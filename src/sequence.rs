//! Structural timeline edits. Intervals are half-open and the caller owns the transaction.
use crate::{
    action::{Address, Effect},
    captiming as ct,
    model::*,
};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct Change {
    kind: Kind,
    delta: i64,
    tracks: i64,
    start: i64,
    end: i64,
    len: i64,
    from: Option<usize>,
    to: Option<usize>,
    exclude_tracks: Vec<i64>,
    solo: bool,
    allow_reflow: bool,
    asset: String,
    track: Option<i64>,
    overlap: bool,
}
#[derive(Deserialize, Default, Clone, Copy, PartialEq)]
#[serde(rename_all = "camelCase")]
enum Kind {
    #[default]
    Invalid,
    Group,
    Ungroup,
    Move,
    Slip,
    Roll,
    Detach,
    Split,
    Delete,
    RippleDelete,
    Keep,
    Insert,
    Transition,
}

/// Compact, read-only presentation of the same map used for decoding.
pub fn describe(p: &Project, id: &str, t: i64) -> Result<serde_json::Value> {
    let c = p.clip(id)?;
    let clock = c.curve();
    if c.len == 0 {
        return Ok(serde_json::json!({"id":c.id,"duration":0,"outside":true,"binding":c.binding}));
    }
    let t = c.handle(t);
    let (a, b) = clock.range();
    let visits = c.visits(c.local(t) as f64 - 0.5, c.local(t) as f64 + 0.5);
    let mut points = Vec::new();
    for i in 0..=144 {
        let at = c.len as f64 * i as f64 / 144.;
        let (f, speed) = clock.sample(at);
        points.push([at, f, speed]);
    }
    let source_len = p.source_len(c).ok();
    Ok(
        serde_json::json!({"id":c.id,"start":c.start,"end":c.end(),"duration":c.len,
        "content":c.nested().then_some(&c.reel),"sourceIn":a.min(b),"sourceOut":a.max(b),"sourceFrames":source_len,"reverse":clock.backwards(),"speed":clock.distance()/c.len as f64,"passes":clock.legs(),"visits":visits,"visible":c.visible_ranges(),
        "at":t,"source":c.position(t),"velocity":clock.sample((t-c.start)as f64).1,
        "sampling":clock.sampling,"smooth":clock.smooth,"pins":clock.knots.iter().map(|k|(k.0,k.1)).collect::<Vec<_>>(),"curve":points}),
    )
}
pub fn plan(p: &Project, v: &serde_json::Value) -> Result<serde_json::Value> {
    use crate::action::Edit;
    use serde_json::json;
    let op = &v["command"];
    let t = num(v, "t", 0);
    if op.is_null() {
        return describe(p, &text(v, "id")?, t);
    }
    ensure!(
        matches!(op["op"].as_str(), Some("retime" | "sequence" | "compound")),
        "仅用于时间线操作"
    );
    let mut edit = Edit::from_wire(p, op)?.context("未知命令")?;
    let mut range = None;
    let mut info = None;
    if let Edit::Sequence(ids, x) = &edit
        && matches!(x.kind, Kind::RippleDelete | Kind::Keep)
    {
        range = Some(x.range(p, ids)?)
    }
    let mut protected = false;
    if let Edit::Sequence(_, ch) = &mut edit
        && matches!(
            ch.kind,
            Kind::Keep | Kind::RippleDelete | Kind::Insert | Kind::Split
        )
    {
        let (l, r) = range.unwrap_or((ch.start, ch.start));
        protected = p.clips.iter().any(|c| {
            c.kind == "caption"
                && !ch.exclude_tracks.contains(&c.track)
                && [l, r].iter().any(|t| c.start < *t && *t < c.end())
                && crate::dialogue::protected(p, c)
        });
        // The trial may reflow a protected translation to show the scope.
        // The real command still needs explicit consent and an unchanged base.
        ch.allow_reflow = protected;
    }
    let mut trial = p.clone();
    let fx = edit.apply(&mut trial)?;
    let mut warnings = vec![];
    let changed = fx.writes().collect::<HashSet<_>>();
    let parked = trial
        .clips
        .iter()
        .filter(|c| c.len == 0 && changed.contains(c.id.as_str()))
        .count();
    let restored = p
        .clips
        .iter()
        .filter(|c| {
            c.len == 0
                && changed.contains(c.id.as_str())
                && trial.clip(&c.id).is_ok_and(|x| x.len > 0)
        })
        .count();
    if parked > 0 {
        warnings.push("有图层超出源片区间，已保留校正，扩大范围可恢复")
    }
    if restored > 0 {
        warnings.push("已恢复原先超出范围的图层")
    }
    if op["op"] == "compound"
        && let Ok(c) = trial.clip(&fx.id)
        && c.nested()
    {
        info = Some(describe(&trial, &fx.id, t)?);
    }
    if op["op"] == "retime" {
        if trial.clip(&fx.id).is_ok_and(Clip::nested) && op["id"].as_str() != Some(fx.id.as_str()) {
            warnings.push("独立字幕与声音会收入可双击打开的复合片段，随画面一起往返")
        } else if fx.before.len() > fx.after.len() {
            warnings.push("有独立图层或字幕将随选区一起裁去。需要保留时请取消同步或先解除编组")
        }
        let c = trial.clip(&fx.id)?;
        info = Some(describe(&trial, &c.id, t)?);
        if trial
            .clips
            .iter()
            .any(|x| x.track == c.track && x.id != c.id && x.start < c.end() && x.end() > c.start)
        {
            warnings.push("与同轨片段重叠，可开启波纹移动后续片段")
        }
        if c.reversed()
            && trial
                .clips
                .iter()
                .any(|x| x.kind == "caption" && x.start < c.end() && x.end() > c.start)
        {
            warnings.push("倒放原声，独立配音仍按正序朗读")
        }
    }
    let mut tracks = fx
        .before
        .iter()
        .chain(fx.after.iter())
        .map(|a| a.track)
        .collect::<Vec<_>>();
    tracks.sort();
    tracks.dedup();
    let names = fx.writes().take(12).map(str::to_owned).collect::<Vec<_>>();
    Ok(
        json!({"base":p.revision,"range":range,"protected":protected,"affected":fx.affected,"tracks":tracks,"count":changed.len(),
              "ids":names,"parked":parked,"restored":restored,"duration":trial.duration(),"map":info,"warnings":warnings}),
    )
}

