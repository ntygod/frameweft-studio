//! Non-destructive separation of an animated foreground and its background.
//! The plate is anchored in the source, before grading, user animation and
//! other visual edits. Only a cropped chart and camera parameters are stored.
use crate::{
    camera::{self, ID, View},
    flow::Pyramid,
    homography::H,
    media::{Media, fit},
    model::*,
    vision::pixels,
};
use anyhow::{Context, Result, ensure};
use image::{GrayImage, ImageEncoder, Rgba, RgbaImage};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    sync::{Arc, Mutex},
    time::Instant,
};
use windows::Win32::Security::Cryptography::{CRYPT_STRING_BASE64, CryptStringToBinaryA};
#[path = "plate_detail.rs"]
mod detail;
#[path = "envelope.rs"]
mod envelope;
mod parallax;
mod photometry;
#[path = "relight.rs"]
mod relight;
pub use relight::{Cache, Shade, Shield, belongs, foreground, inspect, substitute};
pub(crate) use relight::{apply, replace_native};
type Col = [f32; 3];

fn unpack(data: &str) -> Result<Vec<u8>> {
    let mut bytes = vec![0u8; data.len()];
    let mut n = bytes.len() as u32;
    unsafe {
        CryptStringToBinaryA(
            data.as_bytes(),
            CRYPT_STRING_BASE64,
            Some(bytes.as_mut_ptr()),
            &mut n,
            None,
            None,
        )?;
    }
    bytes.truncate(n as usize);
    Ok(bytes)
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Lift {
    pub mode: String,
    pub first: i64,
    pub end: i64,
    pub expand: f32,
    pub shade: f32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub local_align: bool,
    pub replace: String,
    pub guard: String,
    pub strength: f32,
    pub shift: [f32; 2],
    pub book: Arc<Book>,
}
impl Lift {
    pub(crate) fn options(&self) -> serde_json::Value {
        let Self {
            mode,
            first,
            end,
            expand,
            shade,
            local_align,
            replace,
            guard,
            strength,
            shift,
            book: _,
        } = self;
        serde_json::json!([
            mode,
            first,
            end,
            expand,
            shade,
            local_align,
            replace,
            guard,
            strength,
            shift
        ])
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Book {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub overlay: bool,
    scenes: Vec<Arc<Scene>>,
    pub reference: Option<i64>,
    #[serde(default)]
    pub method: String,
    pub padding: f32,
    #[serde(default)]
    pub reach: f32,
    pub protect: String,
    pub elapsed: u64,
}
#[derive(Debug, Serialize, Deserialize)]
struct Scene {
    dim: [u32; 2],
    origin: [i32; 2],
    poses: Vec<Pose>,
    sources: Vec<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    exterior: Option<Pose>,
    data: String,
    seen: u64,
    holes: u64,
    #[serde(default)]
    engine: String,
    #[serde(skip)]
    token: Arc<()>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Pose {
    f: i64,
    m: [[f32; 3]; 3],
    quality: f32,
    light: [f32; 6],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    transfer: Option<Arc<photometry::Transfer>>,
}
impl Pose {
    fn new(f: i64) -> Self {
        Self {
            f,
            m: ID.0,
            quality: 0.,
            light: [1., 0., 0., 0., 0., 0.],
            transfer: None,
        }
    }
    fn offset(&self, u: f32, v: f32) -> Col {
        let [_, r, g, b, x, y] = self.light;
        let a = x * (u - 0.5) + y * (v - 0.5);
        [r + a, g + a, b + a]
    }
}
impl Scene {
    fn at(&self, f: i64) -> Option<&Pose> {
        self.poses
            .get(f.checked_sub(self.poses.first()?.f)? as usize)
            .filter(|r| r.f == f && r.quality > 0.)
    }
    // The encoded chart belongs to the project. Decoded pixels live only in
    // the bounded playback working set, including across undo and variants.
    fn chart(&self) -> Result<Arc<RgbaImage>> {
        type Pool = std::collections::VecDeque<(Arc<()>, Arc<RgbaImage>)>;
        static CACHE: Mutex<Pool> = Mutex::new(Pool::new());
        {
            let mut charts = CACHE.lock().unwrap();
            if let Some(i) = charts
                .iter()
                .position(|(key, _)| Arc::ptr_eq(key, &self.token))
            {
                let pair = charts.remove(i).unwrap();
                let im = pair.1.clone();
                charts.push_front(pair);
                return Ok(im);
            }
        }
        {
            let bytes = unpack(&self.data)?;
            let mut decoder = image::ImageReader::with_format(
                std::io::Cursor::new(bytes),
                image::ImageFormat::Png,
            );
            let mut lim = image::Limits::default();
            lim.max_image_width = Some(16384);
            lim.max_image_height = Some(16384);
            lim.max_alloc = Some(96 << 20);
            decoder.limits(lim);
            let im = decoder.decode()?.into_rgba8();
            ensure!(im.width() > 1 && im.height() > 1, "底图损坏");
            let im = Arc::new(im);
            let mut charts = CACHE.lock().unwrap();
            charts.retain(|(key, _)| Arc::strong_count(key) > 1 && !Arc::ptr_eq(key, &self.token));
            charts.push_front((self.token.clone(), im.clone()));
            let mut bytes = 0;
            charts.retain(|(_, v)| {
                bytes += v.len();
                bytes <= 96 << 20
            });
            charts.truncate(12);
            Ok(im)
        }
    }
}
impl Book {
    /// Rebuilding a donor changes the whole scene that shares it.
    pub(crate) fn refresh_span(&self, changed: [i64; 2]) -> [i64; 2] {
        let mut span = changed;
        for s in &self.scenes {
            if let (Some(a), Some(b)) = (s.poses.first(), s.poses.last())
                && b.f >= changed[0]
                && a.f < changed[1]
            {
                span = [span[0].min(a.f), span[1].max(b.f + 1)];
            }
        }
        span
    }
    pub fn bytes(&self) -> usize {
        self.scenes
            .iter()
            .map(|s| {
                s.data.capacity()
                    + s.poses.len() * std::mem::size_of::<Pose>()
                    + s.poses
                        .iter()
                        .filter_map(|p| p.transfer.as_deref())
                        .map(|t| t.bytes())
                        .sum::<usize>()
            })
            .sum()
    }
    fn at(&self, f: i64) -> Option<(&Scene, &Pose)> {
        self.bracket(f).next()
    }
    fn bracket(&self, f: i64) -> impl Iterator<Item = (&Scene, &Pose)> {
        let i = self
            .scenes
            .partition_point(|s| s.poses.first().is_some_and(|p| p.f <= f));
        self.scenes[..i]
            .iter()
            .rev()
            .take(2)
            .filter_map(move |s| Some((s.as_ref(), s.at(f)?)))
    }
}
pub(crate) struct Coverage {
    pub available: Vec<[i64; 2]>,
    pub lost: Vec<[i64; 2]>,
    pub review: Vec<[i64; 2]>,
    pub applied: Vec<[i64; 2]>,
    pub seen: u64,
    pub painted: u64,
}
impl Lift {
    // A book can cover many more or fewer source frames than the edited
    // range. Walk its poses once, including overlap between adjacent charts.
    pub(crate) fn coverage(&self, c: &Clip) -> Coverage {
        use crate::ranges::{intersect, push, subtract};
        let mut poses = Vec::new();
        // In an overlap the newer chart takes precedence, except when
        // its pose is missing. Mirror Book::bracket's fallback exactly.
        let scenes = &self.book.scenes;
        for (i, scene) in scenes.iter().enumerate() {
            let next = scenes
                .get(i + 1)
                .and_then(|s| s.poses.first())
                .map_or(i64::MAX, |p| p.f);
            for pose in scene.poses.iter().take_while(|p| p.f < next) {
                if pose.quality > 0. {
                    poses.push(pose);
                } else if i > 0
                    && let Some(p) = scenes[i - 1].at(pose.f)
                {
                    poses.push(p);
                }
            }
        }
        let exposures = crate::retime::exposure(c, &poses, |p| p.f, |p| p.quality < 0.5);
        let target = intersect(
            &c.visible_ranges(),
            &c.visits(self.first as f64 - 0.5, self.end as f64 - 0.5),
        );
        let mut available = vec![];
        let mut used = vec![];
        for (span, _) in exposures.runs {
            push(&mut available, span);
            if c.applies(span[0]) {
                push(&mut used, span)
            }
        }
        let applied = intersect(&used, &target);
        Coverage {
            lost: subtract(&target, &used),
            review: intersect(&applied, &exposures.review),
            available,
            applied,
            seen: self.book.scenes.iter().map(|s| s.seen).sum(),
            painted: self.book.scenes.iter().map(|s| s.holes).sum(),
        }
    }
    pub fn display_expand(&self, w: u32, f: i64) -> u32 {
        self.book.at(f).map_or(0, |(scene, _)| {
            (self.expand * w as f32 / scene.dim[0] as f32).round() as u32
        })
    }
    pub fn check(&self, p: &Project, c: &Clip) -> Result<()> {
        ensure!(
            c.kind == "cutout"
                && !c.origin.is_empty()
                && self.first < self.end
                && self.end <= 100_000_000
                && self.first >= 0
                && matches!(self.book.method.as_str(), "texture" | "lama")
                && matches!(self.mode.as_str(), "copy" | "lift" | "remove" | "replace")
                && (0.0..=40.).contains(&self.expand)
                && (0.0..=240.).contains(&self.shade)
                && (0.0..=2.).contains(&self.strength)
                && self.shift.iter().all(|v| v.abs() <= 8192.)
                && (self.replace.is_empty() || p.asset(&self.replace)?.kind == "image")
                && (self.mode != "replace" || !self.replace.is_empty()),
            "补底模式、范围或替换图片无效"
        );
        ensure!(
            self.book
                .scenes
                .iter()
                .all(|s| s.dim.iter().all(|d| (2..=8192).contains(d))
                    && !s.poses.is_empty()
                    && s.poses.len() <= 512
                    && s.sources.len() <= 60
                    && s.poses.iter().all(|r| r.f >= 0
                        && r.f < 100_000_000
                        && r.light.iter().all(|v| v.is_finite())
                        && r.transfer.as_ref().is_none_or(|t| t.valid())
                        && r.m.iter().flatten().all(|v| v.abs() < 20.)))
                && self.book.bytes() <= 512 << 20,
            "补底数据超出范围"
        );
        Ok(())
    }
    fn active(&self, f: i64) -> bool {
        self.first <= f && f < self.end
    }
    pub fn valid_for(&self, c: &Clip, t: i64) -> bool {
        let f = c.local(t);
        self.active(f) && (self.mode == "copy" || self.book.at(f).is_some())
    }
    pub fn brief(&self, c: &Clip) -> Value {
        let (left, right) = c.interval(self.first as f64, self.end as f64);
        let bounds = self
            .book
            .scenes
            .first()
            .and_then(|s| s.poses.first())
            .zip(self.book.scenes.last().and_then(|s| s.poses.last()))
            .map(|(a, b)| c.interval(a.f as f64, (b.f + 1) as f64));
        let Coverage {
            seen,
            painted: holes,
            available,
            lost,
            review,
            ..
        } = self.coverage(c);
        json!({
          "mode":self.mode,
          "analysisFirst":bounds.map(|q|q.0),
          "analysisEnd":bounds.map(|q|q.1),
          "analysisExpand":self.book.padding, "analysisShade":self.book.reach,
          "engines":self.book.scenes.iter().map(|s|s.engine.as_str()).collect::<Vec<_>>(),
          "first":left, "end":right, "expand":self.expand, "shade":self.shade,
          "localAlign":self.local_align,
          "replace":self.replace, "strength":self.strength, "shift":self.shift, "guard":self.guard,
          "reference":self.book.reference.map(|n|c.timeline(n)), "seen":seen, "painted":holes,
          "method":self.book.method, "available":available, "lost":lost,
          "review":review, "elapsedMs":self.book.elapsed,
          "bytes":self.book.scenes.iter().map(|s|s.data.len()).sum::<usize>(),
          "sources":self.book.scenes.iter().flat_map(|s|s.sources.iter().map(|n|c.timeline(*n))).collect::<Vec<_>>()
        })
    }
}
pub fn report(c: &Clip) -> Result<Value> {
    let l = c.lift.as_ref().context("请先生成底图")?;
    let mut v = l.brief(c);
    v["scenes"] = json!(
        l.book
            .scenes
            .iter()
            .map(|s| json!({"engine":s.engine,"origin":s.origin,"dim":s.dim,"sources":s.sources,"frames":s.poses}))
            .collect::<Vec<_>>()
    );
    Ok(v)
}
pub fn edit(p: &mut Project, v: &Value) -> Result<String> {
    let id = text(v, "id")?;
    let c = p
        .clips
        .iter_mut()
        .find(|c| c.id == id)
        .context("请先选中主体")?;
    if v["discard"] == true {
        c.lift = None;
        return Ok(id);
    }
    let range = if v["first"].is_i64() || v["end"].is_i64() {
        let current = c.lift.as_ref().context("请先生成底图")?;
        let (l, r) = c.interval(current.first as f64, current.end as f64);
        let (a, b) = (num(v, "first", l), num(v, "end", r));
        ensure!(c.start <= a && a < b && b <= c.end(), "补底范围超出片段");
        ((l, r) != (a, b)).then(|| c.source_window(a, b))
    } else {
        None
    };
    let l = c.lift.as_mut().context("请先生成底图")?;
    if let Some(s) = v["mode"].as_str() {
        l.mode = s.into()
    }
    if let Some(s) = v["replace"].as_str() {
        l.replace = s.into()
    }
    if let Some(n) = v["expand"].as_f64() {
        l.expand = n as f32
    }
    if let Some(n) = v["strength"].as_f64() {
        l.strength = n as f32
    }
    if v["shift"].is_array() {
        l.shift = serde_json::from_value(v["shift"].clone())?
    }
    if let Some(n) = v["shade"].as_f64() {
        l.shade = n as f32
    }
    if let Some(align) = v["localAlign"].as_bool() {
        l.local_align = align
    }
    if let Some((a, b)) = range {
        l.first = a;
        l.end = b;
    }
    ensure!(
        l.first
            >= l.book
                .scenes
                .first()
                .and_then(|s| s.poses.first())
                .context("没有可用底图")?
                .f
            && l.end
                <= l.book
                    .scenes
                    .last()
                    .and_then(|s| s.poses.last())
                    .context("没有可用底图")?
                    .f
                    + 1,
        "区间超出已分析范围，请重新生成底图"
    );
    Ok(id)
}
fn guard_at<'a>(p: &'a Project, c: &Clip, t: i64, id: &str) -> Option<&'a Clip> {
    if id.is_empty() {
        return None;
    }
    p.clips.iter().find(|g| {
        g.kind == "cutout"
            && g.matte_id() == id
            && g.asset == c.asset
            && g.local(t) == c.local(t)
            && g.applies(t)
    })
}
// Camera registration works in source space, not the (possibly reversed)
// presentation clock. Do not skip source measurements in fast sections.
fn color(p: &Rgba<u8>) -> Col {
    [p[0] as f32, p[1] as f32, p[2] as f32]
}
fn lum(c: Col) -> f32 {
    0.25 * c[0] + 0.6 * c[1] + 0.15 * c[2]
}
fn length(c: Col) -> f32 {
    c[0].abs() + c[1].abs() + c[2].abs()
}
fn add(a: Col, b: Col) -> Col {
    std::array::from_fn(|k| a[k] + b[k])
}
fn sub(a: Col, b: Col) -> Col {
    std::array::from_fn(|k| a[k] - b[k])
}
fn mul(a: Col, t: f32) -> Col {
    a.map(|v| v * t)
}
fn mix(a: Col, b: Col, t: f32) -> Col {
    add(a, mul(sub(b, a), t))
}
#[inline]
fn rgb(im: &RgbaImage, x: f32, y: f32) -> Col {
    let i = x as u32;
    let j = y as u32;
    let k = x - i as f32;
    let row = |j| mix(color(&im[(i, j)]), color(&im[(i + 1, j)]), k);
    mix(row(j), row(j + 1), y - j as f32)
}
// Access the same frame-local matte as transparent rendering, leaving its
// user-position, colour keys and clipboard transforms out of the equation.
#[derive(PartialEq)]
struct Mask {
    left: u32,
    top: u32,
    map: GrayImage,
}
impl Mask {
    fn new(src: &RgbaImage, c: &Clip, t: i64, margin: u32) -> Self {
        if !c.applies(t) {
            return Self::empty();
        }
        let [x, y, w, h] = pixels(src, c.region(t));
        let cut = crate::render::cut(src, c, t);
        let l = x.saturating_sub(margin);
        let u = y.saturating_sub(margin);
        let mut map = GrayImage::new(
            (x + w + margin).min(src.width()) - l,
            (y + h + margin).min(src.height()) - u,
        );
        for (i, j, px) in cut.enumerate_pixels() {
            map[(i + x - l, j + y - u)][0] = px[3]
        }
        Self {
            left: l,
            top: u,
            map,
        }
    }
    fn empty() -> Self {
        Self {
            top: 0,
            left: 0,
            map: GrayImage::new(0, 0),
        }
    }
    #[inline]
    fn at(&self, x: u32, y: u32) -> u8 {
        let i = x.wrapping_sub(self.left);
        let j = y.wrapping_sub(self.top);
        if i < self.map.width() && j < self.map.height() {
            self.map[(i, j)][0]
        } else {
            0
        }
    }
    fn union(&mut self, other: Self) {
        if other.map.is_empty() {
            return;
        }
        if self.map.is_empty() {
            *self = other;
            return;
        }
        let l = self.left.min(other.left);
        let t = self.top.min(other.top);
        let r = (self.left + self.map.width()).max(other.left + other.map.width());
        let b = (self.top + self.map.height()).max(other.top + other.map.height());
        let mut map = GrayImage::new(r - l, b - t);
        for m in [&*self, &other] {
            for (i, j, p) in m.map.enumerate_pixels() {
                let v = &mut map[(i + m.left - l, j + m.top - t)][0];
                *v = (*v).max(p[0]);
            }
        }
        *self = Self {
            left: l,
            top: t,
            map,
        }
    }
    fn small(&self, dim: (u32, u32), w: u32, h: u32) -> GrayImage {
        let mut a = GrayImage::new(w, h);
        for (x, y, q) in self.map.enumerate_pixels() {
            if q[0] > 0 {
                a[((x + self.left) * w / dim.0, (y + self.top) * h / dim.1)][0] = 255;
            }
        }
        let mut m = Mask {
            left: 0,
            top: 0,
            map: a,
        };
        m.outline(8.);
        m.map
    }
    fn outline(&mut self, r: f32) {
        let d = distance(&self.map);
        for (v, &x) in self.map.as_mut().iter_mut().zip(&d) {
            *v = if x <= r { 255 } else { 0 }
        }
    }
}
pub(crate) fn distance(a: &GrayImage) -> Vec<f32> {
    let w = a.width() as usize;
    if a.is_empty() {
        return Vec::new();
    }
    let mut d: Vec<f32> = a
        .as_raw()
        .iter()
        .map(|&v| if v > 12 { 0. } else { 9999. })
        .collect();
    // Factor the chamfer sweep into the independent costs from the previous
    // scanline, then a single horizontal running minimum. Every value here
    // is finite. The first pass vectorizes without a row modulo per pixel.
    #[inline(always)]
    fn lower(x: f32, y: f32) -> f32 {
        if y < x { y } else { x }
    }
    #[inline]
    fn vertical(dst: &mut [f32], row: &[f32]) {
        let n = dst.len();
        let diag = 1.4142;
        dst[0] = lower(dst[0], row[0] + 1.);
        if n == 1 {
            return;
        }
        dst[0] = lower(dst[0], row[1] + diag);
        dst[n - 1] = lower(dst[n - 1], lower(row[n - 1] + 1., row[n - 2] + diag));
        for x in 1..n - 1 {
            let q = lower(row[x - 1], row[x + 1]) + diag;
            dst[x] = lower(dst[x], lower(row[x] + 1., q));
        }
    }
    for j in 0..a.height() as usize {
        let (above, here) = d.split_at_mut(w * j);
        let line = &mut here[..w];
        if j > 0 {
            vertical(line, &above[(j - 1) * w..])
        }
        let mut v = 9999.;
        for q in line {
            v = lower(*q, v + 1.);
            *q = v;
        }
    }
    for j in (0..a.height() as usize).rev() {
        let (line, below) = d[w * j..].split_at_mut(w);
        if !below.is_empty() {
            vertical(line, &below[..w])
        }
        let mut v = 9999.;
        for q in line.iter_mut().rev() {
            v = lower(*q, v + 1.);
            *q = v;
        }
    }
    d
}
struct Frame {
    gray: GrayImage,
    skip: GrayImage,
    color: RgbaImage,
}
struct Donor {
    im: Arc<RgbaImage>,
    mask: Mask,
    pose: Pose,
    manual: bool,
}
// At the same physical point fit gain, intercept and a slowly varying light
// ramp. The robust weights reject other foregrounds and passing shadows.
fn lighting(a: &Frame, b: &Frame, m: H) -> [f32; 6] {
    let (w, h) = a.gray.dimensions();
    let mut lines = Vec::with_capacity(5000);
    let stride = ((w * h / 5400) as f32).sqrt().max(1.) as usize;
    for j in (0..h).step_by(stride) {
        for i in (0..w).step_by(stride) {
            if a.skip[(i, j)][0] > 0 {
                continue;
            }
            let u = (i as f32 + 0.5) / w as f32;
            let v = (j as f32 + 0.5) / h as f32;
            let [x, y] = m.at(u, v);
            let x = x * w as f32 - 0.5;
            let y = y * h as f32 - 0.5;
            if !(x >= 0. && y >= 0. && x < (w - 1) as f32 && y < (h - 1) as f32)
                || b.skip[(x as u32, y as u32)][0] > 0
            {
                continue;
            }
            let l = a.gray[(i, j)][0] as f32;
            lines.push([
                (l - 128.) / 100.,
                1.,
                u - 0.5,
                v - 0.5,
                crate::flow::sample(&b.gray, x, y) - l,
            ]);
        }
    }
    let mut fit = [0f32; 4];
    for r in [40., 12., 6.] {
        let mut mat = [[0f32; 9]; 8];
        for row in &lines {
            let e = (row[4] - (0..4).map(|i| row[i] * fit[i]).sum::<f32>()) / r;
            let s = 1. / (1. + e * e);
            for i in 0..4 {
                for j in i..4 {
                    mat[i][j] += row[i] * row[j] * s
                }
                mat[i][8] += row[i] * row[4] * s;
            }
        }
        for i in 0..8 {
            mat[i][i] += if i == 0 { 25. } else { 2. }
        }
        if let Some(x) = crate::homography::solve(mat) {
            fit.copy_from_slice(&x[..4]);
        }
    }
    let g = (fit[0] / 100.).clamp(-0.35, 0.35);
    let d = (fit[1] - 128. * g).clamp(-68., 68.);
    [
        1. + g,
        d,
        d,
        d,
        fit[2].clamp(-75., 75.),
        fit[3].clamp(-75., 75.),
    ]
}
fn register(
    frames: &[Frame],
    a: usize,
    first: i64,
    progress: &mut impl FnMut(f64) -> Result<()>,
) -> Result<Vec<Pose>> {
    let mut poses: Vec<_> = (0..frames.len())
        .map(|i| Pose::new(first + i as i64))
        .collect();
    poses[a].quality = 1.;
    let anchor = View::new(&Pyramid::new(frames[a].gray.clone()), &frames[a].skip, ID);
    let mut count = 0;
    for dir in [-1, 1] {
        let mut prev = ID;
        let mut last = ID;
        let mut gap = 0;
        let mut key = None;
        for j in 1..frames.len() {
            let index = a as i64 + j as i64 * dir;
            if index < 0 || index >= poses.len() as i64 {
                break;
            }
            let i = index as usize;
            let cur = &frames[i];
            let ref_frame = &frames[a];
            count += 1;
            progress(count as f64 / frames.len() as f64)?;
            let pyr = Pyramid::new(cur.gray.clone());
            let prior = camera::forecast(last, prev);
            let mut obs = anchor.register(&pyr, &cur.skip, prior, j == 1 || gap > 0);
            if obs.is_none_or(|(_, s)| s < 0.62) {
                if let Some(view) = key.as_ref().map(|v: &View| v)
                    && let Some((m, s)) = view.register(&pyr, &cur.skip, prior, true)
                    && obs.is_none_or(|(_, t)| t < s * 0.85)
                {
                    obs = Some((m, s * 0.85));
                }
            }
            if obs.is_none() {
                // Low-texture locked-off shots are usable only when the
                // background still agrees photometrically at the previous pose.
                let mut n = 0;
                let mut same = 0;
                let (w, h) = cur.gray.dimensions();
                for y in (0..h).step_by(11) {
                    for x in (0..w).step_by(11) {
                        let [u, v] = last.at(x as f32 / w as f32, y as f32 / h as f32);
                        if !(0.0..1.).contains(&u) || !(0.0..1.).contains(&v) {
                            continue;
                        }
                        let q = (
                            ((u * w as f32) as u32).min(w - 1),
                            ((v * h as f32) as u32).min(h - 1),
                        );
                        if cur.skip[q][0] == 0 && ref_frame.skip[(x, y)][0] == 0 {
                            n += 1;
                            if cur.gray[q][0].abs_diff(ref_frame.gray[(x, y)][0]) < 12 {
                                same += 1
                            }
                        }
                    }
                }
                if n > 6 && same * 100 > n * 82 {
                    obs = Some((last, 0.35))
                }
            }
            if let Some((m, s)) = obs {
                let corners = [[0., 0.], [1., 0.], [1., 1.], [0., 1.]];
                let jumps = corners.map(|[u, v]| {
                    let [x, y] = last.at(u, v);
                    let [p, q] = m.at(u, v);
                    (x - p).hypot(y - q)
                });
                if jumps.iter().any(|&v| !v.is_finite() || v > 0.17) {
                    break;
                }
                if s > 0.26 && j % 5 == 0 {
                    key = Some(View::new(&pyr, &cur.skip, m));
                }
                prev = last;
                last = m;
                gap = 0;
                poses[i].m = m.0;
                poses[i].quality = s;
            } else {
                prev = last;
                gap += 1;
                if gap >= 4 {
                    break;
                }
            }
        }
    }
    // A barely moving camera should not make the image shimmer. Suppress only
    // subpixel jitter, leaving actual rapid camera movement untouched.
    let raw = poses.clone();
    for i in 1..poses.len().saturating_sub(1) {
        if raw[i - 1..=i + 1].iter().any(|v| v.quality <= 0.) || i == a {
            continue;
        }
        let pose = &mut poses[i];
        let mut q = pose.m;
        for j in 0..3 {
            for k in 0..3 {
                q[j][k] += 0.24 * (raw[i - 1].m[j][k] + raw[i + 1].m[j][k] - 2. * q[j][k])
            }
        }
        if [[0., 0.], [1., 0.], [1., 1.], [0., 1.]]
            .iter()
            .all(|&[x, y]| {
                let r = H(q).at(x, y);
                let v = H(pose.m).at(x, y);
                (v[0] - r[0]).hypot(v[1] - r[1]) < 0.00034
            })
        {
            pose.m = q
        }
    }
    Ok(poses)
}
#[derive(Copy, Clone, Default)]
struct Sample {
    c: Col,
    l: f32,
    q: f32,
    id: u8,
}
fn gather(donors: &[Donor], u: f32, v: f32, shadows: bool, trust: &mut u8) -> Rgba<u8> {
    let mut all = [Sample::default(); 40];
    let mut n = 0;
    let mut clearance = 0f32;
    let mut count = 0;
    for (idx, d) in donors.iter().enumerate() {
        let p = &d.pose;
        let [x, y] = H(p.m).at(u, v);
        let (w, h) = d.im.dimensions();
        let x = x * w as f32 - 0.5;
        let y = y * h as f32 - 0.5;
        if !(x >= 0. && x < (w - 1) as f32 && y >= 0. && y < (h - 1) as f32) {
            continue;
        }
        let exclusion = d.mask.at(x as u32, y as u32);
        if exclusion == 255 {
            continue;
        }
        let c = p.to_chart(rgb(&d.im, x, y), u, v);
        let id = idx as u8 + 2;
        if d.manual {
            *trust = 255;
            return Rgba([
                c[0].round() as u8,
                c[1].round() as u8,
                c[2].round() as u8,
                id,
            ]);
        }
        let free = 1. - exclusion as f32 / 254.;
        clearance = clearance.max(free);
        if free > 0.88 {
            count += 1;
        }
        if free < 0.115 {
            continue;
        }
        all[n] = Sample {
            c,
            l: lum(c),
            q: p.quality * (0.16 + 0.84 * free),
            id,
        };
        n += 1;
    }
    if n == 0 || clearance < 0.25 || (n < 2 && clearance < 0.5) {
        return Rgba([0; 4]);
    }
    // A trimmed high quantile avoids carrying a cast shadow into the plate.
    // Within the consensus favour a real, well conditioned observation.
    *trust = if !shadows || count >= 6 {
        255
    } else {
        (255.
            * ((clearance - 0.49) / 0.58).clamp(0., 1.)
            * (0.12 + 0.88 * (count as f32 / 6.).min(1.))) as u8
    };
    let data = &mut all[..n];
    let pos = ((n - 1) as f32
        * if shadows {
            0.61 + 0.23 * (1. - *trust as f32 / 255.)
        } else {
            0.5
        })
    .round() as usize;
    let base = *data
        .select_nth_unstable_by(pos, |a, b| a.l.total_cmp(&b.l))
        .1;
    let mut sw = 0.;
    let mut col = [0.; 3];
    let mut top = 0.;
    let mut id = base.id;
    for s in data.iter() {
        let e = length(sub(base.c, s.c));
        let w = (0.32 + s.q) / (1. + (e / 22.).powi(2)).powi(2);
        if w > top {
            top = w;
            id = s.id
        }
        sw += w;
        col = add(col, mul(s.c, w));
    }
    if n >= 6 && sw < 1.1 {
        return Rgba([0; 4]);
    }
    // Five bits address the donor. Use the upper bits for the absence
    // of observed temporal attenuation. This prevents a stationary lamp
    // gradient near the image edge from moving as a second "shadow".
    if shadows {
        let low = data
            .select_nth_unstable_by((n - 1) / 22, |a, b| a.l.total_cmp(&b.l))
            .1
            .l;
        let falloff = (base.l - low - 3.).max(0.) / base.l.max(52.);
        let confidence = (falloff / 0.185).clamp(0., 1.);
        id |= (((1. - confidence) * 7.).round() as u8) << 5;
    }
    let c = mix(mul(col, 1. / sw), base.c, 0.32);
    Rgba([
        c[0].round() as u8,
        c[1].round() as u8,
        c[2].round() as u8,
        id,
    ])
}
// Only alpha contributors used by this source interval. A keyframe on
// another shot, a title, the placement of the foreground, its grade, and
// output settings cannot invalidate a camera solve or a clean plate.
fn dependency(c: &Clip, lo: i64, hi: i64) -> Result<String> {
    let rig = c.rig.as_ref().map(|r| {
        let a = r.frames.partition_point(|h| h.f < lo);
        let b = r.frames.partition_point(|h| h.f < hi);
        let frames = &r.frames[a..b];
        let active = frames
            .iter()
            .map(|h| h.key)
            .collect::<std::collections::HashSet<_>>();
        let shapes = r
            .shapes
            .iter()
            .filter(|s| active.contains(&s.id))
            .collect::<Vec<_>>();
        (frames, shapes)
    });
    crate::review::object_hash(&(
        (
            rig,
            c.bounds(),
            &c.touch,
            c.spill,
            c.alpha_bias,
            c.raw_motion,
            c.halo,
            &c.mask,
        ),
        (
            &c.key_color,
            c.tolerance,
            c.rect,
            &c.motion,
            &c.pins,
            &c.coverage,
            &c.matte,
        ),
    ))
}
fn build_scene(
    p: &Project,
    c: &Clip,
    lo: i64,
    hi: i64,
    l: &Lift,
    media: &mut Media,
    mut progress: impl FnMut(f64, &str) -> Result<()>,
) -> Result<(Scene, bool)> {
    let key = if l.book.method == "lama" {
        None
    } else {
        let source = crate::memo::visual(p, c, || progress(0., "核对原片与取样范围"))?;
        let alpha = dependency(c, lo, hi)?;
        let masks = p
            .clips
            .iter()
            .filter(|x| !l.guard.is_empty() && x.matte_id() == l.guard && x.asset == c.asset)
            .map(|x| {
                dependency(
                    x,
                    lo.min(l.book.reference.unwrap_or(lo)),
                    hi.max(l.book.reference.unwrap_or(hi - 1) + 1),
                )
            })
            .collect::<Result<Vec<_>>>()?;
        let size = fit(p, p.asset(&c.asset)?);
        Some(crate::review::object_hash(&(
            "scene-v9",
            source,
            alpha,
            masks,
            lo,
            hi,
            size,
            l.book.overlay,
            l.local_align,
            l.expand,
            l.shade,
            l.book.reference,
        ))?)
    };
    if let Some(b) = key.as_deref().and_then(crate::memo::get)
        && let Ok(s) = serde_json::from_slice::<Scene>(&b)
    {
        progress(1., "沿用这段原片的底图与相机运动")?;
        return Ok((s, true));
    }
    let result = take_scene(p, c, lo, hi, l, media, &mut progress)?;
    if let Some(k) = key {
        crate::memo::put(&k, &serde_json::to_vec(&result)?);
    }
    Ok((result, false))
}
fn take_scene(
    p: &Project,
    c: &Clip,
    lo: i64,
    hi: i64,
    opts: &Lift,
    media: &mut Media,
    mut progress: impl FnMut(f64, &str) -> Result<()>,
) -> Result<Scene> {
    let asset = p.asset(&c.asset)?;
    let guards = if opts.guard.is_empty() {
        Vec::new()
    } else {
        p.clips
            .iter()
            .filter(|g| {
                g.kind == "cutout" && g.matte_id() == opts.guard && g.asset == c.asset && g.len > 0
            })
            .map(|g| crate::evidence::Window::new(g, g.start, g.end()).map(|w| w.film))
            .collect::<Result<Vec<_>>>()?
    };
    let c = &crate::evidence::Window::new(c, c.start, c.end())?.film;
    let sz = fit(p, asset);
    let (w, h) = sz;
    let n = (hi - lo) as usize;
    let scale = (870. / (w.max(h) as f32))
        .min(((65 << 20) as f32 / (n as f32 * w as f32 * h as f32)).sqrt())
        .min(1.);
    let (a, b) = (
        ((w as f32 * scale).round() as u32).max(1),
        ((h as f32 * scale).round() as u32).max(1),
    );
    let max_count = ((212 << 20) / (w as usize * h as usize * 4))
        .clamp(5, 27)
        .min(n);
    let mut donors = vec![];
    let mut frames = Vec::with_capacity(n);
    let anchor = (n - 1) / 2;
    let clean = opts.book.reference;
    let pad = ((opts.shade * 1.22).max(opts.expand)).ceil() as u32 + 6;
    let mut targets = Vec::new();
    let mut wanted: Vec<_> = (0..max_count)
        .map(|i| i * (n - 1) / (max_count - 1).max(1))
        .collect();
    if let Some(ref_t) = clean.filter(|f| *f >= lo && *f < hi) {
        wanted.push((ref_t - lo) as usize)
    }
    for i in 0..n {
        progress(i as f64 / n as f64 * 0.36, "读取原片与逐帧轮廓")?;
        let f = lo + i as i64;
        let t = f;
        let im = media.get(&c.id, asset, f, p.rate(), w, h)?;
        let manual = clean == Some(f);
        let mut mask = Mask::new(&im, c, t, pad);
        let subject = !mask.map.is_empty();
        if subject {
            targets.push((i, c.region(t)))
        }
        if manual {
            mask = Mask::empty();
        }
        if let Some(g) = guards.iter().find(|g| g.active(f)) {
            mask.union(Mask::new(&im, g, t, pad))
        }
        let small = mask.small(sz, a, b);
        frames.push(Frame {
            gray: camera::gray(&im, a, b),
            skip: small,
            color: photometry::thumbnail(&im),
        });
        if (subject || manual) && wanted.contains(&i) {
            let d = distance(&mask.map);
            for (v, x) in mask.map.as_mut().iter_mut().zip(d) {
                *v = if x <= opts.expand + 3. {
                    255
                } else if opts.shade > 0. {
                    (254. * (1. - x / (opts.shade * 1.22)).clamp(0., 1.)) as u8
                } else {
                    0
                }
            }
            donors.push(Donor {
                im,
                mask,
                pose: Pose::new(f),
                manual,
            });
        }
    }
    ensure!(
        !targets.is_empty(),
        "区间内没有有效主体轮廓，请缩短区间或补选"
    );
    let mut poses = register(&frames, anchor, lo, &mut |r| {
        progress(0.36 + 0.20 * r, "排除主体，解算背景相机运动")
    })?;
    let surface = if opts.local_align {
        parallax::Surface::new(&frames[anchor], &poses, &targets)
    } else {
        None
    };
    let calibrate = |pose: &mut Pose, frame: &Frame| {
        if pose.quality <= 0. || pose.f == lo + anchor as i64 {
            return;
        }
        if let Some(surface) = &surface {
            pose.m = surface.refine(frame, H(pose.m)).0;
        }
        pose.light = lighting(&frames[anchor], frame, H(pose.m));
        pose.transfer = photometry::estimate(&frames[anchor], frame, pose);
    };
    for (k, batch) in poses.chunks_mut(16).enumerate() {
        progress(
            0.56 + 0.07 * (k * 16) as f64 / n as f64,
            "核对局部视差与光照",
        )?;
        batch
            .par_iter_mut()
            .enumerate()
            .for_each(|(j, pose)| calibrate(pose, &frames[k * 16 + j]));
    }
    for d in &mut donors {
        d.pose = poses[(d.pose.f - lo) as usize].clone();
    }
    donors.retain(|d| d.pose.quality > 0.);
    // A manual clean plate can come from outside the selected interval.
    if let Some(f) = clean.filter(|f| *f < lo || *f >= hi) {
        let im = media.get(&c.id, asset, f, p.rate(), w, h)?;
        let mut mask = if let Some(g) = guards.iter().find(|g| g.active(f)) {
            Mask::new(&im, g, f, pad)
        } else {
            Mask::empty()
        };
        let reference = Frame {
            gray: camera::gray(&im, a, b),
            skip: mask.small(sz, a, b),
            color: photometry::thumbnail(&im),
        };
        let pyramid = Pyramid::new(reference.gray.clone());
        let ext = View::new(&pyramid, &reference.skip, ID);
        let near = poses
            .iter()
            .enumerate()
            .filter(|(_, p)| p.quality > 0.)
            .min_by_key(|(_, p)| p.f.abs_diff(f))
            .map_or(anchor, |(i, _)| i);
        let seed = ext
            .register(
                &Pyramid::new(frames[near].gray.clone()),
                &frames[near].skip,
                ID,
                true,
            )
            .map(|(m, score)| (m.inverse().compose(H(poses[near].m)), score));
        // The nearest exposure gives a useful starting point, but chaining
        // two projective fits can soften a distant edge by several pixels.
        // Refit directly from the chart anchor, with its own foreground mask.
        let center = View::new(
            &Pyramid::new(frames[anchor].gray.clone()),
            &frames[anchor].skip,
            ID,
        );
        let refined = center.register(
            &pyramid,
            &reference.skip,
            seed.map_or(ID, |q| q.0),
            seed.is_none(),
        );
        let obs = refined
            .filter(|(_, s)| seed.is_none_or(|(_, r)| *s >= r * 0.92))
            .or(seed);
        let mut pose = Pose::new(f);
        if let Some((m, score)) = obs {
            pose.m = m.0;
            pose.quality = score;
            calibrate(&mut pose, &reference);
            mask.outline(opts.expand + 3.);
            donors.push(Donor {
                im,
                mask,
                pose,
                manual: true,
            });
        }
    }
    if clean.is_some() {
        ensure!(
            donors.iter().any(|d| d.manual && d.pose.quality > 0.),
            "指定的干净帧未能与背景对齐，请选同镜头内更近的一帧或改用自动"
        );
    }
    ensure!(!donors.is_empty(), "没有可对齐的背景，请选取更短的同一镜头");
    let mut l = f32::MAX;
    let mut u = l;
    let mut r = -l;
    let mut bottom = -l;
    let mut area = GrayImage::new(a * 3, b * 3);
    for (i, [x, y, bw, bh]) in targets {
        let pose = &poses[i];
        if pose.quality <= 0. {
            continue;
        }
        let inv = H(pose.m).inverse();
        for xx in [x, x + bw] {
            for yy in [y, y + bh] {
                let [p, q] = inv.at(xx as f32, yy as f32);
                l = l.min(p);
                u = u.min(q);
                r = r.max(p);
                bottom = bottom.max(q);
            }
        }
        for y0 in (y * b as f64) as u32..(((y + bh) * b as f64).ceil() as u32).min(b) {
            for x0 in (x * a as f64) as u32..(((x + bw) * a as f64).ceil() as u32).min(a) {
                if frames[i].skip[(x0, y0)][0] == 0 {
                    continue;
                }
                let [x1, y1] = inv.at((x0 as f32 + 0.5) / a as f32, (y0 as f32 + 0.5) / b as f32);
                let (x1, y1) = (((x1 + 1.) * a as f32) as u32, ((y1 + 1.) * b as f32) as u32);
                if x1 < a * 3 && y1 < b * 3 {
                    area[(x1, y1)][0] = 255
                }
            }
        }
    }
    ensure!(r > l && bottom > u, "目标位置无法对齐，请调整区间");
    let margin = (opts.shade + opts.expand + 24.).max(72.);
    let left = (l * w as f32 - margin).floor().max(-(w as f32)) as i32;
    let top = (u * h as f32 - margin).floor().max(-(h as f32)) as i32;
    let width = (r * w as f32 + margin).ceil().min(2. * w as f32) as i32 - left;
    let height = (bottom * h as f32 + margin).ceil().min(2. * h as f32) as i32 - top;
    ensure!(
        width > 2
            && height > 2
            && width as i64 * height as i64 <= 13_500_000
            && width <= 16384
            && height <= 16384,
        "需重建的范围过大，请缩短选区"
    );
    let mut chart = RgbaImage::new(width as u32, height as u32);
    let mut seen = 0;
    let mut holes = 0;
    let mut active = Vec::new();
    let mut missing = [width as u32, height as u32, 0, 0];
    let mut trust = vec![0u8; width as usize * height as usize];
    for (k, (part, certainty)) in chart
        .as_mut()
        .chunks_mut(width as usize * 4 * 80)
        .zip(trust.chunks_mut(width as usize * 80))
        .enumerate()
    {
        progress(
            0.63 + 0.25 * (k * 80) as f64 / height as f64,
            "融合未遮挡的原片纹理",
        )?;
        part.par_chunks_mut(width as usize * 4)
            .zip(certainty.par_chunks_mut(width as usize))
            .enumerate()
            .for_each(|(j, (row, conf))| {
                let v = ((j + k * 80) as f32 + 0.5 + top as f32) / h as f32;
                for (i, pixel) in row.chunks_exact_mut(4).enumerate() {
                    let x = (i as f32 + 0.5 + left as f32) / w as f32;
                    pixel.copy_from_slice(&gather(&donors, x, v, opts.shade > 0., &mut conf[i]).0);
                }
            });
    }
    if opts.shade > 0. {
        envelope::balance(&mut chart, &trust);
    }

    // Count observed versus synthesized locations only along the swept mask.
    for (i, j, pixel) in chart.enumerate_pixels() {
        let x = (((i as i32 + left) as f32 / w as f32 + 1.) * a as f32) as u32;
        let y = (((j as i32 + top) as f32 / h as f32 + 1.) * b as f32) as u32;
        if x < 3 * a && y < 3 * b && area[(x, y)][0] != 0 {
            if pixel[3] > 1 {
                seen += 1
            } else {
                holes += 1;
                missing[0] = missing[0].min(i);
                missing[1] = missing[1].min(j);
                missing[2] = missing[2].max(i + 1);
                missing[3] = missing[3].max(j + 1);
            }
        }
    }
    let exterior = donors
        .iter()
        .find(|d| d.manual && !(lo..hi).contains(&d.pose.f))
        .map(|d| d.pose.clone());
    for d in &donors {
        active.push(d.pose.f);
    }

    drop(frames);
    ensure!(
        chart.pixels().filter(|q| q[3] > 1).take(40).count() >= 40,
        "没有可用的周围纹理，请改选范围或指定干净帧"
    );
    progress(0.89, "在稳定背景上补绘未曾露出的孔洞")?;
    let mut engine = if holes > 0 { "texture" } else { "source" };
    if opts.book.method == "lama" && holes > 0 && crate::inpaint::complete(&mut chart, missing)? {
        engine = "lama";
    }
    if opts.shade > 0. {
        progress(0.94, "消除供体之间的光照接缝")?;
        envelope::seams(&mut chart, [left, top], [w, h], &donors, &trust);
    }
    drop(trust);
    crate::exemplar::fill(&mut chart);
    if engine == "texture" {
        // A reconstructed flat diagram has its own detail. Photograph
        // texture would stamp copies of the grid back into the flat field.
        let ruled = opts.book.overlay && crate::exemplar::bridge(&mut chart);
        if !ruled && holes > 200 {
            progress(0.965, "恢复局部纹理与对比度")?;
            detail::restore(&mut chart, [left, top], [w, h], &donors, opts.shade > 0.);
        }
    }
    drop(donors);
    progress(0.97, "保存可复用底图与来源")?;
    let mut bytes = vec![];
    image::codecs::png::PngEncoder::new(&mut bytes).write_image(
        chart.as_raw(),
        chart.width(),
        chart.height(),
        image::ExtendedColorType::Rgba8,
    )?;
    Ok(Scene {
        dim: [w, h],
        origin: [left, top],
        poses,
        sources: active,
        exterior,
        engine: engine.into(),
        seen,
        holes,
        data: crate::mcp::base64(&bytes)?,
        token: Arc::default(),
    })
}
/// Re-estimate only the plates that consumed changed matte samples.
/// Unchanged plates and decoded textures stay shared with undo history.
/// This path never loads an optional inference backend.
pub(crate) fn refresh(
    p: &mut Project,
    id: &str,
    changed: [i64; 2],
    mut progress: impl FnMut(f64) -> Result<()>,
) -> Result<(usize, [i64; 2])> {
    let c = p.clip(id)?;
    let Some(mut layer) = c.lift.clone() else {
        return Ok((0, changed));
    };
    let original = layer.book.clone();
    let mut updated = Book {
        reference: original.reference,
        overlay: original.overlay,
        method: "texture".into(),
        scenes: vec![],
        padding: original.padding,
        reach: original.reach,
        protect: original.protect.clone(),
        elapsed: 0,
    };
    let started = Instant::now();
    let mut options = layer.clone();
    options.expand = updated.padding;
    options.shade = updated.reach;
    options.guard = updated.protect.clone();
    options.book = Arc::new(Book {
        method: "texture".into(),
        scenes: vec![],
        ..updated.clone()
    });
    let mut media = Media::linear();
    let mut count = 0;
    let span = original.refresh_span(changed);
    let mut bytes = 0;
    for (i, s) in original.scenes.iter().enumerate() {
        let (Some(a), Some(b)) = (s.poses.first(), s.poses.last()) else {
            continue;
        };
        if b.f < changed[0] || a.f >= changed[1] {
            bytes += s.data.len();
            updated.scenes.push(s.clone());
            continue;
        }
        let (lo, hi) = (a.f, b.f + 1);
        count += 1;
        if !c
            .rig
            .as_ref()
            .is_some_and(|r| r.frames.iter().any(|v| v.f >= lo && v.f < hi))
        {
            continue;
        }
        let (scene, _) = build_scene(p, c, lo, hi, &options, &mut media, |q, _| {
            progress((i as f64 + q) / original.scenes.len() as f64)
        })?;
        bytes += scene.data.len();
        updated.scenes.push(Arc::new(scene));
        ensure!(bytes < 320 << 20, "压缩底图超过 320 MiB");
    }
    if count > 0 {
        updated.elapsed = started.elapsed().as_millis() as u64;
        layer.book = Arc::new(updated);
        p.clips.iter_mut().find(|c| c.id == id).unwrap().lift = Some(layer);
    }
    Ok((count, span))
}

// Split at actual gaps before allocating image pyramids. Long runs share
// context in both directions. No plate may bridge a loss of the subject.
fn plate_windows(c: &Clip, lo: i64, hi: i64) -> Vec<(i64, i64)> {
    let mut runs = Vec::<(i64, i64)>::new();
    if let Some(rig) = c.rig.as_ref().filter(|r| !r.frames.is_empty()) {
        let start = rig.frames.partition_point(|x| x.f < lo);
        for h in rig.frames[start..].iter().take_while(|h| h.f < hi) {
            if let Some((_, b)) = runs.last_mut().filter(|(_, end)| *end == h.f) {
                *b += 1
            } else {
                runs.push((h.f, h.f + 1))
            }
        }
    } else {
        runs.push((lo, hi))
    }
    let mut windows = vec![];
    for (a, b) in runs {
        let mut first = a;
        let mut join = a;
        while b - join > 180 {
            join += 156;
            let weak = c
                .rig
                .as_ref()
                .and_then(|r| r.at(join))
                .is_some_and(|h| h.score < 0.68);
            let pad = if weak { 16 } else { 9 };
            windows.push((first, join + pad));
            first = join - pad;
        }
        windows.push((first, b));
    }
    windows
}
pub fn bake(
    p: &mut Project,
    id: &str,
    v: &Value,
    mut progress: impl FnMut(f64, &str) -> Result<()>,
) -> Result<Value> {
    let start = Instant::now();
    let mut c = p.clip(id)?.clone();
    ensure!(c.kind == "cutout", "请选中已分离的主体");
    let first = num(v, "first", c.start);
    let end = num(v, "end", c.end());
    ensure!(
        first >= c.start && end <= c.end() && first < end,
        "请在主体片段内选择有效范围"
    );
    let origin = |x: &Clip| {
        if x.origin.is_empty() {
            x.id.clone()
        } else {
            x.origin.clone()
        }
    };
    let base = p
        .clips
        .iter()
        .find(|x| {
            matches!(x.kind.as_str(), "video" | "image")
                && x.asset == c.asset
                && x.start <= first
                && x.end() > first
                && x.local(first) == c.local(first)
                && (c.origin.is_empty() || origin(x) == c.origin)
        })
        .context("原片与主体未对齐，请将它们移回同一时间，或恢复原视频层")?
        .clone();
    c.origin = origin(&base);
    let (lo, hi) = c.source_window(first, end);
    let mut guard = v["guard"].as_str().unwrap_or("").to_owned();
    if !guard.is_empty() {
        let g = p
            .clips
            .iter()
            .find(|g| {
                (g.id == guard || g.matte_id() == guard)
                    && g.asset == c.asset
                    && g.local(first) == c.local(first)
            })
            .context("未找到对齐的前景保护层")?;
        guard = g.matte_id().to_owned();
        ensure!(
            g.matte_id() != c.matte_id()
                && g.kind == "cutout"
                && g.asset == c.asset
                && g.local(first) == c.local(first),
            "保护层需要同一原片、同一时间的另一主体蒙版"
        );
    }
    let shade = v["shade"].as_f64().unwrap_or(0.) as f32;
    let expand = v["expand"].as_f64().unwrap_or(4.) as f32;
    let clean = v["reference"].as_i64().map(|n| c.local(n));
    if let Some(f) = clean {
        ensure!(
            f >= 0 && f < p.frames(p.asset(&c.asset)?),
            "干净帧不在原片内"
        );
    }
    let book = Book {
        overlay: v["overlay"] == true,
        scenes: vec![],
        method: v["method"].as_str().unwrap_or("texture").into(),
        padding: expand,
        reach: shade,
        reference: clean,
        protect: guard.clone(),
        elapsed: 0,
    };
    let mut l = Lift {
        local_align: v["localAlign"].as_bool().unwrap_or(!book.overlay),
        strength: v["strength"].as_f64().unwrap_or(0.) as f32,
        shift: if v["shift"].is_array() {
            serde_json::from_value(v["shift"].clone())?
        } else {
            [0.; 2]
        },
        mode: v["mode"].as_str().unwrap_or("lift").to_string(),
        replace: v["replace"].as_str().unwrap_or("").to_string(),
        first: lo,
        end: hi,
        book: Arc::new(book),
        guard,
        expand,
        shade,
    };
    l.check(p, &c)?;
    let windows = plate_windows(&c, lo, hi);
    ensure!(!windows.is_empty(), "区间没有可用主体，请补一个轮廓参考");
    let total = windows.iter().map(|(a, b)| b - a).sum::<i64>() as f64;
    let mut done = 0.;
    let mut media = Media::linear();
    let mut size = 0;
    let mut reused = 0;
    for (i, &(a, b)) in windows.iter().enumerate() {
        let n = (b - a) as f64;
        let prefix = format!("补底 {}/{} · 源帧 {}–{}", i + 1, windows.len(), a, b - 1);
        let (s, warm) = build_scene(p, &c, a, b, &l, &mut media, |r, msg| {
            progress((done + n * r) / total, &format!("{prefix} · {msg}"))
        })
        .with_context(|| format!("{prefix}，请检查主体轮廓与参考帧"))?;
        done += n;
        reused += usize::from(warm);
        size += s.data.len() + s.poses.len() * std::mem::size_of::<Pose>();
        ensure!(
            size < 320 << 20,
            "压缩底图已达 320 MiB，源帧 {a} 之后请另设范围"
        );
        Arc::get_mut(&mut l.book).unwrap().scenes.push(Arc::new(s));
    }
    Arc::get_mut(&mut l.book).unwrap().elapsed = start.elapsed().as_millis() as u64;
    let mut info = l.brief(&c);
    info["reusedScenes"] = reused.into();
    progress(1., "写入底图")?;
    c.lift = Some(l);
    let target = p.clips.iter_mut().find(|a| a.id == id).unwrap();
    *target = c;
    if v["showBase"] == true {
        for x in &mut p.clips {
            if x.id == base.id {
                x.hidden = false
            }
        }
    }
    Ok(info)
}
