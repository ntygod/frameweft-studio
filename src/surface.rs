//! Bake the original exemplar, stroke matte and cleaned paint *once*, in
//! front-facing coordinates. Only this small atlas travels with the project.
//! The renderer estimates a fresh light/occlusion field in the chart.
mod amber;
pub mod art;
mod ground;
mod imprint;
pub(crate) mod numerals;
pub(crate) mod inspection;
pub mod mapping;
pub mod screen;
pub(crate) use ground::Ground;
mod optics;
mod overlay;
mod painted;
mod passage;
mod rules;
mod segments;
mod stroke;
mod transmission;
use crate::{
    homography::*,
    media::*,
    model::*,
    plane::{Optics, Plane, Quad},
};
use anyhow::{Context, Result, ensure};
use image::{ImageEncoder, Rgba, RgbaImage};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, OnceLock};
use windows::Win32::Security::Cryptography::{CRYPT_STRING_BASE64, CryptStringToBinaryA};

type Color = [f32; 3];
#[inline]
fn lum(a: Color) -> f32 {
    a[0] * 0.299 + a[1] * 0.587 + a[2] * 0.114
}
#[inline]
fn d(a: Color, b: Color) -> Color {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
#[inline]
fn add(a: Color, b: Color) -> Color {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
#[inline]
fn mul(a: Color, s: f32) -> Color {
    [a[0] * s, a[1] * s, a[2] * s]
}
#[inline]
fn lerp(a: Color, b: Color, s: f32) -> Color {
    add(a, mul(d(b, a), s))
}
#[inline]
fn dot(a: Color, b: Color) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
#[inline]
fn norm(a: Color) -> f32 {
    dot(a, a) / 3.
}
#[inline]
fn length(a: Color) -> f32 {
    norm(a).sqrt()
}
#[inline]
fn pixel(a: Color, v: u8) -> Rgba<u8> {
    Rgba([
        (a[0] + 0.5) as u8,
        (a[1] + 0.5) as u8,
        (a[2] + 0.5) as u8,
        v,
    ])
}
#[inline]
fn smooth(t: f32) -> f32 {
    let v = t.clamp(0., 1.);
    v * v * (3. - 2. * v)
}
#[inline(always)]
pub(crate) fn read(im: &RgbaImage, x: f32, y: f32) -> [f32; 4] {
    let u = x.clamp(0., (im.width() as f32 - 1.001).max(0.));
    let v = y.clamp(0., (im.height() as f32 - 1.001).max(0.));
    let (i, j) = (u as u32, v as u32);
    let (x, y) = (u - i as f32, v - j as f32);
    let (r, d) = ((i + 1).min(im.width() - 1), (j + 1).min(im.height() - 1));
    let (a, b, c, e) = (im[(i, j)].0, im[(r, j)].0, im[(i, d)].0, im[(r, d)].0);
    std::array::from_fn(|k| {
        let u = a[k] as f32 + (b[k] as f32 - a[k] as f32) * x;
        let v = c[k] as f32 + (e[k] as f32 - c[k] as f32) * x;
        u + (v - u) * y
    })
}
#[inline]
fn rgb4(a: [f32; 4]) -> Color {
    [a[0], a[1], a[2]]
}
#[derive(Serialize, Deserialize, Debug, Clone, Copy)]
pub struct Source {
    pub f: i64,
    pub q: Quad,
}
#[derive(Debug, PartialEq)]
struct Exemplar {
    path: std::path::PathBuf,
    stamp: (u64, std::time::SystemTime),
    dims: (u32, u32),
    rate: crate::clock::Rate,
    source: i64,
    quad: Quad,
    method: String,
    ink: String,
    halo: f32,
}
#[derive(Serialize, Deserialize, Debug, Default)]
pub struct Atlas {
    pub data: String,
    pub ink: String,
    pub clean: Vec<i64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    samples: Vec<Source>,
    pub used: u32,
    pub pixels: u32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) graded_paper: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    solid_paper: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) ink_ramp: Vec<[u8; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) paint_area: Option<[f32; 4]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) estimates: Option<crate::cue::Matte>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    relief: Option<painted::Relief>,
    #[serde(skip)]
    exemplar: Option<Exemplar>,
    #[serde(skip)]
    decoded: OnceLock<Arc<Layers>>,
    #[serde(skip)]
    substrate: OnceLock<Color>,
    #[serde(skip)]
    board: OnceLock<painted::Board>,
    #[serde(skip)]
    guide: OnceLock<Guide>,
    #[serde(skip)]
    overlay: OnceLock<Option<Box<overlay::Stencil>>>,
}
#[derive(Debug)]
struct Layers {
    old: RgbaImage,
    paint: RgbaImage,
}
impl Atlas {
    fn guide(&self, layers: &Layers) -> &Guide {
        self.guide
            .get_or_init(|| Guide::new(&layers.old, &layers.paint, self.graded_paper))
    }

    fn pack(layers: Layers, ink: Color, clean: Vec<i64>, used: u32, pixels: u32) -> Result<Self> {
        let (w, h) = layers.old.dimensions();
        let mut rgba = layers.old.as_raw().clone();
        rgba.extend_from_slice(layers.paint.as_raw());
        let mut data = vec![];
        image::codecs::png::PngEncoder::new(&mut data).write_image(
            &rgba,
            w,
            h * 2,
            image::ExtendedColorType::Rgba8,
        )?;
        Ok(Self {
            data: crate::mcp::base64(&data)?,
            ink: format!(
                "#{:02x}{:02x}{:02x}",
                ink[0] as u8, ink[1] as u8, ink[2] as u8
            ),
            clean,
            samples: vec![],
            used,
            pixels,
            graded_paper: false,
            solid_paper: false,
            ink_ramp: vec![],
            paint_area: None,
            estimates: None,
            relief: None,
            exemplar: None,
            substrate: OnceLock::new(),
            board: OnceLock::new(),
            guide: OnceLock::new(),
            overlay: OnceLock::new(),
            decoded: OnceLock::from(Arc::new(layers)),
        })
    }
    fn layers(&self) -> Result<&Layers> {
        if self.decoded.get().is_none() {
            let mut bytes = vec![0u8; self.data.len()];
            let mut n = bytes.len() as u32;
            // Decoding base64 cannot produce more bytes than its ASCII input.
            unsafe {
                CryptStringToBinaryA(
                    self.data.as_bytes(),
                    CRYPT_STRING_BASE64,
                    Some(bytes.as_mut_ptr()),
                    &mut n,
                    None,
                    None,
                )?
            };
            bytes.truncate(n as usize);
            let mut file = image::ImageReader::with_format(
                std::io::Cursor::new(bytes),
                image::ImageFormat::Png,
            );
            let mut limits = image::Limits::default();
            limits.max_image_width = Some(1536);
            limits.max_image_height = Some(3072);
            limits.max_alloc = Some(32 << 20);
            file.limits(limits);
            let frame = file.decode()?.into_rgba8();
            let w = frame.width();
            let mut pixels = frame.into_raw();
            let h = pixels.len() as u32 / (w * 8);
            ensure!(
                w >= 4 && h >= 4 && pixels.len() == (w * h * 8) as usize,
                "平面底图损坏"
            );
            let paint = RgbaImage::from_raw(w, h, pixels.split_off((w * h * 4) as usize)).unwrap();
            let old = RgbaImage::from_raw(w, h, pixels).unwrap();
            let _ = self.decoded.set(Arc::new(Layers { old, paint }));
        }
        Ok(self.decoded.get().unwrap())
    }
    fn substrate(&self, mask: &RgbaImage) -> Color {
        *self.substrate.get_or_init(|| {
            let samples: Vec<_> = mask
                .pixels()
                .step_by(7)
                .filter(|p| p[3] >= 224)
                .map(|p| [p[0] as f32, p[1] as f32, p[2] as f32])
                .collect();
            median(&samples)
        })
    }
    /// For type fitting only. Exclude the trim and the surrounding scene
    /// from the assumed paper and shadow of an explicitly painted sign.
    pub(crate) fn isolate_paint(&self, views: &mut [Vec<Color>], w: usize, h: usize) -> Result<()> {
        let mask = &self.layers()?.paint;
        let paper = self.substrate(mask);
        let isolated = self
            .estimates
            .as_ref()
            .map(|_| rgb(&self.ink).map(f32::from));
        for tile in views {
            for (i, pixel) in tile.iter_mut().enumerate() {
                let x = ((i % w) * mask.width() as usize / w) as u32;
                let y = ((i / w) * mask.height() as usize / h) as u32;
                let sample = mask[(x, y)];
                if let Some(ink) = isolated {
                    // Preserve the silhouette but remove changes of
                    // substrate colour from the style measurement.
                    let ground = rgb4(sample.0.map(f32::from));
                    let axis = d(ink, ground);
                    let amount = dot(d(*pixel, ground), axis) / dot(axis, axis).max(400.);
                    *pixel = lerp(paper, ink, amount.clamp(0., 1.) * sample[3] as f32 / 255.);
                } else {
                    *pixel = lerp(paper, *pixel, sample[3] as f32 / 255.);
                }
            }
        }
        Ok(())
    }
    pub fn bytes(&self) -> usize {
        self.data.capacity()
            + self.estimates.as_ref().map_or(0, |m| m.len())
            + self
                .overlay
                .get()
                .and_then(Option::as_deref)
                .map_or(0, overlay::Stencil::bytes)
            + self.guide.get().map_or(0, |g| g.w * g.h * 24)
            + self
                .decoded
                .get()
                .map_or(0, |l| l.old.as_raw().capacity() * 2)
    }
}
struct Chart {
    w: usize,
    h: usize,
    pad: usize,
}
impl Chart {
    fn at(&self, x: usize, y: usize) -> [f32; 2] {
        [
            (2. * (x as f32 + 0.5 - self.pad as f32) / (self.w - 2 * self.pad) as f32) - 1.,
            (2. * (y as f32 + 0.5 - self.pad as f32) / (self.h - 2 * self.pad) as f32) - 1.,
        ]
    }
    fn inside(&self, i: usize) -> bool {
        let (x, y) = (i % self.w, i / self.w);
        x >= self.pad && y >= self.pad && x < self.w - self.pad && y < self.h - self.pad
    }
    fn extract(&self, im: &RgbaImage, q: Quad) -> Vec<Color> {
        let warp = H::new(sized(q, im.width() as f32, im.height() as f32));
        (0..self.h * self.w)
            .map(|i| {
                let [u, v] = self.at(i % self.w, i / self.w);
                let [x, y] = warp.at(u, v);
                rgb4(read(im, x - 0.5, y - 0.5))
            })
            .collect()
    }
}
fn quantile(mut a: Vec<f32>, q: f32) -> f32 {
    if a.is_empty() {
        return 0.;
    }
    let i = ((a.len() - 1) as f32 * q) as usize;
    *a.select_nth_unstable_by(i, |x, y| x.total_cmp(y)).1
}
fn median(v: &[Color]) -> Color {
    std::array::from_fn(|k| quantile(v.iter().map(|a| a[k]).collect(), 0.5))
}
fn mask(
    chart: &Chart,
    raw: &[Color],
    method: &str,
    halo: f32,
    custom: Color,
    ground: Option<&Ground>,
) -> (Vec<f32>, Color) {
    let Chart { w, h, .. } = *chart;
    if method == "none" {
        // A fresh inscription has no original ink. Start with a legible
        // neutral against the material, and avoid running the erase pass.
        let levels = (0..raw.len())
            .step_by(3)
            .filter(|&i| chart.inside(i))
            .map(|i| lum(raw[i]))
            .collect();
        return (
            vec![0.; raw.len()],
            if quantile(levels, 0.5) > 126. {
                [23., 24., 26.]
            } else {
                [245., 245., 242.]
            },
        );
    }
    if let Some(paper) = ground {
        let mut dist = vec![10000.; w * h];
        let mut counts = vec![0usize; h];
        let rows = paper.letter_rows(raw, w, h, chart.pad);
        for (i, &color) in raw.iter().enumerate() {
            if !chart.inside(i) || !rows.contains(&(i / w)) {
                continue;
            }
            let [x, y] = chart.at(i % w, i / w);
            let coverage = paper.coverage(color, 0.5 * (x + 1.), 0.5 * (y + 1.));
            if coverage > 0.27 {
                dist[i] = 0.;
                counts[i / w] += usize::from(coverage > 0.43);
            }
        }
        // Keep the full horizontal feather between adjacent strokes. Fade
        // vertically at the measured cap and baseline before reaching trim.
        let printed = |&n: &usize| n * 20 >= w - 2 * chart.pad;
        if let (Some(top), Some(bottom)) = (
            counts.iter().position(printed),
            counts.iter().rposition(printed),
        ) {
            let roll = ((bottom - top) as f32 * 0.038).clamp(2., 6.);
            // A terminal can be narrower than 5% of the line. Follow a
            // connected stroke a little past the shared cap or baseline,
            // without opening the entire horizontal rule to the repair.
            let mut ends = vec![[top, bottom]; w];
            for (x, [a, b]) in ends.iter_mut().enumerate() {
                let occupied = |y: usize| dist[y * w + x] == 0.;
                let halo = |y| {
                    let [u, v] = chart.at(x, y);
                    paper.overshoot(raw[y * w + x], u, v)
                };
                if occupied(top) && occupied((top + 1).min(bottom)) {
                    while *a > rows.start && top - *a < roll as usize && occupied(*a - 1) {
                        *a -= 1;
                    }
                    *a = a.saturating_sub(1).max(rows.start);
                    if let Some(y) = (a.saturating_sub(2).max(rows.start)..*a).find(|&y| halo(y)) {
                        *a = y.saturating_sub(1).max(rows.start);
                    }
                }
                if occupied(bottom) && occupied(bottom.saturating_sub(1).max(top)) {
                    while *b + 1 < rows.end && *b - bottom < roll as usize && occupied(*b + 1) {
                        *b += 1;
                    }
                    *b = (*b + 1).min(rows.end - 1);
                    if let Some(y) = (*b + 1..(*b + 3).min(rows.end)).rev().find(|&y| halo(y)) {
                        *b = (y + 1).min(rows.end - 1);
                    }
                }
            }
            let mut alpha = feather(chart, dist, halo, 1.35 + halo * 0.68);
            for (y, row) in alpha.chunks_exact_mut(w).enumerate() {
                for (a, &[t, b]) in row.iter_mut().zip(&ends) {
                    let span = (y as f32 - t as f32).min(b as f32 - y as f32);
                    *a *= smooth(0.5 + span / roll);
                }
            }
            return (alpha, paper.ink);
        }
        return (feather(chart, dist, halo, 1.35 + halo * 0.68), paper.ink);
    }
    let bg = median(
        &(0..w * h)
            .step_by(3)
            .filter(|&i| !chart.inside(i))
            .map(|i| raw[i])
            .collect::<Vec<_>>(),
    );
    let mut candidates = Vec::new();
    let mut values = vec![0.; raw.len()];
    for (i, &a) in raw.iter().enumerate() {
        if !chart.inside(i) {
            continue;
        }
        let delta = d(a, bg);
        let power = match method {
            "dark" => -lum(delta),
            "light" => lum(delta),
            "ink" => 255. - length(d(a, custom)) * 2.,
            _ => length(delta),
        };
        values[i] = power;
        candidates.push(power);
    }
    let peak = quantile(candidates, 0.96).max(15.);
    let ink = if method == "ink" {
        custom
    } else {
        let src = (0..w * h)
            .filter(|&i| values[i] >= peak * 0.87)
            .map(|i| raw[i])
            .collect::<Vec<_>>();
        if src.is_empty() { custom } else { median(&src) }
    };
    // Two-pass chamfer distance keeps a soft boundary outside both the
    // antialiased stem and any dark outline or offset shadow.
    let mut dist = vec![10000f32; w * h];
    for i in 0..w * h {
        let core = match method {
            "all" => true,
            "none" => false,
            "ink" => length(d(raw[i], custom)) < 48.,
            _ => {
                values[i] > (peak * 0.41).max(12.)
                    && length(d(raw[i], ink)) < (peak * 0.67).max(22.)
            }
        };
        if chart.inside(i) && core {
            dist[i] = 0.
        }
    }
    let extra = if method == "all" { 0. } else { halo };
    (feather(chart, dist, extra, 1.35), ink)
}

