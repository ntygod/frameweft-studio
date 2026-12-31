//! Original-grid matting. Keep runs of clear/solid pixels and the recovered
//! foreground colours only where the lens mixes background with foreground.
#[path = "filament.rs"]
mod filament;
use crate::vision::pixels;
use anyhow::{Context, Result, ensure};
use image::{GrayImage, RgbaImage, imageops};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use windows::Win32::Security::Cryptography::{CRYPT_STRING_BASE64, CryptStringToBinaryA};

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct Soft {
    w: u32,
    h: u32,
    data: String,
    pub(crate) edge: u32,
    #[serde(default)]
    pub guided: u32,
    pub(crate) iou: f32,
    pub(crate) object: f32,
    pub(crate) identity: f32,
    pub paired: bool,
}
fn emit(buf: &mut Vec<u8>, mut n: usize) {
    while n >= 128 {
        buf.push((n as u8 & 127) | 128);
        n >>= 7
    }
    buf.push(n as u8)
}
fn pack(c: Color) -> u16 {
    let [r, g, b] = c.map(|v| v.clamp(0., 255.) / 255.);
    (((r * 31. + 0.5) as u16) << 11) | (((g * 63. + 0.5) as u16) << 5) | ((b * 31. + 0.5) as u16)
}
fn expand(c: u16) -> [u8; 3] {
    let (r, g, b) = ((c >> 11) as u8, ((c >> 5) & 63) as u8, (c & 31) as u8);
    [r << 3 | r >> 2, g << 2 | g >> 4, b << 3 | b >> 2]
}
impl Soft {
    pub(crate) fn bytes(&self) -> usize {
        self.data.capacity()
    }
    pub(crate) fn valid(&self) -> bool {
        (1..=16384).contains(&self.w)
            && (1..=16384).contains(&self.h)
            && !self.data.is_empty()
            && self.edge <= self.w * self.h
            && self.data.len() < 64 << 20
    }
    fn encode(
        w: u32,
        h: u32,
        alpha: &[u8],
        colors: &[u16],
        info: [f32; 3],
        paired: bool,
    ) -> Result<Self> {
        let mut code = Vec::new();
        let mut i = 0;
        let mut edge = 0;
        while i < alpha.len() {
            let a = alpha[i];
            if a == 0 || a == 255 {
                let start = i;
                i += 1;
                while i < alpha.len() && alpha[i] == a {
                    i += 1
                }
                emit(&mut code, ((i - start) << 1) + usize::from(a == 255));
            } else {
                let begin = i;
                while i < alpha.len() && alpha[i] != 0 && alpha[i] != 255 {
                    i += 1
                }
                code.push(0);
                emit(&mut code, i - begin);
                edge += (i - begin) as u32;
                for j in begin..i {
                    code.push(alpha[j]);
                    code.extend_from_slice(&colors[j].to_le_bytes());
                }
            }
        }
        let [iou, object, identity] = info;
        Ok(Self {
            w,
            h,
            data: crate::mcp::base64(&code)?,
            edge,
            iou,
            object,
            identity,
            paired,
            guided: 0,
        })
    }
    pub(crate) fn painted(tile: &RgbaImage, count: u32, prev: Option<&Self>) -> Result<Self> {
        let alpha: Vec<_> = tile.pixels().map(|p| p[3]).collect();
        let colors: Vec<_> = tile
            .pixels()
            .map(|p| pack([p[0] as f32, p[1] as f32, p[2] as f32]))
            .collect();
        let mut z = Self::encode(
            tile.width(),
            tile.height(),
            &alpha,
            &colors,
            prev.map_or([1., 1., 1.], |m| [m.iou, m.object, m.identity]),
            prev.is_some_and(|m| m.paired),
        )?;
        z.guided = count.saturating_add(prev.map_or(0, |m| m.guided));
        Ok(z)
    }
    /// Preserve sub-pixel coverage and foreground colour outside a stroke.
    /// The UI edits a downsampled binary view; replacing the whole native
    /// mask by that view would create a one-frame shimmer at every key.
    pub(crate) fn repaint(&self, w: u32, h: u32, paint: &[[u32; 4]]) -> Result<Self> {
        let mut buf = vec![255u8; self.w as usize * self.h as usize * 4];
        self.apply(&mut buf, false, 1., 0.)
            .context("读取柔边数据失败")?;
        let mut alpha = Vec::with_capacity(buf.len() / 4);
        let mut colors = Vec::with_capacity(buf.len() / 4);
        for p in buf.chunks_exact(4) {
            alpha.push(p[3]);
            colors.push(pack([p[0] as f32, p[1] as f32, p[2] as f32]));
        }
        let x = |u: u32| ((u * self.w + w / 2) / w).min(self.w);
        let y = |v: u32| ((v * self.h + h / 2) / h).min(self.h);
        let mut count = 0;
        for &[j, l, r, k] in paint {
            for row in y(j)..y(j + 1) {
                let start = row * self.w;
                let run = &mut alpha[(start + x(l)) as usize..(start + x(r)) as usize];
                run.fill(if k == 1 { 255 } else { 0 });
                count += run.len() as u32;
            }
        }
        let mut replacement = Self::encode(
            self.w,
            self.h,
            &alpha,
            &colors,
            [1., self.object, 1.],
            false,
        )?;
        replacement.guided = count;
        Ok(replacement)
    }
    /// Thin edge queries use only the original alpha, never a placed proxy.
    /// Weak ownership avoids retaining a project on a render worker thread.
    pub(crate) fn coverage(
        self: &std::sync::Arc<Self>,
    ) -> Option<std::sync::Arc<image::GrayImage>> {
        use std::sync::{Arc, Weak};
        type Pair = (Weak<Soft>, Arc<image::GrayImage>);
        thread_local! {static LAST:std::cell::RefCell<Option<Pair>>=const{std::cell::RefCell::new(None)};}
        LAST.with_borrow_mut(|slot| {
            if let Some((weak, im)) = slot
                && weak.ptr_eq(&Arc::downgrade(self))
            {
                return Some(im.clone());
            }
            if !self.valid() || self.w * self.h > 24_000_000 {
                return None;
            }
            let mut bytes = vec![255; (self.w * self.h * 4) as usize];
            self.apply(&mut bytes, true, 0., 0.)?;
            let im = Arc::new(image::GrayImage::from_raw(
                self.w,
                self.h,
                bytes.chunks_exact(4).map(|v| v[3]).collect(),
            )?);
            *slot = Some((Arc::downgrade(self), im.clone()));
            Some(im)
        })
    }
    fn apply(&self, buf: &mut [u8], raw: bool, spill: f32, bias: f32) -> Option<()> {
        let mut bytes = vec![0u8; self.data.len()];
        let mut n = bytes.len() as u32;
        unsafe {
            CryptStringToBinaryA(
                self.data.as_bytes(),
                CRYPT_STRING_BASE64,
                Some(bytes.as_mut_ptr()),
                &mut n,
                None,
                None,
            )
            .ok()?
        }
        let mut bytes = bytes[..n as usize].iter().copied();
        let count = |it: &mut std::iter::Copied<std::slice::Iter<'_, u8>>| -> Option<usize> {
            let mut v = 0;
            for k in 0..5 {
                let d = it.next()?;
                v |= ((d & 127) as usize) << (7 * k);
                if d < 128 {
                    return Some(v);
                }
            }
            None
        };
        let mut offset = 0;
        while offset < buf.len() {
            let val = count(&mut bytes)?;
            let size = if val == 0 {
                count(&mut bytes)?
            } else {
                val >> 1
            };
            if size == 0 {
                return None;
            }
            let end = offset + size * 4;
            let area = buf.get_mut(offset..end)?;
            if val == 0 {
                for pixel in area.chunks_exact_mut(4) {
                    let a = bytes.next()?;
                    let fg = expand(u16::from_le_bytes([bytes.next()?, bytes.next()?]));
                    if raw {
                        pixel[3] = if a >= 128 { pixel[3] } else { 0 };
                        continue;
                    }
                    for k in 0..3 {
                        pixel[k] = (pixel[k] as f32
                            + (fg[k] as f32 - pixel[k] as f32) * spill
                            + 0.5) as u8;
                    }
                    let a = a as f32 / 255.;
                    let a = (a + 4. * bias * a * (1. - a)).clamp(0., 1.);
                    pixel[3] = (pixel[3] as f32 * a + 0.5) as u8;
                }
            } else if val & 1 == 0 {
                area.fill(0)
            }
            offset = end;
        }
        Some(())
    }
    pub fn render(
        &self,
        src: &RgbaImage,
        r: [f64; 4],
        raw: bool,
        spill: f32,
        bias: f32,
    ) -> Option<RgbaImage> {
        if !self.valid() {
            return None;
        }
        let [x, y, w, h] = pixels(src, r);
        let mut im = imageops::crop_imm(src, x, y, w, h).to_image();
        let native = im.dimensions() == (self.w, self.h);
        let mut sampled = if native {
            None
        } else {
            Some(imageops::resize(
                &im,
                self.w,
                self.h,
                imageops::FilterType::Triangle,
            ))
        };
        let buf = sampled.as_mut().unwrap_or(&mut im).as_mut();
        self.apply(buf, raw, spill, bias)?;
        // The analysis was done at project resolution. On a resized project
        // transfer the matte and fringe colour, never a resampled interior.
        if let Some(mut small) = sampled {
            for p in small.pixels_mut() {
                for k in 0..3 {
                    p[k] = (p[k] as u16 * p[3] as u16 / 255) as u8
                }
            }
            let scaled = imageops::resize(&small, w, h, imageops::FilterType::Triangle);
            for (p, q) in im.pixels_mut().zip(scaled.pixels()) {
                p[3] = q[3];
                if (1..255).contains(&q[3]) {
                    for k in 0..3 {
                        p[k] = (q[k] as u16 * 255 / q[3] as u16).min(255) as u8;
                    }
                }
            }
        }
        Some(im)
    }
}

