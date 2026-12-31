//! Rebuild nodes through the normal clip, template and animation engines.
//! Provenance lives on the placed instance. It remembers only property hashes,
//! so a later hand-correction survives the next update, including after Save As.
use super::*;
use crate::action::Address;

fn span(m: &Layer, display: [i64; 2], total: i64) -> [i64; 2] {
    let x = m.time.map(|v| {
        display[0] + ((display[1] - display[0]) as f64 * v as f64 / total as f64).round() as i64
    });
    let l = x[0].clamp(display[0], display[1] - 1);
    [l, x[1].clamp(l + 1, display[1])]
}
fn tag(series: &str, id: &str) -> String {
    if id.is_empty() {
        String::new()
    } else {
        format!("fw_{}", token(&format!("{series}:{id}")))
    }
}
fn stamped<'a>(p: &'a Project, m: &Layer, plan: &Plan) -> Option<&'a Clip> {
    p.clips.iter().find(|c| {
        c.placed
            .as_ref()
            .is_some_and(|r| r.series == plan.series && r.row == m.key)
    })
}
fn hashes(c: &Clip) -> Result<Map> {
    let mut result = Map::new();
    for k in [COMMON, LOOK, IMAGE, SOUND, "text"]
        .iter()
        .flat_map(|k| k.split_whitespace())
    {
        if let Some(x) = properties::read(c, k) {
            result.insert(k.into(), object_hash(&x)?);
        }
    }
    if let Some(rule) = c.slot.as_ref().and_then(|s| s.flow) {
        result.insert("flow".into(), object_hash(&rule)?);
    }
    for (k, v) in [
        ("keys", object_hash(&c.keys)?),
        ("grade", object_hash(&c.grade)?),
        ("mix", object_hash(&c.strip)?),
        (
            "plate",
            object_hash(&c.lift.as_ref().map(|q| {
                (
                    q.options(),
                    q.book.reference,
                    q.book.overlay,
                    &q.book.method,
                )
            }))?,
        ),
        ("timing", object_hash(&(c.start, c.len, c.offset))?),
        (
            "groups",
            object_hash(&(
                &c.group,
                &c.param,
                c.slot.as_ref().map(|s| {
                    (
                        &s.group,
                        &s.visible,
                        &s.tint,
                        &s.fit,
                        s.focus,
                        s.wrap,
                        s.repeat,
                        s.min_scale,
                        s.adapt,
                    )
                }),
            ))?,
        ),
        ("typeset", object_hash(&c.typeset)?),
        (
            "asset",
            object_hash(&c.picture_inputs().collect::<Vec<_>>())?,
        ),
        (
            "crop",
            object_hash(&(c.rect, &c.mask, c.halo, &c.key_color, c.tolerance))?,
        ),
        (
            "animation",
            object_hash(&c.cue.as_ref().map(|v| {
                (
                    &v.keys,
                    v.pivot,
                    v.reveal,
                    &v.shape,
                    &v.group,
                    v.shutter,
                    v.stop_at_last,
                )
            }))?,
        ),
    ] {
        result.insert(k.into(), v);
    }
    if !driven(c) && c.touch.is_some() {
        result.insert("paths".into(), object_hash(&c.touch)?);
    }
    Ok(result)
}
fn preserve(c: &Clip, series: &str, m: &Layer) -> Result<BTreeSet<String>> {
    let mut kept = BTreeSet::new();
    if let Some(last) = &c.placed
        && last.series == series
        && last.row == m.key
    {
        let now = hashes(c)?;
        for key in now.keys().chain(last.hashes.keys()) {
            if last.hashes.get(key) != now.get(key) {
                kept.insert(key.clone());
            }
        }
    }
    Ok(kept)
}
fn link(c: &mut Clip, series: &str, m: &Layer, kept: &BTreeSet<String>) -> Result<()> {
    let mut next = hashes(c)?;
    // Do not adopt manual changes into the last machine-written baseline.
    if let Some(last) = &c.placed
        && last.series == series
        && last.row == m.key
    {
        for k in kept {
            if let Some(old) = last.hashes.get(k) {
                next.insert(k.clone(), old.clone());
            } else {
                next.remove(k);
            }
        }
    }
    c.placed = Some(Arc::new(Placement {
        series: series.into(),
        row: m.key.clone(),
        hashes: next,
        contents: m
            .nested
            .as_ref()
            .map(object_hash)
            .transpose()?
            .unwrap_or_default(),
        evidence: c
            .placed
            .as_ref()
            .map(|r| r.evidence.clone())
            .unwrap_or_default(),
    }));
    Ok(())
}
fn slot_key(p: &Project, field: &str, series: &str) -> String {
    if field.is_empty() {
        return String::new();
    }
    let conflict = |name: &str| {
        p.clips
            .iter()
            .chain(p.reels.values().flat_map(|r| &r.clips))
            .any(|c| {
                (c.param == name
                    || c.slot
                        .as_ref()
                        .is_some_and(|s| s.tint == name || s.visible == name))
                    && c.placed.as_ref().is_none_or(|r| r.series != series)
            })
    };
    if !conflict(field) && !p.variants.iter().any(|x| x.contains_key(field)) {
        return field.into();
    }
    format!(
        "{}_{}",
        field.chars().take(180).collect::<String>(),
        &tag(series, field)[3..11]
    )
}
fn rank(p: &Project, min: i64, time: [i64; 2]) -> Result<i64> {
    (min..64)
        .find(|v| {
            !p.manual_tracks.contains(v)
                && !p
                    .clips
                    .iter()
                    .any(|c| c.track == *v && c.start < time[1] && c.end() > time[0])
        })
        .context("没有可用轨道，请先整理图层")
}
struct Clock {
    length: i64,
    duration: i64,
    hz: f64,
    still: Option<[i64; 2]>,
}
impl Clock {
    fn new(m: &Layer, len: i64, hz: f64) -> Self {
        let length = m.time[1] - m.time[0];
        let mut still = m.animation.as_ref().and_then(|v| v.still);
        if still.is_none() {
            // Infer a common hold only where no authored channel moves.
            let mut cuts = vec![0, length - 1];
            let mut moving = vec![];
            for row in m.look.keys.values() {
                for ab in row.windows(2) {
                    cuts.push(ab[0].0);
                    cuts.push(ab[1].0);
                    if (ab[0].1 - ab[1].1).abs() > 1e-5 {
                        moving.push((ab[0].0, ab[1].0))
                    }
                }
            }
            cuts.sort();
            cuts.dedup();
            if !moving.is_empty() && m.animation.is_none() {
                still = cuts
                    .windows(2)
                    .filter(|w| {
                        w[1] - w[0] > length / 6
                            && !moving.iter().any(|&(a, b)| a < w[1] && w[0] < b)
                    })
                    .max_by_key(|w| w[1] - w[0])
                    .map(|w| [w[0], w[1]]);
            }
        }
        Self {
            length,
            duration: len,
            hz,
            still: still.filter(|[a, b]| 0 <= *a && a < b && *b < length),
        }
    }
    fn frame(&self, k: i64) -> i64 {
        let n = self.length - 1;
        let end = self.duration - 1;
        if k <= 0 {
            return 0;
        }
        if k >= n {
            return end;
        }
        if let Some([a, b]) = self.still {
            let ratio = self
                .hz
                .min((end - 1).max(0) as f64 / (a + n - b).max(1) as f64);
            let x = if k <= a {
                k as f64 * ratio
            } else if k >= b {
                end as f64 - (n - k) as f64 * ratio
            } else {
                a as f64 * ratio
                    + (end as f64 - (a + n - b) as f64 * ratio) * (k - a) as f64 / (b - a) as f64
            };
            return x.round() as i64;
        }
        (k as f64 * end as f64 / n as f64).round() as i64
    }
}
fn keys(
    c: &mut Clip,
    m: &Layer,
    map: &Clock,
    series: &str,
    ratio: [f64; 2],
    position: [[f64; 2]; 2],
    protect: &BTreeSet<String>,
) {
    for (name, samples) in &m.look.keys {
        if protect.contains("keys") {
            break;
        }
        if protect.contains(name) || !PROPS.contains(&name.as_str()) && !name.starts_with("grade.")
        {
            continue;
        }
        let [factor, offset] = match name.as_str() {
            "x" => position[0],
            "y" => position[1],
            _ => [1., 0.],
        };
        let mut row = BTreeMap::new();
        for &(dt, v) in samples {
            let t = c.start + map.frame(dt);
            if c.applies(t) {
                row.insert(c.local(t), v * factor + offset);
            }
        }
        if !row.is_empty() {
            c.keys.insert(name.clone(), row.into_iter().collect());
        }
    }
    if protect.contains("animation") {
        return;
    }
    if let Some(a) = &m.animation {
        if a.trace && !a.touched && c.captured() {
            if !a.group.is_empty()
                && let Some(q) = &mut c.cue
            {
                Arc::make_mut(q).group = tag(series, &a.group)
            }
            return;
        }
        let mut q = cue::Cue {
            pivot: a.pivot,
            shutter: a.shutter,
            reveal: a.reveal,
            shape: a.shape.clone(),
            group: tag(series, &a.group),
            touched: true,
            ..Default::default()
        };
        // Fold repeated instants deterministically. Reverse spatial controls
        // along with time, including the ease of the departing segment.
        let mut knots = BTreeMap::new();
        for (n, old) in a.keys.iter().enumerate() {
            let mut k = old.clone();
            k.f = c.local(c.start + map.frame(k.f));
            if c.reversed() {
                std::mem::swap(&mut k.incoming, &mut k.outgoing);
                if n > 0 {
                    let before = &a.keys[n - 1];
                    k.mode = before.mode;
                    k.timing = before
                        .timing
                        .map(|[x, y, u, v]| [1. - u, 1. - v, 1. - x, 1. - y]);
                }
            }
            knots.insert(k.f, k);
        }
        q.keys = knots.into_values().collect();
        q.resize(ratio[0], ratio[1]);
        q.source = c.cue.as_ref().and_then(|s| s.source.clone());
        if a.trace {
            if q.source.is_none() {
                return;
            }
            q.on_new_measurement()
        }
        c.cue = Some(Arc::new(q));
    }
}