pub const HELP: &str = "sequence: ids:[clip IDs] + change:{kind:group|ungroup|move(delta,tracks)|slip(delta source frames)|split(start)|roll(delta)|detach|transition(len,overlap?:shorten timeline instead of using handles)|delete|rippleDelete|keep|insert(start,len gap, supplied clips or asset?:existing asset ID,track?,len=0 for whole asset),allowReflow?:explicit permission to redivide locked translations and flag them for review,solo?:ignore linked clips,excludeTracks?:[zero-based tracks]}. rippleDelete/keep across tracks take [start,end) OR one caption ID + from,to exclusive word indices. Roll/transition need two adjacent cuts.";
pub fn record(
    p: &mut Project,
    out: &mut Effect,
    apply: impl FnOnce(&mut Project) -> Result<()>,
) -> Result<()> {
    // No second project snapshot, serialization of masks, or comparison of video buffers.
    let tag = |c: &Clip| {
        (
            (
                c.start, c.offset, c.len, c.track, c.fade_in, c.fade_out, c.muted, c.hidden,
                c.mix_out,
            ),
            (c.parent.clone(), c.reel.clone(), c.kind.clone()),
            c.group.clone(),
            c.warp.clone(),
            c.binding.clone(),
        )
    };
    let mut was: HashMap<_, _> = p
        .clips
        .iter()
        .map(|c| (c.id.clone(), (tag(c), Address::of(p, c))))
        .collect();
    let variants = p.variants.clone();
    apply(p)?;
    for c in &p.clips {
        if let Some((old, before)) = was.remove(&c.id) {
            if old == tag(c) {
                continue;
            }
            out.before.push(before)
        }
        p.check_clip(c)?;
        out.after.push(Address::of(p, c));
    }
    for (_, (_, before)) in was {
        out.before.push(before)
    }
    if out.id.is_empty() || !p.clips.iter().any(|c| c.id == out.id) {
        out.id = out.after.first().map_or_else(String::new, |a| a.id.clone());
    }
    if variants != p.variants {
        out.variants = (1..=p.variants.len()).collect()
    }
    out.fields.push("timeline".into());
    Ok(())
}

