//! Four pinned corners define a chart on the parent's untransformed pixels.
//! Observations have clip-local frame indices, so trims and splits are windows.
use crate::{homography::*, media::*, model::*};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::Arc};

pub type Quad = [[f32; 2]; 4];
pub fn valid(q: Quad) -> bool {
    q.iter().flatten().all(|x| (-2.0..=3.0).contains(x))
        && (0..4).all(|i| {
            let (a, b, c) = (q[i], q[(i + 1) % 4], q[(i + 2) % 4]);
            (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0]) > 0.000005
        })
}
pub(crate) fn corners([x, y, w, h]: [f64; 4]) -> Quad {
    [[x, y], [x + w, y], [x + w, y + h], [x, y + h]].map(|v| v.map(|x| x as f32))
}
pub fn rect(q: Quad) -> [f64; 4] {
    let (mut a, mut b, mut c, mut d) = (1f32, 1f32, 0f32, 0f32);
    for [x, y] in q {
        a = a.min(x);
        b = b.min(y);
        c = c.max(x);
        d = d.max(y)
    }
    let (x, y) = (a.clamp(0., 0.999), b.clamp(0., 0.999));
    [
        x as f64,
        y as f64,
        (c.min(1.) - x).max(0.0001) as f64,
        (d.min(1.) - y).max(0.0001) as f64,
    ]
}
#[derive(Clone, Copy, Serialize, Deserialize, Debug, PartialEq)]
pub struct Hit {
    pub f: i64,
    pub q: Quad,
    pub key: bool,
    pub score: f32,
    pub support: u16,
    #[serde(
        default,
        skip_serializing_if = "std::ops::Not::not",
        rename = "focusMatch"
    )]
    pub focus_match: bool,
}
/// Older projects retain their original sampling and proposal identity.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Optics {
    #[default]
    Legacy,
    Lens,
    Sharp,
}
impl Optics {
    fn legacy(&self) -> bool {
        *self == Self::Legacy
    }
}
#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Plane {
    pub base: i64,
    pub atlas: Arc<crate::surface::Atlas>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) digits: Option<Arc<crate::surface::numerals::Samples>>,
    pub halo: f32,
    pub ink: String,
    pub clean: Option<crate::surface::Source>,
    pub margin: f32,
    pub protect: f32,
    #[serde(default, skip_serializing_if = "Optics::legacy")]
    pub optics: Optics,
    pub method: String,
    pub decal: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artwork: Vec<crate::surface::art::Item>,
    /// Known physical width / height. Tracking and cleanup stay in observed pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aspect: Option<f32>,
    pub frames: Vec<Hit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mesh: Option<crate::bend::Mesh>,
}
impl Plane {
    pub fn observed_size(&self, w: u32, h: u32) -> Result<[f32; 2]> {
        let q = self.at(self.base).context("缺少平面参考")?.q;
        Ok(size(sized(q, w as f32, h as f32)))
    }

    pub fn design_size(&self, w: u32, h: u32) -> Result<[f32; 2]> {
        let dims = self.observed_size(w, h)?;
        Ok(self.aspect.map_or(dims, |r| [dims[0], dims[0] / r]))
    }

    // Only newly detected boards participate in automatic fitting. A manually
    // painted plate may already have been fitted and scaled by its author.
    pub(crate) fn auto_paint_area(&self) -> Option<[f32; 4]> {
        self.atlas
            .paint_area
            .filter(|_| self.method == "auto" && self.atlas.estimates.is_none())
    }

