//! Optional silhouette correction around an already registered subject.
//! A separate model per reference compares its interior and surrounding ring.
//! Only regions connected to supported pixels may expand beyond the prior.
use crate::{
    motion::{Hit, Shape, project},
    vision::pixels,
};
use image::{GrayImage, RgbaImage, imageops};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Outline {
    w: u32,
    h: u32,
    data: String,
}
impl Outline {
    pub(crate) fn bytes(&self) -> usize {
        self.data.capacity()
    }
    /// Positive run lengths, alternating background and foreground. Use a
    /// printable 5-bit variable length encoding so no sidecar file is needed.
    fn encode(im: &[u8], w: u32, h: u32) -> Option<Self> {
        let mut s = String::new();
        let mut current = 0u8;
        let mut len = 0;
        let mut emit = |mut n: u32| {
            while n >= 32 {
                s.push((95 + (n & 31) as u8) as char);
                n >>= 5;
            }
            s.push((63 + n as u8) as char)
        };
        for &v in im {
            if v != current {
                emit(len);
                len = 0;
                current = v
            }
            len += 1
        }
        emit(len);
        if s.len() > 5400 {
            return None;
        }
        Some(Self { w, h, data: s })
    }
    fn parse(&self, mut mark: impl FnMut(usize, usize)) -> bool {
        if self.w == 0 || self.h == 0 || self.w > 960 || self.h > 960 || self.data.len() > 5400 {
            return false;
        }
        let n = (self.w * self.h) as usize;
        let mut start = 0;
        let mut fill = false;
        let mut shift = 0;
        let mut k = 0;
        for b in self.data.bytes() {
            if !(63..=126).contains(&b) || shift > 20 {
                return false;
            }
            let b = b - 63;
            k |= ((b & 31) as usize) << shift;
            if b >= 32 {
                shift += 5;
                continue;
            }
            let end = start + k;
            if end > n {
                return false;
            }
            if fill {
                mark(start, end)
            }
            start = end;
            fill = !fill;
            shift = 0;
            k = 0;
        }
        start == n && shift == 0
    }
    pub fn valid(&self) -> bool {
        self.parse(|_, _| {})
    }
    pub fn size(&self) -> usize {
        self.data.len()
    }
    pub fn render(&self, src: &RgbaImage, r: [f64; 4]) -> Option<RgbaImage> {
        let mut mask = GrayImage::new(self.w, self.h);
        if !self.parse(|a, b| mask.as_mut()[a..b].fill(255)) {
            return None;
        }
        // Apply a subpixel edge ramp at the analysis resolution.
        let smooth = GrayImage::from_fn(self.w, self.h, |x, y| {
            let l = x.saturating_sub(1);
            let u = y.saturating_sub(1);
            let r = (x + 1).min(self.w - 1);
            let d = (y + 1).min(self.h - 1);
            let v = mask[(x, y)][0] as u16 * 8
                + 2 * (mask[(x, u)][0] as u16
                    + mask[(x, d)][0] as u16
                    + mask[(l, y)][0] as u16
                    + mask[(r, y)][0] as u16);
            image::Luma([((v + 8) / 16) as u8])
        });
        let [l, u, w, h] = pixels(src, r);
        let mut im = imageops::crop_imm(src, l, u, w, h).to_image();
        let smooth = if (w, h) == smooth.dimensions() {
            smooth
        } else {
            imageops::resize(&smooth, w, h, imageops::FilterType::Triangle)
        };
        for (p, a) in im.pixels_mut().zip(smooth.pixels()) {
            p[3] = ((p[3] as u16 * a[0] as u16 + 127) / 255) as u8
        }
        Some(im)
    }
}
fn bin(c: [u8; 4]) -> usize {
    let [r, g, b, _] = c.map(i32::from);
    let y = (r + g * 2 + b) / 4;
    let u = ((r - g) / 9 + 16).clamp(1, 30);
    let v = ((b - g) / 9 + 16).clamp(1, 30);
    (1 + y / 9 + 32 * u + 1024 * v) as usize
}

