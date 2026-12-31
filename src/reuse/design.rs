//! Transfer authored relationships; source-bound layers are queries, never pixels.
//! All references below are local to this document. There are no media paths or
//! executable commands in the interchange format.
use super::*;
use crate::{cue, review::object_hash};
use std::sync::Arc;
mod assign;
mod install;
pub(crate) use assign::clear as clear_cache;
use assign::{Candidate, Plan};
type Rect = [f64; 4];

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Placement {
    // Project side only. Rebinding a recipe never imports the old instance id.
    series: String,
    row: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    evidence: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    contents: String,
    #[serde(default)]
    hashes: BTreeMap<String, String>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Design {
    key: String,
    canvas: [u32; 2],
    rate: f64,
    span: i64,
    // union of the selected layers in the donor's enclosing source shot
    interval: [f64; 2],
    layers: Vec<Layer>,
    notes: Vec<String>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Layer {
    key: String,
    role: String,
    z: i64,
    port: usize,
    detached: bool,
    #[serde(default)]
    reference_only: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    plate: Option<Plate>,
    time: [i64; 2],
    offset: i64,
    size: [u32; 2],
    group: String,
    field: String,
    hint: String,
    original: String,
    replacement: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    file: Option<AssetRef>,
    region: Rect,
    motion: [f64; 2],
    ink: String,
    #[serde(default)]
    edge: Vec<f32>,
    look: Step,
    #[serde(skip_serializing_if = "Option::is_none")]
    type_style: Option<Arc<crate::compose::Typeset>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    animation: Option<Animation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    grade: Option<crate::grade::Grade>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mask: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    guard: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    frame: Option<BoxStyle>,
    #[serde(skip_serializing_if = "Option::is_none")]
    slot: Option<Field>,
    #[serde(skip_serializing_if = "Option::is_none")]
    nested: Option<Design>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Plate {
    mode: String,
    window: [f64; 2],
    expand: f32,
    shade: f32,
    strength: f32,
    shift: [f32; 2],
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BoxStyle {
    crop: Rect,
    shape: String,
    feather: f64,
    color: String,
    tolerance: f64,
    paths: Option<Arc<crate::touch::Stack>>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct AssetRef {
    kind: String,
    digest: String,
    w: u32,
    h: u32,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Field {
    fit: String,
    focus: [f64; 2],
    wrap: bool,
    repeat: bool,
    min_scale: f64,
    tint: String,
    visible: String,
    adapt: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    flow: Option<crate::template::Flow>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Animation {
    keys: Vec<cue::Knot>,
    pivot: [f64; 2],
    reveal: cue::Reveal,
    shutter: f64,
    shape: Option<cue::Shape>,
    still: Option<[i64; 2]>,
    group: String,
    // Re-estimate the target's occlusion, erase plate and exposure samples.
    trace: bool,
    touched: bool,
}
impl Layer {
    fn needs_match(&self) -> bool {
        matches!(
            self.role.as_str(),
            "print" | "mark" | "inset" | "subject" | "shot" | "decal"
        )
    }
    fn required(&self) -> bool {
        matches!(self.role.as_str(), "video" | "audio" | "image")
    }
}
fn role(c: &Clip) -> &str {
    match c.kind.as_str() {
        "patch" if c.decal().is_some() => "decal",
        "patch" => c
            .slot
            .as_ref()
            .filter(|v| v.window())
            .map_or("print", |s| s.role.as_str()),
        "cutout" => "subject",
        kind => kind,
    }
}
fn token(s: &str) -> String {
    if s.is_empty() {
        String::new()
    } else {
        crate::memo::key(s)[..20].to_owned()
    }
}
fn group(c: &Clip) -> String {
    if !c.group.is_empty() {
        return token(&c.group);
    }
    if let Some(s) = &c.slot
        && !s.group.is_empty()
    {
        return token(&s.group);
    }
    c.cue.as_ref().map_or(String::new(), |q| token(&q.group))
}
fn driven(c: &Clip) -> bool {
    matches!(c.kind.as_str(), "patch" | "cutout")
}
fn footage<'a>(p: &'a Project, c: &Clip) -> Option<&'a Clip> {
    if !c.parent.is_empty() {
        return p.clip(&c.parent).ok();
    }
    if let Some(b) = &c.binding
        && let Ok(root) = p.clip(&b.video)
    {
        return Some(root);
    }
    if c.kind == "cutout" {
        return p.clips.iter().find(|r| {
            r.kind == "video" && r.asset == c.asset && r.start <= c.start && r.end() >= c.end()
        });
    }
    None
}
fn movement(c: &Clip) -> [f64; 2] {
    let a = c.region(c.start);
    let b = c.region(c.end() - 1);
    [
        b[0] - a[0] + (b[2] - a[2]) * 0.5,
        b[1] - a[1] + (b[3] - a[3]) * 0.5,
    ]
}
fn capture_layer(
    p: &Project,
    c: &Clip,
    media: &mut Media,
    lo: i64,
    notes: &mut BTreeSet<String>,
    depth: usize,
) -> Result<Layer> {
    let mut look = values(c, None, p);
    look.bind = Bind::default();
    look.grade.clear();
    // Keep only the ordinary channel settings selected by values(). Never
    // copy a side-chain index, sync reference or solo state across projects.
    look.mix.remove("mute");
    look.mix.remove("duckDb");
    if c.strip
        .as_ref()
        .is_some_and(|s| s.solo || s.duck_track >= 0 || !s.keys.is_empty() || s.delay != 0)
    {
        notes.insert("沿用声像、均衡和压缩，包络、独听、侧链和音频延时由目标工程决定".into());
    }
    // Keep endpoints even for channels with a curve; they are used when a
    // target clock rounds two short keys onto the same sample.
    for name in look.keys.keys() {
        if let Some(v) = properties::read(c, name) {
            look.values.insert(name.clone(), v);
        }
    }
    let source = footage(p, c);
    let asset = if driven(c) {
        c.decal()
            .or_else(|| {
                c.slot
                    .as_ref()
                    .map(|v| v.replacement.as_str())
                    .filter(|v| !v.is_empty())
            })
            .or_else(|| {
                c.lift
                    .as_ref()
                    .map(|l| l.replace.as_str())
                    .filter(|v| !v.is_empty())
            })
    } else {
        (!c.asset.is_empty()).then_some(c.asset.as_str())
    };
    let file = asset.and_then(|k| p.asset(k).ok()).map(|a| AssetRef {
        kind: a.kind.clone(),
        digest: if a.digest.is_empty() {
            crate::memo::known(&a.path).unwrap_or_default()
        } else {
            a.digest.clone()
        },
        w: a.w,
        h: a.h,
    });
    let mut size = [p.width, p.height];
    let mid = c.start + c.len / 2;
    let mut region = c.region(mid);
    let mut edge = Vec::new();
    if let Some(root) = source {
        let a = p.asset(&root.asset)?;
        let (w, h) = crate::media::fit(p, a);
        size = [w, h];
        if root.active(mid)
            && let Ok(im) = media.source(p, root, mid)
        {
            edge = assign::descriptor(&im, region);
        }
    } else if !driven(c) {
        let (w, h) = if let Ok(a) = p.asset(&c.asset) {
            let z = crate::media::fit(p, a);
            (z.0 as f64 * c.scale, z.1 as f64 * c.scale)
        } else {
            (c.width, c.size * 1.18)
        };
        region = [
            (c.x - w / 2.) / p.width as f64,
            (c.y - h / 2.) / p.height as f64,
            w / p.width as f64,
            h / p.height as f64,
        ];
    }
    let animation = c.cue.as_ref().map(|q| {
        let mut keys = q.authored();
        // This is the authored transform only. Never store q.source.
        let base = c.local(c.start);
        for k in &mut keys {
            k.f = if c.warp.is_some() {
                c.visit_at(k.f, c.start) - c.start
            } else {
                k.f - base
            };
        }
        if c.reversed() {
            keys.reverse();
            for k in &mut keys {
                std::mem::swap(&mut k.incoming, &mut k.outgoing);
            }
        }
        keys.sort_by_key(|k| k.f);
        keys.dedup_by_key(|k| k.f);
        Animation {
            keys,
            pivot: q.pivot,
            reveal: q.reveal,
            shutter: q.shutter,
            shape: q.shape.clone(),
            still: cue::dwell(q).map(|a| a.map(|v| v - base)),
            group: token(&q.group),
            trace: c.captured(),
            touched: q.touched,
        }
    });
    let mut grade = c.grade.clone();
    let mask = grade.as_mut().and_then(|v| {
        v.source = Default::default();
        (!v.mask.is_empty()).then(|| token(&std::mem::take(&mut v.mask)))
    });
    let plate = c.lift.as_ref().map(|l| {
        let (a, b) = c.interval(l.first as f64, l.end as f64);
        let window = if b > a {
            [a, b].map(|k| ((k - c.start) as f64 / c.len.max(1) as f64).clamp(0., 1.))
        } else {
            [0., 1.]
        };
        Plate {
            mode: l.mode.clone(),
            window,
            expand: l.expand,
            shade: l.shade,
            strength: l.strength,
            shift: l.shift,
        }
    });
    let guard = c
        .lift
        .as_ref()
        .filter(|s| !s.guard.is_empty())
        .map(|s| token(&s.guard));
    let slot = c.slot.as_deref().map(|s| Field {
        fit: s.fit.clone(),
        focus: s.focus,
        wrap: s.wrap,
        repeat: s.repeat,
        min_scale: s.min_scale,
        tint: s.tint.clone(),
        visible: s.visible.clone(),
        adapt: s.adapt,
        flow: s.flow,
    });
    let paths = c
        .touch
        .as_ref()
        .filter(|s| !driven(c) && s.authored_paths())
        .cloned();
    if c.touch.is_some() && paths.is_none() {
        notes.insert("跟踪路径、轮廓与修复取样留在原片，请在目标上精修".into());
    }
    if c.plane.as_ref().is_some_and(|a| !a.artwork.is_empty()) {
        notes.insert("正视编辑的图文留在原平面。请先定位目标平面，再复制图文并核对位置".into());
    }
    if c.lift.is_some() || c.plane.is_some() || c.matte.is_some() {
        notes.insert("请先在新片上分离主体或定位透视面。切出时只用新片重建底图".into());
    }
    if c.warp.is_some() && !driven(c) {
        notes.insert("独立素材按新片时长放置，变速曲线请另行调整".into());
    }
    if c.script.is_some() || c.cube.is_some() || c.alignment.is_some() {
        notes.insert("词时间、录音同步点和外部 LUT 不随组合迁移".into());
    }
    let frame = (!driven(c) && c.kind != "audio").then(|| BoxStyle {
        crop: c.rect,
        shape: c.mask.clone(),
        feather: c.halo,
        color: c.key_color.clone(),
        tolerance: c.tolerance,
        paths,
    });
    let nested = if c.nested() {
        let child = p.materialize(c, None)?;
        let list = child.clips.iter().collect::<Vec<_>>();
        ensure!(
            !list.iter().any(|k| driven(k)),
            "含原片修复的复合片段请单独选取，或进入内部复制组合"
        );
        let d = extract(&child, list, 0, child.duration(), [0., 1.], depth + 1)?;
        notes.extend(d.notes.clone());
        Some(d)
    } else {
        None
    };
    let hint = match role(c) {
        "print" => {
            if c.original.is_empty() {
                c.text.as_str()
            } else {
                &c.original
            }
        }
        "text" | "caption" => &c.text,
        _ => &c.param,
    }
    .chars()
    .take(48)
    .collect();
    let replace =
        matches!(role(c), "text" | "caption") || role(c) == "print" && c.text != c.original;
    Ok(Layer {
        key: token(&c.id),
        role: role(c).into(),
        z: c.track,
        port: 0,
        reference_only: false,
        plate,
        detached: c.slot.as_ref().is_some_and(|s| s.bottom.is_some()),
        time: [c.start - lo, c.end() - lo],
        offset: c.offset,
        size,
        group: group(c),
        field: c.param.clone(),
        hint,
        original: c.original.clone(),
        replacement: replace.then(|| c.text.clone()),
        file,
        region,
        motion: movement(c),
        ink: c.ink_color.clone(),
        edge,
        look,
        type_style: c.typeset.clone(),
        animation,
        grade,
        mask,
        guard,
        frame,
        slot,
        nested,
    })
}
fn extract(
    p: &Project,
    mut list: Vec<&Clip>,
    lo: i64,
    hi: i64,
    interval: [f64; 2],
    depth: usize,
) -> Result<Design> {
    ensure!(
        depth <= 10 && (1..=128).contains(&list.len()) && hi > lo,
        "组合需包含 1–128 个有效图层，最多 10 级"
    );
    list.sort_by_key(|c| (c.track, c.start));
    let mut media = Media::default();
    let mut notes = BTreeSet::new();
    let mut layers = Vec::new();
    for c in list {
        ensure!(c.len > 0, "有图层已剪出可见区，请先恢复或取消选择");
        layers.push(capture_layer(p, c, &mut media, lo, &mut notes, depth)?)
    }
    let mut keys = layers.iter().map(|k| &k.key).collect::<Vec<_>>();
    keys.sort();
    Ok(Design {
        key: object_hash(&keys)?,
        canvas: [p.width, p.height],
        rate: p.rate().hz(),
        span: hi - lo,
        interval,
        layers,
        notes: notes.into_iter().collect(),
    })
}
pub(super) fn capture_one(p: &Project, c: &Clip) -> Result<Recipe> {
    Ok(Recipe {
        name: c.kind.clone(),
        layout: Some(extract(p, vec![c], c.start, c.end(), [0., 1.], 0)?),
        steps: vec![],
    })
}
pub fn capture_layout(p: &Project, ids: &[String]) -> Result<Recipe> {
    let mut list = ids
        .iter()
        .map(|id| p.clip(id))
        .collect::<Result<Vec<_>>>()?;
    ensure!(!list.is_empty(), "请先选择文字、图形、组或复合片段");
    if list.len() == 1 && list[0].nested() {
        let child = p.materialize(list[0], None)?;
        if child.clips.iter().any(driven) {
            let subset = child
                .clips
                .iter()
                .filter(|c| {
                    !child
                        .clips
                        .iter()
                        .any(|m| footage(&child, m).is_some_and(|r| r.id == c.id))
                })
                .map(|c| c.id.clone())
                .collect::<Vec<_>>();
            let mut r = capture_layout(&child, &subset)?;
            r.layout
                .as_mut()
                .unwrap()
                .notes
                .push("原片合成按内部图层适配新镜头，外层裁切与变速由新片决定".into());
            return Ok(r);
        }
    }
    // Do not walk through the common video parent: it links unrelated shots.
    let mut chosen: BTreeSet<_> = ids.iter().cloned().collect();
    loop {
        let mut changed = false;
        for k in &p.clips {
            if chosen.contains(&k.id) {
                continue;
            }
            if list.iter().any(|c| {
                (!c.group.is_empty() && c.group == k.group)
                    || c.slot.as_ref().is_some_and(|s| {
                        !s.group.is_empty()
                            && !c.parent.is_empty()
                            && c.parent == k.parent
                            && k.slot.as_ref().is_some_and(|t| t.group == s.group)
                    })
                    || c.cue.as_ref().is_some_and(|s| {
                        !s.group.is_empty() && k.cue.as_ref().is_some_and(|t| t.group == s.group)
                    })
            }) {
                chosen.insert(k.id.clone());
                list.push(k);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    // A matte required only for an adjustment/occluder is read-only. Do
    // not transitively pull in the mask owner's other operations or group.
    let mut references = BTreeSet::new();
    for k in &p.clips {
        if k.kind == "cutout"
            && !chosen.contains(&k.id)
            && list.iter().any(|c| {
                chosen.contains(&c.id)
                    && (c.mask_link(k.matte_id())
                        || c.lift.as_ref().is_some_and(|l| l.guard == k.matte_id()))
                    && k.start < c.end()
                    && c.start < k.end()
            })
        {
            references.insert(token(&k.id));
            list.push(k)
        }
    }
    let parents = list
        .iter()
        .filter_map(|c| footage(p, c))
        .map(|r| r.id.clone())
        .collect::<BTreeSet<_>>();
    ensure!(
        parents.len() <= 1,
        "每组可适配一个原片，请分别复制不同镜头的组合"
    );
    list.retain(|c| !parents.contains(&c.id));
    let lo = list
        .iter()
        .map(|c| c.start)
        .min()
        .context("请选中可复用的图层")?;
    let hi = list.iter().map(|c| c.end()).max().unwrap();
    let interval = if let Some(id) = parents.first() {
        let a = p.clip(id)?;
        [
            (lo - a.start) as f64 / a.len.max(1) as f64,
            (hi - a.start) as f64 / a.len.max(1) as f64,
        ]
    } else {
        [0., 1.]
    };
    let mut d = extract(p, list, lo, hi, interval, 0)?;
    let captured: BTreeSet<_> = d.layers.iter().map(|x| x.key.clone()).collect();
    for c in &mut d.layers {
        if references.contains(&c.key) {
            c.reference_only = true;
            c.plate = None;
            c.guard = None;
            c.mask = None;
            c.file = None;
            c.grade = None;
            c.animation = None;
            c.look = Step::default();
            c.slot = None;
            continue;
        }
        for target in [&mut c.mask, &mut c.guard].into_iter().flatten() {
            if let Some(m) = p.clips.iter().find(|v| {
                v.kind == "cutout"
                    && captured.contains(&token(&v.id))
                    && token(v.matte_id()) == *target
            }) {
                *target = token(&m.id)
            }
        }
    }
    fn ports(d: &mut Design, n: &mut usize) {
        for layer in &mut d.layers {
            layer.port = *n;
            *n += 1
        }
        for child in d.layers.iter_mut().filter_map(|m| m.nested.as_mut()) {
            ports(child, n)
        }
    }
    ports(&mut d, &mut 0);
    Ok(Recipe {
        name: "图层组合".into(),
        layout: Some(d),
        steps: vec![],
    })
}