type Color = [f32; 3];
fn color(im: &RgbaImage, i: usize) -> Color {
    let v = &im.as_raw()[i * 4..i * 4 + 3];
    [v[0] as f32, v[1] as f32, v[2] as f32]
}
fn dot(a: Color, b: Color) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn d(a: Color, b: Color) -> Color {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn mix(a: Color, b: Color, k: f32) -> Color {
    std::array::from_fn(|i| a[i] + k * (b[i] - a[i]))
}
fn norm(a: Color) -> f32 {
    dot(a, a) / 3.
}
fn unit(x: f32) -> f32 {
    x.clamp(0., 1.)
}
fn smooth(x: f32) -> f32 {
    let x = unit(x);
    x * x * (3. - 2. * x)
}
fn shift(i: usize, w: usize, h: usize, dx: isize, dy: isize) -> usize {
    let col = (i % w).saturating_add_signed(dx).min(w - 1);
    (i / w).saturating_add_signed(dy).min(h - 1) * w + col
}
// Distance to the opposite label, measured at pixel centres. This keeps
// stable regions out of the expensive colour and motion solves.
fn band(prior: &[u8], w: usize, h: usize) -> Vec<u16> {
    let mut dist = vec![3000u16; w * h];
    let mut edge = |i: usize, j: usize, k: u16| {
        dist[i] = dist[i].min(if (prior[i] >= 128) != (prior[j] >= 128) {
            5
        } else {
            dist[j] + k
        });
    };
    for y in 0..h {
        let first = y * w;
        for x in 0..w {
            let i = first + x;
            if x > 0 {
                edge(i, i - 1, 10)
            }
            if y > 0 {
                edge(i, i - w, 10);
                if x > 0 {
                    edge(i, i - 1 - w, 14)
                }
                if x + 1 < w {
                    edge(i, i + 1 - w, 14)
                }
            }
        }
    }
    for y in (0..h).rev() {
        let first = y * w;
        for x in (0..w).rev() {
            let i = first + x;
            if x + 1 < w {
                edge(i, i + 1, 10)
            }
            if y + 1 < h {
                edge(i, i + w, 10);
                if x > 0 {
                    edge(i, i + w - 1, 14)
                }
                if x + 1 < w {
                    edge(i, i + w + 1, 14)
                }
            }
        }
    }
    dist
}
const DIR: [(isize, isize); 8] = [
    (-1, 0),
    (1, 0),
    (0, -1),
    (0, 1),
    (-1, -1),
    (1, 1),
    (-1, 1),
    (1, -1),
];
#[derive(Clone, Copy, Default)]
struct Estimate {
    alpha: f32,
    fg: Color,
    bg: Color,
    reliability: f32,
}
// Fit a discriminating colour direction using the reliable interior
// and the local exterior ring. Use it only with on-frame evidence of
// class separation. This can see through a gap *inside* a coarse mask.
// No particular chroma or background colour is assumed.
pub(crate) struct Separation {
    axis: Color,
    lo: f32,
    hi: f32,
    fg: Color,
    bg: Color,
    palette: Vec<Color>,
}
impl Separation {
    fn applicable(&self, im: &RgbaImage, prior: &[u8], dist: &[u16]) -> bool {
        let mut counts = [0usize; 2];
        let mut agree = [0usize; 2];
        for i in (0..prior.len()).step_by((prior.len() / 6400) | 1) {
            let inner = prior[i] > 128;
            if dist[i] < 65 || (!inner && dist[i] > 450) {
                continue;
            }
            let k = usize::from(inner);
            counts[k] += 1;
            let a = (dot(color(im, i), self.axis) - self.lo) / (self.hi - self.lo);
            agree[k] += usize::from(if inner { a > 0.52 } else { a < 0.38 })
        }
        counts[0] > 35
            && counts[1] > 35
            && agree[0] * 100 >= counts[0] * 78
            && agree[1] * 100 >= counts[1] * 61
    }

    fn fit(im: &RgbaImage, mask: &[u8], dist: &[u16], r: usize) -> Option<Self> {
        let mut classes: [Vec<Color>; 2] = Default::default();
        let stride = ((mask.len() / 6500) | 1).clamp(5, 139);
        for i in (0..mask.len()).step_by(stride) {
            let inside = mask[i] >= 128;
            if dist[i] < (r * if inside { 11 } else { 19 }) as u16 || (!inside && dist[i] > 460) {
                continue;
            }
            classes[usize::from(inside)].push(color(im, i));
        }
        if classes.iter().any(|a| a.len() < 44) {
            return None;
        }
        let mean = |a: &[Color]| -> Color {
            std::array::from_fn(|k| a.iter().map(|c| c[k]).sum::<f32>() / a.len() as f32)
        };
        let bg = mean(&classes[0]);
        let fg = mean(&classes[1]);
        let mut cov = [[0.; 3]; 3];
        for (a, m) in classes.iter().zip([bg, fg]) {
            for &v in a {
                let q = d(v, m);
                for i in 0..3 {
                    for j in 0..3 {
                        cov[i][j] += q[i] * q[j] / a.len() as f32
                    }
                }
            }
        }
        let mut ratio = 0.;
        let mut axis = [0.; 3];
        for u in 0..=3 {
            for v in -3..=3 {
                for k in -3..=3 {
                    let e = [u as f32, v as f32, k as f32];
                    let len = dot(e, e).sqrt();
                    if len == 0. {
                        continue;
                    }
                    let delta = dot(d(fg, bg), e);
                    let variance = dot(e, cov.map(|row| dot(row, e)));
                    let q = delta.abs() / (variance + 260. * len * len).sqrt();
                    if q > ratio {
                        ratio = q;
                        axis = e.map(|x| x * delta.signum() / len)
                    }
                }
            }
        }
        if ratio < 3.25 {
            return None;
        }
        // Keep the separate materials on a multicoloured subject.
        // Pixels matching a confident interior should stay opaque even
        // when a second, more saturated material dominates the mean.
        let mut palette = Vec::<(Color, u32)>::new();
        for &c in &classes[1] {
            if let Some((q, n)) = palette.iter_mut().find(|(q, _)| norm(d(*q, c)) < 144.) {
                *n += 1;
                *q = mix(*q, c, 1. / (*n as f32));
            } else if palette.len() < 48 {
                palette.push((c, 1))
            }
        }
        let palette = palette
            .into_iter()
            .filter(|(_, n)| *n >= 5)
            .map(|(c, _)| c)
            .collect();
        let mut v = classes.map(|a| a.into_iter().map(|c| dot(c, axis)).collect::<Vec<_>>());
        for q in &mut v {
            q.sort_unstable_by(f32::total_cmp)
        }
        let lo = v[0][v[0].len() * 65 / 100];
        let hi = v[1][v[1].len() * 40 / 100];
        let gap = v[1][v[1].len() / 10] - v[0][v[0].len() * 97 / 100];
        if hi - lo < 52. || gap < 0.27 * (hi - lo) {
            return None;
        }
        Some(Self {
            palette,
            axis,
            lo,
            hi,
            fg,
            bg,
        })
    }
    fn solve(&self, ctx: &Trimap, i: usize) -> Estimate {
        let c = color(ctx.image, i);
        let a = (dot(c, self.axis) - self.lo) / (self.hi - self.lo);
        if !(-0.07..=1.08).contains(&a) {
            return Estimate {
                alpha: unit(a),
                ..Default::default()
            };
        }
        let mut nearest = self.fg;
        let mut best = f32::MAX;
        for &p in &self.palette {
            let q = norm(d(c, p));
            if q < best && dot(p, self.axis) > self.lo + (self.hi - self.lo) * 0.40 {
                best = q;
                nearest = p
            }
        }
        if a > 0.4 && best < 65. && ctx.prior[i] > 128 {
            return Estimate {
                fg: c,
                bg: self.bg,
                alpha: 1.,
                reliability: 1.,
            };
        }
        let mut fg = if best < 1050. { nearest } else { self.fg };
        let mut bg = self.bg;
        let (mut nf, mut nb) = (1., 1.);
        // Re-estimate both end points in a local patch. Mixed pixels between
        // differently coloured strands should not inherit a global cast.
        for (dx, dy) in DIR {
            for n in [2, 5, 10, 16, 25] {
                let j = shift(i, ctx.w, ctx.h, dx * n, dy * n);
                let p = color(ctx.image, j);
                let s = (dot(p, self.axis) - self.lo) / (self.hi - self.lo);
                let weight = 8. / (2. + n as f32);
                if s > 0.81 || (s > 0.4 && best < 1050. && norm(d(nearest, p)) < 190.) {
                    nf += weight;
                    fg = mix(fg, p, weight / nf);
                } else if s < 0.15 {
                    nb += weight;
                    bg = mix(bg, p, weight / nb);
                }
            }
        }
        let x = unit(dot(d(c, bg), self.axis) / dot(d(fg, bg), self.axis).max(1.));
        let err = norm(d(c, mix(bg, fg, x)));
        let reliability = unit(1. - err / 1100.);
        let mut value = unit((x - 0.046) / 0.908);
        if err > 1250. && ctx.dist[i] > 75 {
            value = if ctx.prior[i] >= 128 { 1. } else { 0. };
        }
        Estimate {
            alpha: value,
            fg,
            bg,
            reliability,
        }
    }
}
struct Trimap<'a> {
    image: &'a RgbaImage,
    prior: &'a [u8],
    dist: &'a [u16],
    w: usize,
    h: usize,
    r: usize,
}
impl Trimap<'_> {
    fn solve(&self, i: usize) -> Estimate {
        let Self {
            image,
            prior,
            dist,
            w,
            h,
            r,
        } = *self;
        let inner = prior[i] >= 128;
        let mut fg = [([0.; 3], 0.); 8];
        let mut bg = fg;
        let (mut nf, mut nb) = (0, 0);
        let c = color(image, i);
        let deep = 0.56 * r as f32;
        for (dx, dy) in DIR {
            let mut best = 0;
            let mut index = i;
            let mut fallback = i;
            for l in (1..=2 * r + 1).step_by((r / 5).max(1)) {
                let j = shift(i, w, h, dx * l as isize, dy * l as isize);
                if l > r && j == index {
                    break;
                }
                let depth = dist[j];
                if prior[j] >= 128 && prior[j] > prior[fallback] {
                    fallback = j
                }
                if depth > best {
                    index = j;
                    best = depth;
                }
                if depth as f32 >= deep * 10. {
                    index = j;
                    break;
                }
            }
            let k = if best < 10 && prior[fallback] >= 128 {
                fallback
            } else {
                index
            };
            if k == i {
                continue;
            }
            let v = color(image, k);
            let penalty = unit(1. - dist[k] as f32 / (deep * 10.)) * 24.;
            if prior[k] >= 128 {
                fg[nf] = (v, penalty);
                nf += 1
            } else {
                bg[nb] = (v, penalty);
                nb += 1
            }
        }
        let sign = if inner { 1. } else { -1. };
        let radius = r as f32;
        let sd = sign * dist[i] as f32 * 0.1;
        let prior_a = smooth(0.5 + 0.77 * sd / radius);
        let geometric = 0.68 * unit(0.5 + 0.85 * sd) + 0.32 * prior[i] as f32 / 255.;
        let mut answer = Estimate {
            alpha: geometric,
            fg: c,
            bg: c,
            reliability: 0.,
        };
        let mut min = f32::INFINITY;
        for &(f, p) in &fg[..nf] {
            for &(b, q) in &bg[..nb] {
                let ray = d(f, b);
                let e = d(c, b);
                let separation = norm(ray);
                if separation < 4. {
                    continue;
                }
                let a = unit((dot(e, ray) + 3. * prior_a) / (3. * separation + 3.));
                let err = norm(d(c, mix(b, f, a)));
                let rank = err
                    + (a - prior_a).powi(2) * (108. + 6. * sd.abs())
                    + p
                    + q
                    + 210. / (3. + separation);
                if rank >= min {
                    continue;
                }
                min = rank;
                let conf =
                    smooth((separation - 16.) / 350.) * unit(1. - err / (65. + 0.095 * separation));
                answer = Estimate {
                    alpha: geometric + (a - geometric) * conf,
                    fg: f,
                    bg: b,
                    reliability: conf,
                };
            }
        }
        answer
    }
}