fn feather(chart: &Chart, mut dist: Vec<f32>, extra: f32, fade: f32) -> Vec<f32> {
    let Chart { w, h, pad } = *chart;
    for i in w + 1..w * (h - 1) - 1 {
        dist[i] = dist[i]
            .min(dist[i - 1].min(dist[i - w]) + 1.)
            .min(dist[i - w - 1].min(dist[i - w + 1]) + 1.414);
    }
    for i in (w + 1..w * (h - 1) - 1).rev() {
        dist[i] = dist[i]
            .min(dist[i + 1].min(dist[i + w]) + 1.)
            .min(dist[i + w + 1].min(dist[i + w - 1]) + 1.414);
    }
    for i in 0..dist.len() {
        dist[i] = if chart.inside(i) {
            smooth((extra + 1.35 - dist[i]) / fade)
        } else {
            0.
        }
    }
    debug_assert!(pad >= 2);
    dist
}
// First solve low frequencies. Directional continuation locates isophotes
// across narrow strokes. Successive over-relaxation removes the medial seam.
fn fill(c: &Chart, raw: &[Color], a: &[f32]) -> Vec<Color> {
    let w = c.w;
    let mut out = raw.to_vec();
    let ids = (0..a.len()).filter(|&i| a[i] > 0.).collect::<Vec<_>>();
    if ids.is_empty() {
        return out;
    }
    // Each run has a single pair of clean endpoints. Visit those once for
    // each direction, even when an entire logo covers the chart. The matte
    // is strictly inside the padded chart, so every run has both endpoints.
    let mut weights = vec![0f32; a.len()];
    for &i in &ids {
        out[i] = [0.; 3];
    }
    for k in [1, w, w - 1, w + 1] {
        for &i in &ids {
            let l = i - k;
            if a[l] > 0. {
                continue;
            }
            let mut r = i + k;
            while a[r] > 0. {
                r += k;
            }
            let span = ((r - l) / k) as f32;
            let weight = 1. / ((span * span + 10.) * (100. + norm(d(raw[l], raw[r]))));
            for j in (i..r).step_by(k) {
                out[j] = add(
                    out[j],
                    mul(
                        lerp(raw[l], raw[r], (j - l) as f32 / (r - l) as f32),
                        weight,
                    ),
                );
                weights[j] += weight;
            }
        }
    }
    for &i in &ids {
        out[i] = mul(out[i], 1. / weights[i]);
    }
    let init = out.clone();
    for _ in 0..12 {
        for &i in &ids {
            let u = add(add(out[i - 1], out[i + 1]), add(out[i - w], out[i + w]));
            out[i] = lerp(out[i], lerp(mul(u, 0.25), init[i], 0.05), 1.44);
        }
    }
    if ids.len() < 40 || ids.len() * 100 > raw.len() * 70 {
        return out;
    }
    // PatchMatch high-frequency transfer. Only compare & vote inside the
    // erased strokes. Keep the low frequencies from the structural solve.
    let mut allowed = vec![false; a.len()];
    let mut pool = vec![];
    for y in 3..c.h - 3 {
        for x in 3..w - 3 {
            let i = x + y * w;
            if (i - 3 * w..=i + 3 * w)
                .step_by(w)
                .all(|j| a[j - 3..=j + 3].iter().all(|v| *v == 0.))
            {
                allowed[i] = true;
                pool.push(i)
            }
        }
    }
    if pool.len() < 16 {
        return out;
    }
    let mut seed = 713u32;
    let mut next = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed as usize
    };
    let mut offsets = vec![0isize; raw.len()];
    let mut cost = vec![f32::MAX; raw.len()];
    let low: Vec<_> = (0..3)
        .map(|k| average(&out.iter().map(|a| a[k]).collect::<Vec<_>>(), w, 7))
        .collect();
    let mut result = out.clone();
    for turn in 0..4 {
        let reverse = turn % 2 != 0;
        for r in 0..ids.len() {
            let i = ids[if reverse { ids.len() - 1 - r } else { r }];
            let delta = if reverse { 1isize } else { -1 };
            let (l, u, j) = (
                offsets[i.wrapping_add_signed(delta)],
                offsets[i.wrapping_add_signed(delta * w as isize)],
                offsets[i],
            );
            cost[i] = f32::MAX;
            let mut check = |j: usize| {
                if j >= allowed.len() || !allowed[j] {
                    return;
                }
                let off = j as isize - i as isize;
                let mut e = norm(d(out[i], raw[j]))
                    + 160. * (off != u) as u8 as f32
                    + 160. * (off != l) as u8 as f32;
                e += ((i % w).abs_diff(j % w) + (i / w).abs_diff(j / w)) as f32 * 0.22;
                for k in [0, 2, 4, 6] {
                    let x = i + (k * w) - 3 * w;
                    let y = j + (k * w) - 3 * w;
                    for m in [0, 2, 4, 6] {
                        let q = x + m - 3;
                        e += norm(d(result[q], raw[y + m - 3]))
                            * (if a[q] == 0. { 2.8 } else { 0.22 });
                    }
                    if e >= cost[i] {
                        return;
                    }
                }
                cost[i] = e;
                offsets[i] = j as isize - i as isize;
            };
            check(i.wrapping_add_signed(j));
            check(i.wrapping_add_signed(l));
            check(i.wrapping_add_signed(u));
            check(pool[next() % pool.len()]);
            for radius in [24, 6, 2] {
                let m = next() % (radius * 2 + 1);
                let n = next() % (radius * 2 + 1);
                check(i.wrapping_add_signed(j + (m + w * n) as isize - ((1 + w) * radius) as isize))
            }
        }
        for &i in &ids {
            let j = i.wrapping_add_signed(offsets[i]);
            let lo = std::array::from_fn(|k| low[k][j]);
            // A donor crossing a strong edge already carries the same
            // contrast as the structural solve. Adding both in full creates
            // a dark outline on one side and a bright outline on the other.
            let detail = d(raw[j], lo);
            let available = dot(d(raw[j], out[i]), detail) / dot(detail, detail).max(1.);
            let strong = smooth((length(detail) - 2.) / 9.);
            let gain = 1. + strong * (available.clamp(0., 1.) - 1.);
            result[i] = add(out[i], mul(detail, gain));
        }
    }
    rules::continue_edges(c, raw, a, &mut result);
    result
}

// Match a nearby clean exposure on *unmasked* paint. Only take samples that
// are consistent with the local underlying material, never the whole frame.
fn transfer(
    chart: &Chart,
    raw: &[Color],
    alpha: &[f32],
    clean: &[Color],
    result: &mut [Color],
    votes: &mut [u8],
    manual: bool,
) -> Option<Color> {
    let ids = (0..raw.len())
        .step_by(3)
        .filter(|&i| alpha[i] == 0.)
        .collect::<Vec<_>>();
    let bias = median(&ids.iter().map(|&i| d(raw[i], clean[i])).collect::<Vec<_>>());
    let error = quantile(
        ids.iter()
            .map(|&i| length(d(d(raw[i], clean[i]), bias)))
            .collect(),
        0.72,
    );
    if !manual && (length(bias) > 57. || error > 19.) {
        return None;
    }
    let mut valid = vec![];
    let mut expected = 0;
    let mut remaining = 0;
    for i in 0..alpha.len() {
        if alpha[i] == 0. || !chart.inside(i) {
            continue;
        }
        let b = add(clean[i], bias);
        let dev = length(d(raw[i], result[i]));
        let e = length(d(b, result[i]));
        if dev > 36. {
            expected += 1;
            // A slightly misregistered copy can expose enough blank
            // material to win the vote and still leave the old strokes.
            let ink = d(raw[i], result[i]);
            if dot(d(b, result[i]), ink) > 0.46 * dot(ink, ink) {
                remaining += 1;
            }
        }
        if manual || e < 21. + error * 0.55 && e < dev * 0.63 + 12. {
            valid.push((i, b, dev > 36.))
        }
    }
    if !manual
        && (expected < 15
            || remaining * 4 > expected
            || valid.iter().filter(|v| v.2).count() * 2 < expected)
    {
        return None;
    }
    for (i, b, _) in valid {
        votes[i] += 1;
        result[i] = lerp(result[i], b, 1. / votes[i] as f32)
    }
    Some(bias)
}
fn panel_paper(chart: &Chart, raw: &[Color], alpha: &mut [f32]) -> Vec<Color> {
    let pad = chart.pad;
    let width = chart.w - 2 * pad;
    let height = chart.h - 2 * pad;
    let ring = (height.min(width) as f32 * 0.098).max(1.4);
    let mut stops: [Vec<Color>; 4] = Default::default();
    for (i, a) in alpha.iter_mut().enumerate() {
        let (x, y) = (i % chart.w, i / chart.w);
        let dist = x.min(chart.w - 1 - x).min(y.min(chart.h - 1 - y)) as f32 + 0.5 - pad as f32;
        let [u, v] = chart.at(x, y);
        *a = smooth((dist / ring - 0.25) / 0.86);
        if (dist - ring).abs() <= 1. {
            stops[usize::from(u > 0.) + 2 * usize::from(v > 0.)].push(raw[i]);
        }
    }
    let tone = stops.map(|v| median(&v));
    (0..raw.len())
        .map(|i| {
            let [u, v] = chart.at(i % chart.w, i / chart.w);
            let x = (u + 1.) * 0.5;
            lerp(
                lerp(tone[0], tone[1], x),
                lerp(tone[2], tone[3], x),
                (v + 1.) * 0.5,
            )
        })
        .collect()
}
pub fn bake(p: &Project, parent: &Clip, c: &Clip, plane: &mut Plane, search: bool) -> Result<()> {
    bake_with_media(p, parent, c, plane, search, &mut Media::default())
}

pub(crate) fn bake_with_media(
    p: &Project,
    parent: &Clip,
    c: &Clip,
    plane: &mut Plane,
    search: bool,
    media: &mut Media,
) -> Result<()> {
    let base = plane.at(plane.base).context("缺少原字参考帧")?;
    // Estimate the atlas from actual exposures even if its source frame
    // has no exact presentation time after trimming, retiming or a hold.
    let asset = p.asset(&parent.asset)?;
    let dims = fit(p, asset);
    let origin = parent.local(c.start) - c.local(c.start);
    // Creating a plane immediately followed by a track used to decode
    // and inpaint its atlas twice, even on long-GOP media. Reuse only an
    // exact in-process match, never a plate carried over from a relink.
    let exemplar = signature(asset).map(|stamp| Exemplar {
        path: asset.path.clone(),
        stamp,
        dims,
        rate: p.rate(),
        source: origin + base.f,
        quad: base.q,
        method: plane.method.clone(),
        ink: plane.ink.clone(),
        halo: plane.halo,
    });
    let (lo, hi) = c.bounds();
    let available = |f| (0..p.frames(asset)).contains(&(origin + f));
    let candidates = search
        && plane.method != "none"
        && parent.kind == "video"
        && (available(lo - 1) || available(hi));
    if !candidates
        && plane.clean.is_none()
        && plane.atlas.clean.is_empty()
        && exemplar.is_some()
        && plane.atlas.exemplar == exemplar
    {
        return Ok(());
    }
    let mut last = base.f;
    let mut load = |f| {
        let reverse = f < last;
        last = f;
        media.measured(asset, origin + f, p.rate(), dims.0, dims.1, reverse)
    };
    let im = load(base.f)?;
    let [w, h] = size(sized(base.q, im.width() as f32, im.height() as f32));
    let factor = (1280. / w.max(h)).min((440000. / (w * h)).sqrt()).min(1.);
    let (width, height) = (
        (w * factor).round().max(8.) as usize,
        (h * factor).round().max(8.) as usize,
    );
    let pad = (width.min(height) / 6).clamp(5, 48);
    let chart = Chart {
        w: width + pad * 2,
        h: height + pad * 2,
        pad,
    };
    let raw = chart.extract(&im, base.q);
    let ground = if plane.method == "auto" && plane.clean.is_none() && plane.mesh.is_none() {
        Ground::estimate(&raw, chart.w, chart.h, chart.pad)
    } else {
        None
    };
    let hint = rgb(&plane.ink).map(f32::from);
    let finish = match plane.method.as_str() {
        "paint" => Some(painted::solve(&chart, &raw, hint)?),
        "auto"
            if plane.clean.is_none()
                && plane.mesh.is_none()
                && ground.as_ref().is_none_or(|g| !g.solid && !g.faint()) =>
        {
            painted::detect(&chart, &raw, hint, ground.is_none())
        }
        _ => None,
    };
    // A low-contrast surface can also contain distinctly coloured strokes.
    // Fit those from their own support instead of the whole illumination ramp.
    let ground = ground.filter(|_| finish.is_none());
    let mut estimates = None;
    let (alpha, ink, mut result, paint_area) = if let Some(finish) = finish {
        estimates = finish.estimates;
        (finish.alpha, finish.ink, finish.paint, Some(finish.area))
    } else {
        let (mut alpha, ink) = mask(
            &chart,
            &raw,
            &plane.method,
            factor * plane.halo,
            hint,
            ground.as_ref(),
        );
        let result = if plane.method == "none" {
            raw.clone()
        } else if plane.method == "panel" {
            panel_paper(&chart, &raw, &mut alpha)
        } else if let Some(g) = ground.as_ref().filter(|g| !g.faint()) {
            // The trim just outside a label may be darker than its letters.
            // Use the same measured support for ink polarity and for filling.
            (0..raw.len())
                .map(|i| {
                    let [x, y] = chart.at(i % chart.w, i / chart.w);
                    g.at(0.5 * (x + 1.), 0.5 * (y + 1.))
                })
                .collect()
        } else {
            fill(&chart, &raw, &alpha)
        };
        (alpha, ink, result, None)
    };
    let mut votes = vec![0u8; raw.len()];
    let mut clean = vec![];
    let mut samples = vec![];
    if let Some(a) = plane.clean {
        let source = load(a.f)?;
        let paint = chart.extract(&source, a.q);
        transfer(&chart, &raw, &alpha, &paint, &mut result, &mut votes, true);
        clean.push(a.f);
    } else if candidates && (paint_area.is_none() || plane.method == "auto" && estimates.is_some())
    {
        // Outside the edit look for the same surface without the old ink.
        // Register on its surround; the missing text must not attract the fit.
        let mut gaps = vec![];
        for (t, dir) in [(lo, -1), (hi - 1, 1)] {
            if !available(t + dir) {
                continue;
            }
            let Some(hit) = plane.at(t) else {
                continue;
            };
            let anchor = pyramid(&*load(t)?);
            let mut tracker = Template::new(&anchor, hit.q, plane.margin.max(0.28));
            tracker.surround();
            let mut accepted = 0;
            for step in 1..=8 {
                let n = t + dir * step;
                if !available(n) {
                    break;
                }
                let frame = load(n)?;
                // Do not jump a cut in search of a superficially similar donor.
                let Some((q, score, _)) = tracker.track(&pyramid(&frame)) else {
                    break;
                };
                // Chart extraction clamps at the image boundary. A sign
                // leaving the frame can then appear to have a clean plate
                // made from a single column of pixels.
                if score <= 0.39 || q.iter().flatten().any(|x| !(0.0..=1.).contains(x)) {
                    break;
                }
                let candidate = chart.extract(&frame, q);
                let Some(bias) = transfer(
                    &chart,
                    &raw,
                    &alpha,
                    &candidate,
                    &mut result,
                    &mut votes,
                    false,
                ) else {
                    continue;
                };
                if estimates.is_some() {
                    if samples.is_empty() {
                        for (i, &a) in alpha.iter().enumerate() {
                            if a > 0. && votes[i] == 0 {
                                gaps.push((i, add(candidate[i], bias), None));
                            }
                        }
                    } else {
                        for (i, last, pair) in &mut gaps {
                            let next = add(candidate[*i], bias);
                            if pair.is_none() && votes[*i] == 0 {
                                *pair = painted::agree(*last, next, ink, raw[*i]);
                            }
                            *last = next;
                        }
                    }
                }
                samples.push(Source { f: n, q });
                clean.push(n);
                accepted += 1;
                if accepted >= 2 {
                    break;
                }
            }
        }
        // Resolve gaps only after the regular transfers. A pair must not
        // change how a later frame is judged against the original plate.
        for (i, _, pair) in gaps {
            if let Some(color) = pair
                && votes[i] == 0
            {
                result[i] = color;
                votes[i] = 2;
            }
        }
    }
    let old = RgbaImage::from_fn(width as u32, height as u32, |x, y| {
        pixel(raw[(x as usize + pad) + (y as usize + pad) * chart.w], 255)
    });
    let paint = RgbaImage::from_fn(width as u32, height as u32, |x, y| {
        let i = (x as usize + pad) + (y as usize + pad) * chart.w;
        pixel(result[i], (alpha[i] * 255. + 0.5) as u8)
    });
    let used = votes.iter().filter(|&&x| x > 0).count() as u32;
    let pixels = alpha.iter().filter(|&&a| a > 0.).count() as u32;
    let mut atlas = Atlas::pack(Layers { old, paint }, ink, clean, used, pixels)?;
    atlas.graded_paper = ground.is_some() && samples.is_empty();
    if atlas.graded_paper && ground.as_ref().is_some_and(|g| !g.faint()) {
        atlas.ink_ramp =
            imprint::measure_ramp(&im, base.q, atlas.layers()?, ink).unwrap_or_default();
    }
    atlas.paint_area = paint_area;
    // A verified donor supersedes the spatial estimate at just the samples
    // it supplied. Zero is unambiguous inside the known repair footprint.
    if let Some(mut codes) = estimates {
        if used > 0 {
            for (i, &count) in votes.iter().enumerate() {
                if count > 0 {
                    let at = (i / chart.w - pad) * width + i % chart.w - pad;
                    codes[at / 4] &= !(3 << (2 * (at % 4)));
                }
            }
        }
        atlas.estimates = Some(crate::cue::Matte::new(codes));
    }
    if paint_area.is_some() && plane.clean.is_none() {
        atlas.relief = painted::Relief::fit(&atlas, ink)?;
    }
    atlas.solid_paper = atlas.graded_paper && ground.as_ref().is_some_and(|g| g.solid);
    atlas.samples = samples;
    atlas.exemplar = exemplar;
    plane.atlas = Arc::new(atlas);
    Ok(())
}