fn tweak(
    p: &Project,
    c: &mut Clip,
    d: &Design,
    m: &Layer,
    ch: &Change,
    index: usize,
    plan: &Plan,
    bindings: &BTreeMap<String, String>,
    fresh: bool,
) -> Result<BTreeSet<String>> {
    let kept = preserve(c, &plan.series, m)?;
    let mut protect = kept.clone();
    if !fresh || driven(c) {
        protect.extend(ch.protect.iter().cloned())
    }
    let style = protect.contains("style");
    let ratio = [
        p.width as f64 / d.canvas[0] as f64,
        p.height as f64 / d.canvas[1] as f64,
    ];
    let uniform = ratio[0].min(ratio[1]);
    let mut xy = ratio;
    let mut font = uniform;
    if let Some(root) = footage(p, c) {
        let size = crate::media::fit(p, p.asset(&root.asset)?);
        xy = [
            size.0 as f64 / m.size[0] as f64,
            size.1 as f64 / m.size[1] as f64,
        ];
        if c.kind == "patch" {
            font =
                (xy[1] * c.region(c.start + c.len / 2)[3] / m.region[3].max(0.003)).clamp(0.12, 8.);
            xy = [font, font];
        }
    }
    let hz = p.rate().hz() / d.rate;
    let map = Clock::new(m, c.len, hz);
    let mut position = [[xy[0], 0.], [xy[1], 0.]];
    if !driven(c)
        && matches!(
            c.kind.as_str(),
            "text" | "caption" | "image" | "video" | "compound"
        )
        && d.layers.iter().any(|v| v.needs_match())
    {
        // The base position and animated keys share the same shot transform.
        for (a, size) in [p.width, p.height].into_iter().enumerate() {
            position[a] = [xy[a] * plan.fit[a], plan.fit[2 + a] * size as f64];
        }
    }
    let mut props = Fields::new();
    let mut stash = BTreeMap::new();
    for (k, v) in &m.look.values {
        ensure!(
            eligible(k) && !matches!(k.as_str(), "text" | "dx" | "dy"),
            "不支持的组合属性 {k}"
        );
        if protect.contains(k) || style && LOOK.split_whitespace().any(|s| s == k) || v.is_null() {
            continue;
        }
        if c.keys.contains_key(k) && (!m.look.keys.contains_key(k) || protect.contains("keys")) {
            continue;
        }
        let mut value = v.clone();
        if let Some(x) = v.as_f64() {
            value = match k.as_str() {
                "x" | "y" => {
                    let a = usize::from(k == "y");
                    json!(x * position[a][0] + position[a][1])
                }
                "scale" if c.nested() => json!((x * uniform).clamp(0.01, 30.)),
                "size" => json!((x * font).clamp(4., 4096.)),
                "width" => json!((x * if driven(c) { font } else { ratio[0] }).clamp(1., 65536.)),
                "outline" => json!((x * font).round().clamp(0., 32.) as i64),
                "fadeIn" | "fadeOut" => json!(((x * hz).round() as i64).min(c.len)),
                _ => value,
            }
        }
        if let Some(old) = c.keys.remove(k) {
            stash.insert(k.clone(), old);
        }
        props.insert(k.clone(), value);
    }
    if !props.is_empty() {
        properties::Patch::parse(p, c, c.start, false, &json!(props), false)?.apply(c)
    }
    c.keys.extend(stash);
    if matches!(m.role.as_str(), "text" | "caption" | "print") {
        let replacement = ch.words.get(&index).or(m.replacement.as_ref());
        if !style
            && !protect.contains("typeset")
            && !protect.contains("text")
            && let Some(a) = &m.type_style
        {
            let prev = if ch.versions.is_empty() {
                replacement.cloned().unwrap_or_else(|| c.text.clone())
            } else {
                c.text.clone()
            };
            let mut t = (**a).clone();
            for r in &mut t.runs {
                if let Some(n) = &mut r.style.size {
                    *n = (*n * font as f32).clamp(1., 4096.)
                }
            }
            c.typeset = Some(Arc::new(t));
            c.text = m.replacement.as_ref().unwrap_or(&m.original).clone();
            crate::compose::validate(c)?;
            crate::compose::replace(c, prev);
        }
        if fresh
            && !driven(c)
            && !ch.versions.is_empty()
            && let Some(initial) = &m.replacement
        {
            crate::compose::replace(c, initial.clone());
        }
        if !protect.contains("text")
            && ch.versions.is_empty()
            && let Some(text) = replacement
        {
            crate::compose::replace(c, text.clone())
        }
    }
    if let Some(g) = &m.grade
        && !protect.contains("grade")
    {
        let mut value = g.clone();
        ensure!(value.mask.is_empty(), "请选择目标主体作为蒙版");
        if let Some(k) = &m.mask {
            value.mask = bindings
                .get(k)
                .context("请同时绑定调色使用的主体蒙版")?
                .clone();
        }
        if let Some(current) = &c.grade {
            value.source = current.source.clone();
        }
        c.grade = Some(value)
    }
    if !m.look.mix.is_empty()
        && !protect.contains("mix")
        && (c.nested() || crate::mixer::is_sound(p, c))
    {
        let mut strip = json!(c.strip.as_deref().cloned().unwrap_or_default());
        for (k, v) in &m.look.mix {
            ensure!(
                allowed_mix(k) && !matches!(k.as_str(), "mute" | "duckDb"),
                "不支持的混音设置"
            );
            strip[k] = v.clone();
        }
        c.strip = Some(Arc::new(serde_json::from_value(strip)?));
        crate::mixer::validate_clip(p, c)?;
    }
    if let Some(f) = &m.frame
        && !driven(c)
    {
        if !protect.contains("crop") {
            c.rect = f.crop;
            c.mask = f.shape.clone();
            c.halo = f.feather;
            c.key_color = f.color.clone();
            c.tolerance = f.tolerance;
        }
        if let Some(s) = &f.paths
            && !protect.contains("paths")
        {
            ensure!(s.authored_paths() && c.visual(), "原片轮廓不可迁移");
            let mut paths = (**s).clone();
            paths.rebase_paths(
                m.offset,
                |k| {
                    c.local(c.start + map.frame(k.min(map.length - 1))) + i64::from(k >= map.length)
                },
                hz,
            );
            c.touch = Some(Arc::new(paths))
        }
    }
    if !protect.contains("groups") {
        if !m.group.is_empty() && c.group.is_empty() {
            c.group = tag(&plan.series, &m.group)
        }
        if c.param.is_empty() && !m.field.is_empty() {
            c.param = slot_key(p, &m.field, &plan.series)
        }
        if let Some(s) = &m.slot {
            let role = match m.role.as_str() {
                "text" | "caption" | "print" => "text",
                "video" | "image" => "media",
                k => k,
            };
            let slot = c.slot.get_or_insert_with(|| {
                Box::new(crate::template::Slot {
                    role: role.into(),
                    ..Default::default()
                })
            });
            slot.fit = s.fit.clone();
            slot.focus = s.focus;
            slot.repeat = s.repeat;
            slot.wrap = s.wrap;
            slot.min_scale = s.min_scale;
            if let Some(flow) = s.flow
                && !protect.contains("flow")
                && !c.parent.is_empty()
            {
                let source = p.clip(&c.parent)?;
                let (w, h) = crate::media::fit(p, p.asset(&source.asset)?);
                slot.flow =
                    Some(flow.resized(w as f64 / m.size[0] as f64, h as f64 / m.size[1] as f64));
            }
            if !m.group.is_empty() && slot.group.is_empty() {
                slot.group = tag(&plan.series, &m.group)
            }
            if slot.tint.is_empty() {
                slot.tint = slot_key(p, &s.tint, &plan.series)
            }
            if slot.visible.is_empty() {
                slot.visible = slot_key(p, &s.visible, &plan.series)
            }
            if slot.role == "text" {
                slot.adapt = s.adapt;
            }
        }
    }
    keys(c, m, &map, &plan.series, xy, position, &protect);
    if let Some(id) = ch.media.get(&index)
        && m.plate.is_none()
        && !protect.contains("asset")
    {
        let a = p.asset(id)?;
        ensure!(a.path.is_file() && !a.preview, "请选择已经重连的原始素材");
        if m.required() {
            ensure!(
                &c.asset == id,
                "已放置的素材请从模板替换，避免改写另一个实例"
            )
        } else if let Some(l) = &mut c.lift {
            l.replace = id.clone()
        } else if let Some(s) = &mut c.slot
            && s.window()
        {
            s.replacement = id.clone()
        } else if let Some(q) = &mut c.plane {
            Arc::make_mut(q).decal = id.clone()
        } else {
            anyhow::bail!("请先建立图像槽位")
        }
    }
    link(c, &plan.series, m, &kept)?;
    Ok(kept)
}
fn assets<'a>(d: &'a Design, rows: &mut Vec<&'a Layer>) {
    for v in &d.layers {
        if v.required() {
            rows.push(v)
        }
        if let Some(a) = &v.nested {
            assets(a, rows)
        }
    }
}
fn missing(m: &Layer, ch: &Change) -> Vec<Value> {
    let mut children = Vec::new();
    if let Some(d) = &m.nested {
        assets(d, &mut children)
    }
    children.iter().map(|m|json!({"port":m.port,"kind":m.role,"missing":!ch.media.contains_key(&m.port),"file":m.file})).collect()
}
impl Design {
    pub(in crate::reuse) fn inspect(
        &self,
        ch: &Change,
        p: &Project,
        ids: &[String],
        t: i64,
        mut progress: impl FnMut(f64) -> Result<()>,
    ) -> Result<Value> {
        let plan = assign::plan(p, self, ch, ids, t, &mut progress)?;
        let root = p.clip(&plan.root)?;
        let mut rows = Vec::new();
        for (i, m) in self.layers.iter().enumerate() {
            let pick = &plan.rows[i];
            let matched = pick.hit.map(|j| &plan.choices[j]);
            let mut problem = pick.problem.clone();
            let current = if m.needs_match() {
                matched
                    .and_then(|q| q.layer.as_deref())
                    .and_then(|k| p.clip(k).ok())
            } else {
                stamped(p, m, &plan)
            };
            let kept = current
                .map(|c| preserve(c, &plan.series, m))
                .transpose()?
                .unwrap_or_default();
            let choices=pick.choices.iter().take(24).map(|&(j,score)|{
                let c=&plan.choices[j];
                json!({"key":c.key,"name":c.name.chars().take(64).collect::<String>(),"rect":c.rect,"span":c.span,"t":c.at,"locked":c.block_for(m),"score":score,"existing":c.layer.is_some()})
            }).collect::<Vec<_>>();
            let files = missing(m, ch);
            if m.plate.as_ref().is_some_and(|l| l.mode == "replace")
                && current.is_some()
                && !ch.media.contains_key(&i)
                && !ch.protect.contains("plate")
                && current
                    .and_then(|c| c.lift.as_ref())
                    .is_none_or(|l| l.replace.is_empty())
            {
                problem = "请选择替换主体的图片".into();
            }
            let mut titles = vec![];
            if let Some(d) = &m.nested {
                child_titles(d, &mut titles)
            }
            let shared = current.is_some_and(|c| c.nested() && p.users(&c.reel) > 1);
            if current.is_none() && files.iter().any(|v| v["missing"] == true) {
                problem = "请选择内部插镜素材".into()
            }
            if m.mask.iter().chain(&m.guard).any(|k| {
                !self.layers.iter().enumerate().any(|(n, v)| {
                    v.key == *k
                        && !ch.omit.contains(&n)
                        && plan.rows[n].hit.is_some()
                        && plan.rows[n].problem.is_empty()
                })
            }) {
                problem = "需同时绑定对应主体蒙版".into()
            }
            let range = current
                .map(|v| [v.start, v.end()])
                .unwrap_or_else(|| span(m, plan.display, self.span));
            let times = matched.map_or(range, |m| m.span);
            if m.role == "subject" && current.is_none() && pick.choices.is_empty() {
                problem = "请先在这段视频里分离主体，再选中对应层".into()
            }
            if m.role == "print"
                && !ch.versions.is_empty()
                && matched.is_some_and(|c| c.layer.is_none() && c.name.is_empty())
            {
                problem = "要单独更改版本，请先确认视频里的原字".into()
            }
            rows.push(json!({"n":i,"role":m.role,"referenceOnly":m.reference_only,"name":m.hint,"field":m.field,"choices":choices,"issue":problem,
                "matched":matched.map(|h|&h.key),"fixed":pick.fixed,"kept":kept,"span":times,"existing":current.is_some(),
                "score":pick.confidence,"gap":pick.margin,"files":files,"titles":titles,"shared":shared,
                "rebuild":m.plate.as_ref().is_some_and(|l|l.mode!="copy")&&current.is_some_and(|c|c.lift.is_none())||matched.is_some_and(|m|m.operation.is_some())||m.detached&&current.is_none_or(|v|v.slot.as_ref().is_none_or(|s|s.bottom.is_none()))||
                    m.animation.as_ref().is_some_and(|a|a.trace)&&current.is_none_or(|c|!c.captured())}));
        }
        progress(1.)?;
        Ok(
            json!({"layout":true,"target":root.id,"base":p.revision,"range":plan.range,"issue":plan.issue,"notes":self.notes,
            "display":plan.display,"steps":rows}),
        )
    }
}
fn author(
    p: &Project,
    m: &Layer,
    ch: &Change,
    time: [i64; 2],
    track: i64,
    hz: f64,
    nested: String,
) -> Result<Clip> {
    let mut c = Clip {
        kind: m.role.clone(),
        start: time[0],
        len: time[1] - time[0],
        track,
        ..Default::default()
    };
    if m.required() {
        let a = p.asset(ch.media.get(&m.port).context("请选择已导入的设计素材")?)?;
        ensure!(a.path.is_file() && !a.preview, "请先重连设计素材");
        ensure!(
            a.kind == m.role || m.role == "audio" && a.audio,
            "素材类型不匹配"
        );
        c.asset = a.id.clone();
        if a.kind != "image" {
            let n = p.frames(a);
            c.offset = ((m.offset as f64 * hz).round() as i64).clamp(0, (n - c.len).max(0));
            c.len = c.len.min(n - c.offset);
            ensure!(c.len > 0, "插镜没有可用时长");
        }
    }
    if c.nested() {
        c.reel = nested;
    }
    ensure!(
        matches!(
            m.role.as_str(),
            "image" | "video" | "text" | "caption" | "compound" | "adjustment" | "audio"
        ),
        "不能直接添加此类图层"
    );
    Ok(c)
}