// Prior frame exists only during analysis. Estimate residual flow on edge
// blocks, check the photometric fit again per pixel before combining alpha.
pub(crate) struct Previous {
    strands: filament::Tracks,
    pub frame: i64,
    pub origin: [i32; 2],
    pub image: RgbaImage,
    pub alpha: Vec<u8>,
}
#[derive(Clone, Copy, Default)]
struct Flow {
    dx: i32,
    dy: i32,
    weight: f32,
}
const BLOCK: usize = 8;
fn movement(
    prev: &Previous,
    current: &RgbaImage,
    origin: [i32; 2],
    dist: &[u16],
    limit: u16,
) -> Vec<Flow> {
    let (w, h) = (current.width() as usize, current.height() as usize);
    let (a, b) = (prev.image.width() as i32, prev.image.height() as i32);
    let nx = w.div_ceil(BLOCK);
    let ny = h.div_ceil(BLOCK);
    let dx = origin[0] - prev.origin[0];
    let dy = origin[1] - prev.origin[1];
    let cx = (a - w as i32) / 2;
    let cy = (b - h as i32) / 2;
    (0..nx * ny)
        .into_par_iter()
        .map(|i| {
            let (l, t) = ((i % nx) * BLOCK, (i / nx) * BLOCK);
            let mut at = None;
            for y in t..(t + BLOCK).min(h) {
                let p = y * w;
                if let Some(x) = dist[p + l..p + (l + BLOCK).min(w)]
                    .iter()
                    .position(|&v| v < limit)
                {
                    at = Some((x + l, y));
                    break;
                }
            }
            let Some((x, y)) = at else {
                return Flow::default();
            };
            if x < 4 || y < 4 || x + 4 >= w || y + 4 >= h {
                return Flow::default();
            }
            let mut samples = [([0.; 3], 0); 25];
            for (j, (value, offset)) in samples.iter_mut().enumerate() {
                let ox = (j % 5) as i32 * 2 - 4;
                let oy = (j / 5) as i32 * 2 - 4;
                *value = color(
                    current,
                    ((y as i32 + oy) * w as i32 + x as i32 + ox) as usize,
                );
                *offset = oy * a + ox;
            }
            let mut score = f32::INFINITY;
            let mut sol = Flow::default();
            for step in [0, 6, 3, 1] {
                let (gx, gy) = (sol.dx, sol.dy);
                let mut test = |u: i32, v: i32| {
                    let (p, q) = (x as i32 + u, y as i32 + v);
                    if p < 4 || q < 4 || p + 4 >= a || q + 4 >= b {
                        return;
                    }
                    let mut s = 0.;
                    for &(c, k) in &samples {
                        let e = d(c, color(&prev.image, (q * a + p + k) as usize));
                        s += (e[0].abs() + e[1].abs() + e[2].abs()).min(160.);
                        if s >= score {
                            return;
                        }
                    }
                    if s < score {
                        score = s;
                        sol = Flow {
                            dx: u,
                            dy: v,
                            weight: unit(1. - s / (75. * 22.)),
                        }
                    }
                };
                if step == 0 {
                    test(dx, dy);
                    test(cx, cy)
                } else {
                    for (u, v) in DIR {
                        test(gx + step * u as i32, gy + step * v as i32)
                    }
                }
            }
            sol
        })
        .collect()
}
// Discover thin connected structures that disappear on the 512 grid.
// Test pairs of pixels across the normal, requiring both sides to be
// plausible background. Only grow from an existing contour, never from
// disconnected texture. Costs scale with contour length, not frame size.
#[derive(Clone, Copy, Default)]
struct Ridge {
    bg: Color,
    strength: f32,
}
fn ridge(im: &RgbaImage, i: usize, prior: &[u8], w: usize, h: usize) -> Ridge {
    let (x, y) = (i % w, i / w);
    let rgb = color(im, i);
    let mut out = Ridge::default();
    for &(dx, dy) in &[(0, 1), (1, 0), (1, 1), (1, -1)] {
        let step = dx + w as isize * dy;
        for r in [2usize, 4, 7, 11, 16] {
            if (dx != 0 && (x < r || x + r >= w)) || (dy != 0 && (y < r || y + r >= h)) {
                break;
            }
            let u = (i as isize + step * r as isize) as usize;
            let v = (i as isize - step * r as isize) as usize;
            if prior[u] >= 128 || prior[v] >= 128 {
                break;
            }
            let (a, b) = (color(im, u), color(im, v));
            let balance = norm(d(a, b));
            let bg = mix(a, b, 0.5);
            let contrast = norm(d(rgb, bg));
            if contrast < 21. * 21. || balance > 0.29 * contrast {
                continue;
            }
            let strength = (contrast - 1.7 * balance) / (1. + r as f32 * 0.035);
            if strength > out.strength {
                out = Ridge { bg, strength }
            }
        }
    }
    out
}
// Evaluate candidates against the colours actually observed in *this*
// frame. A coherent background edge (e.g. a leaf or cable behind a
// moving subject) can be much longer and sharper than a genuine limb.
struct Appearance {
    hist: Vec<[f32; 2]>,
}
impl Appearance {
    fn index(c: Color) -> usize {
        let [r, g, b] = c.map(|x| (x.clamp(0., 255.) as usize) >> 4);
        r + (g << 4) + (b << 8)
    }
    fn learn(im: &RgbaImage, prior: &[u8], dist: &[u16]) -> Self {
        let mut raw = vec![[0f32; 2]; 4096];
        let mut n = [1f32; 2];
        for i in (0..prior.len()).step_by((prior.len() / 75000) | 1) {
            let k = usize::from(prior[i] > 128);
            if dist[i] < if k != 0 { 34 } else { 110 } || (k == 0 && dist[i] > 760) {
                continue;
            }
            n[k] += 1.;
            raw[Self::index(color(im, i))][k] += 1.;
        }
        let mut hist = vec![[0.; 2]; 4096];
        for (i, h) in raw.iter().enumerate() {
            if h[0] + h[1] == 0. {
                continue;
            }
            for z in -1isize..=1 {
                for y in -1isize..=1 {
                    for x in -1isize..=1 {
                        let (r, g, b) = (
                            (i & 15) as isize + x,
                            ((i >> 4) & 15) as isize + y,
                            (i >> 8) as isize + z,
                        );
                        if (r | g | b) & !15 != 0 {
                            continue;
                        }
                        let weight = [1., 0.47, 0.23, 0.11][(x * x + y * y + z * z) as usize];
                        let p = &mut hist[(r + 16 * g + 256 * b) as usize];
                        for k in 0..2 {
                            p[k] += weight * h[k] / n[k];
                        }
                    }
                }
            }
        }
        Self { hist }
    }
    fn score(&self, c: Color) -> f32 {
        let [b, f] = self.hist[Self::index(c)];
        (f + 0.000075) / (f + b + 0.0003)
    }
}

