//! A layout pass uses *resting* geometry, in fitted source pixels. Measured
//! source tracks, cue curves and repair apertures never become layout keys.
//! In particular a long translation cannot push the next version further.
use super::*;
use crate::action::{Address, Edit, Effect};
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Direction {
    Row,
    Column,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Edge {
    #[default]
    Start,
    Center,
    End,
}

impl Edge {
    fn fraction(self) -> f64 {
        match self {
            Self::Start => 0.,
            Self::Center => 0.5,
            Self::End => 1.,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Flow {
    direction: Direction,
    gap: f64,
    #[serde(default)]
    anchor: Edge,
    // No cross alignment leaves the original cross offset in place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    align: Option<Edge>,
    #[serde(default)]
    reverse: bool,
    /// Explicit extra horizontal room. Zero keeps every current text box.
    #[serde(default)]
    width: u32,
    /// If explicitly enabled, the sole lower graphic is a proportional
    /// title plate, not another item in reading order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bar_padding: Option<u32>,
}

impl Flow {
    pub(super) fn valid(&self) -> bool {
        (0.0..=8192.).contains(&self.gap)
            && self.width <= 8192
            && self.bar_padding.is_none_or(|n| n <= 8192)
    }

    pub(crate) fn resized(self, x: f64, y: f64) -> Self {
        let px = |n: u32| (n as f64 * x).round().clamp(0., 8192.) as u32;
        Self {
            gap: (self.gap
                * if self.direction == Direction::Row {
                    x
                } else {
                    y
                })
            .min(8192.),
            width: px(self.width),
            bar_padding: self.bar_padding.map(px),
            ..self
        }
    }
}

type Point = [f64; 2];

fn frame_size(p: &Project, c: &Clip) -> Result<Point> {
    let (w, h) = crate::media::fit(p, p.asset(&p.clip(&c.parent)?.asset)?);
    Ok([w as f64, h as f64])
}

fn shown(c: &Clip) -> bool {
    !c.hidden
        && c.slot
            .as_ref()
            .is_some_and(|s| !s.suppressed && (s.role != "text" || !c.text.trim().is_empty()))
}

fn rotate([x, y]: Point, angle: f64) -> Point {
    let (s, c) = angle.to_radians().sin_cos();
    [x * c - y * s, x * s + y * c]
}

#[derive(Clone, Copy)]
struct Box2 {
    center: Point,
    size: Point,
}

fn bounds(c: &Clip, frame: Point) -> Result<Box2> {
    let [x, y, w, h] = c.rect;
    let [dx, dy] = rotate([c.x, c.y], c.tilt);
    let origin = [(x + w * 0.5) * frame[0] + dx, (y + h * 0.5) * frame[1] + dy];
    let slot = c.slot.as_ref().context("组内缺少槽位")?;
    let (offset, bw, bh) = if slot.role == "mark" {
        let pad = slot
            .border
            .as_ref()
            .filter(|b| b.keep)
            .map_or(0., |b| b.thickness * h * frame[1]);
        ([0., 0.], w * frame[0] + 2. * pad, h * frame[1] + 2. * pad)
    } else if crate::compose::enabled(c) {
        let page = crate::compose::compose(c)?;
        let [l, t, r, b] = page.ink.map(f64::from);
        (
            [
                (l + r) * 0.5 + crate::compose::shift(c, page.advance),
                (t + b) * 0.5,
            ],
            r - l,
            b - t,
        )
    } else {
        let label = crate::letters::raster(c)?;
        (
            [crate::compose::shift(c, label.advance), 0.],
            label.advance,
            label.bitmap.height() as f64,
        )
    };
    let angle = c.angle + c.tilt;
    let shift = rotate(offset, angle);
    let (sin, cos) = angle.to_radians().sin_cos();
    Ok(Box2 {
        center: [
            origin[0] + c.scale * shift[0],
            origin[1] + c.scale * shift[1],
        ],
        size: [
            c.scale * (cos.abs() * bw + sin.abs() * bh),
            c.scale * (cos.abs() * bh + sin.abs() * bw),
        ],
    })
}

// All source-local breakpoints receive the same translation. Interpolation,
// holds, reverse playback and the entrance/exit handles remain intact.
fn translate(c: &mut Clip, delta: Point) {
    let [dx, dy] = rotate(delta, -c.tilt);
    c.x += dx;
    c.y += dy;
    for (key, d) in [("x", dx), ("y", dy)] {
        if let Some(curve) = c.keys.get_mut(key) {
            for (_, v) in curve {
                *v += d;
            }
        }
    }
}

// A shared cue rotates about one common center. Changing relative positions
// must keep that center common, including for independently timed members.
fn pivots(p: &mut Project, changes: &[(usize, Point)]) {
    let mut anchors = HashMap::new();
    for &(i, d) in changes {
        let c = &mut p.clips[i];
        if let Some(cue) = c.cue.as_mut().filter(|q| !q.group.is_empty()) {
            let a = *anchors.entry(cue.group.clone()).or_insert(d);
            let [dx, dy] = rotate([a[0] - d[0], a[1] - d[1]], -c.tilt);
            let cue = Arc::make_mut(cue);
            cue.pivot[0] += dx;
            cue.pivot[1] += dy;
        }
    }
}

fn pack(p: &mut Project, before: Option<&Project>, ids: &[usize], flow: Flow) -> Result<()> {
    ensure!(flow.valid(), "请检查组内间距和文字框宽度");
    let frame = frame_size(p, &p.clips[ids[0]])?;
    let axis = usize::from(flow.direction == Direction::Column);
    let cross = 1 - axis;
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    let mut members = vec![];
    let plate = if let Some(pad) = flow.bar_padding {
        let bars = ids
            .iter()
            .copied()
            .filter(|&i| p.clips[i].slot.as_ref().is_some_and(|s| s.role == "mark"))
            .collect::<Vec<_>>();
        let &[i] = bars.as_slice() else {
            anyhow::bail!("底条需要组内唯一的图形层")
        };
        ensure!(
            ids.iter()
                .all(|&j| j == i || p.clips[i].track < p.clips[j].track),
            "请先将底条移到文字下方的轨道"
        );
        Some((i, pad))
    } else {
        None
    };
    for &i in ids {
        if plate.is_some_and(|(index, _)| i == index) {
            continue;
        }
        let c = &p.clips[i];
        let old = before.map_or(c, |b| &b.clips[i]);
        if shown(old) {
            let b = bounds(old, frame)?;
            for d in 0..2 {
                lo[d] = lo[d].min(b.center[d] - b.size[d] * 0.5);
                hi[d] = hi[d].max(b.center[d] + b.size[d] * 0.5);
            }
        }
        if !shown(c) {
            continue;
        }
        let mut next = c.clone();
        if c.slot.as_ref().unwrap().role == "text" && flow.width > 0 {
            next.width = c.width.max((flow.width as f64).min(frame[0]));
        }
        let b = bounds(&next, frame)?;
        let key = c.rect[axis] + c.rect[axis + 2] * 0.5;
        members.push((i, key, b, next.width));
    }
    if members.is_empty() {
        if before.is_some()
            && let Some((i, _)) = plate
        {
            p.clips[i].slot.as_mut().unwrap().suppressed = true;
        }
        return Ok(());
    }
    // Source order is stable, even when the previous version was reversed.
    members.sort_by(|a, b| a.1.total_cmp(&b.1));
    if flow.reverse {
        members.reverse()
    }
    if !lo[0].is_finite() {
        for &(_, _, b, _) in &members {
            for d in 0..2 {
                lo[d] = lo[d].min(b.center[d] - b.size[d] * 0.5);
                hi[d] = hi[d].max(b.center[d] + b.size[d] * 0.5);
            }
        }
    }
    let extent = members.iter().map(|(_, _, b, _)| b.size[axis]).sum::<f64>()
        + flow.gap * (members.len() - 1) as f64;
    let mut cursor = lo[axis] + (hi[axis] - lo[axis] - extent) * flow.anchor.fraction();
    let mut changes = vec![];
    let mut envelope = [[f64::INFINITY; 2], [f64::NEG_INFINITY; 2]];
    for (i, _, b, width) in members {
        let mut delta = [0., 0.];
        delta[axis] = cursor + b.size[axis] * 0.5 - b.center[axis];
        cursor += b.size[axis] + flow.gap;
        if let Some(a) = flow.align {
            delta[cross] = lo[cross]
                + (hi[cross] - lo[cross] - b.size[cross]) * a.fraction()
                + b.size[cross] * 0.5
                - b.center[cross];
        }
        for d in 0..2 {
            envelope[0][d] = envelope[0][d].min(b.center[d] + delta[d] - b.size[d] * 0.5);
            envelope[1][d] = envelope[1][d].max(b.center[d] + delta[d] + b.size[d] * 0.5);
        }
        changes.push((i, delta, width, 1.));
    }
    if let Some((i, pad)) = plate
        && shown(&p.clips[i])
    {
        let c = &p.clips[i];
        let b = bounds(c, frame)?;
        let [lo, hi] = envelope;
        let factor = (hi[0] - lo[0] + 2. * pad as f64) / b.size[0];
        ensure!(
            (0.01..=30.).contains(&(c.scale * factor))
                && c.keys
                    .get("scale")
                    .is_none_or(|a| a.iter().all(|&(_, v)| (0.01..=30.).contains(&(v * factor)))),
            "底条与文字尺寸相差过大，请换用宽度接近的图形"
        );
        changes.push((
            i,
            [
                (lo[0] + hi[0]) * 0.5 - b.center[0],
                (lo[1] + hi[1]) * 0.5 - b.center[1],
            ],
            c.width,
            factor,
        ));
    }
    let mut shifts = vec![];
    for (i, delta, width, factor) in changes {
        let c = &mut p.clips[i];
        c.width = width;
        translate(c, delta);
        if factor != 1. {
            c.scale *= factor;
            if let Some(curve) = c.keys.get_mut("scale") {
                for (_, v) in curve {
                    *v *= factor;
                }
            }
        }
        shifts.push((i, delta));
    }
    pivots(p, &shifts);
    Ok(())
}

fn group_key(c: &Clip) -> Option<(&str, &str)> {
    let slot = c.slot.as_ref()?;
    (!slot.group.is_empty() && !c.parent.is_empty()).then_some((&c.parent, &slot.group))
}

pub(super) fn variants(base: &Project, p: &mut Project, notes: &mut Vec<String>) {
    if !p
        .clips
        .iter()
        .any(|c| c.slot.as_ref().is_some_and(|s| s.flow.is_some()))
    {
        return;
    }
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for (i, c) in base.clips.iter().enumerate() {
        if let Some(k) = group_key(c) {
            groups.entry(k).or_default().push(i)
        }
    }
    for ((_, name), ids) in groups {
        let Some(rule) = ids.iter().find_map(|&i| base.clips[i].slot.as_ref()?.flow) else {
            continue;
        };
        if !ids.iter().any(|&i| {
            base.clips[i].text != p.clips[i].text || shown(&base.clips[i]) != shown(&p.clips[i])
        }) {
            continue;
        }
        if !ids
            .iter()
            .all(|&i| base.clips[i].slot.as_ref().unwrap().flow == Some(rule))
        {
            notes.push(format!("{name} · 分组成员已更改，请重新确认重排方式"));
            continue;
        }
        if let Err(e) = pack(p, Some(base), &ids, rule) {
            notes.push(format!("{name} · 未自动重排，{e}"))
        }
    }
}

pub(super) fn edit(p: &mut Project, v: &Value) -> Result<Effect> {
    let id = text(v, "id")?;
    let c = p.clip(&id)?;
    let group = group_key(c).context("请先为同一原片中的标题和图形设置分组")?;
    let ids: Vec<_> = p
        .clips
        .iter()
        .enumerate()
        .filter_map(|(i, a)| (group_key(a) == Some(group)).then_some(i))
        .collect();
    let mut out = Effect::new("layout", id.clone());
    for &i in &ids {
        let c = &p.clips[i];
        ensure!(
            c.plane.is_none() && matches!(c.slot.as_ref().unwrap().role.as_str(), "text" | "mark"),
            "成组重排适合平面标题与图形"
        );
        out.before.push(Address::of(p, c));
    }
    let number = |key: &str, default: f64| -> Result<f64> {
        v.get(key)
            .map_or(Ok(default), |f| f.as_f64().context("位移与缩放必须是数字"))
    };
    let zoom = number("scale", 1.)?;
    let delta = [number("dx", 0.)?, number("dy", 0.)?];
    ensure!(
        (0.01..=30.).contains(&zoom) && delta.into_iter().all(|x| x.abs() <= 100000.),
        "请检查整组的缩放与位移"
    );
    let motion = v
        .get("motion")
        .map_or(Some("keep"), Value::as_str)
        .context("请选择动效关系")?;
    ensure!(
        matches!(motion, "keep" | "copy" | "link" | "unlink"),
        "请选择动效关系"
    );
    ensure!(
        v.get("remember").is_none_or(Value::is_boolean),
        "请确认是否用于版本"
    );
    if zoom != 1. || delta != [0., 0.] {
        let previous = ids
            .iter()
            .map(|&i| [p.clips[i].x, p.clips[i].y])
            .collect::<Vec<_>>();
        super::transform(p, v)?;
        let shifts = ids
            .iter()
            .zip(previous)
            .map(|(&i, [x, y])| {
                let c = &p.clips[i];
                (i, rotate([c.x - x, c.y - y], c.tilt))
            })
            .collect::<Vec<_>>();
        pivots(p, &shifts);
    }
    if let Some(rule) = v.get("flow") {
        ensure!(ids.len() >= 2, "自动排列需要同组的两个以上槽位");
        let flow: Flow =
            serde_json::from_value(rule.clone()).context("请检查排列方向、间距与对齐方式")?;
        pack(p, None, &ids, flow)?;
        for &i in &ids {
            p.clips[i].slot.as_mut().unwrap().flow = (v["remember"] == true).then_some(flow)
        }
    } else if v["remember"] == false {
        for &i in &ids {
            p.clips[i].slot.as_mut().unwrap().flow = None
        }
    }
    if motion != "keep" {
        for &i in &ids {
            let c = &p.clips[i];
            let change = if motion == "unlink" {
                if c.cue.as_ref().is_none_or(|a| a.group.is_empty()) {
                    continue;
                }
                json!({"mode":"unlink"})
            } else {
                if c.id == id {
                    continue;
                }
                json!({"mode":"copy","from":id,"link":motion=="link"})
            };
            let op = json!({"op":"animate","id":c.id,"t":c.start,"change":change});
            Edit::from_wire(p, &op)?
                .context("无法应用组内动效")?
                .apply(p)?;
        }
    }
    out.fields = vec!["x".into(), "y".into(), "scale".into(), "keys".into()];
    if v.get("flow").is_some() || v.get("remember").is_some() {
        out.fields.extend(["slot".into(), "width".into()]);
    }
    if motion != "keep" || ids.iter().any(|&i| p.clips[i].cue.is_some()) {
        out.fields.push("cue".into());
    }
    for &i in &ids {
        let c = &p.clips[i];
        out.after.push(Address::of(p, c));
        out.ranges.extend(c.visible_ranges());
    }
    out.ranges = crate::ranges::union(out.ranges);
    out.finish();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grouped() -> Result<Project> {
        let mut p = Project::load(Path::new("sample/海岸手记/scene.fw"))?;
        let mut mark = serde_json::from_str::<Value>(include_str!(
            "../../sample/海岸手记/plan.json"
        ))?["layers"][0]
            .take();
        let mut title =
            serde_json::from_str::<Value>(include_str!("../../sample/海岸手记/type.json"))?[0]
                .take();
        title["projected"] = json!(false);
        title["role"] = json!("text");
        title["group"] = json!("title");
        mark["group"] = json!("title");
        let plan = json!({"id":p.clips[0].id,"layers":[mark,title]});
        reconstruct(&mut p, &plan, |_| Ok(()))?;
        p.check()?;
        Ok(p)
    }

    #[test]
    fn versions_pack_ink_without_drifting_or_baking_entrances() -> Result<()> {
        let mut p = grouped()?;
        let key = p.clips[2].id.clone();
        let mark = p.clips[1].id.clone();
        let old = p.clips[2].x;
        let offset = p.clips[2].offset;
        p.clips[2]
            .keys
            .insert("x".into(), vec![(offset, old - 25.), (offset + 14, old)]);
        p.edit(&json!({"op":"animate","id":key,"t":0,"change":{"mode":"key","y":26.}}))?;
        p.edit(&json!({"op":"animate","id":key,"t":14,"change":{"mode":"key","y":0.}}))?;
        let layout = json!({"op":"layout","id":key,"flow":{"direction":"row","gap":15.,"align":"center","width":360,"reverse":true},"dy":8.,"motion":"link","remember":true});
        let (master, out) = crate::api::run(&p, &layout)?;
        assert_eq!(out.effects[0].writes().count(), 2);
        let cue = |i: usize| master.clips[i].cue.as_ref().unwrap().group.clone();
        assert!(!cue(1).is_empty() && cue(1) == cue(2));
        let check = |q: &Project| -> Result<()> {
            let size = frame_size(q, &q.clips[1])?;
            let left = bounds(q.clip(&key)?, size)?;
            let right = bounds(q.clip(&mark)?, size)?;
            assert!(
                (right.center[0] - left.center[0] - (right.size[0] + left.size[0]) * 0.5 - 15.)
                    .abs()
                    < 0.01
            );
            assert!((left.center[1] - right.center[1]).abs() < 0.01);
            assert_eq!(q.clips[2].rect, p.clips[2].rect);
            assert_eq!(q.clips[2].keys["x"].len(), 2);
            assert!((q.clips[2].val("x", 14) - q.clips[2].val("x", 0) - 25.).abs() < 0.01);
            assert!((q.clips[2].val("y", 0) - q.clips[2].val("y", 14) - 26.).abs() < 0.01);
            Ok(())
        };
        check(&master)?;
        let row = Map::from([
            ("name".into(), "en".into()),
            ("title_1".into(), "First Light".into()),
        ]);
        let (version, notes) = variant_inner(&master, &row, false);
        assert!(notes.is_empty(), "{notes:?}");
        check(&version)?;
        assert!((version.clips[1].x - master.clips[1].x).abs() > 1.);
        let (again, _) = variant_inner(&version, &row, false);
        assert_eq!(again.clips[1].x, version.clips[1].x);
        let (solo, _) = crate::api::run(
            &version,
            &json!({"op":"layout","id":key,"motion":"unlink","remember":false}),
        )?;
        assert!(
            solo.clips[1..]
                .iter()
                .all(|c| c.cue.as_ref().unwrap().group.is_empty()
                    && c.slot.as_ref().unwrap().flow.is_none())
        );
        // A lower graphic can be explicitly bound to the measured ink.
        // Reflow does not rescale the repair aperture or bake a cue twice.
        let follow = json!({"op":"layout","id":key,"flow":{"direction":"row","gap":0,"barPadding":12,"width":360},"remember":true});
        let (plated, _) = crate::api::run(&master, &follow)?;
        let (translated, _) = variant_inner(&plated, &row, false);
        for q in [&plated, &translated] {
            let frame = frame_size(q, &q.clips[1])?;
            let text = bounds(&q.clips[2], frame)?;
            let bar = bounds(&q.clips[1], frame)?;
            assert!((bar.size[0] - text.size[0] - 24.).abs() < 0.01);
            assert!((bar.center[0] - text.center[0]).abs() < 0.01);
            assert_eq!(q.clips[1].rect, p.clips[1].rect);
        }
        let recipe = crate::reuse::capture_layout(&plated, &[key.clone()])?;
        let wire = serde_json::to_value(&recipe)?;
        assert_eq!(
            wire["layout"]["layers"][0]["slot"]["flow"]["barPadding"],
            12
        );
        p.clips[1].manual_only = true;
        assert!(crate::api::run(&p, &layout).is_err());
        Ok(())
    }
}