// Update only the members we created. Deleted/split members are deliberate
// local decisions. If the receiver later acquired siblings, break the link
// with the normal instance operation before changing any child.
fn revise_inside(
    p: &mut Project,
    id: &str,
    m: &Layer,
    ch: &Change,
    parent: &str,
    depth: usize,
    kept: &mut Vec<usize>,
) -> Result<()> {
    let Some(d) = &m.nested else { return Ok(()) };
    ensure!(
        depth <= 10
            && !d.layers.is_empty()
            && d.span > 0
            && d.rate > 0.
            && d.canvas.iter().all(|&s| s > 0),
        "内部组合无效"
    );
    let wrapper = p.clip(id)?;
    let fingerprint = object_hash(d)?;
    let update = wrapper
        .placed
        .as_ref()
        .is_some_and(|x| x.contents != fingerprint);
    fn touched(d: &Design, ch: &Change) -> bool {
        d.layers.iter().any(|x| {
            ch.words.contains_key(&x.port)
                || x.nested.as_ref().is_some_and(|nested| touched(nested, ch))
        })
    }
    if !update && !touched(d, ch) {
        return Ok(());
    }
    let t = wrapper.start;
    p.isolate(id)?;
    let at = p.enter(id, t)?;
    let result = (|| -> Result<()> {
        let plan = Plan::inside(tag(parent, &m.key), p.duration());
        for part in &d.layers {
            ensure!(
                !part.needs_match()
                    && part.time[0] >= 0
                    && part.time[1] > part.time[0]
                    && part.time[1] <= d.span
                    && part.size.iter().all(|&s| s > 0),
                "内部组合的图层或时段无效"
            );
            if !update
                && !ch.words.contains_key(&part.port)
                && part
                    .nested
                    .as_ref()
                    .is_none_or(|nested| !touched(nested, ch))
            {
                continue;
            }
            let mut found = p.clips.iter().filter(|x| {
                x.placed
                    .as_ref()
                    .is_some_and(|r| r.series == plan.series && r.row == part.key)
            });
            let Some(c) = found.next() else {
                kept.push(part.port);
                continue;
            };
            if found.next().is_some()
                || c.len == 0
                || role(c) != part.role
                || assign::protected(p, c)
            {
                kept.push(part.port);
                continue;
            }
            let k = c.id.clone();
            revise_inside(p, &k, part, ch, &plan.series, depth + 1, kept)?;
            let mut c = p.clip(&k)?.clone();
            let locked = tweak(
                p,
                &mut c,
                d,
                part,
                ch,
                part.port,
                &plan,
                &BTreeMap::new(),
                false,
            )?;
            if !locked.is_empty() {
                kept.push(part.port)
            }
            *p.clips.iter_mut().find(|x| x.id == k).unwrap() = c;
        }
        Ok(())
    })();
    p.leave(at)?;
    result
}
impl Plan {
    fn inside(series: String, length: i64) -> Self {
        Self {
            root: String::new(),
            range: [0, length],
            series,
            display: [0, length],
            fit: [1., 1., 0., 0.],
            issue: String::new(),
            rows: vec![],
            choices: vec![],
        }
    }
}
fn child_titles(d: &Design, out: &mut Vec<Value>) {
    for part in &d.layers {
        if let Some(nested) = &part.nested {
            child_titles(nested, out)
        } else if matches!(part.role.as_str(), "text" | "caption") {
            out.push(json!({"port":part.port,"text":part.replacement,"name":part.hint}));
        }
    }
}
// Independent child reels retain their own canvas and layer order. Run the
// same mapping recursively; never flatten to a temporary image or movie.
fn reel(
    p: &mut Project,
    m: &Layer,
    length: i64,
    ch: &Change,
    parent: &str,
    depth: usize,
) -> Result<String> {
    let Some(d) = &m.nested else {
        return Ok(String::new());
    };
    ensure!(
        depth <= 10
            && m.role == "compound"
            && (1..=20_000_000).contains(&d.span)
            && (1..=128).contains(&d.layers.len())
            && d.canvas.iter().all(|x| *x > 0 && *x <= 32768)
            && d.rate > 0.,
        "嵌套组合无效"
    );
    let series = tag(parent, &m.key);
    let mut local = Project::new("", d.canvas[0], d.canvas[1], p.fps).with_rate(p.rate());
    local.assets = p.assets.clone();
    let hz = p.rate().hz() / d.rate;
    let plan = Plan::inside(series, length);
    for part in &d.layers {
        ensure!(
            !part.needs_match()
                && part.time[0] >= 0
                && part.time[1] <= d.span
                && part.time[0] < part.time[1],
            "请先在目标复合片段内匹配原片"
        );
        let interval = span(part, [0, length], d.span);
        let nested = reel(
            p,
            part,
            interval[1] - interval[0],
            ch,
            &plan.series,
            depth + 1,
        )?;
        let mut c = author(&local, part, ch, interval, part.z, hz, nested)?;
        tweak(
            &local,
            &mut c,
            d,
            part,
            ch,
            part.port,
            &plan,
            &BTreeMap::new(),
            true,
        )?;
        local.push(c);
    }
    let key = uid();
    p.reels.insert(
        key.clone(),
        Arc::new(crate::compound::Reel {
            name: "复用组合".into(),
            width: local.width,
            height: local.height,
            duration_floor: length,
            manual_tracks: Default::default(),
            console: Default::default(),
            tracks: local.tracks,
            clips: local.clips,
        }),
    );
    Ok(key)
}

