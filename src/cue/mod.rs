//! Source observations are immutable. Edits only alter the destination curve.
//! Coordinates are fitted source pixels before the composite transform for a
//! patch, canvas pixels for standalone layers. Knot times are the clip clock.
use crate::{
    action::{Address, Effect},
    coords::{Placement, SourceUv},
    media::{Media, fit},
    model::*,
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;
mod stamp;
mod trace;
pub(crate) use stamp::{
    Motion, Occlusion, animate_bitmap, bounds, effect_key, erase, footprint, mark,
};
pub use trace::recover;
/// A captured cue is absent at this instant, including an authored early exit.
/// This is a compositor decision, not a test for other layers covering the cue.
pub fn occluded(c: &Clip, t: i64) -> bool {
    let Some(s) = c.cue.as_ref().and_then(|q| q.source.as_ref()) else {
        return false;
    };
    let f = c.local(t);
    // On an early exit the clip may still be active solely to erase the
    // original pixels. Never latch a non-transparent last frame in that tail.
    if c.cue
        .as_ref()
        .is_some_and(|q| q.stop_at_last && q.keys.last().is_some_and(|k| k.f < f))
    {
        return true;
    }
    if s.track.binary_search_by_key(&f, |e| e.f).is_ok() {
        return false;
    }
    if f > s.track[0].f && f < s.track.last().unwrap().f {
        return true;
    }
    !c.cue.as_ref().is_some_and(|q| {
        q.touched
            && q.keys.first().is_some_and(|k| k.f <= f)
            && q.keys.last().is_some_and(|k| k.f >= f)
    })
}
type Pt = [f64; 2];
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Pose {
    pub x: f64,
    pub y: f64,
    pub scale: f64,
    pub angle: f64,
    pub alpha: f64,
    pub show: f64,
}
impl Default for Pose {
    fn default() -> Self {
        Self {
            x: 0.,
            y: 0.,
            scale: 1.,
            angle: 0.,
            alpha: 1.,
            show: 1.,
        }
    }
}
impl Pose {
    fn vector(self) -> [f64; 6] {
        [
            self.x, self.y, self.scale, self.angle, self.alpha, self.show,
        ]
    }
    fn at(mut self, pivot: Pt) -> Self {
        let [x, y] = pivot;
        let (s, c) = self.angle.to_radians().sin_cos();
        self.x += x - self.scale * (x * c - y * s);
        self.y += y - self.scale * (x * s + y * c);
        self
    }
    fn valid(&self) -> bool {
        self.x.abs() < 1e6
            && self.y.abs() < 1e6
            && (0.01..=50.).contains(&self.scale)
            && self.angle.abs() <= 3600.
            && (0.0..=1.).contains(&self.alpha)
            && (0.0..=1.).contains(&self.show)
    }
    fn error(self, b: Self, r: f64) -> f64 {
        let d = self.angle.to_radians() - b.angle.to_radians();
        (self.x - b.x)
            .hypot(self.y - b.y)
            .hypot(r * (self.scale - b.scale))
            .hypot(r * d * b.scale)
            .max((self.alpha - b.alpha).abs() * 30.)
            .max((self.show - b.show).abs() * r.min(68.))
    }
}
#[derive(Default, Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    #[default]
    Auto,
    Linear,
    Hold,
    In,
    Out,
    Smooth,
    Custom,
}
#[derive(Default, Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Knot {
    pub f: i64,
    #[serde(flatten)]
    pub value: Pose,
    pub mode: Mode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timing: Option<[f64; 4]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub incoming: Option<Pt>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outgoing: Option<Pt>,
}
impl Knot {
    fn at(f: i64, value: Pose) -> Self {
        Self {
            f,
            value,
            ..Default::default()
        }
    }
    fn u(&self, x: f64) -> f64 {
        match self.mode {
            Mode::Hold => 0.,
            Mode::Linear | Mode::Auto => x,
            Mode::In => x * x,
            Mode::Out => x * (2. - x),
            Mode::Smooth => x * x * (3. - 2. * x),
            Mode::Custom => {
                let [x1, y1, x2, y2] = self.timing.unwrap_or([0.42, 0., 0.58, 1.]);
                let eval =
                    |a: f64, b: f64, t: f64| t * (3. * (1. - t) * ((1. - t) * a + t * b) + t * t);
                let (mut l, mut r) = (0., 1.);
                for _ in 0..18 {
                    let m = (l + r) * 0.5;
                    if eval(x1, x2, m) < x { l = m } else { r = m }
                }
                eval(y1, y2, (l + r) * 0.5)
            }
        }
    }
}
// A shape-preserving Hermite segment stops at real reversals. Using actual
// time intervals prevents a short overshoot leaking into the long hold.
fn tangent(a: &Knot, b: &Knot, c: &Knot, i: usize) -> f64 {
    let h = (b.f - a.f) as f64;
    let j = (c.f - b.f) as f64;
    let u = (b.value.vector()[i] - a.value.vector()[i]) / h;
    let v = (c.value.vector()[i] - b.value.vector()[i]) / j;
    if u * v <= 0. {
        0.
    } else {
        3. * (h + j) / ((h + 2. * j) / u + (2. * h + j) / v)
    }
}
fn sample(k: &[Knot], t: f64) -> Pose {
    if k.is_empty() {
        return Pose::default();
    }
    let j = k.partition_point(|b| (b.f as f64) < t);
    if j == 0 {
        return k[0].value;
    }
    if j == k.len() {
        return k[j - 1].value;
    }
    let a = &k[j - 1];
    let b = &k[j];
    if b.f as f64 == t {
        return b.value;
    }
    let h = (b.f - a.f) as f64;
    let u = a.u((t - a.f as f64) / h);
    let (l, r) = (a.value.vector(), b.value.vector());
    let [x, y, scale, angle, alpha, show] = std::array::from_fn(|i| {
        let v = r[i] - l[i];
        let auto = a.mode == Mode::Auto;
        let mut m = if auto && j > 1 {
            tangent(&k[j - 2], a, b, i) * h
        } else {
            v
        };
        let mut n = if auto && j + 1 < k.len() {
            tangent(a, b, &k[j + 1], i) * h
        } else {
            v
        };
        if i < 2 {
            if let Some(s) = a.outgoing {
                m = s[i] * 3.
            }
            if let Some(s) = b.incoming {
                n = -s[i] * 3.
            }
        }
        l[i] + u * (m + u * ((3. * v - 2. * m - n) + u * (m + n - 2. * v)))
    });
    Pose {
        x,
        y,
        scale: scale.clamp(0.01, 50.),
        angle,
        alpha: alpha.clamp(0., 1.),
        show: show.clamp(0., 1.),
    }
}
#[derive(Default, Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Reveal {
    #[default]
    Wipe,
    Reverse,
    Letters,
    Words,
    Lines,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Shape {
    pub kind: String,
    pub fill: String,
    pub stroke: String,
    pub radius: f64,
    pub border: f64,
    pub width: f64,
    pub height: f64,
}
impl Default for Shape {
    fn default() -> Self {
        Self {
            kind: "source".into(),
            fill: "#ffffff".into(),
            stroke: "#000000".into(),
            radius: 0.,
            border: 0.,
            width: 1.,
            height: 1.,
        }
    }
}
// The immutable reference is shared by undo, drafts and source-anchor edits.
// Deflate only once per extraction, never while sampling the playhead.
#[derive(Clone, Debug)]
pub struct Matte {
    pixels: Vec<u8>,
    packed: std::sync::OnceLock<String>,
}
impl Matte {
    pub(crate) fn new(pixels: Vec<u8>) -> Self {
        Self {
            pixels,
            packed: Default::default(),
        }
    }
}
impl PartialEq for Matte {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other) || self.pixels == other.pixels
    }
}
impl std::ops::Deref for Matte {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.pixels
    }
}
impl Serialize for Matte {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        if self.packed.get().is_none() {
            let data =
                crate::mcp::base64(&miniz_oxide::deflate::compress_to_vec_zlib(&self.pixels, 2))
                    .map_err(serde::ser::Error::custom)?;
            let _ = self.packed.set(data);
        }
        s.serialize_str(self.packed.get().unwrap())
    }
}
impl<'de> Deserialize<'de> for Matte {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        use serde::de::Error;
        use windows::Win32::Security::Cryptography::{CRYPT_STRING_BASE64, CryptStringToBinaryA};
        let b = String::deserialize(d)?;
        let mut z = vec![0; b.len()];
        let mut n = z.len() as u32;
        unsafe {
            CryptStringToBinaryA(
                b.as_bytes(),
                CRYPT_STRING_BASE64,
                Some(z.as_mut_ptr()),
                &mut n,
                None,
                None,
            )
            .map_err(D::Error::custom)?
        }
        z.truncate(n as usize);
        let data = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(&z, 12_000_000)
            .map_err(|_| D::Error::custom("无法解压原片图形"))?;
        Ok(Self {
            pixels: data,
            packed: b.into(),
        })
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Observation {
    pub f: i64,
    pub pose: Pose,
    pub quality: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lighting: Option<[f32; 4]>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub protected: Vec<u8>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Source {
    pub base: i64,
    pub w: u32,
    pub h: u32,
    pub image: Arc<Matte>,
    pub track: Vec<Observation>,
    pub reverse: bool,
    #[serde(default)]
    pub shutter: f64,
    #[serde(default)]
    pub stepped: bool,
    pub plate: [Option<i64>; 2],
    pub error: f64,
}
#[derive(Clone, Default, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Cue {
    pub keys: Vec<Knot>,
    pub pivot: Pt,
    pub reveal: Reveal,
    pub shutter: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<Arc<Source>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shape: Option<Shape>,
    pub group: String,
    pub touched: bool,
    pub stop_at_last: bool,
}
impl Cue {
    pub fn check(&self, c: &Clip) -> Result<()> {
        ensure!(
            c.kind != "audio"
                && c.kind != "adjustment"
                && self.keys.windows(2).all(|p| p[0].f < p[1].f)
                && self.pivot.iter().all(|x| x.abs() < 1e6)
                && (0.0..=1.).contains(&self.shutter),
            "动画时间或中心无效"
        );
        for k in &self.keys {
            ensure!(
                k.f.unsigned_abs() < 100000000
                    && k.value.valid()
                    && k.incoming
                        .iter()
                        .chain(&k.outgoing)
                        .flatten()
                        .all(|x| x.abs() < 1e6)
                    && k.timing.is_none_or(|[a, b, u, v]| (0.0..=1.).contains(&a)
                        && (0.0..=1.).contains(&u)
                        && b.abs() <= 3.
                        && v.abs() <= 3.),
                "动画控制点超出范围"
            )
        }
        if let Some(s) = &self.source {
            ensure!(
                c.kind == "patch"
                    && c.plane.is_none()
                    && s.w > 1
                    && s.h > 1
                    && s.w <= 4096
                    && s.h <= 4096
                    && (s.w * s.h) <= 3000000
                    && s.image.len() == (s.w * s.h * 4) as usize
                    && !s.track.is_empty()
                    && s.track.windows(2).all(|q| q[0].f < q[1].f)
                    && s.track
                        .iter()
                        .all(|v| v.pose.valid()
                            && (v.protected.is_empty() || v.protected.len() == 32)),
                "原片动效证据无效"
            );
        }
        if let Some(s) = &self.shape {
            ensure!(
                matches!(s.kind.as_str(), "source" | "rect" | "ellipse" | "line")
                    && [&s.fill, &s.stroke].iter().all(|v| v.len() == 7
                        && v.starts_with('#')
                        && v.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit))
                    && [s.width, s.height].iter().all(|v| (0.01..=8.).contains(v))
                    && (0.0..=4096.).contains(&s.radius)
                    && (0.0..=512.).contains(&s.border),
                "图形尺寸或颜色无效"
            )
        }
        Ok(())
    }
    pub fn sample(&self, t: f64) -> Pose {
        sample(&self.keys, t).at(self.pivot)
    }
    pub fn resize(&mut self, x: f64, y: f64) {
        let adapt = |k: &mut Knot| {
            k.value.x *= x;
            k.value.y *= y;
            for p in k.incoming.iter_mut().chain(&mut k.outgoing) {
                p[0] *= x;
                p[1] *= y
            }
        };
        for k in &mut self.keys {
            adapt(k)
        }
        self.pivot[0] *= x;
        self.pivot[1] *= y;
        if let Some(sh) = &mut self.shape {
            sh.radius *= x;
            sh.border *= x;
        }
        if let Some(s) = &mut self.source {
            for k in &mut Arc::make_mut(s).track {
                k.pose.x *= x;
                k.pose.y *= y
            }
        }
    }
    pub fn memory(
        &self,
        refs: &mut std::collections::HashSet<*const Source>,
        images: &mut std::collections::HashSet<*const Matte>,
    ) -> usize {
        self.keys.capacity() * size_of::<Knot>()
            + self
                .source
                .as_ref()
                .filter(|s| refs.insert(Arc::as_ptr(s)))
                .map_or(0, |s| {
                    s.track.capacity() * size_of::<Observation>()
                        + if images.insert(Arc::as_ptr(&s.image)) {
                            s.image.len() + s.image.packed.get().map_or(0, String::len)
                        } else {
                            0
                        }
                })
    }
}
impl Clip {
    pub fn cue_at(&self, t: i64) -> Pose {
        self.cue
            .as_ref()
            .map_or_else(Pose::default, |s| s.sample(self.position(t)))
    }
    pub fn captured(&self) -> bool {
        self.cue.as_ref().is_some_and(|s| s.source.is_some())
    }
}
#[derive(Default, Clone, Debug, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Change {
    /// Geometric text detection without a transcript. Capture as editable
    /// artwork, retaining stroke alpha separately from the photographed bed.
    #[serde(skip)]
    pub(crate) lettering: bool,
    pub mode: String,
    pub from: Option<String>,
    pub at: Option<i64>,
    pub start: Option<i64>,
    pub end: Option<i64>,
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub angle: Option<f64>,
    pub scale: Option<f64>,
    pub alpha: Option<f64>,
    pub show: Option<f64>,
    pub ease: Option<Mode>,
    pub incoming: Option<Pt>,
    pub outgoing: Option<Pt>,
    pub pivot: Option<Pt>,
    pub delta: Option<Pt>,
    pub auto: bool,
    pub timing: Option<[f64; 4]>,
    pub reveal: Option<Reveal>,
    pub shutter: Option<f64>,
    pub shape: Option<Shape>,
    pub frames: Option<i64>,
    pub link: bool,
    pub rect: Option<[f64; 4]>,
    pub text: Option<String>,
    pub original: Option<String>,
    pub param: Option<String>,
}
fn center(p: &Project, c: &Clip) -> Result<Pt> {
    if c.kind == "patch" {
        let (w, h) = fit(p, p.asset(&p.clip(&c.parent)?.asset)?);
        let [x, y, a, b] = c.rect;
        Ok([
            (x + 0.5 * a) * w as f64 + c.x,
            (y + 0.5 * b) * h as f64 + c.y,
        ])
    } else {
        Ok([c.x, c.y])
    }
}
fn slot(keys: &mut Vec<Knot>, f: i64) -> &mut Knot {
    let j = keys.partition_point(|q| q.f < f);
    if j == keys.len() || keys[j].f != f {
        let v = sample(keys, f as f64);
        keys.insert(j, Knot::at(f, v))
    }
    &mut keys[j]
}
// An extracted animation has two owners. Source motion is measured on the
// destination. Only residual user edits, easing and hold timing are portable.
impl Cue {
    fn measured(&self) -> Vec<Knot> {
        let Some(s) = self.source.as_ref() else {
            return vec![];
        };
        if s.track.len() < 2 {
            return s.track.iter().map(|q| Knot::at(q.f, q.pose)).collect();
        }
        trace::knots(&s.track, (s.w as f64).hypot(s.h as f64) * 0.5).0
    }
    pub(crate) fn authored(&self) -> Vec<Knot> {
        if self.source.is_none() {
            return self.keys.clone();
        }
        if !self.touched {
            return vec![];
        }
        let measured = self.measured();
        let mut keys = self.keys.clone();
        let mut changed = false;
        for k in &mut keys {
            let a = sample(&measured, k.f as f64);
            let v = &mut k.value;
            v.x -= a.x;
            v.y -= a.y;
            v.angle -= a.angle;
            v.scale /= a.scale.max(0.01);
            v.alpha -= a.alpha;
            v.show -= a.show;
            changed |= v.x.hypot(v.y) > 0.08
                || v.angle.abs() > 0.05
                || (v.scale - 1.).abs() > 0.002
                || v.alpha.abs() > 0.008
                || v.show.abs() > 0.008
                || k.incoming.is_some()
                || k.outgoing.is_some()
                || k.mode != Mode::Auto;
        }
        if !changed {
            keys.clear()
        }
        keys
    }
    pub(crate) fn on_new_measurement(&mut self) {
        let raw = self.measured();
        if self.keys.is_empty() {
            self.keys = raw;
            return;
        }
        let mut edits = std::mem::take(&mut self.keys);
        // Retain all sharp turns in the new camera path, including frames
        // at which the original design had no key.
        let mut added = vec![];
        for k in &raw {
            let i = edits.partition_point(|e| e.f < k.f);
            if edits.get(i).is_some_and(|e| e.f == k.f) {
                continue;
            }
            let l = &edits[i.saturating_sub(1)];
            let r = &edits[i.min(edits.len() - 1)];
            let t = ((k.f - l.f) as f64 / (r.f - l.f).max(1) as f64).clamp(0., 1.);
            let q = l.value.vector();
            let z = r.value.vector();
            let [x, y, scale, angle, alpha, show] =
                std::array::from_fn(|j| q[j] + (z[j] - q[j]) * t);
            added.push(Knot::at(
                k.f,
                Pose {
                    x,
                    y,
                    scale,
                    angle,
                    alpha,
                    show,
                },
            ));
        }
        edits.append(&mut added);
        edits.sort_by_key(|k| k.f);
        for k in &mut edits {
            let a = sample(&raw, k.f as f64);
            let v = &mut k.value;
            v.x += a.x;
            v.y += a.y;
            v.angle += a.angle;
            v.scale = (v.scale * a.scale).clamp(0.01, 50.);
            v.alpha = (v.alpha + a.alpha).clamp(0., 1.);
            v.show = (v.show + a.show).clamp(0., 1.);
        }
        self.keys = edits;
    }
}