    pub fn at(&self, f: i64) -> Option<&Hit> {
        self.frames
            .binary_search_by_key(&f, |h| h.f)
            .ok()
            .map(|i| &self.frames[i])
    }
    pub fn sample(&self, c: &Clip, t: i64) -> Option<Hit> {
        let mut out = *self.at(c.local(t))?;
        if let Some((a, b, k)) = c.blend_at(t)
            && let (Some(l), Some(r)) = (self.at(a), self.at(b))
        {
            for i in 0..4 {
                for j in 0..2 {
                    out.q[i][j] = l.q[i][j] + (r.q[i][j] - l.q[i][j]) * k as f32
                }
            }
        }
        Some(out)
    }
    pub fn bytes(&self) -> usize {
        self.frames.capacity() * size_of::<Hit>()
            + self.atlas.bytes()
            + self.artwork.iter().map(|item| item.bytes()).sum::<usize>()
            + self.mesh.as_ref().map_or(0, |m| m.bytes())
    }
    pub fn check(&self, p: &Project, c: &Clip) -> Result<()> {
        ensure!(
            c.kind == "patch"
                && c.type_track.is_none()
                && c.pins.is_empty()
                && c.motion.is_empty()
                && c.coverage.is_empty()
                && (0.0..=0.8).contains(&self.margin)
                && (0.0..=1.0).contains(&self.protect)
                && matches!(
                    self.method.as_str(),
                    "auto" | "light" | "dark" | "none" | "all" | "ink" | "panel" | "paint"
                )
                && (0.0..=36.0).contains(&self.halo)
                && self.ink.len() == 7
                && !self.atlas.data.is_empty()
                && self.digits.as_ref().is_none_or(|s| s.valid())
                && self.clean.is_none_or(|s| valid(s.q))
                && crate::evidence::track_budget(self.frames.len() as i64, size_of::<Hit>())
                    .is_ok()
                && self.frames.windows(2).all(|w| w[0].f < w[1].f)
                && self.frames.iter().all(|h| valid(h.q)
                    && h.f.unsigned_abs() < 100000000
                    && (0.0..=1.0).contains(&h.score))
                && self.at(self.base).is_some_and(|h| h.key),
            "请检查四角范围、修复模式或平面参考帧"
        );
        if let Some(m) = &self.mesh {
            m.check(self)?
        }
        crate::surface::art::check_aspect(self.aspect)?;
        crate::surface::art::check(p, &self.artwork)?;
        if !self.decal.is_empty() {
            ensure!(
                p.asset(&self.decal)?.kind == "image",
                "贴图需要已导入的图片"
            )
        }
        Ok(())
    }
    fn options(&mut self, v: &Value) -> Result<()> {
        if let Some(x) = v["halo"].as_f64() {
            self.halo = x as f32
        }
        if let Some(x) = v["ink"].as_str() {
            self.ink = x.into()
        }
        if let Some(x) = v.get("margin") {
            self.margin = serde_json::from_value(x.clone())?
        }
        if let Some(x) = v.get("protect") {
            self.protect = serde_json::from_value(x.clone())?
        }
        if let Some(x) = v.get("optics") {
            self.optics =
                serde_json::from_value(x.clone()).context("请选择镜头匹配、清晰或旧版采样")?
        }
        if let Some(x) = v["method"].as_str() {
            self.method = x.into()
        }
        if let Some(x) = v["decal"].as_str() {
            self.decal = x.into()
        }
        Ok(())
    }
}
// A still carries a chart for the entire layer. Animate its shape with
// material pins and interpolate any deliberate four-corner keys locally.
fn still(plane: &mut Plane, c: &Clip) -> Result<()> {
    let mut keys = plane.frames.iter().copied().filter(|h| h.key).peekable();
    let (lo, hi) = c.bounds();
    ensure!(hi - lo <= 50000, "请将长图片分段贴图");
    let mut left = None;
    let mut out = vec![];
    for f in lo..hi {
        while keys.peek().is_some_and(|h| h.f <= f) {
            left = keys.next()
        }
        let mut hit = left
            .or_else(|| keys.peek().copied())
            .context("请确认参考帧")?;
        if hit.f != f {
            if let (Some(a), Some(b)) = (left, keys.peek()) {
                let r = (f - a.f) as f32 / (b.f - a.f) as f32;
                let q = std::array::from_fn(|j| crate::bend::mix(a.q[j], b.q[j], r));
                if valid(q) {
                    hit.q = q
                }
            }
            hit.key = false;
            hit.f = f
        }
        out.push(hit)
    }
    out.extend(
        plane
            .frames
            .iter()
            .copied()
            .filter(|h| h.f < lo || h.f >= hi),
    );
    out.sort_by_key(|h| h.f);
    plane.frames = out;
    Ok(())
}
pub fn edit(p: &mut Project, v: &Value) -> Result<String> {
    edit_with_media(p, v, &mut Media::default())
}