fn extensions(
    im: &RgbaImage,
    prior: &mut [u8],
    dist: &[u16],
    w: usize,
    h: usize,
    prev: Option<&Previous>,
    origin: [i32; 2],
    proven: &mut Vec<usize>,
    strands: &mut filament::Tracks,
    adaptive: bool,
) -> std::collections::HashMap<usize, Estimate> {
    let appearance = Appearance::learn(im, prior, dist);
    let mut used = vec![0u8; w * h];
    let mut result = std::collections::HashMap::new();
    let mut queue = Vec::new();
    for start in 0..w * h {
        if used[start] != 0 || prior[start] >= 128 || !(15..=55).contains(&dist[start]) {
            continue;
        }
        used[start] = 1;
        let test = ridge(im, start, prior, w, h);
        if test.strength < 720. {
            continue;
        }
        // Require contact with a similarly coloured point of the subject.
        let c = color(im, start);
        let touching = DIR.iter().any(|&(dx, dy)| {
            [3, 6, 9].iter().any(|r| {
                let j = shift(start, w, h, dx * r, dy * r);
                prior[j] > 145 && norm(d(c, color(im, j))) < 0.62 * test.strength + 380.
            })
        });
        if !touching {
            continue;
        }
        queue.clear();
        queue.push((start, test));
        let mut n = 0;
        let mut reach = 0;
        let mut energy = 0.;
        let mut history = 0;
        while n < queue.len() && queue.len() < 4800 {
            let (i, e) = queue[n];
            n += 1;
            reach = reach.max(dist[i]);
            energy += e.strength.min(10000.);
            let c = color(im, i);
            if let Some(p) = prev {
                let x = (i % w) as i32 + origin[0] - p.origin[0];
                let y = (i / w) as i32 + origin[1] - p.origin[1];
                if x >= 0 && x < p.image.width() as i32 && y >= 0 && y < p.image.height() as i32 {
                    let ix = x as usize + y as usize * p.image.width() as usize;
                    if p.alpha[ix] > 127 && norm(d(color(&p.image, ix), c)) < 450. {
                        history += 1
                    }
                }
            }
            for (dx, dy) in DIR {
                let j = shift(i, w, h, dx, dy);
                if used[j] != 0 || prior[j] >= 128 || dist[j] > 1150 {
                    continue;
                }
                if norm(d(c, color(im, j))) > 0.28 * e.strength + 250. {
                    continue;
                }
                let g = ridge(im, j, prior, w, h);
                used[j] = 1;
                if g.strength > 480. && norm(d(g.bg, e.bg)) < 0.50 * e.strength + 170. {
                    queue.push((j, g));
                }
            }
        }
        if reach < 95
            || n < 14
            || n == 4800
            || energy / (n as f32) < if history > n / 5 { 620. } else { 1130. }
        {
            continue;
        }
        // Ignore broad protrusions, detached spots and contours that run
        // along the mask (e.g. shadows). Require a slender path advancing
        // away from the subject, with lighter constraints under continuity.
        let (mut sx, mut sy, mut xx, mut yy, mut xy) = (0., 0., 0., 0., 0.);
        let mut far = 0f32;
        for &(j, _) in &queue {
            let x = (j % w) as f32 - (start % w) as f32;
            let y = (j / w) as f32 - (start / w) as f32;
            sx += x;
            sy += y;
            xx += x * x;
            yy += y * y;
            xy += x * y;
            far = far.max(x * x + y * y);
        }
        let count = queue.len() as f32;
        let (xx, yy, xy) = (
            xx - sx * sx / count,
            yy - sy * sy / count,
            xy - sx * sy / count,
        );
        let stretch = (xx - yy).hypot(2. * xy) / (xx + yy).max(0.1);
        let linked = history > n / 3;
        let association = queue
            .iter()
            .map(|&(i, e)| {
                let c = color(im, i);
                // A narrow translucent line can be a mixture. Extrapolate
                // once along the estimated background-to-observation ray.
                appearance
                    .score(c)
                    .max(0.82 * appearance.score(mix(e.bg, c, 1.60)))
            })
            .sum::<f32>()
            / count;
        if association < if linked { 0.32 } else { 0.44 } {
            continue;
        }

        if stretch < if linked { 0.66 } else { 0.78 }
            || far < if linked { 155. } else { 315. }
            || (stretch < 0.91 && (reach as f32) < far.sqrt() * if linked { 4.2 } else { 5.6 })
            || (stretch < 0.905 && count > 0.004 * (reach as f32).powi(2))
        {
            continue;
        }
        for &(i, e) in &queue {
            // Normalise against a local foreground peak. This preserves subpixel
            // coverage on tapered parts without thickening the core.
            let rgb = color(im, i);
            let mut fg = rgb;
            let mut best = norm(d(rgb, e.bg));
            for (dx, dy) in DIR {
                for r in [1, 2, 4] {
                    let j = shift(i, w, h, dx * r, dy * r);
                    let a = color(im, j);
                    let ray = d(a, e.bg);
                    let len = norm(ray);
                    if len > best
                        && dot(d(rgb, e.bg), ray) > 2.87 * (norm(d(rgb, e.bg)) * len).sqrt()
                    {
                        best = len;
                        fg = a
                    }
                }
            }
            let alpha = unit(dot(d(rgb, e.bg), d(fg, e.bg)) / (3. * best).max(0.01));
            result.insert(
                i,
                Estimate {
                    alpha,
                    fg,
                    bg: e.bg,
                    reliability: 0.95,
                },
            );
        }
    }
    filament::trace(
        im,
        prior,
        dist,
        &appearance,
        &mut result,
        proven,
        strands,
        adaptive,
    );
    result
}