pub(crate) fn dwell(q: &Cue) -> Option<[i64; 2]> {
    // A user's extra stop or pin inside a hold must not turn it into two
    // unrelated holds. Compare every pose to the start, not just its predecessor.
    let mut best = None;
    let mut longest = 0;
    let mut i = 0;
    for j in 1..q.keys.len() {
        let a = &q.keys[i];
        let b = &q.keys[j];
        if a.value.alpha <= 0.45
            || a.value.show <= 0.7
            || a.value.error(b.value, 90.) >= 1.6
            || q.keys[j - 1].outgoing.is_some()
            || b.incoming.is_some()
            || q.keys[j - 1].mode == Mode::Hold && b.f - q.keys[j - 1].f > 1
        {
            i = j;
        } else if b.f - a.f > longest {
            longest = b.f - a.f;
            best = Some([a.f, b.f])
        }
    }
    best
}
// Keep the original entry/exit intervals exact. Rounding from the two fixed
// ends avoids drift or duplicate times after successive duration changes.
fn stretch_hold(keys: &mut [Knot], [a, b]: [i64; 2], frames: i64) -> Result<()> {
    let start = keys.partition_point(|v| v.f <= a);
    let end = keys.partition_point(|v| v.f < b);
    let interior = (end - start) as i64;
    ensure!(
        frames > interior,
        "保留停留段中的手调点至少需要 {} 帧",
        interior + 1
    );
    let mut last = a;
    for i in start..end {
        let k = &mut keys[i];
        let offset = ((k.f - a) * frames + (b - a) / 2) / (b - a);
        k.f = (a + offset).clamp(last + 1, a + frames - (end - i) as i64);
        last = k.f;
    }
    for k in &mut keys[end..] {
        k.f += frames - (b - a)
    }
    Ok(())
}
// Correct extraction errors in source space. Smoothly decay into the two
// nearest user anchors. The authored motion stays independent once edited.
fn pin(q: &mut Cue, f: i64, op: &Change, local: Option<Pt>) -> Result<()> {
    let src = Arc::make_mut(q.source.as_mut().context("请先从原片提取动效")?);
    let i = src
        .track
        .binary_search_by_key(&f, |o| o.f)
        .map_err(|_| anyhow::anyhow!("此帧没有可校准的原片观测"))?;
    let mut left = i;
    while left > 0 && f - src.track[left].f < 12 {
        if src.track[left].f - src.track[left - 1].f > 1 {
            break;
        }
        left -= 1;
        if src.track[left].pinned || src.track[left].f == src.base {
            break;
        }
    }
    let mut right = i;
    while right + 1 < src.track.len() && src.track[right].f - f < 12 {
        if src.track[right + 1].f - src.track[right].f > 1 {
            break;
        }
        right += 1;
        if src.track[right].pinned || src.track[right].f == src.base {
            break;
        }
    }
    let a = src.track[i].pose;
    let [dx, dy] = local.unwrap_or_default();
    let (lf, rf) = (src.track[left].f, src.track[right].f);
    for b in &mut src.track[left..=right] {
        let u = if b.f == f {
            1.
        } else if b.f < f {
            (b.f - lf) as f64 / (f - lf) as f64
        } else {
            (rf - b.f) as f64 / (rf - f) as f64
        };
        let w = u * u * (3. - 2. * u);
        b.pose.x += (op.x.unwrap_or(a.x) - a.x + dx) * w;
        b.pose.y += (op.y.unwrap_or(a.y) - a.y + dy) * w;
        b.pose.angle += (op.angle.unwrap_or(a.angle) - a.angle) * w;
        b.pose.scale *= mix(1., op.scale.unwrap_or(a.scale) / a.scale, w);
        b.pose.alpha = (b.pose.alpha + (op.alpha.unwrap_or(a.alpha) - a.alpha) * w).clamp(0., 1.);
        if b.f == f {
            b.pinned = true;
            b.quality = 1.;
            if op.auto {
                b.protected.clear()
            }
        }
    }
    let (keys, err) = trace::knots(&src.track, (src.w as f64).hypot(src.h as f64) * 0.5);
    src.error = err;
    if !q.touched && q.group.is_empty() {
        q.keys = keys
    }
    Ok(())
}
fn adjust(c: &mut Clip, t: i64, op: &Change, local: Option<Pt>) -> Result<()> {
    ensure!(
        c.kind != "audio" && c.kind != "adjustment",
        "请选中文字、图形或画面层"
    );
    let f = c.local(t);
    let dest = c.local(op.at.unwrap_or(t));
    let q = Arc::make_mut(c.cue.get_or_insert_with(Default::default));
    match op.mode.as_str() {
        "pin" => {
            pin(q, f, op, local)?;
            return c.cue.as_ref().unwrap().check(c);
        }
        "clear" => {
            if let Some(s) = &q.source {
                q.keys = trace::knots(&s.track, (s.w as f64).hypot(s.h as f64) * 0.5).0;
                q.pivot = [0.; 2];
                q.stop_at_last = false;
                q.group.clear();
                q.shutter = s.shutter;
                q.reveal = if s.stepped {
                    Reveal::Letters
                } else if s.reverse {
                    Reveal::Reverse
                } else {
                    Reveal::Wipe
                };
                q.touched = q.shape.as_ref().is_some_and(|s| s.kind != "source");
            } else {
                c.cue = None;
            }
            return Ok(());
        }
        "unlink" => q.group.clear(),
        "drop" => {
            ensure!(q.keys.iter().any(|v| v.f == f), "此帧没有路径点");
            q.keys.retain(|v| v.f != f)
        }
        "time" => {
            ensure!(c.warp.is_none(), "变速片段请在目标帧设置新点");
            let i = q
                .keys
                .iter()
                .position(|v| v.f == f)
                .context("请选择已有路径点")?;
            ensure!(
                dest >= c.offset
                    && dest < c.offset + c.len
                    && (i == 0 || q.keys[i - 1].f < dest)
                    && (i + 1 == q.keys.len() || q.keys[i + 1].f > dest),
                "请将时间点放在相邻路径点之间"
            );
            q.keys[i].f = dest
        }
        "hold" => {
            ensure!(c.warp.is_none(), "请先解除变速再修改停留");
            let [a, b] = dwell(q).context("先设置两个位置相同的停稳点")?;
            let keep = op.frames.context("缺少停留帧数")?;
            ensure!((1..=2000000).contains(&keep), "停留长度无效");
            let change = keep - (b - a);
            ensure!(
                b + change < c.offset + c.len
                    || q.source.is_some()
                    || c.parent.is_empty()
                        && matches!(c.kind.as_str(), "text" | "caption" | "image"),
                "停留超出当前片段，请先延长片段"
            );
            stretch_hold(&mut q.keys, [a, b], keep)?;
            if let Some(src) = &q.source {
                q.stop_at_last = true;
                // Even after an early exit, keep the old print erased for
                // its entire visible lifetime. A trim must stay a trim.
                let last = src.track.last().unwrap().f;
                let raw_end = last.max(q.keys.last().unwrap().f) + 1 - c.offset;
                c.len = if change > 0 {
                    c.len.max(raw_end)
                } else {
                    c.len.min(raw_end).max((c.len + change).max(1))
                };
            } else if c.parent.is_empty() && matches!(c.kind.as_str(), "text" | "image" | "caption")
            {
                c.len += change
            } else {
                ensure!(
                    q.keys.last().unwrap().f < c.offset + c.len,
                    "退场超出片段，请先拉长片段"
                )
            }
        }
        "key" | "options" | "" => {
            if op.mode != "options" {
                let k = slot(&mut q.keys, f);
                macro_rules! set {($($n:ident),*)=>{$(if let Some(x)=op.$n{k.value.$n=x})*}}
                set!(x, y, angle, scale, show, alpha);
                if let Some([dx, dy]) = local {
                    k.value.x += dx;
                    k.value.y += dy
                }
                if let Some(e) = op.ease {
                    k.mode = e
                }
                if let Some(z) = op.timing {
                    k.mode = Mode::Custom;
                    k.timing = Some(z)
                }
                if op.auto {
                    k.incoming = None;
                    k.outgoing = None
                }
                if op.incoming.is_some() {
                    k.incoming = op.incoming
                }
                if op.outgoing.is_some() {
                    k.outgoing = op.outgoing
                }
            }
            if let Some(z) = op.pivot {
                q.pivot = z
            }
            if let Some(z) = op.reveal {
                ensure!(
                    matches!(c.kind.as_str(), "text" | "caption" | "patch"),
                    "显现仅支持文字或提取后的图形"
                );
                if matches!(z, Reveal::Letters | Reveal::Words | Reveal::Lines) {
                    ensure!(!c.text.is_empty(), "按字词显现需要文字");
                    c.typeset.get_or_insert_with(Default::default);
                }
                q.reveal = z
            }
            if let Some(z) = op.shutter {
                q.shutter = z
            }
            if let Some(z) = &op.shape {
                ensure!(
                    q.source.is_some()
                        && c.slot
                            .as_ref()
                            .is_some_and(|s| s.role == "mark" && s.replacement.is_empty()),
                    "请选择已提取且未换图的原图形"
                );
                q.shape = Some(z.clone())
            }
        }
        _ => bail!("未知动效操作"),
    }
    q.touched = true;
    c.cue.as_ref().unwrap().check(c)
}
impl Change {
    pub fn apply(&self, p: &mut Project, id: &str, t: i64) -> Result<Effect> {
        if self.mode == "trace" {
            let before = Address::of(p, p.clip(id)?);
            let target = recover(p, id, t, self, &mut Media::default(), |_, _| Ok(()))?;
            if target != id {
                return Ok(Effect::created(p, "animate", target));
            }
            let c = p.clip(&target)?;
            let mut out = Effect::new("animate", target);
            out.before.push(before);
            out.after.push(Address::of(p, c));
            out.fields.push("cue".into());
            return Ok(out);
        }
        let c = p.clip(id)?;
        ensure!(
            c.active(t) || matches!(self.mode.as_str(), "clear" | "unlink" | "copy" | "hold"),
            "播放头不在目标片段内"
        );
        let group = c.cue.as_ref().map(|q| q.group.clone()).unwrap_or_default();
        let mut work = vec![];
        let mut out = Effect::new("animate", id.into());
        let copy = self.mode == "copy";
        if copy {
            let src = p.clip(self.from.as_deref().context("请选择要复制动效的图层")?)?;
            ensure!(src.id != id, "请选择另一个图层");
            let mut q = src.cue.as_deref().context("来源没有动效路径")?.clone();
            let mut d = c.clone();
            let old = d.cue.as_deref();
            q.source = old.and_then(|e| e.source.clone());
            q.shape = old.and_then(|e| e.shape.clone());
            q.touched = true;
            if self.link {
                ensure!(
                    c.parent == src.parent
                        && c.warp.is_none()
                        && src.warp.is_none()
                        && c.tilt == src.tilt
                        && c.plane.is_none()
                        && src.plane.is_none(),
                    "联动需要同一坐标系和时间方向"
                );
                let a = center(p, src)?;
                let b = center(p, c)?;
                let (si, co) = c.tilt.to_radians().sin_cos();
                q.pivot[0] += (a[0] - b[0]) * co + (a[1] - b[1]) * si;
                q.pivot[1] += (a[1] - b[1]) * co - (a[0] - b[0]) * si;
                for k in &mut q.keys {
                    k.f += src.start - src.offset - c.start + c.offset
                }
                if q.group.is_empty() {
                    q.group = uid();
                    let mut source = src.clone();
                    Arc::make_mut(source.cue.as_mut().unwrap()).group = q.group.clone();
                    work.push(source)
                }
            } else {
                q.group.clear();
                let shift = c.offset - src.offset;
                for k in &mut q.keys {
                    k.f += shift
                }
                if let Some([a, b]) = dwell(&q) {
                    let d = c.len - src.len;
                    if d != 0 && src.warp.is_none() && c.warp.is_none() {
                        let span = (b - a) + d;
                        ensure!(
                            span > 0,
                            "保留完整进出场需至少 {} 帧，请先延长目标片段",
                            src.len - (b - a) + 1
                        );
                        stretch_hold(&mut q.keys, [a, b], span)?;
                    }
                }
            }
            d.cue = Some(Arc::new(q));
            work.push(d)
        } else {
            let delta = self
                .delta
                .map(|v| -> Result<Pt> {
                    let pt = crate::coords::translated(p, c, t, crate::coords::CanvasPx(v))?;
                    Ok([pt[0] - c.val("x", t), pt[1] - c.val("y", t)])
                })
                .transpose()?;
            for target in &p.clips {
                let shared = !group.is_empty()
                    && target.cue.as_ref().is_some_and(|q| q.group == group)
                    && (!matches!(self.mode.as_str(), "clear" | "unlink" | "options" | "pin")
                        || self.pivot.is_some());
                if target.id != id && !shared {
                    continue;
                }
                let mut part = target.clone();
                if target.id != id
                    && let Some([x, y]) = self.pivot
                    && let (Some(a), Some(b)) = (&c.cue, &target.cue)
                {
                    let op = Change {
                        mode: "options".into(),
                        pivot: Some([x + b.pivot[0] - a.pivot[0], y + b.pivot[1] - a.pivot[1]]),
                        ..Default::default()
                    };
                    adjust(&mut part, t, &op, None)?
                } else {
                    adjust(&mut part, t, self, delta)?;
                }
                work.push(part)
            }
        }
        for item in &work {
            if item.captured() && item.end() > p.clip(&item.id)?.end() {
                ensure!(
                    item.end() <= p.clip(&item.parent)?.end(),
                    "退场超出原片时长，请缩短停留"
                );
            }
            p.check_clip(item)?;
            out.before.push(Address::of(p, p.clip(&item.id)?));
            out.after.push(Address::of(p, item))
        }
        for item in work {
            let i = p.clips.iter().position(|c| c.id == item.id).unwrap();
            p.clips[i] = item
        }
        out.fields.push("cue".into());
        Ok(out)
    }
}