// A projected text edit fits the anchor, follows both directions, looks for
// donor frames and measures lettering on the same bounded decoder window.
pub(crate) fn edit_with_media(p: &mut Project, v: &Value, media: &mut Media) -> Result<String> {
    let id = text(v, "id")?;
    let c = p.clip(&id)?;
    let t = num(v, "t", c.start);
    let make = v["op"] == "plane";
    let density = v["density"].as_u64().map(|x| x as usize);
    let f = if make {
        c.local(t) - c.local(num(v, "start", c.start).max(c.start))
    } else {
        c.local(t)
    };
    let mut a = if make {
        Plane {
            base: f,
            atlas: Arc::default(),
            digits: None,
            halo: 6.,
            ink: "#ffffff".into(),
            clean: None,
            margin: 0.32,
            protect: 0.65,
            optics: Optics::Lens,
            method: "auto".into(),
            decal: String::new(),
            artwork: vec![],
            aspect: None,
            frames: vec![],
            mesh: None,
        }
    } else {
        c.plane.as_deref().context("请选择四角平面")?.clone()
    };
    if v["flex"] == true && !make {
        let (w, h) = fit(p, p.asset(&p.clip(&c.parent)?.asset)?);
        let dims = size(sized(a.at(a.base).unwrap().q, w as f32, h as f32));
        crate::bend::enable(&mut a, dims, density)?;
    }
    if v["flex"] == false
        && let Some(m) = a.mesh.as_mut()
    {
        m.enabled = false
    }
    let was = (a.halo, a.ink.clone(), a.method.clone());
    a.options(v)?;
    if make {
        if let Some(art) = v.get("artwork") {
            a.artwork = serde_json::from_value(art.clone())?;
            crate::surface::art::check(p, &a.artwork)?;
            if !a.artwork.is_empty() && v.get("method").is_none() {
                a.method = "none".into();
            }
        }
        if let Some(aspect) = v.get("aspect") {
            a.aspect = serde_json::from_value(aspect.clone())?;
            crate::surface::art::check_aspect(a.aspect)?;
        }
    }
    if v["op"] == "planeClean" {
        a.clean = if v["clear"] == true {
            None
        } else {
            ensure!(p.clip(&c.parent)?.active(t), "请选择同一原片的干净帧");
            let q = serde_json::from_value::<Quad>(v["quad"].clone())?;
            ensure!(valid(q), "请检查底图四角");
            Some(crate::surface::Source { f, q })
        }
    }
    if make || v["op"] == "planeKey" {
        ensure!(c.active(t), "请先定位到片段内");
        let q = if make && v.get("rect").is_some() {
            let [x, y, w, h] = serde_json::from_value::<[f32; 4]>(v["rect"].clone())?;
            ensure!(
                valid_rect([x, y, w, h].map(|v| v as f64)),
                "请提供原片中的单行字框"
            );
            crate::surface::fit_line(p, c, t, [[x, y], [x + w, y], [x + w, y + h], [x, y + h]])?
        } else {
            serde_json::from_value::<Quad>(v["quad"].clone())?
        };
        ensure!(
            valid(q),
            "请沿左上、右上、右下、左下依次框住同一平面，四角不可交叉"
        );
        if let Some(m) = &mut a.mesh {
            Arc::make_mut(&mut m.frames).retain(|s| s.f != f);
        }
        a.frames.retain(|h| h.f != f);
        a.frames.push(Hit {
            focus_match: false,
            f,
            q,
            key: true,
            score: 1.,
            support: 0,
        });
        a.frames.sort_by_key(|h| h.f);
        if make {
            ensure!(
                matches!(c.kind.as_str(), "video" | "image"),
                "请选择原片图层"
            );
            let (w, h) = fit(p, p.asset(&c.asset)?);
            let [width, height] = size(sized(q, w as f32, h as f32));
            ensure!(width > 8. && height > 8., "请放大选区");
            let start = num(v, "start", c.start).max(c.start);
            let end = num(v, "end", c.end()).min(c.end());
            ensure!(start <= t && t < end, "参考帧应在改字范围内");
            let mut clip = p.title(
                "patch",
                v["text"].as_str().unwrap_or(if a.artwork.is_empty() { "新文字" } else { "" }),
                start,
                end - start,
            );
            clip.parent = id;
            clip.inherit_clock(c);
            clip.track = p.free_track((c.track + 1).max(2), start, end);
            clip.x = 0.;
            clip.y = 0.;
            clip.rect = rect(q);
            clip.width = width as f64;
            clip.size = (height as f64 * 0.79).round();
            clip.shadow = false;
            clip.param = v["param"].as_str().unwrap_or("").into();
            a.halo = v["halo"]
                .as_f64()
                .unwrap_or((height.min(width) * 0.063).clamp(2., 19.) as f64)
                as f32;
            if v["flex"] == true {
                crate::bend::enable(&mut a, [width, height], density)?
            }
            if c.kind == "image" {
                still(&mut a, &clip)?
            }
            crate::surface::bake_with_media(p, c, &clip, &mut a, false, media)?;
            clip.ink_color = a.atlas.ink.clone();
            clip.color = clip.ink_color.clone();
            clip.plane = Some(Arc::new(a));
            return Ok(p.push(clip));
        }
    }
    if v["op"] == "dropPlaneKey" {
        ensure!(f != a.base, "底图参考帧不可移除，可拖动四角重新校正");
        if a.at(f).is_some_and(|h| h.key)
            && let Some(m) = &mut a.mesh
        {
            Arc::make_mut(&mut m.frames).retain(|s| s.f != f)
        }
        a.frames.retain(|h| h.f != f || !h.key);
    }
    if matches!(v["op"].as_str(), Some("planeKey" | "dropPlaneKey"))
        && p.clip(&c.parent)?.kind == "image"
    {
        still(&mut a, c)?
    }
    if v["op"] == "planeClean"
        || v["op"] == "planeKey" && f == a.base
        || was != (a.halo, a.ink.clone(), a.method.clone())
    {
        crate::surface::bake_with_media(p, p.clip(&c.parent)?, c, &mut a, true, media)?;
    }
    let target = p.clips.iter_mut().find(|c| c.id == id).unwrap();
    target.plane = Some(Arc::new(a));
    Ok(id)
}
pub(crate) const MIN_SCORE: f32 = 0.52;
/// Share of a chart, in normalized picture coordinates, inside the picture.
pub(crate) fn inside(q: Quad) -> f32 {
    let h = H::new(q);
    let mut n = 0;
    for j in 0..5 {
        for i in 0..9 {
            let [x, y] = h.at(i as f32 / 4. - 1., j as f32 / 2. - 1.);
            n += usize::from((0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y));
        }
    }
    n as f32 / 45.
}
pub fn report(c: &Clip, verbose: bool) -> Result<Value> {
    let a = c.plane.as_ref().context("请选择平面图层")?;
    let at = |f: i64| c.timeline(f);
    let shown = crate::retime::exposure(c, &a.frames, |h| h.f, |h| h.score < MIN_SCORE);
    let anchors = shown
        .runs
        .iter()
        .filter(|(_, h)| h.key)
        .map(|(span, _)| span[0])
        .collect::<Vec<_>>();
    let mut info = json!({"id":c.id,"start":c.start,"end":c.end(),"tracked":shown.count,"total":c.len,"lost":shown.lost,"review":shown.review,"anchors":anchors,"base":at(a.base),"method":a.method,"decal":a.decal,"ink":a.atlas.ink,"clean":a.atlas.clean.iter().map(|&f|at(f)).collect::<Vec<_>>(),"fromVideo":a.atlas.used,"strokePixels":a.atlas.pixels});
    if let Some(sheet) = &a.digits {
        info["digitSamples"] = sheet.report(c);
    }
    if let Some(area) = a.atlas.paint_area {
        info["paintArea"] = json!(area);
        info["hasEstimates"] = json!(a.atlas.estimates.is_some());
    }
    if a.mesh.is_some() {
        info["mesh"] = crate::bend::summary(a, c)
    }
    if verbose {
        info["frames"] = json!(
            shown
                .visible()
                .map(|(t, h)| Hit {
                    f: t,
                    ..a.sample(c, t).unwrap_or(*h)
                })
                .collect::<Vec<_>>()
        )
    }
    Ok(info)
}
// Confidence-weighted quadratic prediction in a local window. End points,
// holes and manual keys are fixed. Reject accelerations not explained by
// a common smooth camera path instead of delaying a fast pan or a cut.
pub(crate) fn stabilize(frames: &mut [Hit], lo: i64, hi: i64, w: f32, h: f32) {
    stabilize_with_motion(frames, lo, hi, w, h, true)
}