// A plate belongs to the receiving matte. Its colour samples, camera solution
// and replacement asset never come from the donor. Reuse the receiving book
// for editorial changes that do not change its support or occluder.
fn plate(
    p: &mut Project,
    c: &mut Clip,
    m: &Layer,
    ch: &Change,
    bindings: &BTreeMap<String, String>,
    kept: &BTreeSet<String>,
    progress: impl FnMut(f64, &str) -> Result<()>,
) -> Result<bool> {
    let Some(spec) = &m.plate else {
        return Ok(false);
    };
    if kept.contains("plate") || ch.protect.contains("plate") {
        return Ok(false);
    }
    ensure!(
        c.kind == "cutout"
            && (0.0..=1.0).contains(&spec.window[0])
            && spec.window[0] < spec.window[1]
            && spec.window[1] <= 1.,
        "请先在目标原片分离主体"
    );
    let prev = c.lift.as_ref();
    let guard = if let Some(key) = &m.guard {
        bindings.get(key).context("请同时绑定遮挡主体")?.clone()
    } else {
        prev.map_or_else(String::new, |v| v.guard.clone())
    };
    let media = if kept.contains("asset") || ch.protect.contains("asset") {
        None
    } else {
        ch.media.get(&m.port)
    };
    let replace = media
        .cloned()
        .or_else(|| prev.map(|v| v.replace.clone()))
        .unwrap_or_default();
    let mode = if media.is_some() {
        "replace"
    } else {
        &spec.mode
    };
    if mode == "replace" {
        ensure!(!replace.is_empty(), "请选择替换主体的图片");
        let a = p.asset(&replace)?;
        ensure!(
            a.kind == "image" && !a.preview && a.path.is_file(),
            "请先重连替换图片"
        )
    }
    if mode == "copy" && prev.is_none() {
        return Ok(false);
    }
    let (w, h) = crate::media::fit(p, p.asset(&c.asset)?);
    let rx = w as f32 / m.size[0] as f32;
    let ry = h as f32 / m.size[1] as f32;
    let expand = (spec.expand * rx.min(ry)).min(40.);
    let shade = (spec.shade * rx.min(ry)).min(240.);
    let shift = [spec.shift[0] * rx, spec.shift[1] * ry];
    let [l, r] = spec
        .window
        .map(|x| c.start + (x * c.len as f64).round() as i64);
    let a = l.min(c.end() - 1);
    let b = r.max(a + 1);
    let (first, end) = c.source_window(a, b);
    if let Some(last) = &mut c.lift
        && (mode == "copy"
            || (last.book.protect == guard
                && last.book.padding >= expand
                && last.book.reach >= shade
                && last.first <= first
                && last.end >= end))
    {
        last.mode = mode.into();
        last.strength = spec.strength;
        last.shift = shift;
        last.expand = expand;
        last.shade = shade;
        last.guard = guard;
        last.replace = replace;
        if mode != "copy" {
            last.first = first;
            last.end = end;
        }
        return Ok(false);
    }
    let args = json!({"first":a,"end":b,"method":"texture","guard":guard,
        "expand":expand,"shade":shade,"strength":spec.strength,"shift":shift,"mode":mode,"replace":replace});
    crate::solve::plate(p, &c.id, &args, progress)?;
    let rebuilt = p.clip(&c.id)?;
    c.origin.clone_from(&rebuilt.origin);
    c.lift.clone_from(&rebuilt.lift);
    Ok(true)
}

