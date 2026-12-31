//! Three-way merge in project coordinates. No arbitrary project fields are
//! imported. Start from the live editor and replay only changes relative to
//! the original snapshot. Conflicting groups are opt-in, not last-writer-wins.
use super::*;

pub struct Selection {
    pub project: Project,
    pub rows: Vec<Value>,
    pub kept: Vec<String>,
}
pub fn groups(a: &Project, b: &Project) -> Result<Vec<Group>> {
    let mut list = vec![];
    for g in diff(a, b)? {
        // A colour adjustment and a gain change on the same unlinked
        // source clip can be kept independently. Never split structural edits,
        // shared fields, keyframe sets, or parent-dependent changes.
        if let [Delta::Update { id, fields }] = &g.edits[..]
            && fields.keys().all(|k| {
                matches!(
                    k.as_str(),
                    "strip"
                        | "alignment"
                        | "contrast"
                        | "brightness"
                        | "saturation"
                        | "volume"
                        | "muted"
                        | "x"
                        | "y"
                        | "angle"
                        | "scale"
                        | "opacity"
                        | "text"
                        | "typeset"
                        | "cue"
                        | "size"
                        | "bold"
                        | "color"
                )
            })
            && a.clip(id)?.param.is_empty()
        {
            let mut split = BTreeMap::<u8, BTreeMap<String, Value>>::new();
            for (k, v) in fields {
                let channel = match k.as_str() {
                    "volume" | "muted" | "strip" | "alignment" => 0,
                    "contrast" | "brightness" | "saturation" => 1,
                    "x" | "y" | "angle" | "scale" | "opacity" => 2,
                    _ => 3,
                };
                split
                    .entry(channel)
                    .or_default()
                    .insert(k.clone(), v.clone());
            }
            for f in split.into_values() {
                let mut part = g.clone();
                part.edits = vec![Delta::Update {
                    id: id.clone(),
                    fields: f,
                }];
                list.push(part);
            }
        } else {
            list.push(g)
        }
    }
    for (index, g) in list.iter_mut().enumerate() {
        g.id = format!("g{}", index + 1)
    }
    Ok(list)
}

fn point_map(c: &Clip) -> BTreeMap<(String, i64), f64> {
    c.keys
        .iter()
        .flat_map(|(k, keys)| keys.iter().map(move |&(t, x)| ((k.clone(), t), x)))
        .collect()
}
fn keyed(base: &Clip, live: &Clip, proposed: &Value, conflicts: &mut Vec<String>) -> Result<Value> {
    let mut changed = base.clone();
    changed.keys = serde_json::from_value(proposed.clone())?;
    let (old, desired, mut current) = (point_map(base), point_map(&changed), point_map(live));
    for key in old.keys().chain(desired.keys()).collect::<BTreeSet<_>>() {
        if old.get(key) == desired.get(key) {
            continue;
        }
        if current.get(key) != old.get(key) && current.get(key) != desired.get(key) {
            conflicts.push(format!("{} · 第 {} 帧", key.0, live.timeline(key.1)))
        }
        if let Some(v) = desired.get(key) {
            current.insert(key.clone(), *v);
        } else {
            current.remove(key);
        }
    }
    let mut keys = BTreeMap::<String, Vec<(i64, f64)>>::new();
    for ((axis, t), val) in current {
        keys.entry(axis).or_default().push((t, val))
    }
    Ok(json!(keys))
}
// Merge gain automation by time, and processing parameters by knob, so that
// changing a pan while a proposal is in flight cannot erase a cut or EQ edit.
fn merge_strip(
    a: Option<&Arc<crate::mixer::Strip>>,
    b: Option<&Arc<crate::mixer::Strip>>,
    proposed: Option<Arc<crate::mixer::Strip>>,
    conflicts: &mut Vec<String>,
) -> Result<Option<Arc<crate::mixer::Strip>>> {
    if a == b || b == proposed.as_ref() {
        return Ok(proposed);
    }
    let old = a.cloned().unwrap_or_default();
    let live = b.cloned().unwrap_or_default();
    let want = proposed.unwrap_or_default();
    let base = json!(old);
    let mut out = json!(live);
    let change = json!(want);
    for k in change.as_object().unwrap().keys() {
        if k == "keys" || base[k] == change[k] {
            continue;
        }
        if out[k] != base[k] && out[k] != change[k] {
            conflicts.push(format!("混音 · {k}"))
        }
        out[k] = change[k].clone();
    }
    let mut result: crate::mixer::Strip = serde_json::from_value(out)?;
    if old.keys != want.keys {
        let map = |s: &crate::mixer::Strip| s.keys.iter().copied().collect::<BTreeMap<_, _>>();
        let (prior, target, mut updated) = (map(&old), map(&want), map(&live));
        for f in prior.keys().chain(target.keys()).collect::<BTreeSet<_>>() {
            if prior.get(f) == target.get(f) {
                continue;
            }
            if updated.get(f) != prior.get(f) && updated.get(f) != target.get(f) {
                conflicts.push(format!("音量包络 · 第 {f} 帧"))
            }
            if let Some(v) = target.get(f) {
                updated.insert(*f, *v);
            } else {
                updated.remove(f);
            }
        }
        result.keys = updated.into_iter().collect()
    }
    Ok((result != crate::mixer::Strip::default()).then(|| Arc::new(result)))
}
fn timing(c: &Clip) -> (i64, i64, i64, String) {
    (c.start, c.offset, c.len, c.time_key())
}