fn index(p: &Project, id: &str) -> Result<usize> {
    p.clips
        .iter()
        .position(|x| x.id == id)
        .context("片段不存在")
}
fn roots(p: &Project, ids: &[String], solo: bool) -> Result<HashSet<String>> {
    let mut set = HashSet::new();
    let mut groups = HashSet::new();
    for id in ids {
        let c = p.clip(id)?;
        set.insert(id.clone());
        if !c.group.is_empty() && !solo {
            groups.insert(&c.group);
        }
    }
    for c in &p.clips {
        if groups.contains(&c.group) {
            set.insert(c.id.clone());
        }
    }
    if !solo {
        let parents = p
            .clips
            .iter()
            .filter(|c| c.kind == "video" && set.contains(&c.id))
            .collect::<Vec<_>>();
        for x in p
            .clips
            .iter()
            .filter(|c| c.kind == "cutout" && !c.origin.is_empty())
        {
            if parents.iter().any(|c| x.linked(c)) {
                set.insert(x.id.clone());
            }
        }
    }
    for c in &p.clips {
        if set.contains(&c.parent) {
            set.remove(&c.id);
        }
    }
    Ok(set)
}
pub(crate) fn split(p: &mut Project, id: &str, t: i64, allow: bool) -> Result<()> {
    let c = p.clip(id)?;
    if t <= c.start || t >= c.end() {
        return Ok(());
    }
    if c.kind == "caption" {
        let w = ct::aligned(c, p.rate());
        let n = w.partition_point(|x| (x.start + x.end) / 2 <= p.rate().ticks(t, 1000));
        if n > 0 && n < w.len() {
            crate::dialogue::split_for_cut(p, id, n, Some(t), allow)?;
        } else {
            // A cut in lead-in or tail silence must not clone a complete spoken sentence.
            let (a, b) = if n == 0 { (t, c.end()) } else { (c.start, t) };
            p.trim(index(p, id)?, a, b)?;
        }
    } else {
        p.split(id, t)?;
    }
    Ok(())
}
fn split_set(
    p: &mut Project,
    mut ids: Vec<String>,
    t: i64,
    exclude: &[i64],
    allow: bool,
) -> Result<()> {
    // Process parents first. A derived matte may already have been divided.
    let videos = p
        .clips
        .iter()
        .filter(|x| x.kind == "video")
        .map(|x| x.id.clone())
        .collect::<HashSet<_>>();
    ids.sort_by_key(|id| !videos.contains(id));
    for id in ids {
        if videos.contains(&id) {
            p.split_on(&id, t, exclude)?;
        } else {
            split(p, &id, t, allow)?
        }
    }
    Ok(())
}
impl Change {
    pub fn range(&self, p: &Project, ids: &[String]) -> Result<(i64, i64)> {
        let (a, b) = if let Some(i) = self.from {
            let c = p.clip(ids.first().context("请选择对白")?)?;
            ensure!(c.kind == "caption", "请选择字幕中的词语");
            let w = ct::aligned(c, p.rate());
            let j = self.to.unwrap_or(i + 1);
            ensure!(i < j && j <= w.len(), "所选词语已改变");
            let a = p.rate().frame(w[i].start, 1000).clamp(c.start, c.end() - 1);
            let b = p.rate().frame(w[j - 1].end, 1000).clamp(a + 1, c.end());
            (a, b)
        } else if self.end == 0 && !ids.is_empty() {
            let c = p.clip(&ids[0])?;
            (c.start, c.end())
        } else {
            (self.start, self.end)
        };
        ensure!(
            a >= 0 && a < b && b <= p.duration(),
            "请选择工程内的有效时段"
        );
        Ok((a, b))
    }
    fn ripple(&self, p: &mut Project, ids: &[String]) -> Result<()> {
        let insert = self.kind == Kind::Insert;
        let keep = self.kind == Kind::Keep;
        let selected = if insert {
            roots(p, ids, self.solo)?
        } else {
            HashSet::new()
        };
        let (a, b) = if insert {
            ensure!(
                self.start >= 0 && self.start <= p.duration(),
                "插入位置超出范围"
            );
            (self.start, self.start)
        } else {
            self.range(p, ids)?
        };
        let carry = |c: &Clip| selected.contains(&c.id) || selected.contains(&c.parent);
        let head = p
            .clips
            .iter()
            .filter(|c| carry(c))
            .map(|c| c.start)
            .min()
            .unwrap_or(0);
        let placed = if insert && !self.asset.is_empty() {
            ensure!(ids.is_empty(), "插入素材时不要指定已在时间线上的片段");
            let asset = p.asset(&self.asset)?;
            let n = p.frames(asset);
            let track = self
                .track
                .unwrap_or(if asset.kind == "audio" { 0 } else { 1 });
            ensure!(
                (0..64).contains(&track) && !self.exclude_tracks.contains(&track),
                "请选中素材插入的轨道"
            );
            ensure!(
                asset.kind == "image" || self.len <= n,
                "插入时长超过素材长度"
            );
            Some((track, if self.len == 0 { n } else { self.len }))
        } else {
            None
        };
        let len = if let Some((_, len)) = placed {
            len
        } else if insert {
            p.clips
                .iter()
                .filter(|c| carry(c))
                .map(|c| c.end() - head)
                .max()
                .unwrap_or(self.len)
        } else {
            b - a
        };
        ensure!((1..=20_000_000).contains(&len), "无效时长");
        let enabled = |c: &Clip| {
            c.parent.is_empty() && c.len > 0 && !carry(c) && !self.exclude_tracks.contains(&c.track)
        };
        // Split right edge first; generated caption IDs, takes and corrected rows stay together.
        for t in [b, a] {
            let crossing = p
                .clips
                .iter()
                .filter(|c| enabled(c) && c.start < t && c.end() > t)
                .map(|c| c.id.clone())
                .collect::<Vec<_>>();
            split_set(p, crossing, t, &self.exclude_tracks, self.allow_reflow)?;
            if insert {
                break;
            }
        }
        let mut shifts = HashMap::new();
        let mut removed = HashSet::new();
        for c in p.clips.iter().filter(|c| enabled(c)) {
            let inside = c.start >= a && c.end() <= b;
            if !insert && inside != keep {
                removed.insert(c.id.clone());
                continue;
            }
            let dt = if keep {
                -a
            } else if c.start < b {
                0
            } else if insert {
                len
            } else {
                -len
            };
            shifts.insert(c.id.clone(), dt);
        }
        fn dependent(x: &Clip) -> &str {
            if x.len == 0
                && let Some(b) = &x.binding
            {
                &b.video
            } else {
                &x.parent
            }
        }
        p.clips
            .retain(|c| !removed.contains(&c.id) && !removed.contains(dependent(c)));
        for x in &mut p.clips {
            let dt = if carry(x) {
                a - head
            } else {
                *shifts
                    .get(&x.id)
                    .or_else(|| shifts.get(dependent(x)))
                    .unwrap_or(&0)
            };
            x.start += dt;
        }
        if let Some((track, _)) = placed {
            let id = p.place(&self.asset, a, track)?;
            let i = index(p, &id)?;
            p.clips[i].len = len;
        }
        Ok(())
    }