#[derive(Clone, Copy, Default)]
struct Field {
    gain: f32,
    bias: Color,
    visible: f32,
    lost: f32,
    foreground: Option<(Color, f32)>,
}
struct Light {
    w: usize,
    h: usize,
    grid: Vec<Field>,
    crossing: bool,
    exposure: Option<painted::Exposure>,
    lettering: Option<ground::Lettering>,
    paper: Option<Ground>,
    strips: Option<passage::Strips>,
    passage: Option<passage::Passage>,
    blur: f32,
}
fn average(src: &[f32], w: usize, r: usize) -> Vec<f32> {
    let h = src.len() / w;
    let mut tmp = vec![0.; w * h];
    let mut out = vec![0.; w * h];
    // Streaming separable sum with contiguous vertical passes. In
    // particular avoid the column-strided second pass for a wide sign.
    let inv: Vec<_> = (0..w)
        .map(|x| 1. / ((x + r + 1).min(w) - x.saturating_sub(r)) as f32)
        .collect();
    for (row, dst) in src.chunks_exact(w).zip(tmp.chunks_exact_mut(w)) {
        let mut s: f32 = row[..r.min(w)].iter().sum();
        for x in 0..w {
            if x + r < w {
                s += row[x + r]
            }
            if x > r {
                s -= row[x - r - 1]
            }
            dst[x] = s * inv[x];
        }
    }
    let mut acc = vec![0f32; w];
    for y in 0..h + r {
        if y < h {
            for (a, b) in acc.iter_mut().zip(&tmp[y * w..y * w + w]) {
                *a += b
            }
        }
        if y > r * 2 {
            let i = (y - r * 2 - 1) * w;
            for (a, b) in acc.iter_mut().zip(&tmp[i..i + w]) {
                *a -= b
            }
        }
        if y >= r {
            let idx = (y - r) * w;
            let k = 1. / ((y + 1).min(h) - y.saturating_sub(r * 2)) as f32;
            for (a, b) in out[idx..idx + w].iter_mut().zip(&acc) {
                *a = *b * k
            }
        }
    }
    out
}
// The reference side of the robust local correlation is constant, including
// when a new string, font, logo or keyframe is previewed in the same project.
#[derive(Debug)]
struct Guide {
    pigment: Option<ground::Pigment>,
    palette: Option<transmission::Palette>,
    w: usize,
    h: usize,
    div: f32,
    radius: usize,
    points: Vec<Color>,
    bare: Vec<bool>,
    paper: Option<Color>,
    mean: Vec<f32>,
    square: Vec<f32>,
    power: Vec<f32>,
}
fn neighbours(i: usize, w: usize, h: usize) -> [usize; 4] {
    let x = i % w;
    let y = i / w;
    [
        i - x.min(1),
        i + (w - 1 - x).min(1),
        i - w * y.min(1),
        i + w * (h - 1 - y).min(1),
    ]
}
impl Guide {
    fn new(old: &RgbaImage, paint: &RgbaImage, graded: bool) -> Self {
        let [cw, ch] = [old.width() as f32, old.height() as f32];
        let div = (cw * ch / 33000.).sqrt().max(1.25);
        let (w, h) = (
            (cw / div).round().max(6.) as usize,
            (ch / div).round().max(6.) as usize,
        );
        let points: Vec<_> = (0..w * h)
            .map(|i| {
                let u = ((i % w) as f32 + 0.5) / w as f32;
                let v = ((i / w) as f32 + 0.5) / h as f32;
                rgb4(read(old, u * cw - 0.5, v * ch - 0.5))
            })
            .collect();
        let substrate = (0..w * h)
            .step_by(4)
            .map(|i| {
                let x = ((i % w) as f32 + 0.5) * cw / w as f32;
                let y = ((i / w) as f32 + 0.5) * ch / h as f32;
                rgb4(read(paint, x - 0.5, y - 0.5))
            })
            .collect::<Vec<_>>();
        let tone = median(&substrate);
        let paper = (substrate
            .iter()
            .filter(|&&v| length(d(tone, v)) < 8.)
            .count()
            * 10
            > substrate.len() * 9)
            .then_some(tone);
        let radius = (8. / div).round().clamp(3., 8.) as usize;
        let y: Vec<_> = points.iter().map(|&p| lum(p)).collect();
        let power = (0..w * h)
            .map(|i| {
                neighbours(i, w, h)
                    .map(|j| (y[i] - y[j]).abs())
                    .into_iter()
                    .fold(0., f32::max)
            })
            .collect();
        let mean = average(&y, w, radius);
        let square = average(&y.iter().map(|x| x * x).collect::<Vec<_>>(), w, radius);
        Self {
            w,
            h,
            div,
            radius,
            palette: transmission::Palette::new(&points),
            pigment: if graded {
                ground::Pigment::read(&points, w, h)
            } else {
                None
            },
            points,
            paper,
            bare: (0..w * h)
                .map(|i| {
                    let x = ((i % w) as f32 + 0.5) * cw / w as f32;
                    let y = ((i / w) as f32 + 0.5) * ch / h as f32;
                    read(paint, x - 0.5, y - 0.5)[3] < 16.
                })
                .collect(),
            mean,
            square,
            power,
        }
    }
    fn sample(&self, frame: &RgbaImage, warp: H, pose: Option<&crate::bend::Pose>) -> Vec<Color> {
        let mut obs = vec![[0.; 3]; self.w * self.h];
        obs.par_chunks_mut(self.w)
            .with_min_len(18)
            .enumerate()
            .for_each(|(y, row)| {
                let v = (y as f32 + 0.5) / self.h as f32;
                for (x, dst) in row.iter_mut().enumerate() {
                    let u = (x as f32 + 0.5) / self.w as f32;
                    let [l, t] =
                        crate::bend::project(warp, pose.map_or([u, v], |p| p.skin.at([u, v])));
                    *dst = rgb4(read(frame, l - 0.5, t - 0.5))
                }
            });
        obs
    }
    /// Which samples of `sample` fall inside the picture.
    fn inside(&self, frame: &RgbaImage, warp: H, pose: Option<&crate::bend::Pose>) -> Vec<bool> {
        let (fw, fh) = (frame.width() as f32, frame.height() as f32);
        (0..self.w * self.h)
            .map(|i| {
                let u = ((i % self.w) as f32 + 0.5) / self.w as f32;
                let v = ((i / self.w) as f32 + 0.5) / self.h as f32;
                let [l, t] = crate::bend::project(warp, pose.map_or([u, v], |p| p.skin.at([u, v])));
                (0.0..=fw).contains(&l) && (0.0..=fh).contains(&t)
            })
            .collect()
    }
    /// A chart far below the reference size spans several reference cells
    /// per camera pixel, and a distant sign is often softer as well. Next to
    /// sharp cells every soft stroke edge reads as a passing foreground, and
    /// the old word is kept. Blur the reference by the spread that best
    /// explains the visible chart as a whole, so that a local occluder cannot
    /// choose it, and only when the agreement clearly improves.
    fn matched(&self, obs: &[Color], inside: &[bool], warp: H) -> Option<Matched> {
        let (w, h) = (self.w, self.h);
        let [qw, qh] = size(warp.quad());
        let cells = (w as f32 / qw.max(1.)).max(h as f32 / qh.max(1.));
        if cells < 1.6 {
            return None;
        }
        let seen: Vec<_> = obs.iter().map(|&c| lum(c)).collect();
        let agree = |x: &[f32]| {
            let [mut n, mut a, mut b, mut aa, mut bb, mut ab] = [0f64; 6];
            for ((&p, &q), _) in x.iter().zip(&seen).zip(inside).filter(|(_, v)| **v) {
                let (p, q) = (f64::from(p), f64::from(q));
                n += 1.;
                a += p;
                b += q;
                aa += p * p;
                bb += q * q;
                ab += p * q;
            }
            let (va, vb) = (aa - a * a / n.max(1.), bb - b * b / n.max(1.));
            (n >= 64. && va > 0. && vb > 0.).then(|| ((ab - a * b / n) / (va * vb).sqrt()) as f32)
        };
        // Three box passes of radius r spread by sqrt(r (r + 1)) cells.
        let blur = |x: &[f32], r: usize| average(&average(&average(x, w, r), w, r), w, r);
        let stock: Vec<_> = self.points.iter().map(|&c| lum(c)).collect();
        let base = agree(&stock)?;
        let mut best = (0, base);
        for r in 1..=((2.5 * cells).ceil() as usize).min(16) {
            if let Some(v) = agree(&blur(&stock, r))
                && v > best.1
            {
                best = (r, v);
            }
        }
        if best.0 == 0 || best.1 < base + 0.02 {
            return None;
        }
        let mut points = vec![[0.; 3]; w * h];
        for k in 0..3 {
            let channel: Vec<_> = self.points.iter().map(|c| c[k]).collect();
            for (p, v) in points.iter_mut().zip(blur(&channel, best.0)) {
                p[k] = v;
            }
        }
        let y: Vec<_> = points.iter().map(|&p| lum(p)).collect();
        let power = (0..w * h)
            .map(|i| {
                neighbours(i, w, h)
                    .map(|j| (y[i] - y[j]).abs())
                    .into_iter()
                    .fold(0., f32::max)
            })
            .collect();
        let mean = average(&y, w, self.radius);
        let square = average(&y.iter().map(|x| x * x).collect::<Vec<_>>(), w, self.radius);
        Some(Matched {
            points,
            mean,
            square,
            power,
        })
    }
}
/// Reference cells blurred to the spread of one observation.
struct Matched {
    points: Vec<Color>,
    mean: Vec<f32>,
    square: Vec<f32>,
    power: Vec<f32>,
}
struct Memo {
    owner: std::sync::Weak<Atlas>,
    q: Quad,
    sweep: Option<optics::Sweep>,
    protect: f32,
    score: f32,
    support: Vec<f32>,
    obs: Vec<Color>,
    light: Arc<Light>,
}
impl Light {
    #[allow(clippy::too_many_arguments)]
    fn fit(
        g: &Guide,
        obs: &[Color],
        inside: &[bool],
        warp: H,
        protect: f32,
        score: f32,
        pose: Option<&crate::bend::Pose>,
        bare: bool,
        enamel: bool,
    ) -> Self {
        let fabric = pose.is_some();
        let Guide {
            w, h, div, radius, ..
        } = *g;
        let min_side = size(warp.quad()).into_iter().fold(f32::MAX, f32::min);
        let tiny = smooth((49. - min_side) / 25.);
        // A small, soft chart is compared with an equally soft reference.
        let matched = if tiny > 0. && !fabric && !bare && (protect > 0. || enamel) {
            g.matched(obs, inside, warp)
        } else {
            None
        };
        let (points, mean, square, power) = match &matched {
            Some(m) => (&m.points, &m.mean, &m.square, &m.power),
            None => (&g.points, &g.mean, &g.square, &g.power),
        };
        // Samples beyond the picture edge repeat the border pixel. They are
        // missing data, never evidence for or against a foreground, so all
        // local statistics use the visible cells only.
        let full = inside.iter().all(|&v| v);
        let cells = inside.iter().filter(|&&v| v).count();
        let local = |x: &[f32], r: usize| {
            if full {
                return average(x, w, r);
            }
            let kept: Vec<_> = x
                .iter()
                .zip(inside)
                .map(|(&a, &v)| if v { a } else { 0. })
                .collect();
            let support: Vec<_> = inside.iter().map(|&v| f32::from(u8::from(v))).collect();
            average(&kept, w, r)
                .into_iter()
                .zip(average(&support, w, r))
                .map(|(a, n)| if n > 1e-3 { a / n } else { 0. })
                .collect::<Vec<_>>()
        };
        let pairs: Vec<_> = points.iter().copied().zip(obs.iter().copied()).collect();
        let (s, xx) = if full {
            (mean.clone(), square.clone())
        } else {
            let y: Vec<_> = points.iter().map(|&a| lum(a)).collect();
            let y2: Vec<_> = y.iter().map(|a| a * a).collect();
            (local(&y, radius), local(&y2, radius))
        };
        let ys: Vec<_> = obs.iter().map(|&a| lum(a)).collect();
        let (t, (yy, xy)) = rayon::join(
            || local(&ys, radius),
            || {
                rayon::join(
                    || local(&ys.iter().map(|a| a * a).collect::<Vec<_>>(), radius),
                    || {
                        local(
                            &pairs
                                .iter()
                                .map(|&(a, b)| lum(a) * lum(b))
                                .collect::<Vec<_>>(),
                            radius,
                        )
                    },
                )
            },
        );
        let mut likely = vec![0.; pairs.len()];
        let mut blocked = vec![0.; pairs.len()];
        let mut enough = 0;
        for i in 0..w * h {
            if !inside[i] {
                continue;
            }
            let a = (xx[i] - s[i] * s[i]).max(0.);
            let b = (yy[i] - t[i] * t[i]).max(0.);
            let ncc = (xy[i] - s[i] * t[i]) / ((a + 2.) * (b + 2.)).sqrt();
            likely[i] = smooth((ncc - 0.42) / 0.44) * smooth((a - 49.) / 250.);
            if likely[i] > 0.6 {
                enough += 1
            }
            blocked[i] = smooth((a - 100.) / 360.) * smooth((0.49 - ncc) / 0.37);
        }
        // Gain + per-channel black level with IRLS. Bound chromatic shifts:
        // a moving solid foreground must not become a new illuminant.
        let mut gain = 1.;
        let mut bias = [0.; 3];
        for _ in 0..4 {
            let (mut total, mut s, mut t, mut xx, mut xy) = (0., [0.; 3], [0.; 3], 0., 0.);
            for (i, &(a, b)) in pairs.iter().enumerate().step_by(3) {
                if !inside[i] {
                    continue;
                }
                let e = d(b, add(mul(a, gain), bias));
                let wt = if enough >= 18 { 0.002 + likely[i] } else { 1. };
                let k = wt / (1. + norm(e) / 440. + norm(d(e, [lum(e); 3])) / 195.);
                s = add(s, mul(a, k));
                t = add(t, mul(b, k));
                total += k;
                xx += norm(a) * k;
                xy += dot(a, b) * k / 3.;
            }
            if total <= 0. {
                break;
            }
            let reg = total * if enough >= 18 { 220. } else { 900. };
            gain = ((xy - dot(s, t) / (total * 3.) + reg) / (xx - norm(s) / total + reg))
                .clamp(0.46, 1.64);
            let delta = mul(d(t, mul(s, gain)), 1. / total);
            let v = lum(delta).clamp(-37., 52.);
            bias = delta.map(|a| a.clamp(v - 5., v + 5.));
        }
        if tiny > 0. {
            // Optical blur weakens local contrast on small signs. Estimate
            // exposure from the substrate, excluding a passing foreground
            // when there is enough matching structure to do so.
            let partial = enough >= 18 && !fabric && !bare && protect > 0. && score < 0.74;
            let (src, dst) = pairs
                .iter()
                .enumerate()
                .fold((0., 0.), |(s, t), (i, &(a, b))| {
                    let k = if !inside[i] {
                        0.
                    } else if partial {
                        likely[i].powi(2) / (1. + norm(d(b, a)) / 900.)
                    } else {
                        1.
                    };
                    (s + k * lum(a), t + k * lum(b))
                });
            let relative = (dst / src.max(1.)).clamp(0.63, 1.35);
            gain += (relative - gain) * tiny;
            bias = mul(bias, 1. - tiny);
        }
        // Estimate smooth local illumination from inlier pixels only. Edges
        // are excluded here and receive interpolated light from both sides.
        let mut delta = vec![0.; w * h];
        let mut conf = vec![0.; w * h];
        let (mut ea, mut eb) = (0., 0.);
        for i in 0..w * h {
            if !inside[i] {
                continue;
            }
            let (a, b) = pairs[i];
            let e = d(b, add(mul(a, gain), bias));
            let l = lum(e);
            let gradient = power[i];
            let contrast = neighbours(i, w, h)
                .map(|j| (ys[i] - ys[j]).abs())
                .into_iter()
                .fold(0., f32::max);
            let k =
                1. / (1. + norm(d(e, [l; 3])) / 36. + (gradient / 10.).powi(2) + (l / 48.).powi(4));
            delta[i] = k * l.clamp(-44., 64.);
            conf[i] = k;
            // Softness is reported against the sharp reference, whichever
            // reference the comparison uses.
            let (edge, l) = if matched.is_some() {
                (g.power[i], lum(d(b, add(mul(g.points[i], gain), bias))))
            } else {
                (gradient, l)
            };
            if edge > 22. && contrast > 9. && l.abs() < 46. {
                ea += edge;
                eb += contrast
            }
        }
        let r = (11. / div).round().max(2.) as usize;
        let delta = average(&delta, w, r);
        let conf = average(&conf, w, r);
        let mut grid = vec![Field::default(); w * h];
        let mut mismatch = vec![0.; w * h];
        let mut bad = 0;
        let print = tiny > 0. && !fabric && !bare && protect > 0.;
        let sensitivity = smooth(protect / 0.56);
        for (i, &(a, b)) in pairs.iter().enumerate() {
            let offset = delta[i] / (conf[i] + 0.015);
            let local = add(bias, [offset; 3]);
            grid[i] = Field {
                bias: local,
                gain,
                visible: 1.,
                lost: 0.,
                foreground: None,
            };
            if !inside[i] {
                continue;
            }
            let e = d(b, add(mul(a, gain), local));
            let l = lum(e);
            let edge = (power[i] / 26.).min(1.);
            let chroma = length(d(e, [l; 3]));
            let err = (chroma * 1.48 - 8. * edge).max(l.abs() - power[i] * 0.65 - 4.);
            let discrepant = smooth((err - (23. - protect * 20.)) / 12.);
            mismatch[i] = blocked[i]
                .max(discrepant * (1. - likely[i] * 0.92 * (1. - smooth((chroma - 14.) / 18.))));
            if tiny > 0. {
                let opaque = smooth((chroma - 20.) / 24.)
                    .max(smooth((l.abs() - power[i] * 0.6 - 42.) / 34.));
                // A defocused passer-by may be the same colour as the
                // lettering. If a high-contrast pattern vanishes locally
                // it is stronger evidence than the colour of one pixel.
                mismatch[i] += tiny * (opaque - mismatch[i]);
                if print {
                    let a = (xx[i] - s[i] * s[i]).max(0.);
                    let b = (yy[i] - t[i] * t[i]).max(0.);
                    let signal = smooth((a - 180.) / 430.) * smooth(3. * tiny);
                    let slope = (xy[i] - s[i] * t[i]) / (a * gain + 1.);
                    let lost = signal * smooth((0.43 - slope) / 0.32) * sensitivity;
                    grid[i].lost = lost;
                    mismatch[i] = mismatch[i].max(lost * smooth((0.76 - b / (a + 1.)) / 0.52));
                }
            }
            if let Some(pose) = pose
                && mismatch[i] > 0.03
            {
                // A displaced crease can anticorrelate perfectly in a small
                // window. Test the colour support in BOTH directions. A new
                // foreground colour may not borrow the old ridge's gradient.
                let radius = (6. / div).ceil().clamp(1., 5.) as isize;
                let (x, y) = (i % w, i / w);
                let distance = |src, dst| {
                    let e = d(dst, add(mul(src, gain), local));
                    let l = lum(e);
                    norm(d(e, [l; 3])) * 2.55 + l * l * 0.33
                };
                let mut now = distance(a, b);
                let mut old = now;
                for dy in -radius..=radius {
                    if now.max(old) < 24. {
                        break;
                    }
                    let row = y.saturating_add_signed(dy).min(h - 1) * w;
                    for dx in -radius..=radius {
                        let r2 = dx * dx + dy * dy;
                        if r2 > radius * radius {
                            continue;
                        }
                        let j = row + x.saturating_add_signed(dx).min(w - 1);
                        let penalty = r2 as f32 * div * div * 0.92;
                        now = now.min(distance(pairs[j].0, b) + penalty);
                        old = old.min(distance(a, pairs[j].1) + penalty);
                    }
                }
                let mutual = now.max(old * if bare { 0.46 } else { 0.86 }).sqrt();
                let agree = 1. - smooth((mutual - (16. - protect * 8.)) / 11.);
                // Similar-coloured foreground can pass a nearest-colour
                // test. Require measured support on this triangle first.
                let uv = [(x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32];
                let b = pose.skin.grid.basis(uv);
                let support =
                    b.0.into_iter()
                        .zip(b.1)
                        .map(|(i, w)| pose.support[i] * w)
                        .sum::<f32>();
                let material = smooth((support - 0.035) / 0.119).max(likely[i]);
                mismatch[i] *= 1. - agree * (0.08 + material * 0.89);
            }
            if mismatch[i] > 0.65 {
                bad += 1
            }
        }
        // Agree across two neighbourhoods first, then infer fractional
        // visibility at soft boundaries along the foreground colour line.
        let r = (5.6 / div).ceil() as usize;
        let near = local(&mismatch, r);
        let far = local(&mismatch, 2 * r);
        let mut prior = vec![0.; w * h];
        for i in 0..w * h {
            prior[i] = smooth((0.55 * near[i] + 0.45 * far[i] - (0.395 - 0.24 * protect)) / 0.27)
        }
        let pri = local(&prior, r);
        // A blank space between two covered words may retain a plausible
        // colour. A uniformly occluded surrounding band overrides it.
        let opaque = if print {
            0.87 - 0.2 * sensitivity * smooth(2. * tiny)
        } else {
            0.87
        };
        let all_hidden = enough < 12 && (bad as f32 > 0.55 * cells as f32 || score < 0.20);
        for i in 0..w * h {
            let k = pri[i] * 0.48 + prior[i] * 0.52;
            grid[i].lost *= smooth((k - 0.16) / 0.41);
            grid[i].visible = if protect == 0. {
                1.
            } else if all_hidden {
                0.
            } else if k < 0.05 {
                1.
            } else if k > 0.93 && far[i] > opaque || print && k > 0.79 && near[i] > 0.63 {
                0.
            } else {
                let (x, y) = (i % w, i / w);
                let (a, b) = pairs[i];
                let behind = add(mul(a, gain), grid[i].bias);
                let mut sum = [0.; 3];
                let mut count = 0.;
                for dy in [-1, 0, 1] {
                    for dx in [-1, 0, 1] {
                        // A high prior alone can include a blurred outline.
                        // Sample farther inside the occluder and never use
                        // the mixed pixel itself as its own foreground colour.
                        if dx == 0 && dy == 0 {
                            continue;
                        }
                        let r = r as isize * 2 + 1;
                        let j = y.saturating_add_signed(dy * r).min(h - 1) * w
                            + x.saturating_add_signed(dx * r).min(w - 1);
                        if inside[j] && prior[j] > 0.96 && pri[j] > 0.88 {
                            let wt = 1. / (500. + norm(d(pairs[j].1, b)));
                            sum = add(sum, mul(pairs[j].1, wt));
                            count += wt;
                        }
                    }
                }
                let spatial = 1. - smooth((k - 0.23) / 0.58);
                if count == 0. {
                    spatial
                } else {
                    let fg = mul(sum, 1. / count);
                    grid[i].foreground = Some((fg, k));
                    let ray = d(behind, fg);
                    let coverage = (dot(d(b, fg), ray) / (dot(ray, ray) + 1.)).clamp(0., 1.);
                    let confidence = smooth((length(ray) - 10.) / 34.);
                    spatial + (coverage - spatial) * confidence
                }
            };
        }
        // For a translucent or uneven substrate the illumination at the
        // glyph can differ from its surroundings by only a few grey levels.
        // Ink interiors (even perfectly registered ones) are not samples
        // of that light. Reconstruct the residual from bare substrate and
        // let it decay when the support runs out or is occluded.
        if let Some(tone) = g.paper
            && tiny < 0.5
        {
            // A light panel may itself be translucent. Interpolate the
            // current colour of its substrate, not the captured glyph
            // texture or the illumination of its opaque outlines.
            let predicted = add(mul(tone, gain), bias);
            let support = pairs
                .iter()
                .enumerate()
                .map(|(i, &(a, b))| {
                    if !inside[i] || length(d(a, tone)) > 18. || grid[i].visible < 0.95 {
                        return 0.;
                    }
                    1. - smooth((length(d(b, predicted)) - 16.) / 15.)
                })
                .collect::<Vec<_>>();
            let k = (7. / div).round().clamp(2., 9.) as usize;
            let blur = |x: &[f32]| average(&average(x, w, k), w, k);
            let conf = blur(&support);
            for channel in 0..3 {
                let data = pairs
                    .iter()
                    .zip(&support)
                    .map(|(&(_, b), k)| k * (b[channel] - predicted[channel]))
                    .collect::<Vec<_>>();
                let shift = blur(&data);
                for (i, b) in grid.iter_mut().enumerate() {
                    let change = shift[i] / (conf[i] + 0.002);
                    b.bias[channel] +=
                        (bias[channel] + change - b.bias[channel]) * b.visible * 0.95;
                }
            }
        } else if tiny < 0.5 && g.bare.iter().filter(|&&ok| ok).count() > w * h / 24 {
            let support: Vec<_> = pairs
                .iter()
                .enumerate()
                .map(|(i, &(a, b))| {
                    if !inside[i] || !g.bare[i] || grid[i].visible < 0.94 || power[i] > 14. {
                        return 0.;
                    }
                    let e = d(b, add(mul(a, gain), grid[i].bias));
                    1. / (1. + (norm(e) / 270.).powi(2))
                })
                .collect();
            let k = (7.5 / div).round().clamp(2., 9.) as usize;
            let blur = |x: &[f32]| average(&average(x, w, k), w, k);
            let conf = blur(&support);
            for channel in 0..3 {
                let data = pairs
                    .iter()
                    .enumerate()
                    .map(|(i, &(a, b))| {
                        support[i]
                            * (b[channel] - a[channel] * gain - grid[i].bias[channel])
                                .clamp(-21., 21.)
                    })
                    .collect::<Vec<_>>();
                let shift = blur(&data);
                for (i, b) in grid.iter_mut().enumerate() {
                    b.bias[channel] += shift[i] / (conf[i] + 0.012) * b.visible;
                }
            }
        }
        if fabric {
            // A fold is mostly a multiplicative change in illumination.
            // Estimate the diffuse term on correlated texture and bare
            // substrate only. Do not bake a passing foreground into it.
            let mut support = Vec::with_capacity(w * h);
            let mut exposure = Vec::with_capacity(w * h);
            for i in 0..w * h {
                let v = grid[i].visible;
                let weight = v
                    * v
                    * (0.03
                        + likely[i]
                        + if g.bare[i] {
                            0.26 * (1. - mismatch[i])
                        } else {
                            0.
                        });
                support.push(weight);
                exposure.push(
                    weight
                        * ((t[i] - lum(bias) + 24. * gain) / (s[i] + 24.) - gain)
                            .clamp(-0.48, 0.50),
                );
            }
            let span = (radius / 2).max(1);
            let mass = average(&support, w, span);
            let diff = average(&exposure, w, span);
            let substrate = if bare {
                Some(quantile(s.iter().copied().step_by(5).collect(), 0.58))
            } else {
                None
            };
            for i in 0..w * h {
                let ratio = diff[i] / (mass[i] + 0.037);
                let residual = lum(d(grid[i].bias, bias));
                // Keep a soft additive shoulder, including specular highlights.
                let carried = (0.77 * ratio + 0.23 * residual / (s[i] + 36.)).clamp(-0.46, 0.5);
                grid[i].gain = (gain + carried).clamp(0.32, 1.76);
                let shoulder = (residual - carried * s[i]).clamp(-24., 44.);
                grid[i].bias = add(bias, [shoulder * 0.63; 3]);
                if let Some(median) = substrate {
                    let light = ((s[i] + 48.) / (median + 48.)).clamp(0.55, 1.48);
                    grid[i].gain *= 1. + 0.67 * (light - 1.);
                }
            }
        }
        let crossing = print
            && protect >= 0.5
            && score < 0.74
            && enough >= 18
            && bad * 12 > grid.len()
            && transmission::fit(&mut grid, w, &pairs);
        if full
            && !fabric
            && !bare
            && protect > 0.
            && score < 0.74
            && let Some(palette) = &g.palette
        {
            palette.protect(obs, g, &mut grid, sensitivity);
        }
        let blur = if ea > 1. {
            (1. - eb / (ea * gain)).clamp(0., 0.5) * 2.
        } else {
            0.
        };
        Self {
            w,
            h,
            grid,
            crossing,
            lettering: None,
            exposure: if enamel {
                painted::Exposure::measure(g, points, obs, inside)
            } else {
                None
            },
            blur,
            paper: None,
            strips: None,
            passage: None,
        }
    }
    #[inline(always)]
    fn at(&self, u: f32, v: f32) -> Field {
        let x = (u * self.w as f32 - 0.5).clamp(0., self.w as f32 - 1.001);
        let y = (v * self.h as f32 - 0.5).clamp(0., self.h as f32 - 1.001);
        let i = x as usize + y as usize * self.w;
        let (a, b) = (x.fract(), y.fract());
        let f = |i: usize| {
            let (l, r) = (self.grid[i], self.grid[i + 1]);
            (
                lerp(l.bias, r.bias, a),
                l.gain + (r.gain - l.gain) * a,
                l.visible + (r.visible - l.visible) * a,
                l.lost + (r.lost - l.lost) * a,
            )
        };
        let ((l, gl, p, c), (r, gr, q, d)) = (f(i), f(i + self.w));
        Field {
            gain: gl + (gr - gl) * b,
            bias: lerp(l, r, b),
            visible: p + (q - p) * b,
            lost: c + (d - c) * b,
            foreground: self.grid[i + usize::from(a > 0.5) + usize::from(b > 0.5) * self.w]
                .foreground,
        }
    }
}

// Filtering a decal in gamma-encoded bytes bakes a dark outline into
// every later sample. Cache premultiplied linear mip levels for managed work.
enum PrintMap {
    Byte(RgbaImage),
    Light(crate::linear::Wide),
}
impl PrintMap {
    fn new(bitmap: image::DynamicImage, managed: bool) -> Self {
        if managed {
            let mut img = bitmap.into_rgba16();
            for p in img.pixels_mut() {
                for k in 0..3 {
                    p[k] =
                        (crate::linear::s_decode(p[k] as f32 / 65535.) * p[3] as f32).round() as u16
                }
            }
            PrintMap::Light(img)
        } else {
            let mut bitmap = bitmap.into_rgba8();
            for p in bitmap.pixels_mut() {
                for k in 0..3 {
                    p[k] = ((p[k] as u32 * p[3] as u32 + 127) / 255) as u8
                }
            }
            PrintMap::Byte(bitmap)
        }
    }
    fn pyramid(&self, moving: bool) -> Vec<Self> {
        let mut prefilter = Vec::new();
        // Filter the premultiplied stamp once. Even the high-precision
        // pyramid occupies about a third of the original bitmap.
        for _ in 0..6 {
            let src = prefilter.last().unwrap_or(self);
            let (w, h) = src.size();
            if w.min(h) < 5 {
                break;
            }
            let (dw, dh) = (w.div_ceil(2), h.div_ceil(2));
            // Cached art retains its exact original rounding at faint alpha
            // edges. Video, refreshed at each clock step, uses the parallel
            // display kernel and avoids a full-frame float intermediate.
            prefilter.push(if !moving || w * h < 32 * 1024 {
                src.resize(dw, dh, image::imageops::FilterType::Triangle)
            } else {
                match src {
                    Self::Byte(im) => Self::Byte(crate::preview::resize(im, dw, dh)),
                    Self::Light(im) => Self::Light(crate::preview::resize_wide(im, dw, dh)),
                }
            });
        }

        prefilter
    }
    fn size(&self) -> (u32, u32) {
        match self {
            Self::Byte(im) => im.dimensions(),
            Self::Light(im) => im.dimensions(),
        }
    }
    fn width(&self) -> u32 {
        self.size().0
    }
    fn height(&self) -> u32 {
        self.size().1
    }
    fn blur(&self, r: f32) -> Self {
        match self {
            Self::Byte(i) => Self::Byte(image::imageops::blur(i, r)),
            Self::Light(i) => Self::Light(image::imageops::blur(i, r)),
        }
    }
    fn resize(&self, w: u32, h: u32, filter: image::imageops::FilterType) -> Self {
        match self {
            Self::Byte(i) => Self::Byte(image::imageops::resize(i, w, h, filter)),
            Self::Light(i) => Self::Light(image::imageops::resize(i, w, h, filter)),
        }
    }
    fn bytes(&self) -> usize {
        match self {
            Self::Byte(im) => im.len(),
            Self::Light(im) => im.len() * 2,
        }
    }
    #[inline]
    fn sample(&self, x: f32, y: f32) -> [f32; 4] {
        let Self::Light(im) = self else {
            let Self::Byte(im) = self else { unreachable!() };
            return read(im, x, y);
        };
        let x = x.clamp(0., (im.width() - 1) as f32);
        let y = y.clamp(0., (im.height() - 1) as f32);
        let (i, j) = (x as u32, y as u32);
        let (r, b) = ((i + 1).min(im.width() - 1), (j + 1).min(im.height() - 1));
        let row = |j, k| {
            let a = im[(i, j)][k] as f32;
            a + (im[(r, j)][k] as f32 - a) * x.fract()
        };
        std::array::from_fn(|k| {
            let a = row(j, k);
            (a + (row(b, k) - a) * y.fract()) / 257.
        })
    }
}
struct Print {
    display_bars: Option<segments::Display>,
    key: String,
    owner: std::sync::Weak<Atlas>,
    response: imprint::Response,
    cells: Vec<PrintedCell>,
    ink_spans: OnceLock<Vec<[f32; 3]>>,
    sharp: PrintMap,
    supersampled: bool,
    prefilter: Vec<PrintMap>,
    display: [f32; 2],
    advance: f32,
}
struct PrintedCell {
    first: usize,
    limits: [f32; 2],
    center: [f32; 2],
    print: Print,
}

impl PrintMap {
    fn filters(&self, optics: Optics, small: bool) -> Vec<Self> {
        if optics != Optics::Legacy {
            return self.pyramid(false);
        }
        let mut levels = vec![self.blur(1.62)];
        if small {
            levels.push(self.blur(3.2));
        }
        levels
    }
}
/// Source-space tile for the mesh inspector. Never sample the previous
/// gesture's composited pixels when a patch shrinks or moves.
#[derive(Default)]
pub(crate) struct Tile {
    pub xy: [u32; 2],
    pub image: RgbaImage,
}
enum Target<'a> {
    Layer,
    Subject(&'a RgbaImage, [u32; 2]),
    Detail(&'a RgbaImage, &'a mut [u32; 2]),
}
#[derive(Default)]
pub(crate) struct Cache {
    brush: crate::touch::Brush,
    pub(crate) plates: crate::linear::local::Plates<Atlas>,
    fields: std::collections::VecDeque<Memo>,
    prints: std::collections::HashMap<String, Print>,
    pub(crate) artwork: art::Textures,
}
impl Cache {
    // Re-use the accepted stroke matte and donor transforms. Reconstruct
    // paper from this source, never from a byte rendering of a previous edit.
    fn paper(
        &mut self,
        p: &Project,
        c: &Clip,
        a: &Plane,
        atlas: &Layers,
        space: crate::linear::Space,
    ) -> Result<Option<Arc<crate::linear::local::Chart>>> {
        if a.method == "none" || a.atlas.paint_area.is_some() {
            return Ok(None);
        }
        let parent = p.clip(&c.parent)?;
        let origin = parent.local(c.start) - c.local(c.start);
        let Some(base) = a.at(a.base) else {
            return Ok(None);
        };
        let frames = p.frames(p.asset(&parent.asset)?);
        let (w, h) = atlas.old.dimensions();
        if !(0..frames).contains(&(origin + base.f))
            || w as usize * h as usize > 1_000_000
            || a.atlas.used > 0 && a.clean.is_none() && a.atlas.samples.is_empty()
        {
            return Ok(None);
        }
        let (w, h) = (w as usize, h as usize);
        let pad = (w.min(h) / 6).clamp(5, 48);
        let chart = Chart {
            w: w + 2 * pad,
            h: h + 2 * pad,
            pad,
        };
        self.plates
            .get(p, parent, &a.atlas, space, origin + base.f, |sources| {
                let mut read = |f: i64, q: Quad| -> Result<Vec<Color>> {
                    let bg = sources.reference(p, parent, origin + f)?;
                    let read = space.donor(&bg, chart.w * chart.h);
                    let (iw, ih) = bg.dimensions();
                    let warp = H::new(sized(q, iw as f32, ih as f32));
                    Ok((0..chart.w * chart.h)
                        .into_par_iter()
                        .with_min_len(2048)
                        .map(|i| {
                            let [u, v] = chart.at(i % chart.w, i / chart.w);
                            let [x, y] = warp.at(u, v);
                            read(x - 0.5, y - 0.5)
                        })
                        .collect())
                };
                let raw = read(base.f, base.q)?;
                let mut alpha = vec![0.; raw.len()];
                let slot = |i: usize| (i / w + pad) * chart.w + pad + i % w;
                for (i, px) in atlas.paint.pixels().enumerate() {
                    alpha[slot(i)] = px[3] as f32 / 255.;
                }
                let mut rebuilt = if a.method == "panel" {
                    panel_paper(&chart, &raw, &mut alpha)
                } else {
                    fill(&chart, &raw, &alpha)
                };
                let mut votes = vec![0; alpha.len()];
                for src in a.clean.iter().chain(a.atlas.samples.iter().take(4)) {
                    if !(0..frames).contains(&(origin + src.f))
                        || !src.q.iter().flatten().all(|v| v.is_finite())
                    {
                        continue;
                    }
                    let bg = read(src.f, src.q)?;
                    transfer(
                        &chart,
                        &raw,
                        &alpha,
                        &bg,
                        &mut rebuilt,
                        &mut votes,
                        a.clean.is_some(),
                    );
                }
                Ok(crate::linear::local::Chart {
                    w,
                    h,
                    raw: (0..w * h).map(|i| rebuilt[slot(i)]).collect(),
                })
            })
            .map(Some)
    }
    fn lighting(
        &mut self,
        a: &Plane,
        q: Quad,
        hit: crate::plane::Hit,
        sweep: Option<optics::Sweep>,
        atlas: &Layers,
        frame: &RgbaImage,
        pose: Option<&crate::bend::Pose>,
    ) -> Arc<Light> {
        let guide = a.atlas.guide(atlas);
        let warp = H::new(q);
        let support = pose.map_or(&[][..], |s| s.support.as_slice());
        let obs = guide.sample(frame, warp, pose);
        let inside = guide.inside(frame, warp, pose);
        let score = hit.score;
        let strips = if (hit.focus_match || !a.atlas.ink_ramp.is_empty())
            && a.protect >= 0.5
            && score < 0.98
            && pose.is_none()
            && !a.atlas.solid_paper
        {
            passage::Strips::read(frame, warp, hit.focus_match)
        } else {
            None
        };
        // Compare the *actual* samples. A relink, proxy, different lower
        // layer or another repair at the same timeline time can change them.
        if let Some(m) = self.fields.iter().rev().find(|m| {
            m.owner.as_ptr() == Arc::as_ptr(&a.atlas)
                && m.support == support
                && m.q == q
                && m.sweep == sweep
                && m.score == score
                && m.protect == a.protect
                && m.light.strips == strips
                && m.obs == obs
        }) {
            return m.light.clone();
        }
        let enamel = a.method == "auto"
            && a.atlas.estimates.is_some()
            && a.atlas.relief.is_none()
            && a.atlas.clean.is_empty()
            && pose.is_none()
            && lum(d(
                rgb(&a.atlas.ink).map(f32::from),
                a.atlas.substrate(&atlas.paint),
            )) > 78.;
        let mut light = Light::fit(
            guide,
            &obs,
            &inside,
            warp,
            a.protect,
            score,
            pose,
            a.method == "none",
            enamel,
        );
        if a.atlas.graded_paper && pose.is_none() {
            if let Some(pigment) = &guide.pigment {
                pigment.illuminate(&obs, guide.w, &mut light.grid, sweep);
            } else {
                light.paper = Ground::estimate(&obs, guide.w, guide.h, 0);
                if !a.atlas.solid_paper && a.atlas.ink_ramp.is_empty() && a.method == "auto" {
                    light.lettering = match &light.paper {
                        Some(ramp) if inside.iter().all(|&x| x) => {
                            ground::Lettering::measure(ramp, &obs, guide.w, &inside)
                        }
                        _ => ground::Lettering::follow(guide, &obs, &inside),
                    };
                }
                if let Some(sides) = strips.as_ref() {
                    light.passage = sides.fit(
                        guide,
                        &obs,
                        a.atlas.substrate(&atlas.paint),
                        rgb(&a.atlas.ink).map(f32::from),
                    );
                    light.strips = strips;
                }
            }
        }
        let light = Arc::new(light);
        if self.fields.len() >= 8 {
            self.fields.pop_front();
        }
        self.fields.push_back(Memo {
            support: support.to_vec(),
            owner: Arc::downgrade(&a.atlas),
            q,
            sweep,
            score,
            protect: a.protect,
            obs,
            light: light.clone(),
        });
        light
    }
    fn content(
        &mut self,
        p: &Project,
        c: &Clip,
        a: &Plane,
        dims: [f32; 2],
        managed: bool,
    ) -> Result<Option<&Print>> {
        if a.decal.is_empty() && c.text.is_empty() {
            return Ok(None);
        }
        let asset = if !a.decal.is_empty() {
            Some(p.asset(&a.decal)?)
        } else {
            None
        };
        let key = format!(
            "{managed} {:?} {} {:?} {:?} {:?}",
            a.optics,
            crate::compose::key(c),
            (
                c.x,
                c.y,
                c.angle,
                c.keys.contains_key("x"),
                c.keys.contains_key("y"),
                c.keys.contains_key("angle"),
                a.auto_paint_area(),
                &a.method,
                &c.ink_color,
                c.scale,
                crate::template::observed_ink(c),
                a.digits.as_ref().map(|s| s.key()),
            ),
            dims,
            asset.map(|s| (
                &s.path,
                s.path.metadata().ok().and_then(|m| m.modified().ok())
            ))
        );
        let owner = Arc::downgrade(&a.atlas);
        if !self
            .prints
            .get(&c.id)
            .is_some_and(|v| v.key == key && v.owner.ptr_eq(&owner))
        {
            let mut fit = 1f32;
            let mut display = None;
            let mut cells = Vec::new();
            let study = imprint::Study::new(c, a, dims, managed);
            let small = asset.is_none() && dims[0].min(dims[1]) < 105.;
            let (bitmap, advance) = if let Some(s) = asset {
                (image::open(&s.path)?, None)
            } else if crate::compose::enabled(c) {
                let page = crate::compose::compose(c)?;
                fit = page.aperture(c, dims).factor;
                let digits = a
                    .digits
                    .as_ref()
                    .filter(|s| study.is_some() && s.applies(c));
                for tile in page.tiles() {
                    let mut center = tile.center.map(|x| x * fit);
                    let mut size = [
                        tile.bitmap.width() as f32 * fit,
                        tile.bitmap.height() as f32 * fit,
                    ];
                    let mut response = imprint::Response::default();
                    let mut high = false;
                    let first = tile.first as usize;
                    let image = if let Some(source) = &study
                        && let Some(samples) = digits
                        && let Some(value) =
                            samples.raster(c, first, source, dims, &mut size, &mut center)
                    {
                        response.captured = true;
                        response.sampled = true;
                        response.measured = true;
                        value
                    } else if let Some(source) = &study
                        && let Some(outline) = &tile.outline
                    {
                        if let Some(copy) = source.donor(
                            c,
                            first,
                            tile.limits.map(|p| p * fit),
                            &mut size,
                            &mut center,
                        ) {
                            response.captured = true;
                            copy
                        } else {
                            high = true;
                            let mut image = outline.clone();
                            source.tint(&mut image);
                            source.align(c, first, &image, &mut size, &mut center);
                            source.balance(c, &mut image, size, first);
                            response.slope = source.slope;
                            image
                        }
                    } else {
                        tile.bitmap.clone()
                    };
                    let sharp = PrintMap::new(image::DynamicImage::ImageRgba8(image), managed);
                    let mut print = Print {
                        display_bars: None,
                        key: String::new(),
                        owner: Default::default(),
                        response,
                        cells: vec![],
                        ink_spans: OnceLock::new(),
                        display: size,
                        advance: 0.,
                        supersampled: high,
                        prefilter: sharp.filters(a.optics, small),
                        sharp,
                    };
                    if let Some(source) = &study
                        && high
                    {
                        source.calibrate(&mut print, c, a, Some(first));
                    }
                    let mut limits = tile.limits.map(|x| x * fit);
                    if digits.is_some() {
                        limits = numerals::bounds(c, first, dims[0])
                            .map(|u| ((u - 0.5) * dims[0] - c.x as f32) / c.scale as f32);
                    }
                    if print.response.captured {
                        if first == 0 {
                            limits[0] = f32::NEG_INFINITY;
                        }
                        if first + 1 == c.text.len() {
                            limits[1] = f32::INFINITY;
                        }
                    }
                    cells.push(PrintedCell {
                        first,
                        limits,
                        center,
                        print,
                    });
                }
                let pixels = if a.optics != Optics::Legacy
                    && fit >= 0.8
                    && let Some(mut ink) = crate::compose::plane_ink(c, &page, study.is_some())
                {
                    if let Some(source) = &study {
                        source.tint(&mut ink);
                    }
                    display = Some((
                        page.bitmap.width() as f32 * fit,
                        page.bitmap.height() as f32 * fit,
                    ));
                    ink
                } else {
                    page.bitmap.clone()
                };
                (
                    image::DynamicImage::ImageRgba8(pixels),
                    Some(page.advance as f32 * fit),
                )
            } else {
                let label = crate::letters::raster(c)?;
                (
                    image::DynamicImage::ImageRgba8(label.bitmap),
                    Some(label.advance as f32 * fit),
                )
            };
            let mut bitmap = PrintMap::new(bitmap, managed);
            let (mut w, mut h) =
                display.unwrap_or((bitmap.width() as f32 * fit, bitmap.height() as f32 * fit));
            if fit < 0.80 {
                bitmap = bitmap.resize(
                    w.round().max(1.) as u32,
                    h.round().max(1.) as u32,
                    image::imageops::FilterType::CatmullRom,
                )
            }
            if asset.is_some() {
                let s = (dims[0] / w).min(dims[1] / h);
                w *= s;
                h *= s;
                bitmap = bitmap.resize(
                    (w.round() as u32).clamp(2, 2048),
                    (h.round() as u32).clamp(2, 2048),
                    image::imageops::FilterType::Triangle,
                )
            }
            if self.prints.values().map(|v| v.sharp.bytes()).sum::<usize>() > 24 << 20 {
                self.prints.clear()
            }
            let prefilter = bitmap.filters(a.optics, small);
            let mut print = Print {
                display_bars: segments::Display::fit(c, a),
                key,
                owner,
                response: imprint::Response::default(),
                cells,
                prefilter,
                sharp: bitmap,
                ink_spans: OnceLock::new(),
                supersampled: display.is_some(),
                display: [w, h],
                advance: advance.unwrap_or(w),
            };
            if let Some(source) = &study
                && print.cells.is_empty()
                && print.supersampled
            {
                source.calibrate(&mut print, c, a, None);
            }
            self.prints.insert(c.id.clone(), print);
        }
        Ok(self.prints.get(&c.id))
    }
    /// Compose into the actual cropped foreground, in source coordinates,
    /// before its independent grade/placement. Its soft alpha is already in
    /// the destination; multiplying it a second time leaves a bright fringe.
    pub fn mounted(
        &mut self,
        p: &Project,
        cut: &Clip,
        t: i64,
        source: &RgbaImage,
        patch: &mut RgbaImage,
        mut wide: Option<&mut crate::linear::Film>,
        native: Option<&crate::linear::Native>,
    ) -> Result<()> {
        let mut prints = p
            .clips
            .iter()
            .filter(|a| {
                !a.hidden
                    && crate::bend::attachment(a).is_some()
                    && a.applies(t)
                    && crate::bend::receiver(p, a, t).is_some_and(|s| s.id == cut.id)
            })
            .collect::<Vec<_>>();
        if prints.is_empty() && cut.touch.is_none() {
            return Ok(());
        }
        prints.sort_by_key(|c| c.track);
        let [x, y, _, _] = crate::coords::pixel_rect(source.dimensions(), cut.region(t));
        for layer in prints {
            self.paint(
                p,
                layer,
                patch,
                t,
                "",
                wide.as_deref_mut(),
                Target::Subject(source, [x, y]),
            )?;
            self.brush.apply(
                p,
                layer,
                t,
                patch,
                wide.as_deref_mut(),
                [x, y],
                Some(source),
                native,
            )?
        }
        self.brush
            .apply(p, cut, t, patch, wide, [x, y], Some(source), native)
    }
    pub fn apply(
        &mut self,
        p: &Project,
        c: &Clip,
        frame: &mut RgbaImage,
        t: i64,
        view: &str,
        mut wide: Option<&mut crate::linear::Film>,
        raw: Option<&RgbaImage>,
        native: Option<&crate::linear::Native>,
    ) -> Result<()> {
        self.paint(p, c, frame, t, view, wide.as_deref_mut(), Target::Layer)?;
        if view.is_empty() {
            self.repair(p, c, t, frame, wide, raw, native)?
        }
        Ok(())
    }
    pub(crate) fn repair(
        &mut self,
        p: &Project,
        c: &Clip,
        t: i64,
        frame: &mut RgbaImage,
        wide: Option<&mut crate::linear::Film>,
        raw: Option<&RgbaImage>,
        native: Option<&crate::linear::Native>,
    ) -> Result<()> {
        self.brush.apply(p, c, t, frame, wide, [0, 0], raw, native)
    }
    pub(crate) fn detail(
        &mut self,
        p: &Project,
        c: &Clip,
        frame: &RgbaImage,
        t: i64,
        view: &str,
    ) -> Result<Tile> {
        let mut tile = Tile::default();
        if view != "source" {
            self.paint(
                p,
                c,
                &mut tile.image,
                t,
                view,
                None,
                Target::Detail(frame, &mut tile.xy),
            )?;
            crate::shield::preview(p, c, t, frame, &mut tile.image, tile.xy, view)?;
        }
        Ok(tile)
    }
    fn paint(
        &mut self,
        p: &Project,
        c: &Clip,
        target: &mut RgbaImage,
        t: i64,
        view: &str,
        wide: Option<&mut crate::linear::Film>,
        backing: Target<'_>,
    ) -> Result<passage::Observation> {
        let mounted = matches!(backing, Target::Subject(..));
        let frame = match backing {
            Target::Layer => &*target,
            Target::Subject(src, _) | Target::Detail(src, _) => src,
        };
        let a = c.plane.as_ref().context("缺少平面")?;
        let Some(hit) = a.sample(c, t) else {
            return Ok(Default::default());
        };
        let atlas = a.atlas.layers()?;
        let (w, h) = frame.dimensions();
        let q = sized(hit.q, w as f32, h as f32);
        let dims = a.design_size(w, h)?;
        let warp = H::new(q);
        let inv = warp.inverse();
        let mesh = a.mesh.as_ref().filter(|m| m.enabled);
        let pose = mesh.map(|m| crate::bend::Pose::sample(m, a, c, t));
        let sweep = optics::sweep(frame, a, hit.f, warp);
        let light = self.lighting(a, q, hit, sweep, atlas, frame, pose.as_ref());
        let passage = light.passage.as_ref().zip(light.strips.as_ref());
        let pigment = a
            .atlas
            .guide
            .get()
            .and_then(|s| s.pigment.as_ref())
            .filter(|_| pose.is_none());
        let live = overlay::Frame::resolve(frame, atlas, c, a, q);
        let shutter = mesh.filter(|_| a.optics != Optics::Sharp).and_then(|m| {
            crate::bend::shutter(a, m, hit.f, hit.q, light.blur).map(|v| (m.grid, v))
        });
        let inside = !mounted && crate::bend::attachment(c).is_some();
        let guard = mesh
            .filter(|m| !mounted && !m.guard.is_empty())
            .and_then(|m| {
                let g = crate::bend::matte_at(p, c, t, &m.guard)?;
                let [x, y, _, _] = crate::coords::pixel_rect(frame.dimensions(), g.region(t));
                Some((x, y, crate::render::cut(frame, g, t)))
            });
        let keep = view.is_empty() && !a.artwork.is_empty() && crate::template::original_word(c);
        let preserve = keep || a.method == "none";
        let paper_detail = if !preserve && let Some(f) = &wide {
            self.paper(p, c, a, atlas, f.space)?
        } else {
            None
        };
        let chart = [atlas.old.width() as f32, atlas.old.height() as f32];
        let amber = if !preserve && a.artwork.is_empty() {
            amber::Amber::read(c, a, frame, warp)
        } else {
            None
        };
        let lens = OnceLock::new();
        if let Some(lit) = &amber {
            lens.get_or_init(|| lit.spread);
        }
        let defocus = passage.map_or(0., |(band, _)| band.soft);
        if sweep.is_some() || defocus > 0. && a.optics == Optics::Lens {
            let optical = optics::measure(frame, warp, size(q));
            lens.get_or_init(|| {
                std::array::from_fn(|i| {
                    optical[i]
                        .max(sweep.map_or(0., |s| s.sigma[i]))
                        .max(3.16 * defocus)
                })
            });
        }
        let textures = if view.is_empty() {
            self.artwork.prepare(p, c, hit.f, dims, wide.is_some())?
        } else {
            Vec::new()
        };
        let stamps: Vec<_> = textures
            .iter()
            .map(|(i, texture)| {
                art::Stamp::build(&a.artwork[*i], texture, frame, a, hit.f, warp, dims, &lens)
            })
            .collect();
        let label = if (view.is_empty() || view == "mask") && !keep {
            self.content(p, c, a, dims, wide.is_some())?
        } else {
            None
        };
        let lamps = label
            .and_then(|p| p.display_bars.as_ref())
            .map(|d| d.project(frame, warp));
        let label = label.filter(|_| lamps.is_none() && view.is_empty());
        let (sx, sy) = (c.val("x", t) as f32, c.val("y", t) as f32);
        let scale = c.val("scale", t) as f32;
        let alpha = (c.val("opacity", t) * c.fade(t)) as f32;
        let (si, co) = (c.val("angle", t) as f32).to_radians().sin_cos();
        let optics = |print| {
            optics::Filter::new(
                frame,
                a,
                hit.f,
                print,
                warp,
                dims,
                scale,
                [si, co],
                c.finish.as_ref().map_or(0., |s| s.softness),
                &lens,
            )
        };
        let mut filter = label.and_then(optics);
        let recover = if let (Some(print), Some(lens)) = (label, &mut filter)
            && print.response.measured
            && print.cells.is_empty()
            && passage.is_none()
            && !a.atlas.ink_ramp.is_empty()
            && hit.score >= crate::plane::MIN_SCORE
        {
            let balance = imprint::contrast(
                frame,
                warp,
                &light,
                a,
                print,
                lens,
                a.atlas.substrate(&atlas.paint),
            );
            lens.focus(print, balance);
            balance * 0.52
        } else {
            0.
        };
        // The wider optical kernel already reduces peak contrast. Apply
        // only the remaining loss, and only on auto-fitted lettering.
        let density = passage.map_or(1., |(band, _)| 1. + 0.66 * defocus * (band.contrast - 1.));
        let fixed_pose = c.keys.keys().all(|k| k == "opacity");
        let spaced = c.finish.as_ref().is_some_and(|fit| {
            a.optics == Optics::Lens
                && pose.is_none()
                && a.atlas.graded_paper
                && a.method == "auto"
                && !fit.print_cells.is_empty()
                && !c.shadow
                && c.outline == 0
                && fit.registration == Some([c.x, c.y, c.scale])
                && c.original.bytes().all(|b| b.is_ascii_uppercase())
                && c.typeset.as_ref().is_some_and(|s| {
                    s.restore == crate::compose::Restoration::Auto && s.runs.is_empty()
                })
                && fixed_pose
                && c.decal().is_none()
                && length(d(
                    rgb(&a.atlas.ink).map(f32::from),
                    rgb(&c.color).map(f32::from),
                )) < 10.
        });
        let (print_density, blocks, dark_ink) = if let (Some(print), Some(lens)) =
            (label, &mut filter)
            && spaced
        {
            imprint::spaced_ink(
                frame,
                warp,
                &light,
                rgb(&c.color).map(f32::from),
                print,
                lens,
            )
        } else {
            (1., [0.; 2], None)
        };
        let cells: Vec<_> = label
            .into_iter()
            .flat_map(|label| label.cells.iter())
            .map(|cell| (cell, optics(&cell.print)))
            .collect();
        let anchor = match c.align.as_str() {
            "left" => -0.5,
            "right" => 0.5,
            _ => 0.,
        };
        let digit_grid = cells.iter().any(|(cell, _)| cell.print.response.sampled);
        let band = (!digit_grid && lamps.is_none())
            .then(|| crate::compose::band(c))
            .flatten();
        let fixed_cells = c
            .typeset
            .as_ref()
            .is_some_and(|s| s.restore == crate::compose::Restoration::Glyph);
        let ([sx, sy], grow) = amber
            .as_ref()
            .and_then(|s| {
                if fixed_cells {
                    return None;
                }
                s.register(&atlas.old, label?, dims, scale)
            })
            .unwrap_or(([sx, sy], [1., 1.]));
        let fitted_cells = fixed_cells
            && band.is_some()
            && c.finish.as_ref().is_some_and(|s| !s.print_cells.is_empty())
            && imprint::eligible(c, a);
        let gutters = fitted_cells.then(|| imprint::Gutters::new(c, dims[0], atlas));
        let shift = label.map_or(0., |s| anchor * (c.width as f32 - s.advance));
        // On a faint printed row, lens blur can reach trim even when the
        // old strokes do not. Taper that tail in the movable type space.
        let caps = if pigment.is_some() && a.decal.is_empty() && !c.shadow && c.outline == 0 {
            c.finish
                .as_ref()
                .filter(|f| f.ink_box && f.height_ratio > 0. && f.registration.is_some())
                .map(|f| {
                    (
                        f.height_ratio * c.size as f32 * 0.5,
                        (2. * f.softness).max(1.),
                    )
                })
        } else {
            None
        };
        let [rw, rh] = size(q);
        // Preserve the original two-radius mix in existing projects.
        let shrink = (dims[0] / rw / scale).max(dims[1] / rh / scale);
        let distant = smooth((44. - rw.min(rh)) / 28.) * smooth((shrink - 1.05) / 1.25);
        let soften = (0.15 + light.blur + (shrink - 1.) * 0.39 + 0.38 * distant).clamp(0., 1.);
        // The paper and its outline lose contrast along with the lettering.
        // Reconstruct the low-frequency appearance from this frame instead
        // of leaving a bright, hard-edged rectangle in a defocused shot.
        let panel = if a.method == "panel" {
            let observed = a.observed_size(w, h)?;
            let minify = (observed[0] / rw).max(observed[1] / rh);
            let factor = smooth((47. - rw.min(rh)) / 29.) * smooth((minify - 1.) / 1.16);
            let mut values = Vec::with_capacity(180);
            for j in 0..10 {
                for i in 0..18 {
                    let v = [(i as f32 + 0.5) / 18., (j as f32 + 0.5) / 10.];
                    let [x, y] =
                        crate::bend::project(warp, pose.as_ref().map_or(v, |p| p.skin.at(v)));
                    values.push(rgb4(read(frame, x - 0.5, y - 0.5)));
                }
            }
            Some((factor, median(&values)))
        } else {
            None
        };
        let mut bounds = [w, h, 0, 0];
        let pts = pose.as_ref().map(|m| {
            m.skin
                .points
                .iter()
                .map(|&p| crate::bend::project(warp, p))
                .collect::<Vec<_>>()
        });
        for &[x, y] in pts.as_deref().unwrap_or(&q) {
            bounds[0] = bounds[0].min(x as u32);
            bounds[1] = bounds[1].min(y as u32);
            bounds[2] = bounds[2].max(x.ceil() as u32).min(w);
            bounds[3] = bounds[3].max(y.ceil() as u32).min(h);
        }
        let [left, top, right, bottom] = bounds;
        if bottom <= top || right <= left {
            return Ok(Default::default());
        }
        let painted_ink = a.atlas.paint_area.map(|_| rgb(&a.atlas.ink).map(f32::from));
        let relief = a
            .atlas
            .relief
            .as_ref()
            .zip(painted_ink)
            .filter(|_| a.optics == Optics::Lens && c.finish.is_some() && c.decal().is_none());
        let board = painted_ink
            .filter(|_| a.auto_paint_area().is_some())
            .map(|ink| {
                a.atlas.board.get_or_init(|| {
                    painted::Board::new(&atlas.old, a.atlas.substrate(&atlas.paint), ink)
                })
            });
        let measured_ink = light.exposure.is_some()
            && c.finish.is_some()
            && a.optics == Optics::Lens
            && c.decal().is_none()
            && painted_ink.is_some_and(|ink| length(d(ink, rgb(&c.color).map(f32::from))) < 10.);
        // Foreshortening can collapse horizontal counters while the
        // vertical stems remain tall. Account for the larger reduction.
        let reduction = smooth((shrink - 1.18) / 2.25);
        if measured_ink && let (Some(print), Some(lens)) = (label, &mut filter) {
            lens.focus(print, 0.92 * reduction + 0.32 * distant);
        }
        let fitted_board = board.is_some()
            && fixed_pose
            && c.angle == 0.
            && c.finish.as_ref().and_then(|f| f.registration) == Some([c.x, c.y, c.scale]);
        let stock = (a.atlas.solid_paper && pose.is_none()).then(|| {
            let tone = rgb4(atlas.paint[(0, 0)].0.map(f32::from));
            let ink = rgb(&a.atlas.ink).map(f32::from);
            (tone, ink, lum(d(ink, tone)).signum())
        });
        let coating = stock
            .filter(|_| a.protect > 0.)
            .map(|(tone, ink, _)| ground::coating(frame, bounds, tone, ink, a.protect));
        let [ox, oy] = match backing {
            Target::Layer => [0, 0],
            Target::Subject(_, origin) => origin,
            Target::Detail(src, xy) => {
                *xy = [left, top];
                *target = image::imageops::crop_imm(src, left, top, right - left, bottom - top)
                    .to_image();
                *xy
            }
        };
        let (left, top) = (left.max(ox), top.max(oy));
        let (right, bottom) = (
            right.min(ox + target.width()),
            bottom.min(oy + target.height()),
        );
        if bottom <= top || right <= left {
            return Ok(Default::default());
        }
        let mask = crate::touch::mask(c, t, (w, h), [left, top, right - left, bottom - top], None);
        let stride = target.width() as usize * 4;
        let rows = (top - oy) as usize * stride..(bottom - oy) as usize * stride;
        use crate::linear::local;
        let (frame, details) = local::lines(wide, top - oy..bottom - oy);
        target.as_mut()[rows]
            .par_chunks_mut(stride)
            .zip(details.into_par_iter())
            .enumerate()
            .with_min_len(10)
            .for_each(|(j, (row, mut native))| {
                let mut last = 0;
                let mut glyph = 0;
                for x in left..right {
                    let y = j as u32 + top;
                    let p = crate::bend::uv(inv, [x as f32 + 0.5, y as f32 + 0.5]);
                    let [u, v] = if let Some(pose) = &pose {
                        let Some(coord) = pose.skin.inverse(p, &mut last) else {
                            continue;
                        };
                        coord
                    } else {
                        p
                    };
                    let (s, t) = (u * 2. - 1., v * 2. - 1.);
                    if s.abs() >= 1. || t.abs() >= 1. {
                        continue;
                    }
                    let cover = guard
                        .as_ref()
                        .and_then(|(l, r, cut)| {
                            cut.get_pixel_checked(x.wrapping_sub(*l), y.wrapping_sub(*r))
                        })
                        .map_or(0., |px| px[3] as f32 / 255.);
                    let cover = if inside { 1. - cover } else { cover };
                    let i = (x - ox) as usize * 4;
                    if mounted && row[i + 3] == 0 {
                        continue;
                    }
                    let dst = &mut row[i..i + 3];
                    let pos = (x - ox, y - oy);
                    let bg = if let (Some(f), Some(line)) = (frame, native.as_deref()) {
                        line.code(f, pos.0, pos.1)
                    } else {
                        [dst[0] as f32, dst[1] as f32, dst[2] as f32]
                    };
                    let cover = coating.as_ref().map_or(cover, |matte| {
                        let j = (y - bounds[1]) * (bounds[2] - bounds[0]) + x - bounds[0];
                        1. - (1. - cover) * matte[j as usize]
                    });
                    let sample = if preserve {
                        [0.; 4]
                    } else {
                        read(&atlas.paint, u * chart[0] - 0.5, v * chart[1] - 0.5)
                    };
                    let trace = passage.map(|(pass, sides)| pass.at(sides, u, v, bg));
                    let tones = light
                        .exposure
                        .as_ref()
                        .filter(|_| !preserve)
                        .map(|e| e.at(u, v));
                    let shade =
                        if tones.is_some() || trace.is_some() || lamps.is_some() || amber.is_some()
                        {
                            let keep = tones.filter(|_| a.protect > 0.).map_or_else(
                                || trace.map_or(0., |(_, k)| k),
                                |m| 1. - m.compatible(bg),
                            );
                            Field {
                                gain: 1.,
                                bias: [0.; 3],
                                visible: 1.,
                                lost: keep,
                                foreground: None,
                            }
                        } else {
                            light.at(u, v)
                        };
                    let cover = cover + (1. - cover) * smooth(shade.lost / 0.91);
                    let mut ink = sample[3] / 255.;
                    let material = paper_detail.as_ref().map_or_else(
                        || rgb4(sample),
                        |tex| tex.sample(u * chart[0] - 0.5, v * chart[1] - 0.5),
                    );
                    let mut paper = add(mul(material, shade.gain), shade.bias);
                    if let Some((loss, tone)) = panel {
                        let border = (u.min(1. - u) * rw).min(v.min(1. - v) * rh);
                        let weight = 1. - smooth((border - 0.18) / 3.4);
                        ink *= 1. - loss * weight * 0.76;
                        paper = lerp(paper, tone, loss * (0.66 + weight * 0.3));
                    }
                    let mut on_board = 1.;
                    // A pale edge can leave a second copy of the old glyph.
                    // Extend coverage only where the reference and this
                    // exposure show the same polarity against the substrate.
                    if ink > 0.
                        && ink < 1.
                        && a.atlas.graded_paper
                        && !a.atlas.solid_paper
                        && pigment.is_none()
                        && pose.is_none()
                    {
                        let observed =
                            rgb4(read(&atlas.old, u * chart[0] - 0.5, v * chart[1] - 0.5));
                        let delta = lum(d(observed, material));
                        let amount = delta.signum() * lum(d(bg, paper));
                        let strength = smooth((delta.abs().min(amount) - 2.) / 5.);
                        ink += (1. - ink) * smooth((ink - 0.015) / 0.21) * strength;
                    }
                    if let Some(lamps) = &lamps {
                        (paper, ink) = lamps.change(u, v, bg);
                    } else if let Some(lit) = &amber {
                        paper = lit.base;
                        ink = lit.erase(bg);
                        if fixed_cells
                            && ink > 0.
                            && let Some(bands) = &band
                            && let Some((x, side)) = bands.nearest_edge(s * dims[0] * 0.5)
                        {
                            ink *=
                                1. - lit.neighbour(&atlas.old, [u, v], x / dims[0] + 0.5, side, rw);
                        }
                    } else if let Some((tone, _)) = trace {
                        paper = tone;
                        if !preserve {
                            // Defocused ink extends beyond the sharp mask.
                            // Taper the repair into the original film instead
                            // of exposing a hard quad around the replacement.
                            let border = (u.min(1. - u) * rw).min(v.min(1. - v) * rh);
                            // The sharp stroke is still present at the cap.
                            // Feather only the part added by optical spread.
                            ink += (smooth(border / 5.) - ink).max(0.) * defocus;
                        }
                    } else if let Some(tones) = tones {
                        ink = tones.cover(bg);
                        paper = tones.paper;
                    } else if let Some(pigment) = painted_ink {
                        let pigment = add(mul(pigment, shade.gain), shade.bias);
                        let mut support = painted::coverage(bg, paper, pigment);
                        if ink > 0. && support < 1. && a.atlas.estimates.is_some() {
                            // A chroma-subsampled stroke can deviate from
                            // the pigment line even on the reference frame.
                            // Only expand support where the current frame
                            // still agrees with that exact printed sample.
                            let old =
                                rgb4(read(&atlas.old, u * chart[0] - 0.5, v * chart[1] - 0.5));
                            let expected = add(mul(old, shade.gain), shade.bias);
                            let proximity = length(d(bg, expected)).min(length(d(bg, pigment)));
                            support = support.max(1. - smooth((proximity - 22.) / 16.));
                        }
                        ink *= support;
                        if let Some(board) = board {
                            on_board =
                                board.separate(bg, v, sample[3] / 255., &mut ink, &mut paper);
                        }
                    } else if let Some(film) = &light.lettering
                        && !preserve
                    {
                        paper = film.repair(u, v, bg, &mut ink);
                    } else if a.atlas.graded_paper && ink > 0. {
                        if let Some(pigment) = pigment {
                            paper = pigment.paper(&shade, bg, &mut ink);
                        } else if let Some(ramp) = &light.paper {
                            paper = ramp.at(u, v);
                        }
                        // Keep the actual moving finish between strokes and
                        // beside the letters, even with a large repair halo.
                        if let Some((_, _, direction)) = stock {
                            let offset = d(bg, paper);
                            let signal = direction * lum(offset);
                            // 4:2:0 material can carry a chroma fringe
                            // slightly beyond the luminance edge.
                            ink *= smooth((signal - 1.5) / 5.).max(
                                smooth((signal + 5.) / 5.) * smooth((length(offset) - 4.) / 7.),
                            );
                        }
                    } else if let Some(tone) = a.atlas.guide.get().and_then(|s| s.paper)
                        && panel.is_none()
                        && ink > 0.
                    {
                        if paper_detail.is_none() {
                            let flat = live.as_ref().map_or(1., |v| 1. - v.weight);
                            paper =
                                lerp(paper, add(mul(tone, shade.gain), shade.bias), 0.93 * flat);
                        }
                        // Keep original unprinted samples in the outer fringe.
                        let old = rgb4(read(&atlas.old, u * chart[0] - 0.5, v * chart[1] - 0.5));
                        if length(d(old, tone)) < 9. {
                            ink *= smooth((length(d(bg, paper)) - 5.) / 10.);
                        }
                    }
                    if let Some(live) = &live
                        && ink > 0.
                    {
                        paper = live.correct(paper, u, v);
                    }
                    let cell = if lamps.is_some() {
                        1.
                    } else if digit_grid {
                        let at = (s * dims[0] * 0.5 - c.x as f32) / c.scale as f32;
                        if cells
                            .iter()
                            .any(|(cell, _)| cell.limits[0] <= at && at < cell.limits[1])
                        {
                            1.
                        } else {
                            0.
                        }
                    } else {
                        band.as_ref()
                            .map_or(1., |parts| parts.cover(s * dims[0] * 0.5, 1.))
                    };
                    // A protruding tip can survive the ordinary soft cut.
                    // Only adjust the old ink, not the new type's coverage.
                    if let Some(gutters) = &gutters {
                        ink += (1. - ink) * smooth((ink - 0.18) / 0.64);
                        if panel.is_some() {
                            // The border supplies the plate, but only the
                            // actual ink calls for replacement. Keep the
                            // specular stripe over a shorter suffix intact.
                            let axis = d(gutters.tone, paper);
                            let signal = dot(d(bg, paper), axis) / dot(axis, axis).max(400.);
                            ink *= smooth((signal - 0.075) / 0.21);
                        }
                        if ink > 0. && cell < 1. / 2.4 {
                            let fringe =
                                gutters.fringe(s * dims[0] * 0.5, &atlas.old, u, v, rgb4(sample));
                            ink *= smooth(2.4 * cell).max(fringe);
                        }
                    } else {
                        ink *= cell;
                    }
                    let crossing = light.crossing;
                    let light = |v| frame.map_or(v, |f| f.space.light(v));
                    let base = if let (Some(f), Some(line)) = (frame, native.as_deref()) {
                        local::rgb(line.at(f, pos.0, pos.1))
                    } else {
                        bg
                    };
                    let surface = lerp(base, light(paper), ink);
                    let mut out = surface;
                    let mut over = |fg: Color, coverage: f32| {
                        ink += if crossing {
                            (1. - ink) * coverage
                        } else {
                            coverage
                        };
                        if let Some(f) = frame {
                            if coverage > 1e-6 {
                                let col = mul(fg, 1. / (coverage * 255.));
                                let tone = f.space.code(col);
                                let lit = if shade.gain == 1. && shade.bias == [0.; 3] {
                                    col
                                } else {
                                    light(add(mul(tone, shade.gain), shade.bias))
                                };
                                out = lerp(out, lit, coverage);
                            }
                        } else {
                            out = add(
                                add(mul(out, 1. - coverage), mul(fg, shade.gain)),
                                mul(shade.bias, coverage),
                            );
                        }
                    };
                    let material = if (label.is_some() || !stamps.is_empty())
                        && let Some(map) = pose.as_ref().and_then(|m| m.art.as_ref())
                    {
                        map.inverse([u, v], &mut glyph)
                            .map(|q| q.map(|x| x * 2. - 1.))
                    } else {
                        Some([s, t])
                    };
                    if let Some(print) = label
                        && let Some([s, t]) = material
                    {
                        let material = [u, v];
                        let [s, t] = if blocks != [0.; 2] {
                            // Reproduce only measured sampling loss. The cell
                            // boundary, repair and visibility use the exact point.
                            let at = |i: u32, f: f32| i as f32 + 0.5 + (3.5 - (i % 8) as f32) * f;
                            crate::bend::uv(inv, [at(x, blocks[0]), at(y, blocks[1])])
                                .map(|v| v * 2. - 1.)
                        } else {
                            [s, t]
                        };
                        let (dx, dy) = (
                            (s * dims[0] * 0.5 - sx) / (scale * grow[0]),
                            (t * dims[1] * 0.5 - sy) / (scale * grow[1]),
                        );
                        let local_x = co * dx + si * dy - shift
                            + amber.as_ref().map_or(0., |s| s.shift(v) * dims[0] / scale);
                        let local_y = co * dy - si * dx;
                        // Keep the original stack and material lighting but
                        // sample only the isolated print owning this cell.
                        let target = if cells.is_empty() {
                            Some((print, &filter, [0., 0.]))
                        } else {
                            cells
                                .iter()
                                .find(|(cell, _)| {
                                    cell.limits[0] <= local_x && local_x < cell.limits[1]
                                })
                                .map(|(owner, filter)| (&owner.print, filter, owner.center))
                        };
                        if let Some((print, filter, [x0, y0])) = target {
                            let [bw, bh] = print.display;
                            let u =
                                (local_x - x0 - print.response.slope * (local_y - y0)) / bw + 0.5;
                            let v = (local_y - y0) / bh + 0.5;
                            if (0.0..1.).contains(&u) && (0.0..1.).contains(&v) {
                                let (x, y) = (
                                    u * print.sharp.width() as f32 - 0.5,
                                    v * print.sharp.height() as f32 - 0.5,
                                );
                                let travel = shutter.as_ref().map(|(g, vectors)| {
                                    let [du, dv] = g.basis(material).at(vectors);
                                    let (a, b) = (du * dims[0] / scale, dv * dims[1] / scale);
                                    let vx = (co * a + si * b) * print.sharp.width() as f32 / bw;
                                    let vy = (co * b - si * a) * print.sharp.height() as f32 / bh;
                                    [vx, vy]
                                });
                                let mut sharp = filter.as_ref().map_or_else(
                                    || print.sharp.sample(x, y),
                                    |lens| lens.sample(u, v, travel),
                                );
                                let mut soft = if filter.is_none() {
                                    print.prefilter[0].sample(x, y)
                                } else {
                                    sharp
                                };
                                if filter.is_none()
                                    && let Some([vx, vy]) = travel
                                {
                                    let speed = vx * vx + vy * vy;
                                    if speed > 0.24 {
                                        // Integrate the moving premultiplied texel along
                                        // its exposure. Perpendicular defocus stays local.
                                        let limit = (4.5 / speed.sqrt()).min(1.);
                                        let (mx, my) = (vx * limit, vy * limit);
                                        for dt in [-1., -0.5, 0.5, 1.] {
                                            let value =
                                                print.sharp.sample(x + mx * dt, y + my * dt);
                                            for ch in 0..4 {
                                                sharp[ch] += value[ch]
                                            }
                                        }
                                        for ch in 0..4 {
                                            sharp[ch] *= 0.2;
                                            soft[ch] += (sharp[ch] - soft[ch]) * 0.55;
                                        }
                                    }
                                }
                                if filter.is_none()
                                    && distant > 0.
                                    && let Some(m) = print.prefilter.get(1)
                                {
                                    let coarse = m.sample(x, y);
                                    for k in 0..4 {
                                        soft[k] += (coarse[k] - soft[k]) * 0.86 * distant;
                                    }
                                }
                                let mut coverage =
                                    (sharp[3] + (soft[3] - sharp[3]) * soften) / 255.;
                                let mut fg = lerp(rgb4(sharp), rgb4(soft), soften);
                                let mut gain = print.response.factor(coverage);
                                if print_density != 1. {
                                    gain = (gain * print_density).min(1. / coverage.max(1e-5));
                                }
                                if print.response.measured {
                                    gain *= density;
                                }
                                if recover > 0. {
                                    let alpha = gain * coverage;
                                    gain *=
                                        1. + recover * (1. - alpha) * smooth((alpha - 0.16) / 0.38);
                                }
                                coverage *= gain;
                                fg = mul(fg, gain);
                                if let Some(tone) = dark_ink
                                    && coverage > 0.
                                {
                                    fg = mul(
                                        light(tone),
                                        coverage * if frame.is_some() { 255. } else { 1. },
                                    );
                                }
                                if !a.atlas.ink_ramp.is_empty()
                                    && print.response.measured
                                    && coverage > 0.
                                {
                                    fg = mul(
                                        light(imprint::ramp_at(&a.atlas.ink_ramp, material[0])),
                                        coverage * if frame.is_some() { 255. } else { 1. },
                                    );
                                }
                                if let Some(tones) = tones
                                    && measured_ink
                                    && coverage > 0.
                                {
                                    coverage = (coverage
                                        * (1. + 0.22 * reduction * (1. - 0.5 * coverage)))
                                        .min(1.);
                                    fg = mul(
                                        light(tones.ink),
                                        coverage * if frame.is_some() { 255. } else { 1. },
                                    );
                                }
                                if let Some((half, edge)) = caps {
                                    let taper = smooth((half - local_y.abs()) / edge);
                                    coverage *= taper;
                                    fg = mul(fg, taper);
                                }
                                if let Some(lit) = &amber {
                                    let step = dims[0] * print.sharp.width() as f32
                                        / (bw * scale * grow[0]);
                                    let (tone, amount) =
                                        lit.illuminate(print, [x, y], sharp[3], material, bg, step);
                                    coverage = amount;
                                    fg = mul(
                                        light(tone),
                                        coverage * if frame.is_some() { 255. } else { 1. },
                                    );
                                }
                                // Projection and lens filtering can spread ink
                                // past a cell even when the erase mask is local.
                                if fixed_cells {
                                    coverage *= cell;
                                    fg = mul(fg, cell);
                                }
                                if fitted_board {
                                    coverage *= on_board;
                                    fg = mul(fg, on_board);
                                }
                                if let Some((relief, pigment)) = relief
                                    && coverage > 1e-5
                                {
                                    let amount = if a.atlas.estimates.is_some() {
                                        1.
                                    } else {
                                        on_board * smooth((sample[3] - 128.) / 96.)
                                    };
                                    let tone = frame.map_or_else(
                                        || mul(fg, coverage.recip()),
                                        |f| f.space.code(mul(fg, (coverage * 255.).recip())),
                                    );
                                    let printed = relief.print(tone, pigment, rgb4(sample), amount);
                                    if printed != tone {
                                        fg = mul(
                                            light(printed),
                                            coverage * if frame.is_some() { 255. } else { 1. },
                                        );
                                    }
                                }
                                over(fg, coverage);
                            }
                        }
                    }
                    if !stamps.is_empty()
                        && let Some(coord) = material
                    {
                        let uv = coord.map(|x| 0.5 * x + 0.5);
                        let motion = shutter
                            .as_ref()
                            .map(|(g, vectors)| g.basis([u, v]).at(vectors));
                        for stamp in &stamps {
                            if let Some(pixel) = stamp.sample(uv, motion) {
                                over(rgb4(pixel), pixel[3] / 255.);
                            }
                        }
                    }
                    let edge = (((1. - s.abs()) * rw).min((1. - t.abs()) * rh) * 0.5).clamp(0., 1.);
                    let value = match view {
                        "mask" => lerp(bg, [252., 94., 60.], ink * 0.82),
                        "occlusion" => lerp(
                            bg,
                            [80., 223., 253.],
                            0.86 * (1. - shade.visible * (1. - cover)),
                        ),
                        _ => {
                            if ink == 0. {
                                continue;
                            }
                            // The coarse field locates foreground boundaries. Estimate
                            // subpixel coverage from the decoded output pixel itself;
                            // blending whole colours again would leave a pale sliver
                            // of the old stroke along the occluder.
                            let k = alpha
                                * edge
                                * (1. - cover)
                                * mask.as_ref().map_or(1., |q| q.at(x, y));
                            if crossing {
                                if shade.visible == 0. {
                                    continue;
                                }
                                if shade.visible >= 0.999 {
                                    lerp(base, out, k)
                                } else {
                                    let plate = rgb4(read(
                                        &atlas.old,
                                        u * chart[0] - 0.5,
                                        v * chart[1] - 0.5,
                                    ));
                                    let (mixed, weight) =
                                        shade.composite_edge(bg, base, out, ink, plate, light);
                                    lerp(base, mixed, k * weight)
                                }
                            } else if let Some((fg, prior)) = shade.foreground {
                                let a =
                                    rgb4(read(&atlas.old, u * chart[0] - 0.5, v * chart[1] - 0.5));
                                let pred = add(mul(a, shade.gain), shade.bias);
                                let ray = d(pred, fg);
                                let fraction =
                                    (dot(d(bg, fg), ray) / (dot(ray, ray) + 1.)).clamp(0., 1.);
                                let residual = length(d(bg, add(fg, mul(ray, fraction))));
                                let confidence = smooth((length(ray) - 14.) / 30.)
                                    * (1. - smooth((residual - 16.) / 30.));
                                // A smooth highlight on the foreground also changes
                                // its colour. Only extend the matte into that side
                                // when the pixel actually lies on the mixing line.
                                let evidence = smooth((length(d(bg, fg)) - 9.) / 22.)
                                    * (1. - smooth((residual - 8.) / 14.))
                                    * smooth((length(ray) - 22.) / 29.);
                                let damp = 1. - smooth((prior - 0.57) / 0.31) * (1. - evidence);
                                let visibility =
                                    shade.visible + (fraction - shade.visible) * confidence;
                                let coverage = sample[3] / 255.;
                                let old = lerp(base, light(pred), coverage * confidence);
                                // The old contribution is already in the sample.
                                // Subtract it even where the evidence isn't strong
                                // enough to introduce entirely new lettering.
                                add(base, mul(d(lerp(surface, out, damp), old), visibility * k))
                            } else {
                                lerp(base, out, shade.visible * k)
                            }
                        }
                    };
                    if let (Some(f), Some(line)) = (frame, native.as_deref_mut()) {
                        if value != base {
                            let a = line.at(f, pos.0, pos.1)[3];
                            line.put(f.space, pos.0, dst, local::rgba(value, a))
                        }
                    } else {
                        for b in 0..3 {
                            dst[b] = (value[b] + 0.5) as u8
                        }
                    }
                }
            });
        let mut report = passage.map(|(p, _)| p.observation()).unwrap_or_default();
        if let Some(display) = lamps {
            report.segment_mismatch = !display.visible();
            report.weak_segment = display.weak;
        }
        report.bright_border = amber.is_some_and(|s| s.touches);
        Ok(report)
    }
}
pub fn inspect(p: &Project, c: &Clip, t: i64, mode: &str) -> Result<RgbaImage> {
    let mut frame = Media::default().take_source(p, p.clip(&c.parent)?, t)?;
    if mode != "original" {
        Cache::default().apply(p, c, &mut frame, t, mode, None, None, None)?;
    }
    Ok(frame)
}

// Fit a single row, in the roughly pinned image. Near-horizontal and
// near-vertical vanishing directions are independent. The result is offered
// as four editable points, never used as an automatic tracking correction.
pub fn fit_line(p: &Project, src: &Clip, t: i64, q: Quad) -> Result<Quad> {
    ensure!(
        src.visual() && src.active(t) && crate::plane::valid(q),
        "请先框住一行文字"
    );
    let im = Media::default().source(p, src, t)?;
    if let Some(rect) = upright(&im, q) {
        return Ok(rect);
    }
    fit_letters(&im, q)
}

// On a short line, the tallest parts of two different glyphs often disagree
// by more than the actual perspective. Require independent horizontal AND
// vertical stroke evidence in the source before using an upright envelope.
pub(crate) fn upright(im: &RgbaImage, q: Quad) -> Option<Quad> {
    if !crate::plane::valid(q) {
        return None;
    }
    let (iw, ih) = im.dimensions();
    let [x, y, w, h] = crate::coords::pixel_rect((iw, ih), crate::plane::rect(q));
    if w < 24 || h < 18 || w > h * 8 || h > w * 2 {
        return None;
    }
    for i in 0..4 {
        let axis = 1 - i % 2;
        let delta = (q[i][axis] - q[(i + 1) % 4][axis]).abs();
        if delta * [iw, ih][axis] as f32 > 0.28 * [w, h][axis] as f32 {
            return None;
        }
    }
    let mut hist = [[0f32; 4]; 2];
    let mut cols = vec![[0.; 2]; w as usize];
    let mut rows = vec![[0.; 2]; h as usize];
    let mut peak = 0f32;
    let luma = |i, j| {
        let px = im[(i, j)];
        px[0] as f32 * 0.299 + px[1] as f32 * 0.587 + px[2] as f32 * 0.114
    };
    let step = (h / 240).max(1) as usize;
    for j in (y.max(1)..(y + h).min(ih - 1)).step_by(step) {
        for i in (x.max(1)..(x + w).min(iw - 1)).step_by(step) {
            let (a, b) = (luma(i - 1, j - 1), luma(i + 1, j - 1));
            let (c, d) = (luma(i - 1, j + 1), luma(i + 1, j + 1));
            let gx = b + d - a - c + 2. * (luma(i + 1, j) - luma(i - 1, j));
            let gy = c + d - a - b + 2. * (luma(i, j + 1) - luma(i, j - 1));
            let (major, minor, axis) = if gx.abs() >= gy.abs() {
                (gx, gy, 0)
            } else {
                (gy, gx, 1)
            };
            if major.abs() < 168. {
                continue;
            }
            let power = major.abs();
            peak = peak.max(power);
            for v in [&mut cols[(i - x) as usize], &mut rows[(j - y) as usize]] {
                v[1] = f32::max(v[1], power.min(v[0]));
                v[0] = power.max(v[0]);
            }
            let slope = minor / major;
            if slope.abs() < 0.42 {
                let v = &mut hist[axis];
                v[0] += 1.;
                if slope.abs() < 0.025 {
                    v[1] += 1.;
                }
                if slope.abs() < 0.08 {
                    v[2] += slope;
                    v[3] += 1.;
                }
            }
        }
    }
    if !hist
        .into_iter()
        .all(|[n, straight, drift, k]| n >= 28. && straight > n * 0.43 && drift.abs() < k * 0.009)
    {
        return None;
    }
    let strong = |v: &[f32; 2]| v[1] > peak * 0.42;
    let extent = |v: &[[f32; 2]]| -> Option<(u32, u32)> {
        let a = v.iter().position(strong)?;
        let b = v.iter().rposition(strong)? + 1;
        (b - a >= v.len() / 3).then_some((a as u32, b as u32))
    };
    let (l, r) = extent(&cols)?;
    let (mut t, mut b) = extent(&rows)?;
    // A rotated detection box can graze the adjacent line. Exclude isolated
    // slivers above or below a substantial interval of empty scanlines.
    let mut last = t;
    for line in t + 1..b {
        if !strong(&rows[line as usize]) {
            continue;
        }
        if line - last > (h / 9).max(5) {
            if last - t < h / 6 && b - line > h / 2 {
                t = line;
            } else if b - line < h / 6 && last - t > h / 2 {
                b = last + 1;
                break;
            }
        }
        last = line;
    }
    let pad = ((b - t) as f32 * 0.15).round().clamp(3., 24.) as u32;
    let [l, r] = [(x + l).saturating_sub(pad), (x + r + pad).min(iw)].map(|v| v as f32 / iw as f32);
    let [t, b] = [(y + t).saturating_sub(pad), (y + b + pad).min(ih)].map(|v| v as f32 / ih as f32);
    let rect = [[l, t], [r, t], [r, b], [l, b]];
    crate::plane::valid(rect).then_some(rect)
}

pub(crate) fn fit_letters(im: &RgbaImage, q: Quad) -> Result<Quad> {
    ensure!(crate::plane::valid(q), "请先框住一行文字");
    let map = H::new(q);
    let [rw, rh] = size(sized(q, im.width() as f32, im.height() as f32));
    let scale = (920. / rw.max(rh)).min(1.);
    let (w, h) = ((rw * scale) as usize, (rh * scale) as usize);
    ensure!(w >= 22 && h >= 10, "请框住完整字行，或手动拖动四角");
    // A near-square selection has too little baseline for extrapolating
    // both ends. On one or two digits the curve of a single stroke can
    // otherwise carry the repair over the neighbouring unit.
    if rw < 1.5 * rh {
        return Ok(q);
    }
    let shape = Chart {
        w: w + 12,
        h: h + 12,
        pad: 6,
    };
    let image = shape.extract(im, q);
    // A uniform inner rim surrounding a complete line is stronger evidence
    // for its bounds than the trim of a neighbouring panel or bodywork.
    if !crate::reading::ink::oblique::angled(q, im.dimensions())
        && Ground::estimate(&image, shape.w, shape.h, shape.pad).is_some()
    {
        return Ok(q);
    }
    let (marks, _) = mask(&shape, &image, "auto", 0., [255.; 3], None);
    // Exclude hairline rules and small fragments of adjacent lines.
    let r = (h.min(w) / 63).clamp(1, 5);
    let core = average(&marks, shape.w, r);
    let mut edges = [Vec::new(), Vec::new()];
    let mut all = vec![];
    let mut hist = [[0f32; 61]; 2];
    for x in 0..w {
        let mut ymin = h;
        let mut ymax = 0;
        let start = x + 6 + 6 * shape.w;
        let mut cnt = 0;
        for y in 0..h {
            let i = start + y * shape.w;
            if marks[i] > 0.89 && core[i] > 0.72 {
                ymin = ymin.min(y);
                ymax = ymax.max(y);
                cnt += 1;
            }
            if core[i] < 0.26 || marks[i - 1] + marks[i + 1] <= 0.9 {
                continue;
            }
            let gx = lum(d(image[i + 1], image[i - 1]));
            let gy = lum(d(image[i + shape.w], image[i - shape.w]));
            if gx.abs() > 16. && gy.abs() < gx.abs() * 0.72 {
                let bin = ((-gy / gx) * 40. + 30.).round() as usize;
                hist[(x >= w / 2) as usize][bin] += gx.abs();
            }
        }
        if cnt < (h / 34).max(2) {
            continue;
        }
        edges[0].push([x as f32, ymin as f32]);
        edges[1].push([x as f32, ymax as f32]);
        all.push((x as f32, (ymin + ymax) as f32 * 0.5));
    }
    ensure!(all.len() >= w / 8, "字迹过少，保留手动四角");
    let estimate = |v: &[[f32; 2]]| -> Result<(f32, f32)> {
        let mut best = (0., 0., 0.);
        let tol = (h as f32 * 0.024).max(1.6);
        let mut rng = 5u32;
        let mut pick = || {
            rng = rng.wrapping_mul(1103515245).wrapping_add(12345);
            v[(rng >> 9) as usize % v.len()]
        };
        for _ in 0..210 {
            let [x, y] = pick();
            let [a, b] = pick();
            if (a - x).abs() < w as f32 * 0.26 {
                continue;
            }
            let m = (b - y) / (a - x);
            let k = y - m * x;
            let count: f32 = v
                .iter()
                .map(|[x, y]| (1. - ((x * m + k - y) / tol).powi(2)).max(0.))
                .sum();
            if count > best.0 {
                best = (count, m, k)
            }
        }
        ensure!(
            best.0 > v.len() as f32 * 0.17,
            "未找到稳定的字行边界，可手动校正"
        );
        Ok((best.1, best.2))
    };
    let ((top, t0), (bot, b0)) = (estimate(&edges[0])?, estimate(&edges[1])?);
    // A consensus line can run along the x-height of lower-case letters.
    // Keep the slope, then admit ascenders and descenders supported by
    // several columns of ink. Isolated specks and adjacent rules were
    // excluded by the core test above.
    let shoulder = |edge: &[[f32; 2]], m: f32, b: f32, dir: f32| {
        let residual = edge.iter().map(|[x, y]| dir * (y - (m * x + b))).collect();
        let gap = quantile(residual, 0.94);
        if gap > 0.10 * h as f32 && gap < 0.41 * h as f32 {
            gap
        } else {
            0.
        }
    };
    let up = shoulder(&edges[0], top, t0, -1.);
    let down = shoulder(&edges[1], bot, b0, 1.);
    let slants = hist.map(|a| {
        let k = (2..59)
            .max_by_key(|&i| {
                ((a[i - 2] + a[i + 2]) + 2. * (a[i - 1] + a[i + 1]) + 3. * a[i]) as u32
            })
            .unwrap();
        let mut n = 0.;
        let mut sum = 0.;
        for j in k - 2..=k + 2 {
            sum += a[j] * (j as f32 - 30.);
            n += a[j]
        }
        if n < 240. { 0. } else { sum / n / 40. }
    });
    let (left, right) = (
        slants[0] * 1.42 - slants[1] * 0.42,
        slants[1] * 1.42 - slants[0] * 0.42,
    );
    let mut span = vec![];
    for (x, y) in all {
        let (a, b) = (top * x + t0, bot * x + b0);
        if y < a - 3. || y > b + 3. || b - a < 5. {
            continue;
        }
        let shear = left + (right - left) * x / w as f32;
        span.push(x - shear * (y - (a + b) * 0.5));
    }
    let (l, r) = (quantile(span.clone(), 0.003), quantile(span, 0.997));
    ensure!(r - l > w as f32 * 0.4, "字迹未覆盖选框，请手动调整");
    let side = |x: f32, z: f32, dir: f32| {
        let (u, v) = (top * x + t0, bot * x + b0);
        let center = (u + v) * 0.5;
        let half = (v - u + 1.) * 0.5;
        let edge = x + dir * (half * 0.34 + 2.);
        let point = |y: f32, sl: f32| {
            let y = (y + sl * (edge - x - z * center)) / (1. - sl * z);
            let l = edge + z * (y - center);
            map.at((2. * l + 1.) / w as f32 - 1., (2. * y + 1.) / h as f32 - 1.)
                .map(|v| v.clamp(0., 1.))
        };
        [
            point(center - half * 1.42 - up, top),
            point(center + half * 1.42 + down, bot),
        ]
    };
    let [a, d] = side(l, left, -1.);
    let [b, c] = side(r, right, 1.);
    let result = [a, b, c, d];
    ensure!(crate::plane::valid(result), "无法拟合四角，请调整原框");
    Ok(result)
}