/// The engine already holds the complete, validated draft. Producing review
/// rows must not materialize a second project just to discard it.
pub fn initial(base: &Project, source: &[Group]) -> Result<(Vec<Value>, Vec<String>)> {
    let (_, rows, kept) = resolve(base, base, source, None, None)?;
    Ok((rows, kept))
}
pub fn select(
    base: &Project,
    current: &Project,
    source: &[Group],
    wanted: Option<&[String]>,
    previous: Option<&[String]>,
) -> Result<Selection> {
    let (all, rows, kept) = resolve(base, current, source, wanted, previous)?;
    let mut project = apply(current, all.into_iter())?;
    project.revision = uid();
    Ok(Selection {
        project,
        rows,
        kept,
    })
}
// Merge by stable mark, never by stack index. Geometry and frame constraints
// form a single unit (key.node refers to the same knot topology). Appearance
// changes can coexist with a manual correction on that very path.
fn merge_marks(
    base: &Value,
    current: &Value,
    proposal: Value,
    conflicts: &mut Vec<String>,
) -> Value {
    if base == current || current == &proposal {
        return proposal;
    }
    let list = |v: &Value| {
        v["marks"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|m| m["id"].as_str().unwrap_or_default().to_owned())
            .collect::<Vec<_>>()
    };
    let (a, b, c) = (list(base), list(current), list(&proposal));
    let order = if b == a || b == c {
        &c
    } else if c == a {
        &b
    } else {
        // Both reordered, removed or added marks. Even two independent
        // insertions can change how a protect path gates the brush.
        conflicts.push("路径与修复的顺序".into());
        return proposal;
    };
    fn index(v: &Value) -> BTreeMap<&str, &Value> {
        v["marks"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| Some((m["id"].as_str()?, m)))
            .collect()
    }
    let (left, now, right) = (index(base), index(current), index(&proposal));
    let mut marks = vec![];
    let mut merge = |a: &Value, b: &Value, c: &mut Value, label: &str| {
        if a == c {
            *c = b.clone()
        } else if a != b && b != c {
            conflicts.push(label.to_owned())
        }
    };
    for id in order {
        let (src, live, edit) = (
            left.get(id.as_str()),
            now.get(id.as_str()),
            right.get(id.as_str()),
        );
        if live == src || live == edit {
            if let Some(v) = edit {
                marks.push((**v).clone())
            }
            continue;
        }
        if src == edit {
            if let Some(v) = live {
                marks.push((**v).clone())
            }
            continue;
        }
        let (mut src, mut live, mut edit) = (
            src.copied().cloned().unwrap_or_default(),
            live.copied().cloned().unwrap_or_default(),
            edit.copied().cloned().unwrap_or_default(),
        );
        if src.is_object() && live.is_object() && edit.is_object() {
            for prop in [
                "hidden", "feather", "hardness", "diameter", "opacity", "invert",
            ] {
                merge(&src[prop], &live[prop], &mut edit[prop], "精修参数");
                // Remove independent properties from the structural comparison.
                src[prop] = edit[prop].clone();
                live[prop] = edit[prop].clone();
            }
        }
        merge(&src, &live, &mut edit, "路径形状或取样");
        if !edit.is_null() {
            marks.push(edit)
        }
    }
    drop(merge);
    for id in a.iter().filter(|id| !order.contains(id)) {
        if [now.get(id.as_str()), right.get(id.as_str())]
            .into_iter()
            .flatten()
            .any(|v| Some(v) != left.get(id.as_str()))
        {
            conflicts.push("已移除的精修区域".into());
            return proposal;
        }
    }
    if proposal.is_null() || current.is_null() {
        return if b == a { proposal } else { current.clone() };
    }
    let mut out = json!({});
    {
        for k in ["empty", "isolate"] {
            let mut v = proposal[k].clone();
            if base[k] == v {
                v = current[k].clone()
            } else if base[k] != current[k] && current[k] != v {
                conflicts.push("路径应用方式".into())
            }
            if !v.is_null() || out.get(k).is_some() {
                out[k] = v
            }
        }
    }
    out["marks"] = Value::Array(marks);
    out
}