fn match_layer(
    p: &mut Project,
    root: &str,
    c: &Candidate,
    m: &Layer,
    new: &str,
    ch: &Change,
    mut progress: impl FnMut(f64) -> Result<()>,
) -> Result<String> {
    if let Some(id) = &c.layer {
        let clip = p.clip(id)?;
        if ch.scope == Scope::Pass && (clip.passes().len() > 1 || clip.visible_ranges().len() > 1) {
            return crate::compound::isolate_pass(p, id, c.at);
        }
        return Ok(id.clone());
    }
    let mut v = (**c.operation.as_ref().context("候选已过期")?).clone();
    v["enabled"] = true.into();
    v["id"] = root.into();
    v["param"] = new.into();
    v["role"] = if m.role == "print" {
        "text"
    } else {
        m.role.as_str()
    }
    .into();
    if m.role == "print" {
        v["op"] = "patch".into();
        v["text"] = if c.name.is_empty() {
            ch.words
                .get(&m.port)
                .or(m.replacement.as_ref())
                .context("新片文字未识读，请提供目标文字")?
                .clone()
        } else {
            c.name.clone()
        }
        .into();
        v["fitStyle"] = true.into();
        v["original"] = c.name.clone().into();
    }
    v["motionFit"] = false.into();
    let id = crate::template::reconstruct(p, &json!({"id":root,"layers":[v]}), &mut progress)?;
    Ok(id)
}
impl Design {
    pub(in crate::reuse) fn apply(
        &self,
        ch: &Change,
        p: &mut Project,
        ids: &[String],
        t: i64,
        media: &mut Media,
        mut progress: impl FnMut(f64) -> Result<()>,
    ) -> Result<Effect> {
        p.automatic_enabled()?;
        let plan = assign::plan(p, self, ch, ids, t, |f| progress(f * 0.32))?;
        ensure!(plan.issue.is_empty(), "{}", plan.issue);
        ensure!(
            ch.versions.is_empty() || ch.scope != Scope::Pass,
            "单次经过不写入共享版本"
        );
        ensure!(
            ch.versions.is_empty() || !ch.words.keys().any(|n| *n >= self.layers.len()),
            "复合片段内部文字请在当前实例修改，或进入内部设置版本"
        );
        let mut bindings = BTreeMap::new();
        let mut planned = Vec::new();
        for (i, m) in self.layers.iter().enumerate() {
            if ch.omit.contains(&i) {
                continue;
            }
            let pick = &plan.rows[i];
            ensure!(
                pick.problem.is_empty(),
                "第 {} 项 · {}，请先匹配或跳过",
                i + 1,
                pick.problem
            );
            let cand = pick.hit.map(|j| &plan.choices[j]);
            ensure!(
                ch.versions.is_empty()
                    || m.role != "print"
                    || !cand.is_some_and(|c| c.layer.is_none() && c.name.is_empty()),
                "要单独更改版本，请先确认视频里的原字"
            );
            let prev = if m.needs_match() {
                cand.and_then(|c| c.layer.as_ref())
                    .and_then(|id| p.clip(id).ok())
            } else {
                stamped(p, m, &plan)
            };
            if let Some(c) = prev {
                ensure!(
                    m.reference_only || !assign::protected(p, c),
                    "第 {} 项由用户保护",
                    i + 1
                );
                if c.kind == "cutout" {
                    bindings.insert(m.key.clone(), c.matte_id().to_owned());
                }
            }
            if m.reference_only {
                ensure!(
                    m.role == "subject" && prev.is_some(),
                    "请绑定新片已有的主体蒙版"
                );
                continue;
            }
            planned.push((i, m, cand, prev.map(|c| c.id.clone())));
        }
        ensure!(!planned.is_empty(), "请至少选择一项");
        let old = p.exclusions().then(|| p.clone());
        let mut out = Effect::new("reuse", String::new());
        let mut targets = Targets::new();
        let mut applied = BTreeSet::new();
        let mut cells = Vec::new();
        let mut next = p.clip(&plan.root)?.track + 1;
        let count = planned.len();
        let mut receipts = vec![];
        for (step, (i, m, cand, existing)) in planned.into_iter().enumerate() {
            let mut update = |f: f64| progress(0.32 + 0.67 * (step as f64 + f) / count as f64);
            update(0.)?;
            if let Some(k) = &existing {
                out.before.push(Address::of(p, p.clip(k)?))
            }
            let mut field = slot_key(p, &m.field, &plan.series);
            if field.is_empty() {
                field = format!("layer_{}", token(&format!("{}{}", plan.series, m.key)))
            }
            let id = if let Some(hit) = cand {
                let id = match_layer(p, &plan.root, hit, m, &field, ch, |f| update(f * 0.38))
                    .with_context(|| format!("第 {} 项 · 重新拟合新片", i + 1))?;
                if existing.is_none() {
                    let tr = rank(p, next, hit.span)?;
                    p.clips.iter_mut().find(|v| v.id == id).unwrap().track = tr;
                    p.tracks = p.tracks.max(tr + 1);
                }
                if m.animation.as_ref().is_some_and(|v| v.trace)
                    && !p.clip(&id)?.captured()
                    && !ch.protect.contains("animation")
                {
                    ensure!(
                        p.clip(&id)?.plane.is_none(),
                        "第 {} 项已有透视，请保留目标动效",
                        i + 1
                    );
                    let op = cue::Change {
                        mode: "trace".into(),
                        ..Default::default()
                    };
                    cue::recover(p, &id, hit.at, &op, media, |f, _| update(0.38 + 0.37 * f))?;
                }
                if m.detached
                    && p.clip(&id)?
                        .slot
                        .as_ref()
                        .is_some_and(|s| s.bottom.is_none())
                {
                    crate::template::detach(p, &json!({"id":id,"method":"texture"}), |f, _| {
                        update(0.75 + 0.2 * f)
                    })?;
                }
                id
            } else if let Some(id) = &existing {
                id.clone()
            } else {
                let time = span(m, plan.display, self.span);
                let tr = rank(p, next, time)?;
                let nested = reel(p, m, time[1] - time[0], ch, &plan.series, 1)?;
                let c = author(p, m, ch, time, tr, p.rate().hz() / self.rate, nested)?;
                p.push(c)
            };
            ensure!(
                applied.insert(id.clone()),
                "多个位置引用同一个实际图层。请选择单次经过"
            );
            let mut kept_children = vec![];
            if existing.is_some() {
                revise_inside(p, &id, m, ch, &plan.series, 1, &mut kept_children)?;
            }
            let mut c = p.clip(&id)?.clone();
            next = next.max(c.track + 1);
            let kept = tweak(
                p,
                &mut c,
                self,
                m,
                ch,
                i,
                &plan,
                &bindings,
                existing.is_none(),
            )
            .with_context(|| format!("第 {} 项 · {}", i + 1, m.hint))?;
            let rebuilt = plate(p, &mut c, m, ch, &bindings, &kept, |f, _| {
                update(0.4 + 0.58 * f)
            })?;
            if m.plate.is_some() {
                link(&mut c, &plan.series, m, &kept)?
            }
            if !ch.versions.is_empty()
                && c.lettering()
                && !kept.contains("text")
                && !ch.protect.contains("text")
                && let Some(new) = ch.words.get(&i).or(m.replacement.as_ref())
            {
                cells.push((id.clone(), new.clone()));
            }
            if let Some(h) = cand
                && h.operation.is_some()
                && let Some(marker) = &mut c.placed
            {
                Arc::make_mut(marker).evidence = h.key.clone();
            }
            let spans = c.visible_ranges();
            ensure!(
                !spans.is_empty()
                    && spans
                        .iter()
                        .all(|s| s[0] >= plan.range[0] && s[1] <= plan.range[1]),
                "第 {} 项跨越了选定范围，请单独选择对应片段",
                i + 1
            );
            out.ranges.extend(&spans);
            out.id = id.clone();
            out.after.push(Address::of(p, &c));
            targets.insert(
                id.clone(),
                Target {
                    origin: existing.clone().unwrap_or_else(|| plan.root.clone()),
                    spans: spans.clone(),
                    ..Default::default()
                },
            );
            receipts.push(json!({"row":i,"id":id,"ranges":spans,"kept":kept,"protectedMembers":kept_children,"plateRebuilt":rebuilt,"kind":m.role,"created":existing.is_none(),"rebound":cand.is_some()}));
            *p.clips.iter_mut().find(|v| v.id == id).unwrap() = c;
        }
        // Reflow only complete groups created on this pass. A later partial
        // retry must never move a corrected sibling or rebaseline its keys.
        let fresh: BTreeSet<_> = receipts
            .iter()
            .filter(|r| r["created"] == true)
            .filter_map(|v| v["id"].as_str())
            .collect();
        let mut groups = BTreeMap::<(String, String), Vec<usize>>::new();
        for (i, c) in p.clips.iter().enumerate() {
            if let Some(s) = &c.slot
                && !s.group.is_empty()
                && !c.parent.is_empty()
            {
                groups
                    .entry((c.parent.clone(), s.group.clone()))
                    .or_default()
                    .push(i)
            }
        }
        for members in groups.values().filter(|ids| ids.len() > 1) {
            let c = &p.clips[members[0]];
            let Some(rule) = c.slot.as_ref().and_then(|s| s.flow) else {
                continue;
            };
            if !members.iter().all(|&i| {
                fresh.contains(p.clips[i].id.as_str())
                    && p.clips[i].slot.as_ref().and_then(|s| s.flow) == Some(rule)
            }) {
                continue;
            }
            let op = json!({"op":"layout","id":c.id,"flow":rule,"remember":true});
            crate::template::layout_effect(p, &op)?;
            for &i in members {
                let c = &mut p.clips[i];
                let calculated = hashes(c)?;
                if let Some(link) = c.placed.as_mut() {
                    Arc::make_mut(link).hashes = calculated;
                }
            }
        }
        if !cells.is_empty() {
            for (key, _) in &cells {
                let field = &p.clip(key)?.param;
                ensure!(
                    field.is_empty()
                        || !p
                            .clips
                            .iter()
                            .chain(p.reels.values().flat_map(|r| &r.clips))
                            .any(|v| &v.param == field && !applied.contains(&v.id)),
                    "字段还关联未选择的层，请先解除绑定或同时选择"
                );
                targets.get_mut(key).unwrap().versions.extend(&ch.versions)
            }
            let e = Edit::Versions(
                ch.versions
                    .iter()
                    .map(|&n| crate::action::Version {
                        number: Some(n),
                        name: String::new(),
                        cells: cells.clone(),
                    })
                    .collect(),
            )
            .apply(p)?;
            out.variants = e.variants;
        }
        if let Some(before) = old {
            before.allow_automation(p)?
        }
        p.check()?;
        out.observation =
            Some(json!({"scope":ch.scope,"targets":targets,"layout":receipts,"notes":self.notes}));
        out.fields = vec!["layout".into()];
        out.affected = out
            .ranges
            .iter()
            .map(|&[a, b]| Span(a, b))
            .reduce(|a, b| Span(a.0.min(b.0), a.1.max(b.1)));
        progress(1.)?;
        Ok(out)
    }
}
