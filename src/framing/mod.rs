//! Shot-local camera changes are stored in original source coordinates.
//! Layout, subject masks and tethers remain editable in their own spaces.
mod layout;
mod scan;
mod solve;
use crate::{
    action::{Address, Effect, Span},
    media::{Media, fit},
    model::*,
};
use anyhow::{Context, Result, bail, ensure};
pub use scan::clear;
use scan::{Kind, Sample, Window};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;
/// Keep a single source analysis (including any lifted graphics) across
/// targets. Each layout starts from the same authored positions.
pub fn formats(
    p: &Project,
    folder: &std::path::Path,
    dims: &[[u32; 2]],
    mut options: Change,
    render: bool,
    versions: bool,
    cancel: &std::sync::atomic::AtomicBool,
    mut notice: impl FnMut(f64, &str),
) -> Result<Value> {
    use std::sync::atomic::Ordering;
    ensure!(!dims.is_empty() && dims.len() <= 32, "至少选择一种画幅");
    std::fs::create_dir_all(folder)?;
    let mut root = p.clone();
    let mut results = vec![];
    options.all = true;
    // Per-shot choices are already stored on the draft. Never assign one
    // camera's selected ids to every other shot in a batch.
    options.priority = None;
    options.mode = "auto".into();
    let mut check = |f: f64, label: &str| {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        notice(f, label);
        Ok(())
    };
    ensure!(!versions || !p.variants.is_empty(), "请先设置版本表");
    options.w = None;
    options.h = None;
    // Sign the authored inputs before discovery allocates fresh layer IDs.
    // Restoring a saved layout also preserves IDs for delivered variants.
    let rev = std::mem::take(&mut root.revision);
    for a in root
        .assets
        .iter_mut()
        .filter(|a| a.digest.is_empty() && a.path.is_file())
    {
        a.digest = crate::memo::file(&a.path, || check(0., "核对原片"))?;
    }
    let base =
        crate::review::object_hash(&("layout-2", env!("CARGO_PKG_VERSION"), &root, &options))?;
    root.revision = rev;
    let mut prepared = false;
    let mut sums = crate::queue::Digests::default();
    for (i, &[w, h]) in dims.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let mut track = |v: f64, s: &str| check((i as f64 + v) / dims.len() as f64, s);
        let mut run = || -> Result<Value> {
            track(0., "核对已有画幅")?;
            let job = crate::memo::key(&format!("{base}|{w}|{h}"));
            let project =
                crate::queue::Output::plan(&folder.join(format!("frame-{w}x{h}.fw")), job, vec![])?;
            let (draft, reuse) = if project.reused {
                (Project::load(&project.file)?, 0)
            } else {
                if !prepared {
                    let mut analyzed = root.clone();
                    options.apply(&mut analyzed, "", 0, &mut |v, s| track(0.20 * v, s))?;
                    root = analyzed;
                    prepared = true;
                    options.discover = false;
                }
                let mut draft = root.clone();
                let mut resize = options.clone();
                resize.w = Some(w);
                resize.h = Some(h);
                let effect =
                    resize.apply(&mut draft, "", 0, &mut |v, s| track(0.2 + v * 0.12, s))?;
                draft.check()?;
                draft.revision = uid();
                let (path, bytes) = draft.clone().into_file_bytes(&project.file)?;
                crate::review::write_new(&path, &bytes, "fw")?;
                project.commit()?;
                (
                    draft,
                    effect
                        .fields
                        .iter()
                        .filter(|v| *v == "camera.reuse")
                        .count(),
                )
            };
            let mut report = json!({"canvas":[w,h],"file":project.file,"layoutReused":project.reused,"rendered":false,"reuse":reuse});
            if render || versions {
                track(0.32, "准备编码")?;
                if versions {
                    let dir = folder.join(format!("{w}x{h}"));
                    let rows = crate::encode::batch(&draft, &dir, cancel, |r, name| {
                        let _ = track(0.32 + 0.68 * r, &format!("{w} × {h} · {name}"));
                    })?;
                    report["rendered"] = json!(
                        rows.as_array()
                            .is_some_and(|rs| rs.iter().all(|v| v["error"].is_null()))
                    );
                    report["versions"] = rows;
                } else {
                    crate::encode::ready(&draft)?;
                    let delivery =
                        sums.plan(&folder.join(format!("frame-{w}x{h}.mp4")), &draft, cancel)?;
                    if !delivery.reused {
                        report["output"] = crate::encode::export_version(
                            &draft,
                            &delivery,
                            crate::encode::Encoding::select(&draft, 18, false),
                            cancel,
                            |r| {
                                let _ = track(0.32 + 0.68 * r, "编码多画幅");
                            },
                        )?;
                    } else if let Some(output) = delivery.previous {
                        report["output"] = output;
                    }
                    report["video"] = json!(delivery.file);
                    report["reused"] = json!(delivery.reused);
                    report["rendered"] = true.into();
                }
            }
            track(1., "已完成画幅")?;
            Ok(report)
        };
        results.push(run().unwrap_or_else(|e| json!({"canvas":[w,h],"error":e.to_string()})));
    }
    Ok(json!({"items":results,"cancelled":cancel.load(Ordering::Relaxed),"total":dims.len()}))
}