fn resolve(
    base: &Project,
    current: &Project,
    source: &[Group],
    wanted: Option<&[String]>,
    previous: Option<&[String]>,
) -> Result<(Vec<Group>, Vec<Value>, Vec<String>)> {
    ensure!(
        base.width == current.width
            && base.height == current.height
            && base.overscan == current.overscan
            && base.rate() == current.rate(),
        "画幅或帧率已改变，需在新工程重新生成"
    );
    if let Some(ids) = wanted {
        ensure!(
            ids.iter().all(|id| source.iter().any(|g| g.id == *id)),
            "未知修改组"
        );
    }
    let mut all = vec![];
    let mut rows = vec![];
    let mut kept = vec![];
    let mut skipped = vec![];
    for orig in source {
        let mut group = orig.clone();
        let mut conflicts = Vec::<String>::new();
        let mut blocked = String::new();
        let mut preview = vec![];
        let mut spans = vec![];
        for d in &mut group.edits {
            match d {
                Delta::Update { id, fields } => {
                    let a = base.clip(id)?;
                    let Ok(b) = current.clip(id) else {
                        blocked = "对象已删除，请恢复对象后重试".into();
                        continue;
                    };
                    if a.asset != b.asset || a.kind != b.kind {
                        blocked = "对象已换源，请重新生成".into();
                        continue;
                    }
                    if timing(a) != timing(b)
                        && [
                            "start",
                            "offset",
                            "warp",
                            "binding",
                            "group",
                            "len",
                            "keys",
                            "motion",
                            "typeTrack",
                            "rig",
                            "touch",
                            "lift",
                        ]
                        .iter()
                        .any(|k| fields.contains_key(*k))
                    {
                        conflicts.push("时间范围".into());
                    }
                    if !a.asset.is_empty()
                        && base.asset(&a.asset)?.path != current.asset(&a.asset)?.path
                    {
                        blocked = "媒体已重新定位，需核实后重新生成".into();
                        continue;
                    }
                    let scalar = fields
                        .keys()
                        .all(|k| k == "keys" || crate::properties::reviewable(k));
                    let selected = |c: &Clip| {
                        if !scalar {
                            return selected_values(c, fields);
                        }
                        let mut out = json!({});
                        for k in fields.keys() {
                            out[k] = if k == "keys" {
                                json!(c.keys)
                            } else {
                                crate::properties::read(c, k).unwrap_or_default()
                            };
                        }
                        out
                    };
                    let av = selected(a);
                    let bv = selected(b);
                    for (key, value) in fields {
                        if key == "keys" {
                            *value = keyed(a, b, value, &mut conflicts)?;
                        } else if key == "touch"
                            && av["touch"] != bv["touch"]
                            && bv["touch"] != *value
                        {
                            if a.lift.is_some() || b.lift.is_some() {
                                conflicts.push("路径与已重建底图".into())
                            } else {
                                *value = merge_marks(
                                    &av["touch"],
                                    &bv["touch"],
                                    value.take(),
                                    &mut conflicts,
                                )
                            }
                        } else if key == "strip" {
                            *value = json!(merge_strip(
                                a.strip.as_ref(),
                                b.strip.as_ref(),
                                serde_json::from_value(value.clone())?,
                                &mut conflicts
                            )?);
                        } else if av[key.as_str()] != bv[key.as_str()] && bv[key.as_str()] != *value
                        {
                            conflicts.push(key.to_owned());
                        }
                        let tiny = |v: &Value| {
                            if key == "touch" {
                                brief(key, v)
                            } else {
                                match v {
                                    Value::String(s) => Value::String(s.chars().take(64).collect()),
                                    Value::Object(_) | Value::Array(_) => json!("多项"),
                                    _ => v.clone(),
                                }
                            }
                        };
                        preview.push(json!({"id":id,"key":key,"base":tiny(&av[key.as_str()]),"current":tiny(&bv[key.as_str()]),"after":tiny(value)}))
                    }
                    spans.extend(windows(b));
                }
                Delta::Remove { id } => {
                    if let Ok(c) = current.clip(id) {
                        if json!(base.clip(id)?) != json!(c) {
                            conflicts.push("将移除手调过的对象".into())
                        }
                        if current
                            .clips
                            .iter()
                            .any(|v| v.parent == *id && base.clip(&v.id).is_err())
                        {
                            blocked = "手动新增的子层仍需此对象".into()
                        }
                        spans.extend(windows(c));
                    }
                }
                Delta::Insert { clip, .. } => {
                    let c = clip.0.as_ref();
                    if current.clip(&c.id).is_ok() {
                        blocked = "当前工程已有相同编号的对象".into()
                    }
                    if !c.parent.is_empty()
                        && let Ok(a) = base.clip(&c.parent)
                    {
                        if !current.clip(&c.parent).is_ok_and(|b| {
                            timing(a) == timing(b)
                                && a.asset == b.asset
                                && (a.asset.is_empty()
                                    || base.asset(&a.asset).ok().map(|a| &a.path)
                                        == current.asset(&b.asset).ok().map(|b| &b.path))
                        }) {
                            blocked = "依附片段已裁剪、换源或移除，请重新定位".into()
                        }
                    }
                    if current.clips.iter().any(|b| {
                        b.track == c.track
                            && b.start < c.end()
                            && b.end() > c.start
                            && base.clip(&b.id).is_err()
                    }) {
                        conflicts.push(format!("轨道 {} 已有新增片段", c.track + 1));
                    }
                    spans.extend(windows(c));
                }
                Delta::Channel { track, strip } => {
                    let prev = base.console.get(track);
                    let now = current.console.get(track);
                    *strip = merge_strip(prev, now, strip.take(), &mut conflicts)?;
                    preview.push(json!({"key":"strip","base":prev,"current":now,"after":strip}));
                }
                Delta::Content { key, value } => {
                    let before = base.reels.get(key);
                    let now = current.reels.get(key);
                    if before != now && now != value.as_ref() {
                        conflicts.push("共享内容已变更".into())
                    }
                    for v in &current.clips {
                        if v.nested() && current.includes_reel(&v.reel, key) {
                            spans.extend(windows(v));
                            if base.clip(&v.id).is_err() {
                                conflicts.push("共享内容已有新增实例".into())
                            }
                        }
                    }
                    preview.push(json!({"key":"content","base":before.map(|v|v.brief()),"current":now.map(|v|v.brief()),"after":value.as_ref().map(|v|v.brief())}));
                }
                Delta::Canvas { width, height, .. } => {
                    if current
                        .clips
                        .iter()
                        .any(|c| c.kind != "audio" && base.clip(&c.id).is_err())
                    {
                        blocked = "取景后已新增画面，请基于新图层重算画幅".into()
                    }
                    preview.push(json!({"key":"canvas","base":[base.width,base.height],"current":[current.width,current.height],"after":[width,height]}));
                }
                Delta::Tracks { count } => {
                    if *count >= base.tracks {
                        *count = (*count).max(current.tracks)
                    } else if current.tracks != base.tracks {
                        conflicts.push("轨道数".into())
                    }
                }
                Delta::Variants { rows } => {
                    if base.variants != current.variants && current.variants != *rows {
                        // Row identity is positional. Only replay individual cells when the
                        // existing rows have not been renamed or reordered.
                        let n = base.variants.len();
                        if n == current.variants.len()
                            && rows.len() >= n
                            && (0..n).all(|i| {
                                base.variants[i].get("name") == current.variants[i].get("name")
                            })
                        {
                            for i in 0..n {
                                let a = &base.variants[i];
                                let now = &current.variants[i];
                                let mut merged = now.clone();
                                for key in a.keys().chain(rows[i].keys()).collect::<BTreeSet<_>>() {
                                    if a.get(key) == rows[i].get(key) {
                                        continue;
                                    }
                                    if now.get(key) != a.get(key)
                                        && now.get(key) != rows[i].get(key)
                                    {
                                        conflicts.push(format!("第 {} 版 · {key}", i + 1))
                                    }
                                    if let Some(v) = rows[i].get(key) {
                                        merged.insert(key.clone(), v.clone());
                                    } else {
                                        merged.remove(key);
                                    }
                                }
                                rows[i] = merged;
                            }
                        } else {
                            conflicts.push("版本表结构".into())
                        }
                    }
                }
            }
        }
        // A user can add protection while a draft is running. Block only
        // the groups which would write through the new exclusions.
        if current.exclusions() && blocked.is_empty() {
            if let Err(e) = current.automatic_enabled() {
                blocked = e.to_string()
            } else if group.edits.iter().any(|v| match v {
                Delta::Remove { id } => current.clip(id).is_ok_and(|c| current.protected(c)),
                Delta::Update { id, fields } => {
                    current.clip(id).is_ok_and(|c| current.protected(c))
                        || fields
                            .get("track")
                            .and_then(Value::as_i64)
                            .is_some_and(|n| current.manual_tracks.contains(&n))
                }
                Delta::Insert { clip, .. } => current.protected(&clip.0),
                Delta::Channel { track, .. } => current.manual_tracks.contains(track),
                Delta::Content { key, .. } => current.clips.iter().any(|c| {
                    c.nested() && current.protected(c) && current.includes_reel(&c.reel, key)
                }),
                Delta::Variants { rows } => current.clips.iter().any(|c| {
                    current.protected(c)
                        && !c.param.is_empty()
                        && (0..rows.len().max(current.variants.len())).any(|i| {
                            current.variants.get(i).and_then(|r| r.get(&c.param))
                                != rows.get(i).and_then(|r| r.get(&c.param))
                        })
                }),
                _ => false,
            }) {
                blocked = "目标或轨道已设为仅手工编辑".into()
            }
        }
        let selected = if let Some(ids) = wanted {
            ids.contains(&orig.id)
        } else {
            blocked.is_empty()
                && conflicts.is_empty()
                && previous.is_none_or(|v| v.contains(&orig.id))
        };
        if spans.is_empty()
            || group
                .edits
                .iter()
                .any(|d| matches!(d, Delta::Variants { .. } | Delta::Channel { .. }))
        {
            spans = orig.spans.clone()
        }
        if group.edits.iter().any(|d| match d {
            Delta::Update { fields, .. } => {
                fields.contains_key("start") || fields.contains_key("len")
            }
            _ => false,
        }) {
            spans.extend(&orig.spans);
        }
        rows.push(json!({"id":orig.id,"objects":orig.objects,"conflicts":conflicts,"blocked":blocked,"selected":selected,"fields":preview,"spans":merged(spans)}));
        if selected {
            ensure!(blocked.is_empty(), "{blocked}");
            kept.push(orig.id.clone());
            all.push(group)
        } else {
            for edit in &group.edits {
                if let Delta::Insert { index, .. } = edit {
                    skipped.push(*index)
                }
            }
        }
    }
    skipped.sort_unstable();
    for g in &mut all {
        for d in &mut g.edits {
            if let Delta::Insert { index, .. } = d {
                *index = index.saturating_sub(skipped.partition_point(|x| *x < *index));
            }
        }
    }
    Ok((all, rows, kept))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shared_keys_are_merged_per_property_and_frame() -> Result<()> {
        let mut base = Project::new("三方", 640, 360, 24);
        let c = base.title("text", "风", 0, 48);
        base.push(c);
        assert!(groups(&base, &base)?.is_empty());
        let mut local = base.clone();
        let mut draft = base.clone();
        local.clips[0].keys.insert("x".into(), vec![(8, 83.)]);
        draft.clips[0].keys.insert("x".into(), vec![(21, 248.)]);
        let edits = groups(&base, &draft)?;
        let plan = select(&base, &local, &edits, None, None)?;
        assert_eq!(plan.project.clips[0].keys["x"], vec![(8, 83.), (21, 248.)]);
        local.clips[0].keys.get_mut("x").unwrap().push((21, 222.));
        let plan = select(&base, &local, &edits, None, None)?;
        assert!(plan.kept.is_empty());
        assert_eq!(plan.project.clips[0].keys["x"][1].1, 222.);
        let explicit = select(&base, &local, &edits, Some(&[edits[0].id.clone()]), None)?;
        assert_eq!(
            explicit.project.clips[0].keys["x"],
            vec![(8, 83.), (21, 248.)]
        );
        Ok(())
    }
}