    pub fn apply(&self, p: &mut Project, ids: &[String]) -> Result<()> {
        use Kind::*;
        ensure!(
            self.delta.unsigned_abs() <= 20_000_000 && self.tracks.unsigned_abs() <= 63,
            "位移过大"
        );
        if matches!(self.kind, RippleDelete | Keep | Insert) {
            return self.ripple(p, ids);
        }
        let set = roots(
            p,
            ids,
            self.solo || matches!(self.kind, Group | Ungroup | Detach | Roll | Transition),
        )?;
        let member = |x: &Clip| set.contains(&x.id) || set.contains(&x.parent);
        ensure!(!set.is_empty(), "请先选中片段");
        match self.kind {
            Group | Ungroup => {
                let key = if self.kind == Group {
                    ensure!(set.len() > 1, "请选择多个片段");
                    uid()
                } else {
                    String::new()
                };
                for x in &mut p.clips {
                    if set.contains(&x.id) {
                        x.group = key.clone()
                    }
                }
            }
            Delete => p.clips.retain(|x| !member(x)),
            Split => {
                let crossing = p
                    .clips
                    .iter()
                    .filter(|x| set.contains(&x.id) && self.start > x.start && self.start < x.end())
                    .map(|x| x.id.clone())
                    .collect::<Vec<_>>();
                ensure!(!crossing.is_empty(), "播放头未穿过所选片段");
                let groups = p
                    .clips
                    .iter()
                    .filter(|c| set.contains(&c.id) && !c.group.is_empty())
                    .map(|c| (c.group.clone(), uid()))
                    .collect::<HashMap<_, _>>();
                split_set(
                    p,
                    crossing,
                    self.start,
                    &self.exclude_tracks,
                    self.allow_reflow,
                )?;
                if !self.solo {
                    for x in &mut p.clips {
                        if x.start >= self.start
                            && let Some(g) = groups.get(&x.group)
                        {
                            x.group.clone_from(g)
                        }
                    }
                }
            }
            Move => {
                for x in &mut p.clips {
                    if !member(x) {
                        continue;
                    }
                    x.start += self.delta;
                    if self.delta != 0
                        && x.kind == "cutout"
                        && x.len > 0
                        && x.binding.as_ref().is_some_and(|b| !set.contains(&b.video))
                    {
                        x.binding = None;
                    }
                    if set.contains(&x.id) && !x.parent.is_empty() {
                        x.offset += self.delta;
                        if self.delta != 0 {
                            x.binding = None
                        }
                    }
                    x.track += self.tracks;
                    ensure!(
                        x.start >= 0 && (0..64).contains(&x.track),
                        "联动片段超出时间线或轨道"
                    );
                    p.tracks = p.tracks.max(x.track + 1);
                }
            }
            Slip => {
                let bases = p
                    .clips
                    .iter()
                    .filter(|x| x.kind == "video" && set.contains(&x.id))
                    .cloned()
                    .collect::<Vec<_>>();
                for x in &mut p.clips {
                    if !set.contains(&x.id) || bases.iter().any(|b| x.linked(b)) {
                        continue;
                    }
                    x.binding = None;
                    ensure!(
                        matches!(
                            x.kind.as_str(),
                            "video" | "audio" | "cutout" | "patch" | "compound"
                        ),
                        "滑移只用于有源入出点的素材"
                    );
                    if let Some(w) = &x.warp {
                        x.warp = Some(w.shifted(self.delta as f64))
                    } else {
                        x.offset += self.delta
                    }
                }
                for old in bases {
                    let new = p.clip(&old.id)?.clone();
                    for x in &mut p.clips {
                        if x.linked(&old) {
                            x.project_source(&old, &new)
                        }
                    }
                }
            }
            Detach => {
                for id in ids {
                    let i = index(p, id)?;
                    let c = &p.clips[i];
                    ensure!(
                        c.kind == "video" && !c.muted && crate::mixer::is_sound(p, c),
                        "请选有声音且未静音的视频"
                    );
                    let mut audio = Clip {
                        kind: "audio".into(),
                        asset: c.asset.clone(),
                        start: c.start,
                        len: c.len,
                        offset: c.offset,
                        warp: c.warp.clone(),
                        strip: c.strip.clone(),
                        alignment: c.alignment.clone(),
                        track: p.free_track(c.track + 1, c.start, c.end()),
                        volume: c.volume,
                        fade_in: c.fade_in,
                        fade_out: c.fade_out,
                        mix_out: c.mix_out,
                        ..Clip::default()
                    };
                    if let Some(k) = c.keys.get("volume") {
                        audio.keys.insert("volume".into(), k.clone());
                    }
                    p.clips[i].muted = true;
                    p.push(audio);
                }
            }
            Roll | Transition => {
                ensure!(ids.len() == 2, "请选择切点两侧的片段");
                let (l, r) = (p.clip(&ids[0])?, p.clip(&ids[1])?);
                let (l, r) = if l.start < r.start { (l, r) } else { (r, l) };
                ensure!(
                    l.end() == r.start
                        && l.parent.is_empty()
                        && r.parent.is_empty()
                        && l.track == r.track,
                    "请选择同轨首尾相接的两个片段"
                );
                let (li, ri, cut, end, start) =
                    (l.id.clone(), r.id.clone(), r.start, r.end(), l.start);
                let (a, b) = if self.kind == Roll {
                    (cut + self.delta, cut + self.delta)
                } else {
                    ensure!(
                        (2..=l.len.min(r.len)).contains(&self.len),
                        "转场时长应在两段可用范围内"
                    );
                    ensure!(
                        (l.visual() || l.nested()) && (r.visual() || r.nested())
                            || l.kind == "audio" && r.kind == "audio",
                        "请选择两个画面或两段音频"
                    );
                    if self.overlap {
                        ensure!(l.len > self.len && r.len > self.len, "重叠长度应短于片段");
                        let trailing = p
                            .clips
                            .iter()
                            .filter(|x| {
                                x.start >= cut
                                    && x.parent.is_empty()
                                    && !self.exclude_tracks.contains(&x.track)
                            })
                            .map(|x| x.id.clone())
                            .collect::<HashSet<_>>();
                        ensure!(trailing.contains(&ri), "不能排除交接轨");
                        for x in &mut p.clips {
                            if trailing.contains(&x.id) || trailing.contains(&x.parent) {
                                x.start -= self.len
                            }
                            if x.id == li {
                                x.mix_out = self.len;
                                x.fade_out = 0;
                            }
                            if x.id == ri {
                                x.fade_in = self.len;
                            }
                        }
                        return Ok(());
                    }
                    // Use available handles on either side without shortening the edit.
                    let pre = r.offset.min(self.len).max(0);
                    (cut - pre, cut + self.len - pre)
                };
                ensure!(start < a && b < end, "切点超出片段");
                p.trim(index(p, &li)?, start, b)?;
                p.trim(index(p, &ri)?, a, end)?;
                ensure!(
                    p.clip(&li)?.end() == b && p.clip(&ri)?.start == a,
                    "可用素材余量不足。先为前段留出尾帧，或为后段留出头帧"
                );
                if self.kind == Transition {
                    let i = index(p, &li)?;
                    let j = index(p, &ri)?;
                    p.clips[i].mix_out = self.len;
                    p.clips[i].fade_out = 0;
                    p.clips[j].fade_in = self.len;
                }
            }
            _ => anyhow::bail!("未知时间线操作"),
        }
        Ok(())
    }
}
