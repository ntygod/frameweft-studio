//! Reversible paint and Bezier constraints. All persistent positions are
//! source/material UV. Commands use timeline frames and source image UV;
//! no viewport pixels, decoded buffers or UI transforms enter the project.
use crate::{
    action::{Address, Effect, Span},
    bend::{self, V, add, dot, mix, mul, sub},
    homography::H,
    media::{Media, fit},
    model::*,
    plane::{Hit, Plane, Quad},
};
use anyhow::{Context, Result, bail, ensure};
use image::RgbaImage;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::Arc};
mod desk;
mod edit;
mod paint;
mod raster;
mod track;
pub use desk::{Desk, inspect};
pub use edit::{ARGS, execute, windows};
pub use paint::Brush;
pub(crate) use raster::{cut, cut_alpha, expand, mask};
type Knot = [V; 3]; // anchor, incoming and outgoing controls
const ZERO: V = [0.; 2];
const EPS: f32 = 1e-6;
fn length(x: V) -> f32 {
    dot(x, x).sqrt()
}
fn scale(a: V, b: V) -> V {
    [a[0] * b[0], a[1] * b[1]]
}
fn inv(a: V) -> V {
    [1. / a[0], 1. / a[1]]
}
fn norm(p: V) -> V {
    mul(p, 1. / length(p).max(EPS))
}
fn cubic([a, b, c, d]: [V; 4], u: f32) -> V {
    let m = mix(b, c, u);
    mix(mix(mix(a, b, u), m, u), mix(m, mix(c, d, u), u), u)
}
fn seg(nodes: &[Knot], i: usize) -> [V; 4] {
    let a = nodes[i];
    let b = nodes[(i + 1) % nodes.len()];
    [a[0], a[2], b[1], b[0]]
}
fn split([a, b, c, d]: [V; 4], u: f32) -> (V, Knot, V) {
    let (l, m, r) = (mix(a, b, u), mix(b, c, u), mix(c, d, u));
    let (s, t) = (mix(l, m, u), mix(m, r, u));
    (l, [mix(s, t, u), s, t], r)
}
fn source<'a>(p: &'a Project, c: &'a Clip) -> Result<&'a Clip> {
    if c.plane.is_some() {
        p.clip(&c.parent)
    } else {
        ensure!(c.visual(), "请选择画面、主体或曲面层");
        Ok(c)
    }
}
fn dims(p: &Project, c: &Clip) -> Result<V> {
    let a = p.asset(&source(p, c)?.asset)?;
    Ok([a.w as f32, a.h as f32])
}
fn uvrect([x, y, w, h]: [f64; 4]) -> Quad {
    [[x, y], [x + w, y], [x + w, y + h], [x, y + h]].map(|q| q.map(|x| x as f32))
}
fn time(c: &Clip, t: i64) -> f64 {
    if c.blend_at(t).is_some() {
        c.position(t)
    } else {
        c.local(t) as f64
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Mode {
    Add,
    Subtract,
    Intersect,
    Protect,
    Replace,
    Reshape,
    Clone,
    Heal,
}
impl Mode {
    fn paint(self) -> bool {
        matches!(self, Self::Clone | Self::Heal)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Follow {
    Fixed,
    Layer,
    Flow,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
struct Key {
    f: i64,
    node: usize,
    delta: Knot,
    reach: i64,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
struct Sample {
    point: V,
    // No frame = aligned fresh pixels from the current source exposure.
    frame: Option<i64>,
    asset: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Mark {
    id: String,
    mode: Mode,
    hidden: bool,
    follow: Follow,
    base: i64,
    lo: i64,
    hi: i64,
    feather: f32,
    diameter: f32,
    hardness: f32,
    opacity: f32,
    invert: bool,
    // Diameter and feather retain their source-pixel meaning after reframing.
    size: V,
    nodes: Vec<Knot>,
    keys: Vec<Key>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    original: Vec<Knot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    donor: Option<Sample>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    guard: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    motion: Option<Arc<Plane>>,
}
#[derive(Clone, Default, Debug, Serialize, Deserialize)]
pub struct Stack {
    pub empty: bool,
    /// None = path-only footage masks its own alpha. Adding a stamp
    /// turns the path into a selection unless explicitly pinned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub isolate: Option<bool>,
    pub marks: Vec<Arc<Mark>>,
}
impl Stack {
    // Only authored, fixed paths on an explicitly rebound design asset can
    // travel. No source silhouettes, propagations, donors or external guards.
    pub(crate) fn authored_paths(&self) -> bool {
        !self.empty
            && self.marks.iter().all(|m| {
                m.original.is_empty()
                    && m.donor.is_none()
                    && !m.mode.paint()
                    && m.motion.is_none()
                    && m.follow == Follow::Fixed
                    && m.guard.is_empty()
            })
    }
    pub(crate) fn rebase_paths(&mut self, base: i64, mut time: impl FnMut(i64) -> i64, ratio: f64) {
        for r in &mut self.marks {
            let m = Arc::make_mut(r);
            let convert = |t: i64| t.saturating_sub(base);
            m.base = time(convert(m.base));
            m.lo = time(convert(m.lo));
            m.hi = time(convert(m.hi)).max(m.lo + 1);
            for k in &mut m.keys {
                k.f = time(convert(k.f));
                k.reach = (k.reach as f64 * ratio).round().clamp(0., 1000000.) as i64;
            }
        }
    }
    pub fn bytes(&self) -> usize {
        self.marks
            .iter()
            .map(|m| {
                std::mem::size_of::<Mark>()
                    + (m.nodes.capacity() + m.original.capacity()) * std::mem::size_of::<Knot>()
                    + m.keys.capacity() * std::mem::size_of::<Key>()
                    + m.motion.as_ref().map_or(0, |v| v.bytes())
            })
            .sum()
    }
    pub(crate) fn donors(&self) -> impl Iterator<Item = &str> {
        self.marks
            .iter()
            .filter_map(|m| m.donor.as_ref().map(|d| d.asset.as_str()))
            .filter(|s| !s.is_empty())
    }
    pub fn uses(&self, id: &str) -> bool {
        self.donors().any(|k| k == id)
    }
    pub fn guard_ids(&self) -> impl Iterator<Item = &str> {
        self.marks
            .iter()
            .map(|m| m.guard.as_str())
            .filter(|id| !id.is_empty())
    }
    pub(crate) fn remap_guards(&mut self, map: &std::collections::BTreeMap<String, String>) {
        for m in &mut self.marks {
            if let Some(id) = map.get(&m.guard) {
                Arc::make_mut(m).guard.clone_from(id);
            }
        }
    }
    pub fn guards(&self, id: &str) -> bool {
        !id.is_empty() && self.marks.iter().any(|m| m.guard == id)
    }
    pub fn clips(&self) -> bool {
        self.isolate
            .unwrap_or_else(|| !self.marks.iter().any(|m| m.mode.paint()))
            && self
                .marks
                .iter()
                .any(|m| !m.hidden && !m.mode.paint() && m.mode != Mode::Protect)
    }
    pub fn live(&self) -> bool {
        self.marks
            .iter()
            .any(|m| !m.hidden && m.donor.as_ref().is_some_and(|s| s.frame.is_none()))
    }
    pub fn repairs(&self) -> bool {
        self.marks.iter().any(|m| !m.hidden && m.mode.paint())
    }
    pub fn paths(&self) -> bool {
        self.marks.iter().any(|m| !m.hidden && !m.mode.paint())
    }
    pub fn check(&self, p: &Project, c: &Clip) -> Result<()> {
        ensure!(
            self.marks.len() <= 1024 && (!self.empty || c.kind == "cutout"),
            "精修层无效"
        );
        source(p, c)?;
        self.check_against(p, None)
    }
    fn check_against(&self, p: &Project, known: Option<&Stack>) -> Result<()> {
        ensure!(self.marks.len() <= 1024, "精修笔画过多");
        let mut seen = std::collections::HashSet::new();
        for (i, m) in self.marks.iter().enumerate() {
            ensure!(seen.insert(&m.id), "笔画编号已存在");
            let prev = known.and_then(|s| s.marks.get(i));
            if prev.is_some_and(|a| Arc::ptr_eq(a, m)) {
                continue;
            }
            ensure!(
                m.id.len() <= 120
                    && !m.id.is_empty()
                    && m.lo < m.hi
                    && [m.base, m.lo, m.hi]
                        .iter()
                        .all(|n| n.unsigned_abs() <= 100_000_000)
                    && m.size.iter().all(|x| (1.0..=65536.).contains(x))
                    && (0.0..=1.).contains(&m.opacity)
                    && (0.0..=1.).contains(&m.hardness)
                    && (0.3..=1024.).contains(&m.diameter)
                    && (0.0..=300.).contains(&m.feather),
                "精修范围或笔刷参数无效"
            );
            let n = m.nodes.len();
            ensure!(
                (if m.mode.paint() { 1..=8192 } else { 3..=1024 }).contains(&n)
                    && (m.original.is_empty() || m.original.len() == n)
                    && (m.mode != Mode::Reshape || !m.original.is_empty())
                    && m.keys.len() <= 16000
                    && m.nodes
                        .iter()
                        .chain(&m.original)
                        .chain(m.keys.iter().map(|k| &k.delta))
                        .flatten()
                        .flatten()
                        .all(|x| (-12.0..=12.).contains(x))
                    && m.keys.iter().all(|k| k.node < n
                        && k.f.unsigned_abs() < 100_000_000
                        && (0..=1000000).contains(&k.reach)),
                "请检查路径和控制点"
            );
            ensure!(m.donor.is_some() == m.mode.paint(), "请指定仿制取样点");
            if let Some(s) = &m.donor {
                ensure!(
                    s.point.iter().all(|x| (0.0..=1.).contains(x))
                        && s.frame.is_none_or(|f| f.unsigned_abs() < 100000000),
                    "无效取样点"
                );
                if !s.asset.is_empty() {
                    ensure!(
                        s.frame.is_some() && p.asset(&s.asset)?.kind != "audio",
                        "请选择画面参考帧"
                    )
                }
            }
            if let Some(a) = &m.motion {
                if m.follow == Follow::Flow
                    && prev.is_some_and(|n| crate::dependency::shared(&n.motion, &m.motion))
                {
                    continue;
                }
                ensure!(
                    m.follow == Follow::Flow
                        && crate::evidence::track_budget(a.frames.len() as i64, 1024).is_ok()
                        && a.at(a.base).is_some()
                        && a.frames.iter().all(|h| crate::plane::valid(h.q))
                        && a.frames.windows(2).all(|x| x[0].f < x[1].f),
                    "运动约束无效"
                );
                a.mesh.as_ref().context("缺少局部形变")?.check(a)?
            } else {
                ensure!(m.follow != Follow::Flow, "需要分析运动")
            }
        }
        Ok(())
    }
}
// A mapping is sampled at the actual displayed source time, including flow
// interpolants. Shape, brush centre and clone texture all use this inverse.
struct Warp {
    h: H,
    inv: H,
    edge: Vec<V>,
    mesh: Option<bend::Map>,
    support: Vec<f32>,
    score: f32,
}
impl Warp {
    fn rect(q: Quad, score: f32) -> Self {
        let h = H::new(q);
        Self {
            h,
            inv: h.inverse(),
            mesh: None,
            support: Vec::new(),
            edge: Vec::new(),
            score,
        }
    }
    fn flat() -> Self {
        Self::rect(uvrect([0., 0., 1., 1.]), 1.)
    }
    fn view(a: &Plane, c: &Clip, t: i64) -> Option<Self> {
        let hit = a.sample(c, t)?;
        let mut r = Self::rect(hit.q, hit.score);
        if let Some(m) = a.mesh.as_ref().filter(|q| q.enabled) {
            let pose = bend::Pose::sample(m, a, c, t);
            if !hit.key {
                r.support = pose.support;
                // Temporal support only moderates dropouts. A sustained
                // occlusion should not inherit a confident distant pose.
                let f = c.local(t);
                let prev = m.at(f - 1);
                let next = m.at(f + 1);
                for (i, v) in r.support.iter_mut().enumerate() {
                    let at = |h: Option<&bend::Shape>| h.map_or(*v, |x| x.d[i][2] as f32 / 255.);
                    *v = 0.74 * *v + 0.13 * (at(prev) + at(next));
                }
            }
            r.mesh = Some(pose.skin)
        }
        Some(r)
    }
    fn layer(c: &Clip, t: i64, size: V) -> Option<Self> {
        if let Some(a) = &c.plane {
            return Self::view(a, c, t);
        }
        if !c.applies(t) {
            return None;
        }
        if let Some(r) = &c.rig {
            let h = r.sample(c, t)?;
            let mut q = uvrect(h.rect);
            // Use the fitted similarity for rigid rigs. Dynamic mattes may expand
            // their crop independently of the silhouette, so use its measured box.
            if h.soft.is_some() {
                if let Some(subject) = h.subject {
                    q = uvrect(subject.map(f64::from));
                }
            } else if let Some(shape) = r.shapes.iter().find(|s| s.id == h.key) {
                let ratio = size[0] / size[1];
                let (sn, cs) = h.angle.to_radians().sin_cos();
                q = uvrect(shape.rect).map(|[x, y]| {
                    let dx = x - (shape.rect[0] + shape.rect[2] * 0.5) as f32;
                    let dy = y - (shape.rect[1] + shape.rect[3] * 0.5) as f32;
                    add(
                        h.center,
                        mul(
                            [dx * cs - dy * sn / ratio, dx * sn * ratio + dy * cs],
                            h.scale,
                        ),
                    )
                });
            }
            return Some(Self::rect(q, h.score));
        }
        if c.kind == "cutout" {
            Some(Self::rect(uvrect(c.base_region(t)), 1.))
        } else {
            Some(Self::flat())
        }
    }
    #[inline]
    fn at(&self, p: V) -> V {
        bend::project(self.h, self.mesh.as_ref().map_or(p, |m| m.at(p)))
    }
    #[inline]
    fn from(&self, p: V) -> Option<V> {
        let uv = bend::uv(self.inv, p);
        if let Some(m) = &self.mesh {
            if let Some(v) = m.inverse(uv, &mut 0) {
                return Some(v);
            }
            // Extrapolate just beyond a border for handles and brush radii.
            let mut u = uv;
            for _ in 0..6 {
                u = add(u, sub(uv, m.at(u)))
            }
            return (length(sub(m.at(u), uv)) < 0.002).then_some(u);
        }
        Some(uv)
    }
    fn point(&self, i: usize, p: V) -> V {
        add(self.at(p), self.edge.get(i).copied().unwrap_or(ZERO))
    }
    fn local_point(&self, i: usize, p: V) -> V {
        self.unwarp(sub(p, self.edge.get(i).copied().unwrap_or(ZERO)))
    }
    #[inline]
    fn evidence(&self, p: V) -> f32 {
        if self.support.is_empty() {
            return 1.;
        }
        let bend::Basis(idx, b) = self
            .mesh
            .as_ref()
            .unwrap()
            .grid
            .basis(p.map(|q| q.clamp(0., 1.)));
        let z = (0..3).map(|i| self.support[idx[i]] * b[i]).sum::<f32>();
        let s = ((z - 0.045) / 0.245).clamp(0., 1.);
        s * s * (3. - 2. * s)
    }
    fn unwarp(&self, p: V) -> V {
        self.from(p).unwrap_or_else(|| bend::uv(self.inv, p))
    }
}
impl Mark {
    fn warp(&self, c: &Clip, t: i64) -> Option<Warp> {
        let mut w = match self.follow {
            Follow::Fixed => Some(Warp::flat()),
            Follow::Layer => Warp::layer(c, t, self.size),
            Follow::Flow => Warp::view(self.motion.as_ref()?, c, t),
        }?;
        track::conform(c, t, self, &mut w);
        Some(w)
    }
    fn visible(&self, c: &Clip, t: i64) -> Option<Warp> {
        (!self.hidden && (self.lo..self.hi).contains(&c.local(t))).then(|| self.warp(c, t))?
    }
    fn at(&self, f: f64) -> Vec<Knot> {
        let mut body = self.nodes.clone();
        if self.keys.is_empty() {
            return body;
        }
        let mut nearest = BTreeMap::new();
        for k in &self.keys {
            let (a, b, s) = nearest
                .entry(k.node)
                .or_insert_with(|| (None::<Key>, None::<Key>, Vec::<Key>::new()));
            if k.reach == 0 {
                if (k.f as f64 - f).abs() < 1. {
                    s.push(*k)
                }
            } else if k.f as f64 <= f {
                if a.is_none_or(|v| v.f < k.f) {
                    *a = Some(*k)
                }
            } else if b.is_none_or(|v| v.f > k.f) {
                *b = Some(*k)
            }
        }
        for (i, (a, b, s)) in nearest {
            let ease = |v: f64| {
                let v = v.clamp(0., 1.);
                (v * v * (3. - 2. * v)) as f32
            };
            let val = |k: Option<Key>, side: i64, j: usize| {
                let Some(k) = k else { return ZERO };
                let other = if side < 0 { a } else { b }.map_or(1_000_001, |v| (k.f - v.f).abs());
                let base = if (self.base - k.f) * side > 0 {
                    (self.base - k.f).abs()
                } else {
                    1_000_001
                };
                let range = (k.reach + 1).min(other).min(base);
                mul(k.delta[j], ease(1. - (f - k.f as f64).abs() / range as f64))
            };
            for j in 0..3 {
                let d = add(val(a, 1, j), val(b, -1, j));
                let mut delta = d;
                for q in &s {
                    delta = add(
                        delta,
                        mul(sub(q.delta[j], d), (1. - (q.f as f64 - f).abs()) as f32),
                    )
                }
                if self.mode.paint() {
                    for point in &mut body {
                        point[j] = add(point[j], delta)
                    }
                } else {
                    body[i][j] = add(body[i][j], delta)
                }
            }
        }
        body
    }
    fn display(&self, c: &Clip, t: i64, w: &Warp) -> Vec<Knot> {
        self.at(time(c, t))
            .into_iter()
            .enumerate()
            .map(|(i, k)| k.map(|v| w.point(i, v)))
            .collect()
    }
    fn span(&self, c: &Clip) -> [i64; 2] {
        let (l, h) = c.interval(self.lo as f64 - 0.5, self.hi as f64 - 0.5);
        [l, h]
    }
}
pub fn summary(c: &Clip) -> Value {
    let Some(stack) = &c.touch else {
        return Value::Null;
    };
    json!({"empty":stack.empty,"isolate":stack.isolate,"clipAlpha":stack.clips(),"marks":stack.marks.iter().map(|m|{
 let span=m.span(c);json!({"id":m.id,"mode":m.mode,"hidden":m.hidden,"follow":m.follow,"pins":m.keys.len(),"start":span[0],"end":span[1],"at":c.timeline(m.base)})
 }).collect::<Vec<_>>()})
}