fn stabilize_with_motion(frames: &mut [Hit], lo: i64, hi: i64, w: f32, h: f32, printed: bool) {
    let orig = frames.to_vec();
    for (i, d) in frames.iter_mut().enumerate() {
        if d.key || d.focus_match || d.f < lo || d.f >= hi {
            continue;
        }
        let n = (1..=4)
            .take_while(|&j| {
                i >= j
                    && i + j < orig.len()
                    && !orig[i - j].focus_match
                    && !orig[i + j].focus_match
                    && orig[i - j].f >= lo
                    && orig[i + j].f < hi
                    && orig[i + j].f - orig[i - j].f == 2 * j as i64
            })
            .last()
            .unwrap_or(0);
        if n < 2 {
            continue;
        }
        let mut norm = [[0f32; 3]; 3];
        let mut rhs = [[[0f32; 3]; 2]; 4];
        for s in &orig[i - n..=i + n] {
            let x = (s.f - d.f) as f32;
            let p = [1., x, x * x];
            let weight = if s.key {
                1.5
            } else {
                s.score.clamp(0.12, 0.95).powi(2)
            };
            for a in 0..3 {
                for b in 0..3 {
                    norm[a][b] += weight * p[a] * p[b]
                }
                for (i, q) in s.q.iter().enumerate() {
                    for b in 0..2 {
                        rhs[i][b][a] += weight * p[a] * (q[b] - d.q[i][b])
                    }
                }
            }
        }
        let [_, [a, b, c], [e, f, g]] = norm;
        let adj = [b * g - c * f, c * e - a * g, a * f - b * e];
        let dot = |r: [f32; 3]| r[0] * adj[0] + r[1] * adj[1] + r[2] * adj[2];
        let det = dot(norm[0]);
        if det <= 1e-5 {
            continue;
        }
        let v = rhs.map(|r| [dot(r[0]) / det, dot(r[1]) / det]);
        let delta = v
            .iter()
            .map(|p| (p[0] * w).hypot(p[1] * h))
            .fold(0f32, f32::max);
        let trust = 0.93 / (1. + (delta / (0.88 + 2.4 * (1. - d.score))).powi(4));
        // A hand-held camera can reverse direction within two frames.
        // On small lettering, losing even half a pixel to the temporal
        // fit leaves a visible shadow. Keep a well-supported translation
        // but still damp the relative motion of the four corners.
        let mut offset = [0.; 2];
        if printed && d.score > MIN_SCORE && d.support > 8 {
            let [width, height] = size(sized(d.q, w, h));
            let reliable =
                ((d.score - MIN_SCORE) / 0.18).min(1.) * ((d.support - 8) as f32 / 12.).min(1.);
            let weight = reliable * ((56. - width.min(height)) / 24.).clamp(0., 1.);
            for xy in v {
                for k in 0..2 {
                    offset[k] += xy[k] * (0.25 * weight);
                }
            }
        }
        let q = std::array::from_fn(|j| {
            std::array::from_fn(|k| d.q[j][k] + trust * (v[j][k] - offset[k]))
        });
        if valid(q) {
            d.q = q
        }
    }
}
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Features {
    Surface,
    Printed,
    DetectSlant,
}