fn support_components(mask: &mut [u8], w: usize, prior: &[u8], dist: &[u16]) {
    // A one-pixel, almost-transparent bridge should not carry a whole
    // patch of an unrelated shadow. Trace the opaque pieces first.
    let mut labels = vec![0usize; mask.len()];
    let mut queue = Vec::new();
    let mut pieces = vec![(0usize, 0usize, 0usize)];
    let h = mask.len() / w;
    let mut largest = 0;
    for i in 0..mask.len() {
        if mask[i] < 109 || labels[i] != 0 {
            continue;
        }
        let id = pieces.len();
        queue.clear();
        queue.push(i);
        labels[i] = id;
        let mut head = 0;
        let mut core = 0;
        let mut rect = [w, h, 0, 0];
        while head < queue.len() {
            let p = queue[head];
            head += 1;
            rect[0] = rect[0].min(p % w);
            rect[1] = rect[1].min(p / w);
            rect[2] = rect[2].max(p % w);
            rect[3] = rect[3].max(p / w);
            core += usize::from(prior[p] > 127 && dist[p] >= 16 && mask[p] > 174);
            for (dx, dy) in DIR {
                let j = shift(p, w, h, dx, dy);
                if mask[j] >= 109 && labels[j] == 0 {
                    queue.push(j);
                    labels[j] = id;
                }
            }
        }
        largest = largest.max(core);
        pieces.push((
            core,
            queue.len(),
            (rect[2] - rect[0]).max(rect[3] - rect[1]) + 1,
        ))
    }
    if largest < 15 {
        return;
    }
    let keep: Vec<_> = pieces
        .iter()
        .map(|&(core, n, len)| core * 15 >= largest || (n >= 8 && n <= len * 3 && len >= 6))
        .collect();
    // Recover the fractional fringe of surviving pieces, up to a few
    // pixels. Don't allow rejected islands to grow again.
    queue.clear();
    for i in 0..mask.len() {
        if mask[i] < 109 {
            continue;
        }
        if keep[labels[i]] {
            if dist[i] < 36 || prior[i] < 128 {
                queue.push(i)
            }
        } else {
            mask[i] = 0
        }
    }
    let label = keep.len();
    let mut left = 0;
    for _ in 0..5 {
        let right = queue.len();
        for a in left..right {
            let i = queue[a];
            for (dx, dy) in DIR {
                let j = shift(i, w, h, dx, dy);
                if mask[j] > 0 && labels[j] == 0 {
                    labels[j] = label;
                    queue.push(j)
                }
            }
        }
        left = right;
    }
    for (m, id) in mask.iter_mut().zip(labels) {
        if id == 0 {
            *m = 0
        }
    }
}