type Pt = [f64; 2];
type Rect = [f64; 4];
type Progress<'a> = dyn FnMut(f64, &str) -> Result<()> + 'a;
fn center(r: Rect) -> Pt {
    [r[0] + r[2] * 0.5, r[1] + r[3] * 0.5]
}
fn clip_box(r: Rect) -> Rect {
    let (l, u) = (r[0].clamp(0., 1.), r[1].clamp(0., 1.));
    [
        l,
        u,
        (r[0] + r[2]).clamp(l, 1.) - l,
        (r[1] + r[3]).clamp(u, 1.) - u,
    ]
}
#[derive(Serialize, Deserialize, Clone, Debug)]
struct Pose {
    f: i64, // decoded source frame, not timeline time
    xy: Pt,
    zoom: f64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    cut: bool,
}
#[derive(Serialize, Deserialize, Clone, Debug)]
struct Pin {
    f: i64,
    at: Pt,
    #[serde(skip_serializing_if = "Option::is_none")]
    zoom: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    track: Option<Rect>,
}
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Camera {
    canvas: Pt, // canvas pixels
    extent: Pt, // fitted source in canvas pixels before auto zoom
    poses: Vec<Pose>,
    pins: Vec<Pin>,
    review: Vec<(i64, String)>,
    priority: Vec<String>,
    safe: f64,
    smooth: f64,
    steady: bool,
    separate: bool,
}
impl Camera {
    fn new(p: &Project, c: &Clip) -> Result<Self> {
        let mut s = c.camera.as_deref().cloned().unwrap_or(Self {
            canvas: [0.; 2],
            extent: [0.; 2],
            poses: vec![],
            pins: vec![],
            review: vec![],
            priority: vec![],
            safe: 0.065,
            smooth: 0.62,
            steady: false,
            separate: true,
        });
        let (w, h) = fit(p, p.asset(&c.asset)?);
        s.canvas = [p.width as f64, p.height as f64];
        s.extent = [w as f64 * c.scale, h as f64 * c.scale];
        s.poses.clear();
        s.review.clear();
        Ok(s)
    }
    fn ratios(&self) -> Pt {
        [
            self.canvas[0] / self.extent[0],
            self.canvas[1] / self.extent[1],
        ]
    }
    fn axis(&self) -> usize {
        let r = self.ratios();
        usize::from(r[0] > r[1])
    }
    fn cover(&self) -> f64 {
        let r = self.ratios();
        r[0].max(r[1])
    }
    fn warn(&mut self, f: i64, s: &str) {
        if self.review.len() < 128
            && !self
                .review
                .iter()
                .rev()
                .take(6)
                .any(|(t, v)| v == s && f.abs_diff(*t) < 32)
        {
            self.review.push((f, s.into()))
        }
    }
    fn sample(&self, f: f64) -> (Pt, f64) {
        let n = self.poses.partition_point(|q| q.f as f64 <= f);
        let a = &self.poses[n.saturating_sub(1)];
        let Some(b) = self.poses.get(n).filter(|v| !v.cut && v.f > a.f) else {
            return (a.xy, a.zoom);
        };
        let s = ((f - a.f as f64) / (b.f - a.f) as f64).clamp(0., 1.);
        let lerp = |x: f64, y: f64| x + (y - x) * s;
        // Linear in inverse zoom keeps the crop inside the picture while
        // interpolating two legal windows, even at fractional source times.
        (
            [lerp(a.xy[0], b.xy[0]), lerp(a.xy[1], b.xy[1])],
            1. / lerp(1. / a.zoom, 1. / b.zoom),
        )
    }
    pub fn apply(&self, name: &str, f: f64, v: f64) -> f64 {
        let (xy, z) = self.sample(f);
        if name == "scale" {
            return v * z;
        }
        let i = usize::from(name == "y");
        let mid = self.canvas[i] * 0.5;
        mid + (v - mid + (0.5 - xy[i]) * self.extent[i]) * z
    }
    pub fn padding(&self, f: f64) -> bool {
        let z = self.sample(f).1;
        (0..2).any(|i| self.extent[i] * z + 0.6 < self.canvas[i])
    }
    pub fn memory(&self) -> usize {
        self.poses.len() * std::mem::size_of::<Pose>()
            + self.pins.len() * 96
            + self.review.len() * 100
            + 288
    }
    pub fn check(&self) -> Result<()> {
        ensure!(
            !self.poses.is_empty()
                && self.poses.windows(2).all(|v| v[0].f < v[1].f)
                && self.poses.iter().all(|v| v.zoom > 0.
                    && v.zoom <= 256.
                    && v.xy.iter().all(|x| (0.0..=1.).contains(x)))
                && self.extent.iter().chain(&self.canvas).all(|x| *x > 0.),
            "取景轨迹无效"
        );
        ensure!(
            (0.0..=0.25).contains(&self.safe) && (0.0..=1.).contains(&self.smooth),
            "安全区或稳定度无效"
        );
        Ok(())
    }
}
pub fn target_box(p: &Project, c: &Clip, t: i64, b: Rect) -> Result<Rect> {
    let place = crate::coords::Placement::displayed(p, c, t)?;
    let (mut l, mut r) = ([1f64; 2], [0f64; 2]);
    for x in [b[0], b[0] + b[2]] {
        for y in [b[1], b[1] + b[3]] {
            let uv = place
                .source(crate::coords::CanvasPx([
                    x * p.width as f64,
                    y * p.height as f64,
                ]))
                .0;
            for k in 0..2 {
                l[k] = l[k].min(uv[k]);
                r[k] = r[k].max(uv[k])
            }
        }
    }
    let v = clip_box([l[0], l[1], r[0] - l[0], r[1] - l[1]]);
    ensure!(valid_rect(v), "选区不在当前原片上");
    Ok(v)
}
pub fn brief(c: &Clip, t: i64) -> Value {
    let Some(a) = c.camera.as_ref() else {
        return Value::Null;
    };
    let (xy, z) = a.sample(c.position(t));
    let [w, h] = a.ratios().map(|v| v / z);
    let at = |f| c.timeline(f);
    json!({"center":xy,"view":[xy[0]-w*0.5,xy[1]-h*0.5,w,h],"zoom":z/a.cover(),"safe":a.safe,"smooth":a.smooth,"steady":a.steady,"separate":a.separate,
      "priority":a.priority,"pins":a.pins.iter().filter(|p|c.active(at(p.f))).map(|p|json!({"t":at(p.f),"f":p.f,"at":p.at,"track":p.track,"zoom":p.zoom})).collect::<Vec<_>>(),
      "review":a.review.iter().filter(|(f,_)|c.active(at(*f))).map(|(f,m)|json!([at(*f),m])).collect::<Vec<_>>(),
      "shots":a.poses.iter().filter(|v|v.cut).count(),"points":a.poses.len()})
}
#[derive(Default, Serialize, Deserialize, Debug, Clone)]
#[serde(default, deny_unknown_fields)]
pub struct Change {
    pub mode: String,
    pub w: Option<u32>,
    pub h: Option<u32>,
    pub all: bool,
    safe: Option<f64>,
    smooth: Option<f64>,
    priority: Option<Vec<String>>,
    center: Option<Pt>,
    zoom: Option<f64>,
    rect: Option<Rect>,
    steady: Option<bool>,
    separate: Option<bool>,
    discover: bool,
}
pub fn schema() -> Value {
    json!({"mode":"auto | focus (follow rect at t) | pin (frame at center, optional zoom) | drop (remove pin at t) | clear (reset constraints) | fit (whole project, no crop)",
    "coords":"rect [u,v,width,height], center [u,v] in source 0..1; zoom relative to fill; priority [linked layer ids]",
    "layout":"w,h even canvas; safe 0..0.25; smooth 0..1; all main shots; steady translation correction; separate editable titles & inserts; discover attempts extraction from pixels"})
}
fn primary(c: &Clip) -> bool {
    matches!(c.kind.as_str(), "video" | "image")
        && !c.hidden
        && c.parent.is_empty()
        && c.slot
            .as_ref()
            .is_none_or(|s| s.role != "media" || s.replacement.is_empty())
}
impl Change {
    fn configure(&self, p: &Project, c: &Clip, t: i64, selected: bool) -> Result<Camera> {
        let mut a = Camera::new(p, c)?;
        if let Some(v) = self.safe {
            a.safe = v
        }
        if let Some(v) = self.smooth {
            a.smooth = v
        }
        if let Some(v) = self.steady {
            a.steady = v
        }
        if let Some(v) = self.separate {
            a.separate = v
        }
        ensure!(
            (0.0..=0.25).contains(&a.safe) && (0.0..=1.).contains(&a.smooth),
            "安全区或稳定度无效"
        );
        if selected {
            if let Some(ids) = &self.priority {
                for id in ids {
                    ensure!(p.clip(id)?.linked(c), "请优先选择本片的主体或原片文字")
                }
                a.priority = ids.clone()
            }
            match self.mode.as_str() {
                "" | "auto" => (),
                "clear" => {
                    a.pins.clear();
                    a.priority.clear()
                }
                "pin" | "focus" | "drop" => {
                    ensure!(c.active(t), "请把播放头移到目标片段内");
                    let f = c.local(t);
                    a.pins.retain(|v| v.f != f && c.timeline(v.f) != t);
                    if self.mode != "drop" {
                        let track = if self.mode == "focus" {
                            Some(
                                self.rect
                                    .filter(|r| valid_rect(*r))
                                    .context("请在原片上框选目标")?,
                            )
                        } else {
                            None
                        };
                        let at = track
                            .map(center)
                            .or(self.center)
                            .context("请在原片上选择取景中心")?;
                        ensure!(
                            at.iter().all(|v| (0.0..=1.).contains(v))
                                && self.zoom.is_none_or(|v| (0.05..=3.).contains(&v)),
                            "取景中心或倍率无效"
                        );
                        a.pins.push(Pin {
                            f,
                            at,
                            zoom: self.zoom,
                            track,
                        });
                        a.pins.sort_by_key(|v| v.f);
                    }
                }
                _ => bail!("请选择自动取景、目标或构图锚点"),
            }
        }
        Ok(a)
    }
    pub fn apply(&self, p: &mut Project, id: &str, t: i64, cb: &mut Progress) -> Result<Effect> {
        self.solve(p, id, t, false, cb)
    }
    /// The caller may only reuse the paths of an unchanged, uncommitted
    /// draft in this interaction, never unrelated project history.
    pub fn solve(
        &self,
        p: &mut Project,
        id: &str,
        t: i64,
        same_draft: bool,
        cb: &mut Progress,
    ) -> Result<Effect> {
        let (w, h) = (self.w.unwrap_or(p.width), self.h.unwrap_or(p.height));
        let change = w != p.width || h != p.height;
        let global = change || self.mode == "fit" || !p.overscan;
        let mut affected = std::collections::HashSet::new();
        let mut out = Effect::new("autoframe", id.into());
        if self.mode == "fit" {
            out.before = p
                .clips
                .iter()
                .filter(|c| c.kind != "audio")
                .map(|c| Address::of(p, c))
                .collect();
            p.resize_work(w, h, false, false)?;
        } else {
            let all = change || self.all || id.is_empty();
            let mut targets = vec![];
            for c in p.clips.iter().filter(|c| primary(c)) {
                if c.id == id
                    || all
                        && (c.camera.is_some()
                            || c.slot.as_ref().is_some_and(|s| s.role == "shot")
                            || (c.scale >= 0.92
                                && (c.x - p.width as f64 * 0.5).abs() < p.width as f64 * 0.08
                                && (c.y - p.height as f64 * 0.5).abs() < p.height as f64 * 0.08))
                {
                    targets.push(c.id.clone())
                }
            }
            ensure!(
                !targets.is_empty() && (id.is_empty() || targets.iter().any(|s| s == id)),
                "请先选中主画面片段或图片"
            );
            if out.id.is_empty() {
                out.id = targets[0].clone()
            }
            if !global {
                for key in &targets {
                    let base = p.clip(key)?;
                    for v in &p.clips {
                        if v.id == *key || v.linked(base) {
                            affected.insert(v.id.clone());
                        }
                    }
                }
            }
            out.before = p
                .clips
                .iter()
                .filter(|v| v.kind != "audio" && (global || affected.contains(&v.id)))
                .map(|v| Address::of(p, v))
                .collect();
            let original_count = p.clips.len();
            if global {
                p.resize_work(w, h, false, true)?;
                let safe = self
                    .safe
                    .or_else(|| p.clip(&out.id).ok()?.camera.as_ref().map(|a| a.safe))
                    .unwrap_or(0.065);
                layout::overlay(p, safe);
            }
            let n = targets.len() as f64;
            for (i, key) in targets.iter().enumerate() {
                let mut progress = |f: f64, msg: &str| cb((i as f64 + f) / n, msg);
                let c = p.clip(key)?.clone();
                let mut camera = self.configure(p, &c, t, key == id || id.is_empty())?;
                let (track, hit) = scan::scan(p, &c, &mut |f, msg| progress(f * 0.7, msg))?;
                let local = hit
                    && same_draft
                    && !global
                    && !all
                    && matches!(self.mode.as_str(), "focus" | "pin" | "drop")
                    && c.camera.as_ref().is_some_and(|prev| {
                        camera.priority == prev.priority
                            && camera.safe == prev.safe
                            && camera.smooth == prev.smooth
                            && camera.steady == prev.steady
                            && camera.separate == prev.separate
                    });
                let track = track.view(local.then(|| c.local(t)));
                for v in p
                    .clips
                    .iter_mut()
                    .filter(|v| !track.local && v.parent == *key)
                {
                    if let Some(s) = v.slot.as_mut() {
                        s.dock = None
                    }
                }
                let mut obstacles = layout::objects(p, &c, &track);
                if camera.separate && !track.local {
                    layout::prepare(
                        p,
                        &c,
                        &mut camera,
                        &mut obstacles,
                        self.discover,
                        &mut |f, msg| progress(0.7 + 0.25 * f, msg),
                    )?
                }
                progress(0.96, "优化取景轨迹与构图锚点")?;
                let fields = solve::solve(p, &c, &mut camera, &track, &obstacles)?;
                layout::place(p, &c, &mut camera, &track, &fields);
                if track.local {
                    let old = c.camera.as_deref().unwrap();
                    let (l, r) = (track.shots[0], track.shots[1]);
                    let mut poses = old.poses.clone();
                    let start = poses.partition_point(|k| k.f < l);
                    let end = poses.partition_point(|k| k.f < r);
                    poses.splice(start..end, camera.poses);
                    camera.poses = poses;
                    camera.review.extend(
                        old.review
                            .iter()
                            .filter(|(f, _)| *f < l || *f >= r)
                            .cloned(),
                    );
                    camera.review.sort_by_key(|v| v.0);
                    out.fields.push("camera.shot".into());
                }
                camera.check()?;
                let camera = Arc::new(camera);
                for v in &mut p.clips {
                    if v.id == *key || v.kind == "cutout" && v.linked(&c) {
                        v.camera = Some(camera.clone());
                    }
                }
                out.fields
                    .push(if hit { "camera.reuse" } else { "camera.scan" }.into());
            }
            if !global {
                affected.extend(p.clips.iter().skip(original_count).map(|v| v.id.clone()))
            }
        }
        cb(1., "取景完成")?;
        out.after = p
            .clips
            .iter()
            .filter(|c| c.kind != "audio" && (global || affected.contains(&c.id)))
            .map(|c| Address::of(p, c))
            .collect();
        out.affected = if global {
            Some(Span(0, p.duration()))
        } else {
            out.after
                .iter()
                .map(|v| v.timeline)
                .reduce(|a, b| Span(a.0.min(b.0), a.1.max(b.1)))
        };
        out.fields.push("camera".into());
        Ok(out)
    }
}