/// A single positive click is ambiguous: a feature on an object may be a
/// valid mask in its own right. Prefer a well-separated enclosing silhouette
/// with clear colour boundaries. Preserve the model's unmodified score and
/// keep every alternative accessible by index.
pub fn rank(src: &RgbaImage, items: &mut [serde_json::Value]) {
    if items.len() < 2 {
        return;
    }
    let mut masks = vec![];
    let mut areas = vec![];
    let mut shapes = vec![];
    let (w, h) = src.dimensions();
    for item in items.iter() {
        let Ok(matte) = serde_json::from_value::<crate::model::Matte>(item["matte"].clone()) else {
            return;
        };
        let Ok(rect) = serde_json::from_value(item["rect"].clone()) else {
            return;
        };
        if !matte.valid() || !crate::model::valid_rect(rect) {
            return;
        }
        let [x, y, tw, th] = pixels(src, rect);
        let mut data = GrayImage::new(w, h);
        imageops::replace(&mut data, &matte.raster(tw, th), x as i64, y as i64);
        areas.push(data.iter().filter(|&&p| p >= 128).count());
        masks.push(data);
        shapes.push(Shape {
            paint: vec![],
            id: 0,
            f: 0,
            rect,
            matte,
        })
    }
    for (i, m) in masks.iter().enumerate() {
        let mut edges = 0.;
        let mut strength = 0.;
        let gap = (w.max(h) / 256).clamp(1, 4);
        let mut check = |p: (u32, u32), q: (u32, u32), a: (u32, u32), b: (u32, u32)| {
            if m[p] == m[q] {
                return;
            }
            let delta = (0..3)
                .map(|k| src[a][k].abs_diff(src[b][k]) as f64)
                .sum::<f64>();
            strength += (delta / 190.).min(1.);
            edges += 1.;
        };
        for y in gap..h.saturating_sub(gap) {
            for x in gap..w.saturating_sub(gap) {
                if m[(x, y)] != m[(x + 1, y)] {
                    check((x, y), (x + 1, y), (x - gap, y), (x + gap, y))
                }
                if m[(x, y)] != m[(x, y + 1)] {
                    check((x, y), (x, y + 1), (x, y - gap), (x, y + gap))
                }
            }
        }
        let part = masks.iter().enumerate().any(|(k, other)| {
            k != i
                && areas[k] * 10 > areas[i] * 12
                && areas[k] * 2 < (w * h) as usize
                && other
                    .iter()
                    .zip(m.iter())
                    .filter(|&(&a, &b)| a > 127 && b > 127)
                    .count()
                    * 10
                    >= areas[i] * 9
        });
        let separated = Palette::train(src, &shapes[i]).is_some();
        let score = items[i]["score"].as_f64().unwrap_or(0.);
        let certainty = if score > 0.82 { 0.10 } else { 0. };
        let rating = score
            + certainty
            + 0.28 * (strength / (edges + 1.))
            + if separated { 0.24 } else { 0. }
            - if part { 0.17 } else { 0. };
        items[i]["rank"] = serde_json::json!(rating);
    }
    items.sort_by(|a, b| {
        b["rank"]
            .as_f64()
            .partial_cmp(&a["rank"].as_f64())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
}

pub struct Palette(Vec<f32>);
fn window(src: &RgbaImage, r: [f64; 4]) -> [u32; 4] {
    let [x, y, w, h] = pixels(src, r);
    let pad = (w.max(h) / 5).clamp(6, 96);
    let (l, u) = (x.saturating_sub(pad), y.saturating_sub(pad));
    [
        l,
        u,
        (x + w + pad).min(src.width()) - l,
        (y + h + pad).min(src.height()) - u,
    ]
}

/// Remove isolated colour noise and fill interior holes only when they were
/// foreground in the projected reference. Preserve intentional cut-outs.
fn clean(alpha: &mut [u8], prior: &[u8], width: usize, size: u32) {
    let n = alpha.len();
    let mut seen = vec![false; n];
    let mut ids = Vec::new();
    for first in 0..n {
        if seen[first] {
            continue;
        }
        let value = alpha[first];
        seen[first] = true;
        ids.clear();
        ids.push(first);
        let mut supported = 0;
        let mut edge = false;
        let mut p = 0;
        while p < ids.len() {
            let i = ids[p];
            p += 1;
            supported += prior[i] as usize;
            let mut push = |k: usize| {
                if !seen[k] && alpha[k] == value {
                    seen[k] = true;
                    ids.push(k)
                }
            };
            if i >= width {
                push(i - width)
            } else {
                edge = true
            }
            if i + width < n {
                push(i + width)
            } else {
                edge = true
            }
            if i % width > 0 {
                push(i - 1)
            } else {
                edge = true
            }
            if i % width < width - 1 {
                push(i + 1)
            } else {
                edge = true
            }
        }
        let len = ids.len();
        let change = if value == 0 {
            !edge && len * 30 < size as usize && supported * 10 >= len * 9
        } else {
            len * 35 < size as usize && (supported * 10 < len * 8 || len * 90 < size as usize)
        };
        if change {
            for &i in &ids {
                alpha[i] = 1 - value
            }
        }
    }
}

impl Palette {
    pub fn train(src: &RgbaImage, s: &Shape) -> Option<Self> {
        let [x, y, w, h] = pixels(src, s.rect);
        let [l, u, a, b] = window(src, s.rect);
        let mask = s.matte.raster(w, h);
        let mut counts = vec![[0f32; 2]; 32768];
        let mut total = [0f32; 2];
        for j in u..u + b {
            for i in l..l + a {
                let fg =
                    (i >= x && i < x + w && j >= y && j < y + h && mask[(i - x, j - y)][0] > 127)
                        as usize;
                counts[bin(src[(i, j)].0)][fg] += 1.;
                total[fg] += 1.;
            }
        }
        if total[0] < 200. || total[1] < 200. {
            return None;
        }
        let mut smooth = vec![[0f32; 2]; 32768];
        for (i, &v) in counts.iter().enumerate() {
            if v == [0., 0.] {
                continue;
            }
            for j in [-1024isize, 0, 1024] {
                for k in [-32isize, 0, 32] {
                    for d in -1isize..=1 {
                        let n = (i as isize + j + k + d) as usize;
                        let w = 0.32f32.powi((j != 0) as i32 + (k != 0) as i32 + (d != 0) as i32);
                        for a in 0..2 {
                            smooth[n][a] += w * v[a] / total[a]
                        }
                    }
                }
            }
        }
        let scores: Vec<_> = smooth
            .iter()
            .map(|v| (v[1] - v[0]) / (v[1] + v[0] + 0.000018))
            .collect();
        let mut missed = [0.; 2];
        for (c, &score) in counts.iter().zip(&scores) {
            if score > 0.35 {
                missed[0] += c[0]
            }
            if score < 0.35 {
                missed[1] += c[1]
            }
        }
        // Refuse to hallucinate edges when the foreground and background overlap.
        if missed[0] > total[0] * 0.05 || missed[1] > total[1] * 0.17 {
            return None;
        }
        Some(Self(scores))
    }

    pub fn apply(&self, src: &RgbaImage, s: &Shape, hit: &mut Hit) {
        let patch = project(src, s, hit);
        let [x, y, bw, bh] = pixels(src, hit.rect);
        let [l, u, w, h] = window(src, hit.rect);
        let n = (w * h) as usize;
        let mut prior = vec![0u8; n];
        let mut confidence = vec![0f32; n];
        let mut size = 0;
        let mut reliable = 0;
        for j in 0..h {
            for i in 0..w {
                let k = (j * w + i) as usize;
                let (ix, iy) = (i + l, j + u);
                let inside = ix >= x
                    && iy >= y
                    && ix < x + bw
                    && iy < y + bh
                    && patch[(ix - x, iy - y)][3] > 127;
                let score = self.0[bin(src[(ix, iy)].0)];
                confidence[k] = score;
                if inside {
                    size += 1;
                    if score > 0.32 {
                        reliable += 1
                    }
                    prior[k] = 1;
                }
            }
        }
        if size < 150 || reliable * 100 < size * 54 {
            hit.score = hit.score.min(0.49);
            return;
        }
        let stride = w as usize;
        // Start with the conservative intersection. Colour evidence can extend a
        // connected limb, but cannot bring in isolated islands of matching colour.
        let mut q = VecDeque::new();
        let mut out = vec![0u8; n];
        for i in 0..n {
            if prior[i] == 0 || confidence[i] < -0.48 {
                continue;
            }
            out[i] = 1;
            if confidence[i] > 0.24
                && ((i >= stride && prior[i - stride] == 0)
                    || (i + stride < n && prior[i + stride] == 0)
                    || (i % stride > 0 && prior[i - 1] == 0)
                    || (i % stride < stride - 1 && prior[i + 1] == 0))
            {
                q.push_back((i, 0))
            }
        }
        let max_depth = (bw.max(bh) / 3).clamp(4, 124);
        while let Some((k, depth)) = q.pop_front() {
            if depth >= max_depth {
                continue;
            }
            let mut grow = |i: usize| {
                if out[i] == 0 && confidence[i] > 0.39 {
                    out[i] = 1;
                    q.push_back((i, depth + 1))
                }
            };
            if k >= stride {
                grow(k - stride)
            }
            if k + stride < n {
                grow(k + stride)
            }
            if k % stride > 0 {
                grow(k - 1)
            }
            if k % stride < stride - 1 {
                grow(k + 1)
            }
        }
        let mut smooth = out.clone();
        for j in 1..h.saturating_sub(1) {
            for i in 1..w.saturating_sub(1) {
                let k = (j * w + i) as usize;
                let mut sum = 0;
                for a in [k - stride, k, k + stride] {
                    sum += out[a - 1] + out[a] + out[a + 1]
                }
                if sum <= 3 {
                    smooth[k] = 0
                }
                if sum >= 6 {
                    smooth[k] = 1
                }
            }
        }
        clean(&mut smooth, &prior, stride, size);
        let mut common = 0u32;
        let mut occupied = 0u32;
        let (mut left, mut top, mut right, mut bottom) = (x, y, x + bw, y + bh);
        for (i, (&new, &old)) in smooth.iter().zip(&prior).enumerate() {
            if new == 0 {
                continue;
            }
            occupied += 1;
            if old == 1 {
                common += 1;
                continue;
            }
            let a = l + i as u32 % w;
            let b = u + i as u32 / w;
            left = left.min(a);
            top = top.min(b);
            right = right.max(a + 1);
            bottom = bottom.max(b + 1);
        }
        let agreement = common as f32 / (occupied + size - common) as f32;
        if agreement < 0.51 || occupied * 10 > size * 14 || occupied * 10 < size * 7 {
            hit.score = hit.score.min(0.54);
            return;
        }
        if agreement < 0.73 {
            hit.score = hit.score.min(0.61)
        }
        // Preserve an accurate subpixel fit rather than quantising it again.
        if agreement > 0.981 {
            return;
        }
        let mut bits = Vec::with_capacity(((right - left) * (bottom - top)) as usize);
        for j in top..bottom {
            let k = ((j - u) * w + left - l) as usize;
            bits.extend_from_slice(&smooth[k..k + (right - left) as usize])
        }
        let Some(m) = Outline::encode(&bits, right - left, bottom - top) else {
            return;
        };
        hit.outline = Some(m);
        let (w, h) = (src.width() as f64, src.height() as f64);
        hit.rect = [
            left as f64 / w,
            top as f64 / h,
            (right - left) as f64 / w,
            (bottom - top) as f64 / h,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compact_rows_are_lossless_and_reject_invalid_counts() {
        let source: Vec<u8> = (0..20000)
            .map(|i| if i % 571 < 82 { 1 } else { 0 })
            .collect();
        let mut outline = Outline::encode(&source, 200, 100).unwrap();
        assert!(outline.size() < 200);
        let mut dst = vec![0; 20000];
        assert!(outline.parse(|a, b| dst[a..b].fill(1)));
        assert_eq!(source, dst);
        outline.data.push('~');
        assert!(!outline.valid());
        outline.data = "@@@@@@@@@@@@".to_owned();
        assert!(!outline.valid())
    }
}