pub(crate) fn refine(
    src: &RgbaImage,
    rect: [f64; 4],
    mut prior: GrayImage,
    basis: &mut Option<Separation>,
    marks: &[crate::brush::Mark],
    lines: &[crate::strand::Fringe],
    info: [f32; 3],
    paired: bool,
    radius: usize,
    history: &mut Option<std::sync::Arc<Previous>>,
    frame: i64,
    adaptive: bool,
) -> Result<Soft> {
    let [x, y, w, h] = pixels(src, rect);
    let origin = [x as i32, y as i32];
    let image = imageops::crop_imm(src, x, y, w, h).to_image();
    ensure!(prior.dimensions() == (w, h), "蒙版坐标错误");
    let (w, h) = (w as usize, h as usize);
    let dist = band(prior.as_raw(), w, h);
    let prev = history.as_deref().filter(|r| r.frame.abs_diff(frame) == 1);
    if basis.is_none() && info[2] == 1. {
        *basis = Separation::fit(&image, prior.as_raw(), &dist, radius)
    }
    let key = basis
        .as_ref()
        .filter(|k| k.applicable(&image, prior.as_raw(), &dist));
    // A second surface can intersect the contour with almost the same
    // chroma. Detect broad exterior colour matches that continue well
    // beyond the network support. Near those, trust the spatial prior
    // rather than extruding a chroma key onto the other object.
    let competitor = key.and_then(|k| {
        let mut rival = vec![0; w * h];
        let high = k.lo + (k.hi - k.lo) * 0.44;
        let mut count = 0;
        for i in (0..prior.len()).step_by(3) {
            if prior.as_raw()[i] > 125
                || !(160..=480).contains(&dist[i])
                || dot(color(&image, i), k.axis) < high
            {
                continue;
            }
            if DIR
                .iter()
                .filter(|&&(dx, dy)| {
                    dot(color(&image, shift(i, w, h, dx * 5, dy * 5)), k.axis) > high
                })
                .count()
                >= 6
            {
                rival[i] = 255;
                count += 1;
            }
        }
        (count > 20).then(|| band(&rival, w, h))
    });

    let native = adaptive.then(|| prior.as_raw().clone());
    let mut strands = vec![];
    let mut proven = Vec::new();
    let extra = if key.is_none() {
        extensions(
            &image,
            prior.as_mut(),
            &dist,
            w,
            h,
            prev,
            origin,
            &mut proven,
            &mut strands,
            adaptive,
        )
    } else {
        Default::default()
    };
    let prior = prior.as_raw();

    let limit = (radius * 10) as u16;
    let ctx = Trimap {
        image: &image,
        prior,
        dist: &dist,
        w,
        h,
        r: radius,
    };
    let mut ids: Vec<_> = dist
        .iter()
        .enumerate()
        .filter_map(|(i, &v)| {
            if let Some(k) = &key {
                if v > limit && prior[i] >= 128 && dot(color(&image, i), k.axis) > k.hi {
                    return None;
                }
                if prior[i] < 128
                    && (v > 300 || (v >= limit && dot(color(&image, i), k.axis) < k.lo))
                {
                    return None;
                }
            } else if v >= limit {
                return None;
            }
            Some(i)
        })
        .collect();
    ids.extend(extra.keys().copied().filter(|&i| dist[i] >= limit));
    let (solved, flow) = rayon::join(
        || {
            ids.par_iter()
                .with_min_len(320)
                .map(|&i| {
                    if let Some(k) = &key {
                        let mut z = k.solve(&ctx, i);
                        if let Some(compete) = &competitor {
                            let a = smooth((compete[i] as f32 - 50.) / 185.);
                            if a < 1. {
                                let inside = if prior[i] > 127 { 1. } else { -1. };
                                let spatial = smooth(0.5 + inside * dist[i] as f32 / 64.);
                                z.alpha = spatial + (z.alpha - spatial) * a;
                                z.reliability *= a;
                            }
                        }
                        z
                    } else {
                        extra.get(&i).copied().unwrap_or_else(|| ctx.solve(i))
                    }
                })
                .collect::<Vec<_>>()
        },
        || prev.map(|p| movement(p, &image, origin, &dist, limit)),
    );
    let mut alpha: Vec<u8> = prior
        .iter()
        .map(|&a| if a >= 128 { 255 } else { 0 })
        .collect();
    for (&i, z) in ids.iter().zip(&solved) {
        alpha[i] = (255. * z.alpha + 0.5) as u8
    }
    let mut colors = vec![0u16; w * h];
    let nx = w.div_ceil(BLOCK);
    let fine: Vec<_> = ids
        .par_iter()
        .zip(&solved)
        .with_min_len(384)
        .map(|(&i, &z)| {
            let (px, py) = (i % w, i / w);
            let c = color(&image, i);
            let mut total = 0.;
            let mut sum = 0.;
            for (dx, dy) in DIR {
                for r in [1, 2, 4] {
                    let j = shift(i, w, h, dx * r, dy * r);
                    let k = 1. / (1. + norm(d(c, color(&image, j))) / 207.);
                    sum += k * k * alpha[j] as f32 / 255.;
                    total += k * k;
                }
            }
            let mut a = (z.alpha * 3. + sum) / (3. + total);
            // Push well-supported plateaus towards pure alpha. Isolated
            // pixels with a different colour retain their original mix.
            let k = if key.is_some() {
                0.
            } else {
                0.11 * unit(total / 8.)
            };
            a = unit((a - k) / (1. - 2. * k));
            if let (Some(p), Some(grid)) = (prev, &flow) {
                let m = grid[py / BLOCK * nx + px / BLOCK];
                let (u, v) = ((px as i32 + m.dx) as u32, (py as i32 + m.dy) as u32);
                if m.weight > 0. && u < p.image.width() && v < p.image.height() {
                    let j = (v * p.image.width() + u) as usize;
                    let old = p.alpha[j] as f32 / 255.;
                    let k = m.weight
                        * unit(1. - norm(d(c, color(&p.image, j))) / 355.)
                        * unit(1. - (a - old).abs() / 0.54);
                    a += (old - a) * (0.18 + 0.3 * (1. - z.reliability)) * k;
                }
            }
            let mut value = (a * 255. + 0.5) as u8;
            if value <= 11 {
                value = 0
            } else if value >= 244 {
                value = 255
            }
            // Regularised unmixing: do not divide by an arbitrarily small alpha.
            // The foreground sample dominates when transmission is high.
            let residual = d(c, mix(z.bg, z.fg, a));
            let k = a / (a * a + 0.034);
            let fg = std::array::from_fn(|i| z.fg[i] + k * residual[i]);
            let restored = if key.is_some() {
                mix(
                    c,
                    mix(z.fg, fg, 0.22),
                    smooth((1. - a) * 4.) * z.reliability,
                )
            } else {
                mix(c, fg, z.reliability * smooth((1. - a) * 6.))
            };
            (value, pack(restored))
        })
        .collect();
    for (&i, (v, c)) in ids.iter().zip(fine) {
        alpha[i] = v;
        colors[i] = c
    }
    let restore: Vec<_> = proven.into_iter().map(|i| (i, alpha[i])).collect();
    // A long shadow can have a strong ridge parallel to the subject.
    // Keep only pixels connected right up to supported foreground, even
    // after the alpha solve removes an apparent bridge through background.
    if !extra.is_empty() {
        let mut frontier = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for &i in extra.keys() {
            if alpha[i] < 72 {
                continue;
            }
            if DIR.iter().any(|&(dx, dy)| {
                (1..=4).any(|r| {
                    let j = shift(i, w, h, dx * r, dy * r);
                    !extra.contains_key(&j) && alpha[j] >= 140 && prior[j] >= 120
                })
            }) {
                frontier.push(i);
                seen.insert(i);
            }
        }
        while let Some(i) = frontier.pop() {
            for (dx, dy) in DIR {
                let j = shift(i, w, h, dx, dy);
                if alpha[j] > 56 && extra.contains_key(&j) && seen.insert(j) {
                    frontier.push(j)
                }
            }
        }
        for &i in extra.keys() {
            if !seen.contains(&i) {
                alpha[i] = 0
            }
        }
    }
    if !extra.is_empty() {
        let old = prior;
        // A rejected ridge can still affect its adjacent trimap. Remove
        // isolated residue that is not connected to an original component.
        let mut seen = vec![false; alpha.len()];
        let mut pending = Vec::new();
        for &i in &ids {
            if alpha[i] > 45 && old[i] > 127 {
                seen[i] = true;
                pending.push(i)
            }
        }
        while let Some(i) = pending.pop() {
            for (dx, dy) in DIR {
                let j = shift(i, w, h, dx, dy);
                if !seen[j] && alpha[j] > 24 && old[j] <= 127 {
                    pending.push(j);
                    seen[j] = true
                }
            }
        }
        for &i in &ids {
            if old[i] < 128 && !seen[i] && dist[i] >= 10 {
                alpha[i] = 0
            }
        }
    }
    for (i, v) in restore {
        alpha[i] = v;
    }
    if key.is_none()
        && let Some(p) = prev
    {
        for z in filament::extend(&image, prior, &dist, origin, p, &mut strands) {
            if z.x < 0 || z.y < 0 || z.x >= w as i32 || z.y >= h as i32 {
                continue;
            }
            let i = z.y as usize * w + z.x as usize;
            if z.alpha > alpha[i] && prior[i] < 128 {
                alpha[i] = z.alpha;
                colors[i] = pack(z.fg.map(f32::from))
            }
        }
    }
    // A strand detector can bridge a shadow or a scratch in a similar
    // direction. The native prior is already detailed; keep restorations
    // with a path to a substantial piece of that prior, including fine
    // semi-transparent extensions, before re-applying explicit strokes.
    if let Some(prior) = native {
        support_components(&mut alpha, w, &prior, &dist);
        // An isolated line has passed two-sided colour and tangent tests.
        // Recover sub-pixel coverage from the source even across a short
        // break in binary connectivity, never by drawing the fitted line.
        let mut fringe = Vec::new();
        for (z, _) in &strands {
            filament::sample(&image, z, &mut fringe);
        }
        for z in fringe {
            if z.x < 0 || z.y < 0 || z.x >= w as i32 || z.y >= h as i32 {
                continue;
            }
            let i = z.y as usize * w + z.x as usize;
            if prior[i] < 128 && z.alpha > alpha[i] {
                alpha[i] = z.alpha;
                colors[i] = pack(z.fg.map(f32::from));
            }
        }
    }
    let mut guided = 0;
    for line in lines {
        let (a, b) = ((line.x - x as i32) as usize, (line.y - y as i32) as usize);
        if a < w && b < h {
            let i = b * w + a;
            if alpha[i] < line.alpha {
                if alpha[i].abs_diff(line.alpha) > 25 {
                    guided += 1;
                }
                alpha[i] = line.alpha;
                colors[i] = pack(line.fg.map(f32::from));
            }
        }
    }
    guided += crate::brush::apply(&mut alpha, &mut colors, [x, y], w as u32, src, marks);
    let mut soft = Soft::encode(w as u32, h as u32, &alpha, &colors, info, paired)?;
    soft.guided = guided;
    *history = Some(std::sync::Arc::new(Previous {
        strands,
        frame,
        origin,
        image,
        alpha,
    }));
    Ok(soft)
}
/// Keep handles and the on-canvas pivot consistent when an earlier frame
/// gains a thin feature from subsequent observations or from a brush.
pub(crate) fn extent(alpha: &[u8], rect: [f64; 4], cw: u32, ch: u32) -> [f32; 4] {
    let (mut l, mut u, mut r, mut b) = (cw, ch, 0, 0);
    for (j, row) in alpha.chunks_exact(cw as usize).enumerate() {
        if let Some(x) = row.iter().position(|a| *a >= 105) {
            l = l.min(x as u32);
            r = r.max(1 + row.iter().rposition(|a| *a >= 105).unwrap() as u32);
            u = u.min(j as u32);
            b = b.max(j as u32 + 1);
        }
    }
    if r > l && b > u {
        [
            (rect[0] + rect[2] * l as f64 / cw as f64) as f32,
            (rect[1] + rect[3] * u as f64 / ch as f64) as f32,
            (rect[2] * (r - l) as f64 / cw as f64) as f32,
            (rect[3] * (b - u) as f64 / ch as f64) as f32,
        ]
    } else {
        rect.map(|v| v as f32)
    }
}
// A thin part may become visible only after it swings clear of the
// background. Revisit a bounded set of immediately preceding native crops.
// Do not propagate across a gap or manual correction, and stop at a mask
// which already contains that line. No additional decoding or network run.
#[derive(Default)]
pub(crate) struct Lookback {
    adaptive: bool,
    frames: std::collections::VecDeque<(usize, std::sync::Arc<Previous>)>,
    bytes: usize,
}
impl Lookback {
    pub fn adaptive() -> Self {
        Self {
            adaptive: true,
            ..Default::default()
        }
    }
    pub fn revisit(
        &mut self,
        hits: &mut [crate::motion::Hit],
        current: &std::sync::Arc<Previous>,
        manual: bool,
    ) -> Result<()> {
        if manual
            || self
                .frames
                .back()
                .is_some_and(|(_, p)| p.frame.abs_diff(current.frame) != 1)
        {
            self.frames.clear();
            self.bytes = 0;
        }
        if manual {
            return Ok(());
        }
        let mut fresh: Vec<_> = current
            .strands
            .iter()
            .filter(|(c, a)| *a == 0 && c.y.len() >= 51)
            .map(|(c, _)| c.clone())
            .collect();
        let mut origin = current.origin;
        for (i, previous) in self.frames.iter().rev() {
            if fresh.is_empty() {
                break;
            }
            let Some(soft) = hits[*i].soft.as_mut() else {
                break;
            };
            if soft.guided > 0 {
                break;
            }
            let [x, y] = [
                origin[0] - previous.origin[0],
                origin[1] - previous.origin[1],
            ];
            origin = previous.origin;
            let motion = [x, y].map(|v| -v.clamp(-20, 20) as f32);
            let mut points = vec![];
            fresh.retain_mut(|curve| {
                let Some((found, energy)) = curve.shifted(x, y).seek(&previous.image, motion, 16)
                else {
                    return false;
                };
                // The initiating line has already passed strict two-sided
                // isolation. Allow short low-contrast intervals on long paths.
                if energy < 13. || (found.y.len() < 66 && !found.isolated(&previous.image)) {
                    return false;
                }
                let w = soft.w as usize;
                let h = soft.h as usize;
                let n = found.y.len();
                let mut near = 0;
                let mut filled = 0;
                let mut outside = 0;
                for (j, v) in found.y.iter().enumerate() {
                    let mut x = found.x + j as i32;
                    let mut y = v.round() as i32;
                    if found.vertical {
                        std::mem::swap(&mut x, &mut y)
                    }
                    if (x as usize) >= w || (y as usize) >= h {
                        continue;
                    }
                    let i = y as usize * w + x as usize;
                    if j < 4 || j > n - 5 {
                        if DIR.iter().any(|(a, b)| {
                            [2, 6, 11, 16]
                                .iter()
                                .any(|d| previous.alpha[shift(i, w, h, a * d, b * d)] > 156)
                        }) {
                            near += 1;
                        }
                    }
                    filled += usize::from(previous.alpha[i] >= 36);
                    outside += usize::from(previous.alpha[i] < 128);
                }
                if near == 0 || outside * 2 < n || filled * 4 > 3 * n {
                    return false;
                }
                let begin = points.len();
                if self.adaptive {
                    filament::sample(&previous.image, &found, &mut points);
                } else {
                    found.fringe(&previous.image, &mut points);
                }
                if points.len() - begin < n {
                    points.truncate(begin);
                    return false;
                }
                *curve = found;
                true
            });
            if points.is_empty() {
                continue;
            }
            let mut alpha = previous.alpha.clone();
            let mut colors = vec![0; alpha.len()];
            let mut buf = vec![255; alpha.len() * 4];
            soft.apply(&mut buf, false, 1., 0.)
                .context("读取柔边数据失败")?;
            for (k, p) in buf.chunks_exact(4).enumerate() {
                if p[3] > 0 && p[3] < 255 {
                    colors[k] = pack([p[0] as f32, p[1] as f32, p[2] as f32]);
                }
                alpha[k] = p[3]
            }
            for p in points {
                if (p.x as u32) >= soft.w || (p.y as u32) >= soft.h {
                    continue;
                }
                let k = (p.x as u32 + soft.w * p.y as u32) as usize;
                if p.alpha > alpha[k] {
                    alpha[k] = p.alpha;
                    colors[k] = pack(p.fg.map(f32::from));
                }
            }
            let (w, h) = (soft.w, soft.h);
            *soft = std::sync::Arc::new(Soft::encode(
                soft.w,
                soft.h,
                &alpha,
                &colors,
                [soft.iou, soft.object, soft.identity],
                soft.paired,
            )?);
            if self.adaptive {
                let hit = &mut hits[*i];
                let r = extent(&alpha, hit.rect, w, h);
                hit.subject = Some(r);
                hit.center = [r[0] + 0.5 * r[2], r[1] + 0.5 * r[3]];
            }
        }
        self.frames.push_back((hits.len(), current.clone()));
        self.bytes += current.alpha.len() * 5;
        while self.bytes > 40 << 20 || self.frames.len() > 7 {
            let (_, last) = self.frames.pop_front().unwrap();
            self.bytes -= last.alpha.len() * 5;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fringe_round_trip_repaints_only_signed_runs() {
        let mut a = vec![0u8; 512];
        a[200..310].fill(255);
        a[199] = 93;
        a[310] = 133;
        let m = Soft::encode(
            256,
            2,
            &a,
            &vec![pack([216., 28., 65.]); 512],
            [0.9, 4., 0.8],
            true,
        )
        .unwrap();
        let m: Soft = serde_json::from_str(&serde_json::to_string(&m).unwrap()).unwrap();
        let im = RgbaImage::from_pixel(256, 2, image::Rgba([17, 32, 56, 255]));
        let render = |m: &Soft| m.render(&im, [0., 0., 1., 1.], false, 1., 0.).unwrap();
        let before = render(&m);
        assert_eq!(before[(199, 0)][3], 93);
        assert!(before[(199, 0)][0] > 200);
        assert_eq!(before[(200, 0)][0], 17);
        let painted = m.repaint(128, 2, &[[0, 1, 4, 1], [1, 0, 2, 0]]).unwrap();
        let after = render(&painted);
        for (i, (p, q)) in before.pixels().zip(after.pixels()).enumerate() {
            if (2..8).contains(&i) {
                assert_eq!(q[3], 255)
            } else if (256..260).contains(&i) {
                assert_eq!(q[3], 0)
            } else {
                assert_eq!(p, q)
            }
        }
    }
}