pub fn brief(c: &Clip) -> Value {
    let Some(q) = &c.cue else { return Value::Null };
    let time = |f: i64| c.timeline(f);
    let measured = q.source.as_ref().map(|a| {
        let mut review = vec![];
        let mut last = None;
        for k in &a.track {
            let gap = last.is_some_and(|f| k.f>f+1);
            let weak = !k.pinned && k.pose.alpha>0.01 && (k.quality<0.72 || !k.protected.is_empty());
            if gap || weak {
                let endpoints=if gap {(last.unwrap() as f64+0.5,k.f as f64-0.5)}else{(k.f as f64-0.5,k.f as f64+0.5)};
                for [l,r] in c.visits(endpoints.0,endpoints.1){
                    if l<r && review.last().is_none_or(|prev:&i64|l.abs_diff(*prev)>=5){review.push(l)}
                }
            }
            last=Some(k.f)
        }
        review.sort_unstable();
        let checks=review.len();
        review.dedup();
        if review.len()>180 {review=review.iter().step_by(review.len().div_ceil(180)).copied().collect()}
        let (start,end)=c.interval(a.track[0].f as f64-0.5,a.track.last().unwrap().f as f64+0.5);
        let reference=time(a.base);
        json!({
            "start":start, "end":end, "reference":c.handle(reference), "clipped": !c.active(reference) || c.local(reference)!=a.base,
            "samples":a.track.len(),"issues":checks,"review":review,"curveResidual":a.error,
            "plateCandidates":a.plate.iter().flatten().count()
        })
    });
    let mut ticks = q
        .keys
        .iter()
        .filter_map(|k| {
            let t = time(k.f);
            (c.active(t) && c.local(t) == k.f).then_some(t)
        })
        .collect::<Vec<_>>();
    ticks.sort_unstable();
    if ticks.len() > 1200 {
        let last = ticks.last().copied();
        ticks = ticks
            .iter()
            .step_by(ticks.len().div_ceil(1200))
            .copied()
            .collect();
        if ticks.last().copied() != last {
            ticks.extend(last)
        }
    }
    json!({
        "count":q.keys.len(),"ticks":ticks,"hold":dwell(q).map(|[a,b]|b-a),
        "group":q.group,"reveal":q.reveal,"shutter":q.shutter,"shape":q.shape,"capture":measured
    })
}
// A common movement is a suggestion, not a hierarchy inferred from
// equal text. Transfer the candidate origin through the other element's
// pivot before measuring the error, so a zoom with unequal centres fits.
fn related<'a>(p: &'a Project, c: &Clip) -> Option<&'a str> {
    let q = c.cue.as_ref()?;
    if !c.captured() || q.touched || !q.group.is_empty() || c.warp.is_some() || q.keys.len() < 2 {
        return None;
    }
    let a = center(p, c).ok()?;
    let mut best = None;
    let mut least = 2.4;
    for d in &p.clips {
        if d.id == c.id
            || d.parent != c.parent
            || c.tilt != d.tilt
            || d.warp.is_some()
            || !d.captured()
            || d.hidden
        {
            continue;
        }
        let lo = d.start.max(c.start);
        let hi = d.end().min(c.end());
        if hi - lo < 5 || (hi - lo) * 10 < (d.end().max(c.end()) - c.start.min(d.start)) * 9 {
            continue;
        }
        let Some(r) = d.cue.as_ref().filter(|r| !r.touched && r.keys.len() >= 2) else {
            continue;
        };
        let Ok(b) = center(p, d) else { continue };
        let (sn, cs) = c.tilt.to_radians().sin_cos();
        let pivot = [
            r.pivot[0] + (b[0] - a[0]) * cs + (b[1] - a[1]) * sn,
            r.pivot[1] + (b[1] - a[1]) * cs - (b[0] - a[0]) * sn,
        ];
        let mut errors = vec![];
        let mut moving = 0;
        let mut times = (lo..hi)
            .step_by(((hi - lo) / 20).max(1) as usize)
            .collect::<Vec<_>>();
        times.extend(
            q.keys
                .iter()
                .map(|k| c.timeline(k.f))
                .filter(|t| *t >= lo && *t < hi),
        );
        times.sort_unstable();
        times.dedup();
        for t in times {
            let u = q.sample(c.position(t));
            let v = sample(&r.keys, d.position(t)).at(pivot);
            if u.alpha.max(v.alpha) < 0.15 {
                continue;
            }
            let error = u.error(v, 65.);
            if error > 7. {
                errors.clear();
                break;
            }
            if u.x.hypot(u.y) > 2.5 || (u.scale - 1.).abs() > 0.03 || u.angle.abs() > 2.5 {
                moving += 1
            }
            errors.push(error);
        }
        if errors.len() < 5 || moving < 3 {
            continue;
        }
        errors.sort_by(f64::total_cmp);
        let cost = errors[errors.len() * 9 / 10];
        if cost < least {
            least = cost;
            best = Some(d.id.as_str())
        }
    }
    best
}
// Evaluate guide positions in the source's own axes, including the
// parent transformation at each key, not just at the current playhead.
pub fn info(p: &Project, c: &Clip, t: i64) -> Result<Value> {
    let empty = Cue::default();
    let q = c.cue.as_deref().unwrap_or(&empty);
    let f = c.local(t);
    let z = sample(&q.keys, c.position(t));
    let pt = |t: i64, offset: Pt| -> Result<Pt> {
        let t = t.clamp(c.start, c.end() - 1);
        let x = c.base_val("x", t) + offset[0];
        let y = c.base_val("y", t) + offset[1];
        if c.kind == "cutout" {
            let size = fit(p, p.asset(&c.asset)?);
            let (cx, cy) = crate::coords::subject_center(size, c, t);
            return Ok([x + cx - c.val("x", t), y + cy - c.val("y", t)]);
        }
        if c.kind != "patch" {
            return Ok([x, y]);
        }
        let parent = p.clip(&c.parent)?;
        let (w, h) = fit(p, p.asset(&parent.asset)?);
        let hit = c.word_pose(t);
        let d = c.slot.as_ref().and_then(|s| s.dock);
        let [w, h] = d.map_or([w, h], |v| v.size);
        let [cx, cy] = hit.center(w, h);
        let (s, u) = hit.tilt.to_radians().sin_cos();
        let (x, y) = (
            cx + hit.zoom * (x * u - y * s),
            cy + hit.zoom * (y * u + x * s),
        );
        if let Some(d) = d {
            return Ok([x * d.zoom + d.x, y * d.zoom + d.y]);
        }
        Ok(
            Placement::displayed(p, parent, t.clamp(parent.start, parent.end() - 1))?
                .canvas(SourceUv([x / w as f64, y / h as f64]))
                .0,
        )
    };
    let time = |f: i64| c.timeline(f);
    let mut route = vec![];
    let mut controls = vec![];
    for k in &q.keys {
        let at = time(k.f);
        let a = k.value.at(q.pivot);
        if !c.active(at) || c.local(at) != k.f {
            continue;
        }
        let base = pt(at, [a.x, a.y])?;
        let translate = |h: Option<Pt>| -> Result<Option<Pt>> {
            h.map(|[x, y]| pt(at, [a.x + x, a.y + y])).transpose()
        };
        controls.push(json!({"t":at,"pos":base,"k":k,"left":translate(k.incoming)?,"right":translate(k.outgoing)?}));
    }
    let step = (c.len / 210).max(1);
    let mut times = (c.start..c.end())
        .step_by(step as usize)
        .chain(q.keys.iter().map(|k| time(k.f)).filter(|&f| c.active(f)))
        .collect::<Vec<_>>();
    times.sort_unstable();
    times.dedup();
    for at in times {
        let v = q.sample(c.position(at));
        route.push((at, pt(at, [v.x, v.y])?))
    }
    let a = z.at(q.pivot);
    let pos = pt(t, [a.x, a.y])?;
    let pivot = pt(t, [z.x + q.pivot[0], z.y + q.pivot[1]])?;
    let x = pt(t, [a.x + 1., a.y])?;
    let y = pt(t, [a.x, a.y + 1.])?;
    let observed = q.source.as_ref().and_then(|s| {
        let hit = s
            .track
            .get(s.track.binary_search_by_key(&f, |o| o.f).ok()?)?;
        let mut v = hit.pose;
        v.x -= c.base_val("x", t);
        v.y -= c.base_val("y", t);
        let (w, h) = fit(p, p.asset(&p.clip(&c.parent).ok()?.asset).ok()?);
        let (sn, cs) = v.angle.to_radians().sin_cos();
        let corners = [[-0.5, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]].map(|[u, r]| {
            let a = u * c.rect[2] * w as f64 * v.scale;
            let b = r * c.rect[3] * h as f64 * v.scale;
            pt(t, [v.x + a * cs - b * sn, v.y + a * sn + b * cs]).unwrap_or(pos)
        });
        Some(json!({
            "corners":corners, "pos":pt(t, [v.x,v.y]).ok()?, "pose":hit.pose,
            "pinned":hit.pinned, "guard":!hit.protected.is_empty(), "quality":hit.quality
        }))
    });
    let mode = q
        .keys
        .iter()
        .rev()
        .find(|k| k.f <= f)
        .map(|k| k.mode)
        .unwrap_or_default();
    Ok(
        json!({"summary":brief(c),"pose":z,"at":t,"mode":mode,"related":related(p,c),"observed":observed,"controls":controls,"route":route,"pos":pos,"pivot":pivot,"origin":q.pivot,"axes":[x[0]-pos[0],x[1]-pos[1],y[0]-pos[0],y[1]-pos[1]]}),
    )
}