pub fn follow(
    p: &mut Project,
    id: &str,
    t: i64,
    between: bool,
    progress: impl FnMut(f64) -> Result<()>,
) -> Result<Value> {
    let features = if p.clip(id)?.original.is_empty() {
        Features::Surface
    } else {
        Features::DetectSlant
    };
    follow_with_media(p, id, t, between, features, &mut Media::default(), progress)
}

pub(crate) fn follow_with_media(
    p: &mut Project,
    id: &str,
    t: i64,
    between: bool,
    features: Features,
    media: &mut Media,
    mut progress: impl FnMut(f64) -> Result<()>,
) -> Result<Value> {
    let c = p.clip(id)?;
    let parent = p.clip(&c.parent)?;
    let mut plane = c.plane.as_deref().context("请先框选四角平面")?.clone();
    let asset = p.asset(&parent.asset)?;
    let mut keys = plane
        .frames
        .iter()
        .copied()
        .filter(|h| h.key && h.f >= c.bounds().0 && h.f < c.bounds().1)
        .collect::<Vec<_>>();
    let (mut lo, mut hi) = c.bounds();
    if between {
        let pair = keys
            .windows(2)
            .find(|s| s[0].f <= c.local(t) && s[1].f >= c.local(t))
            .context("请将播放头放到两处参考之间")?;
        lo = pair[0].f;
        hi = pair[1].f + 1;
        keys = pair.to_vec();
    }
    ensure!(!keys.is_empty(), "请给此片段加一帧四角校正");
    crate::evidence::track_budget(
        hi - lo,
        size_of::<Hit>()
            + plane
                .mesh
                .as_ref()
                .filter(|m| m.enabled)
                .map_or(0, |m| 64 + 6 * m.grid.len()),
    )?;

    let (w, h) = tracking_size(fit(p, asset));
    let origin = parent.local(c.start) - c.local(c.start);
    let mut last = None;
    let mut get = |n| {
        let backwards = last.replace(n).is_some_and(|k| k > n);
        media.measured(asset, origin + n, p.rate(), w, h, backwards)
    };
    if plane.mesh.as_ref().is_some_and(|m| m.enabled) {
        crate::fabric::follow(&mut plane, &keys, lo, hi, &mut get, &mut progress)?;
    } else {
        let mut frames = plane
            .frames
            .iter()
            .filter(|r| r.key || r.f < lo || r.f >= hi)
            .map(|h| (h.f, *h))
            .collect::<BTreeMap<_, _>>();
        let mut done = 0;
        let mut registered = BTreeMap::new();
        // A better reverse observation supersedes any correction that
        // was measured at the pose it replaced.
        let mut refine =
            |template: &Template, view: &crate::flow::Pyramid, f: i64, q: Quad, score: f32| {
                if features == Features::Surface {
                    return;
                }
                registered.remove(&f);
                if score < 0.85 {
                    let aligned = template.register(view, q).unwrap_or(q);
                    let adjusted = template.shoulders(&view.0[0], aligned);
                    if adjusted != q {
                        registered.insert(f, adjusted);
                    }
                }
            };
        for (i, key) in keys.iter().enumerate() {
            let anchor = pyramid(&*get(key.f)?);
            let faint = if features == Features::DetectSlant
                && crate::reading::ink::oblique::angled(key.q, (w, h))
            {
                crate::reading::ink::faded::Line::read(&anchor.0[0], key.q)
            } else {
                None
            };
            let left = if i > 0 {
                (keys[i - 1].f + key.f) / 2 + 1
            } else {
                lo
            };
            let right = if i + 1 < keys.len() {
                (keys[i + 1].f + key.f) / 2 + 1
            } else {
                hi
            };
            let oblique = features != Features::Surface
                && faint.is_none()
                && crate::reading::ink::oblique::angled(key.q, (w, h));
            let mark = if features != Features::Surface && faint.is_none() {
                FixedPrint::mark(&anchor, key.q)
            } else {
                None
            };
            for (dir, len) in [(1, right - key.f - 1), (-1, key.f - left)] {
                if len == 0 {
                    continue;
                }
                enum Tracker<'a> {
                    Strokes(crate::reading::ink::faded::Walk<'a>),
                    Surface(Template),
                }
                let mut tracker = match &faint {
                    Some(line) => Tracker::Strokes(line.walk()),
                    None => Tracker::Surface(Template::new(&anchor, key.q, plane.margin)),
                };
                let mut relay = Relay::new(oblique);
                for n in 1..=len {
                    let f = key.f + dir * n;
                    done += 1;
                    progress(done as f64 / (hi - lo) as f64)?;
                    let cur = get(f)?;
                    let (q, score, support) = match &mut tracker {
                        Tracker::Strokes(walk) => match walk.track(&monochrome(&cur)) {
                            Some(hit) => hit,
                            None => break,
                        },
                        Tracker::Surface(template) => {
                            let pyr = pyramid(&cur);
                            let hit = relay.follow(template, &pyr, f, plane.margin, |g| {
                                Ok(pyramid(&*get(g)?))
                            })?;
                            match hit.or_else(|| mark.as_ref()?.stationary(&pyr)) {
                                Some((q, score, support)) => {
                                    refine(template, &pyr, f, q, score);
                                    (q, score, support)
                                }
                                None => continue,
                            }
                        }
                    };
                    frames.insert(
                        f,
                        Hit {
                            focus_match: false,
                            f,
                            q,
                            key: false,
                            score,
                            support,
                        },
                    );
                }
            }
            // Perspective can pivot about the few letters still visible
            // behind a passer-by. Revisit short, weak runs from the clear
            // side, measuring against the same original (never the passer-by).
            if oblique {
                let weak = crate::motion::ranges(
                    (left..right).filter(|f| frames.get(f).is_none_or(|v| !v.key && v.score < 0.7)),
                );
                for [l, r] in weak {
                    if l == left
                        || r == right
                        || r - l > 24
                        || (l..r).all(|f| frames.get(&f).is_some_and(|v| v.score >= MIN_SCORE))
                    {
                        continue;
                    }
                    let (start, dir) = if l > key.f { (r, -1) } else { (l - 1, 1) };
                    let mut reverse = Template::new(&anchor, key.q, plane.margin);
                    reverse.seed(frames[&start].q);
                    for j in 1..=r - l {
                        progress(done as f64 / (hi - lo) as f64)?;
                        let f = start + dir * j;
                        let view = pyramid(&*get(f)?);
                        let Some((q, score, support)) = reverse.track(&view) else {
                            break;
                        };
                        if score >= MIN_SCORE
                            && frames.get(&f).is_none_or(|v| score > v.score + 0.06)
                        {
                            refine(&reverse, &view, f, q, score);
                            frames.insert(
                                f,
                                Hit {
                                    f,
                                    q,
                                    key: false,
                                    score,
                                    support,
                                    focus_match: false,
                                },
                            );
                        }
                    }
                }
            }
            // Estimate derivatives from several preceding observations instead of
            // extrapolating the last, often already half-hidden corner for a second.
            let gaps = crate::motion::ranges((left..right).filter(|f| !frames.contains_key(f)));
            for [l, r] in gaps {
                if features != Features::Surface
                    && faint.is_none()
                    && l > left
                    && r < right
                    && r - l > 32
                {
                    let fringe = Fringe::new(&anchor, key.q, plane.margin);
                    for (start, dir) in [(l - 1, 1), (r, -1)] {
                        fringe.follow(&mut frames, start, dir, [left, right], |f| {
                            progress(done as f64 / (hi - lo) as f64)?;
                            get(f)
                        })?;
                    }
                }
                // At a focus pull a steady, faint inscription can lose all
                // high-frequency features. Check each new exposure against the
                // anchor. Stop on the first gap in either source of evidence.
                if features != Features::Surface && (l == left || r == right) {
                    let (start, dir) = if l == left { (r, -1) } else { (l - 1, 1) };
                    let recent = (0..5).map_while(|j| frames.get(&(start - dir * j)).copied());
                    if let Some(line) = FixedPrint::new(&anchor, key.q, recent) {
                        for j in 1..=r - l {
                            let f = start + j * dir;
                            progress(done as f64 / (hi - lo) as f64)?;
                            let Some(hit) = line.observe(&pyramid(&*get(f)?), f) else {
                                break;
                            };
                            frames.insert(f, hit);
                        }
                    }
                }
                // A chart leaving the picture keeps too few cells for the
                // tracker. Continue the last three poses only while most of
                // the chart is already outside and the visible remainder still
                // agrees with the key. Stop on the first disagreement.
                if l == left || r == right {
                    let (start, dir) = if r == right { (l - 1, 1) } else { (r, -1) };
                    let recent = (0..3)
                        .map_while(|j| frames.get(&(start - dir * j)).copied())
                        .collect::<Vec<_>>();
                    if let [a, b, c] = recent.as_slice()
                        && let Some(mut boundary) = Boundary::new(
                            [a, b, c].map(|r| (r.q, r.score)),
                            features != Features::Surface,
                        )
                    {
                        let context = Template::new(&anchor, key.q, plane.margin);
                        for j in 1..=(r - l).min(8) {
                            let f = start + dir * j;
                            progress(done as f64 / (hi - lo) as f64)?;
                            let view = pyramid(&*get(f)?);
                            let Some((q, score, support)) =
                                boundary.observe(&context, &view, plane.margin, || {
                                    Ok(pyramid(&*get(f - dir)?))
                                })?
                            else {
                                break;
                            };
                            if faint.is_none() && inside(q) > 0.35 {
                                refine(&context, &view, f, q, score);
                            }
                            frames.insert(
                                f,
                                Hit {
                                    focus_match: false,
                                    f,
                                    q,
                                    key: false,
                                    score,
                                    support,
                                },
                            );
                        }
                    }
                }
                if l == left || r == right || r - l > 32 {
                    continue;
                }
                // A brief crossing can leave just one side of the surface
                // exposed. Keep one well-observed endpoint and require
                // support in several patches on the other side.
                let side = |start: i64, dir: i64| {
                    let mut partial = None;
                    for i in 0..10 {
                        let f = start + dir * i;
                        if !(left..right).contains(&f) {
                            break;
                        }
                        if let Some(&v) = frames.get(&f) {
                            if v.score > 0.47 {
                                return Some(v);
                            }
                            if r - l <= 6 && v.score > 0.40 && v.support >= 20 {
                                partial.get_or_insert(v);
                            }
                        }
                    }
                    partial
                };
                let (Some(a), Some(b)) = (side(l - 1, -1), side(r, 1)) else {
                    // In a fast pan there may be no five-frame history on
                    // the far side. Each new observation must agree with
                    // the original lettering and its moving surroundings.
                    if features != Features::Surface && r - l <= 4 {
                        let (a, b) = (frames[&(l - 1)], frames[&r]);
                        if a.score.max(b.score) > 0.47
                            && [a, b]
                                .iter()
                                .all(|v| v.key || v.score > 0.26 && v.support >= 12)
                        {
                            let context = Template::new(&anchor, key.q, plane.margin);
                            for f in l..r {
                                progress(done as f64 / (hi - lo) as f64)?;
                                if let Some(hit) =
                                    context.pan(&anchor.0[0], &pyramid(&*get(f)?), a, b, f)
                                {
                                    frames.insert(f, hit);
                                }
                            }
                        }
                    }
                    continue;
                };
                if a.score.max(b.score) <= 0.47 {
                    continue;
                }
                let Some(from) = frames.get(&(a.f - 5)).copied() else {
                    continue;
                };
                let Some(to) = frames.get(&(b.f + 5)).copied() else {
                    continue;
                };
                let context = Template::new(&anchor, key.q, plane.margin);
                let dt = (b.f - a.f) as f32;
                for f in l..r {
                    let x = (f - a.f) as f32 / dt;
                    let w = x * x * (3. - 2. * x);
                    let q = std::array::from_fn(|i| {
                        std::array::from_fn(|j| {
                            let (u, v) = (a.q[i][j], b.q[i][j]);
                            (1. - w) * u
                                + w * v
                                + dt / 5.
                                    * (x * (1. - x).powi(2) * (u - from.q[i][j])
                                        - x * x * (1. - x) * (to.q[i][j] - v))
                        })
                    });
                    progress(done as f64 / (hi - lo) as f64)?;
                    if let Some((score, support)) = context.check(&pyramid(&*get(f)?), q)
                        && (a.score.min(b.score) > 0.47 || score > 0.14 && support >= 8)
                    {
                        frames.insert(
                            f,
                            Hit {
                                focus_match: false,
                                f,
                                q,
                                key: false,
                                score,
                                support,
                            },
                        );
                    }
                }
            }
        }
        plane.frames = frames.into_values().collect();
        stabilize_with_motion(
            &mut plane.frames,
            lo,
            hi,
            w as f32,
            h as f32,
            features != Features::Surface,
        );
        // Do not feed a single distant exposure into the predictive
        // motion model or average it away with the other corners.
        for (f, q) in registered {
            if let Ok(i) = plane.frames.binary_search_by_key(&f, |r| r.f) {
                plane.frames[i].q = q;
            }
        }
        if let Some(m) = &mut plane.mesh {
            Arc::make_mut(&mut m.frames).retain(|s| s.f < lo || s.f >= hi);
        }
    }
    // A new full solve also refreshes the exemplar after relinking media.
    // A local solve must not change the appearance outside the two keys.
    let available = |f| (0..p.frames(asset)).contains(&(origin + f));
    if !between && available(plane.base) && plane.clean.is_none_or(|b| available(b.f)) {
        progress(0.995)?;
        crate::surface::bake_with_media(p, parent, c, &mut plane, true, media)?;
    }
    plane.check(p, c)?;
    let target = p.clips.iter_mut().find(|x| x.id == id).unwrap();
    target.plane = Some(Arc::new(plane));
    let out = p.clip(id)?;
    crate::evidence::tracked(out, p.clip(&out.parent)?, lo, hi, report(out, false)?)
}
