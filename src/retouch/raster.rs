//! Adaptive cubic rasterization in source pixels. Fill uses analytic
//! horizontal coverage and four vertical strata, never a downscaled matte.
use super::*;
use image::imageops;
use rayon::prelude::*;
fn spacing(k: V, a: V, b: V) -> f32 {
    let d = sub(b, a);
    length(sub(
        k,
        add(
            a,
            mul(d, (dot(sub(k, a), d) / dot(d, d).max(EPS)).clamp(0., 1.)),
        ),
    ))
}
fn flatten(k: [V; 4], points: &mut Vec<V>, depth: usize) {
    let [a, x, y, b] = k;
    if depth >= 10 || spacing(x, a, b).max(spacing(y, a, b)) < 0.18 {
        points.push(b);
        return;
    }
    let (l, [p, u, v], r) = split(k, 0.5);
    flatten([a, l, u, p], points, depth + 1);
    flatten([p, v, r, b], points, depth + 1)
}
pub(super) fn rect(k: &[Knot], sz: V, pad: f32) -> [u32; 4] {
    let mut l = sz;
    let mut h = ZERO;
    for p in k.iter().flatten() {
        let p = scale(*p, sz);
        for j in 0..2 {
            l[j] = l[j].min(p[j] - pad);
            h[j] = h[j].max(p[j] + pad)
        }
    }
    [
        l[0].clamp(0., sz[0]) as u32,
        l[1].clamp(0., sz[1]) as u32,
        h[0].ceil().clamp(0., sz[0]) as u32,
        h[1].ceil().clamp(0., sz[1]) as u32,
    ]
}
pub(crate) fn expand(c: &Clip, t: i64, base: [f64; 4]) -> [f64; 4] {
    let Some(s) = &c.touch else { return base };
    let mut rect = [base[0], base[1], base[0] + base[2], base[1] + base[3]];
    let mut unset = s.empty;
    for m in &s.marks {
        if !matches!(m.mode, Mode::Add | Mode::Replace | Mode::Reshape) {
            continue;
        }
        let Some(w) = m.visible(c, t) else { continue };
        if m.mode == Mode::Reshape && m.at(time(c, t)) == m.original {
            continue;
        }
        if m.invert {
            return [0., 0., 1., 1.];
        }
        let k = m.display(c, t, &w);
        let [l, u, r, b] = self::rect(&k, m.size, 4. + 2. * m.feather);
        if r <= l || b <= u {
            continue;
        }
        let [sx, sy] = m.size.map(f64::from);
        let next = [l as f64 / sx, u as f64 / sy, r as f64 / sx, b as f64 / sy];
        if unset {
            rect = next;
            unset = false
        } else {
            for j in 0..2 {
                rect[j] = rect[j].min(next[j]);
                rect[j + 2] = rect[j + 2].max(next[j + 2])
            }
        }
    }
    [rect[0], rect[1], rect[2] - rect[0], rect[3] - rect[1]]
}
pub(super) struct Tile {
    pub x: u32,
    pub y: u32,
    pub w: usize,
    pub h: usize,
    pub a: Vec<f32>,
}
impl Tile {
    fn new(x: u32, y: u32, w: u32, h: u32, default: f32) -> Self {
        Self {
            x,
            y,
            w: w as usize,
            h: h as usize,
            a: vec![default; w as usize * h as usize],
        }
    }
    #[inline]
    pub fn at(&self, x: u32, y: u32) -> f32 {
        let (x, y) = (
            x.wrapping_sub(self.x) as usize,
            y.wrapping_sub(self.y) as usize,
        );
        if x >= self.w || y >= self.h {
            0.
        } else {
            self.a[y * self.w + x]
        }
    }
    fn blur(&mut self, r: f32) {
        if r < 0.2 {
            return;
        }
        let w = self.w;
        fn blur_line(row: &mut [f32], tmp: &mut Vec<f32>, r: f32) {
            let b = r.floor() as usize;
            let f = r - b as f32;
            tmp.clear();
            tmp.push(0.);
            let mut s = 0.;
            for x in row.iter() {
                s += x;
                tmp.push(s)
            }
            let n = row.len();
            for (i, x) in row.iter_mut().enumerate() {
                let (l, h) = (i.saturating_sub(b), (i + 1 + b).min(n));
                *x = ((tmp[h] - tmp[l]) * (1. - f)
                    + f * (tmp[(h + 1).min(n)] - tmp[l.saturating_sub(1)]))
                    / (1. + 2. * r)
            }
        }
        for _ in 0..3 {
            self.a
                .par_chunks_mut(w)
                .with_min_len(32)
                .for_each_init(Vec::new, |s, v| blur_line(v, s, r * 0.46));
            // Contiguous partial sums; two fractional rows retain small radii.
            let k = r * 0.46;
            let b = k.floor() as usize;
            let f = k.fract();
            let mut s = vec![0.; self.a.len() + w];
            for i in 0..self.a.len() {
                s[i + w] = s[i] + self.a[i]
            }
            let h = self.h;
            self.a
                .par_chunks_mut(w)
                .enumerate()
                .with_min_len(16)
                .for_each(|(j, row)| {
                    let (y0, y1) = (j.saturating_sub(b), (j + b + 1).min(h));
                    let (y2, y3) = (y0.saturating_sub(1), (y1 + 1).min(h));
                    for i in 0..w {
                        row[i] = ((s[y1 * w + i] - s[y0 * w + i]) * (1. - f)
                            + (s[y3 * w + i] - s[y2 * w + i]) * f)
                            / (1. + 2. * k);
                    }
                });
        }
    }
}
fn pixel_nodes(k: &[Knot], sz: V, offset: V) -> Vec<Knot> {
    k.iter()
        .map(|q| q.map(|v| sub(scale(v, sz), offset)))
        .collect()
}
pub(super) fn raster(
    m: &Mark,
    k: &[Knot],
    sz: V,
    clip: [u32; 4],
    scale_factor: f32,
) -> Option<Tile> {
    let [cx, cy, cw, ch] = clip;
    let sz_ratio = (sz[0] / m.size[0]).min(sz[1] / m.size[1]);
    let r = 0.5 * m.diameter * sz_ratio * scale_factor;
    let feather = m.feather * sz_ratio;
    let [l, u, h, b] = rect(
        k,
        sz,
        if m.mode.paint() {
            r + 2.
        } else {
            2. * feather + 4.
        },
    );
    let (x, y, right, bot) = (l.max(cx), u.max(cy), h.min(cx + cw), b.min(cy + ch));
    if right <= x || bot <= y {
        return None;
    }
    let mut tile = Tile::new(x, y, right - x, bot - y, 0.);
    let (w, h) = (tile.w, tile.h);
    let k = pixel_nodes(k, sz, [x as f32, y as f32]);
    if m.mode.paint() {
        let tip = (r + 0.5).max(0.6);
        let flat = (m.hardness * r).min(tip - 0.85).max(0.);
        // Swept capsules rather than stamps: no gaps under fast stylus motion.
        for j in 0..k.len().saturating_sub(1).max(1) {
            let (l, h2) = (k[j][0], k[(j + 1).min(k.len() - 1)][0]);
            let d = sub(h2, l);
            let il = 1. / dot(d, d).max(EPS);
            let (x0, x1) = (
                (l[0].min(h2[0]) - tip) as usize,
                ((l[0].max(h2[0]) + tip).ceil() as usize).min(w),
            );
            let (y0, y1) = (
                (l[1].min(h2[1]) - tip) as usize,
                ((l[1].max(h2[1]) + tip).ceil() as usize).min(h),
            );
            for y in y0..y1 {
                for x in x0..x1 {
                    let a = &mut tile.a[y * w + x];
                    if *a >= 1. {
                        continue;
                    }
                    let z = sub([x as f32 + 0.5, y as f32 + 0.5], l);
                    let t = (dot(z, d) * il).clamp(0., 1.);
                    let v = sub(z, mul(d, t));
                    let d2 = dot(v, v);
                    if d2 < tip * tip {
                        let f = ((tip - d2.sqrt()) / (tip - flat)).clamp(0., 1.);
                        *a = a.max(f * f * (3. - 2. * f))
                    }
                }
            }
        }
    } else {
        let mut polygon = vec![k[0][0]];
        for i in 0..k.len() {
            flatten(seg(&k, i), &mut polygon, 0)
        }
        let mut crossings = vec![Vec::<f32>::new(); 4 * h];
        for v in polygon.windows(2) {
            let (a, b) = (v[0], v[1]);
            let i = (a[1].min(b[1]) * 4. - 0.5).ceil() as usize;
            let j = ((a[1].max(b[1]) * 4. - 0.5).ceil() as usize).min(4 * h);
            if i >= j {
                continue;
            }
            let slope = (b[0] - a[0]) / (b[1] - a[1]);
            for (n, row) in crossings[i..j].iter_mut().enumerate() {
                row.push(a[0] + (((i + n) as f32 + 0.5) * 0.25 - a[1]) * slope)
            }
        }
        for (j, row) in crossings.iter_mut().enumerate() {
            row.sort_unstable_by(f32::total_cmp);
            for pair in row.chunks_exact(2) {
                let (l, r) = (pair[0].max(0.), pair[1].min(w as f32));
                for i in (l as usize)..(r.ceil() as usize) {
                    tile.a[(j / 4) * w + i] +=
                        0.25 * ((i + 1) as f32).min(r) - 0.25 * (i as f32).max(l)
                }
            }
        }
        tile.blur(feather)
    }
    Some(tile)
}
// Move the existing soft matte only in a band around modified segments.
// Coverage is inverse-sampled, so a trace with no edits is a true no-op.
fn reshape(m: &Mark, warp: &Warp, nodes: &[Knot], sz: V, field: &mut Tile) {
    let orig = m
        .original
        .iter()
        .enumerate()
        .map(|(i, q)| q.map(|p| warp.point(i, p)))
        .collect::<Vec<_>>();
    let offset = [field.x as f32, field.y as f32];
    let (old, new) = (
        pixel_nodes(&orig, sz, offset),
        pixel_nodes(nodes, sz, offset),
    );
    let (w, h) = (field.w, field.h);
    // The original subpixel alpha is sampled directly. Allocate scratch only
    // for the swept bands of edited arcs, never for an untouched outline.
    let mut bounds = [w, h, 0, 0];
    let mut arcs = Vec::new();
    let feather = m.feather * (sz[0] / m.size[0]).min(sz[1] / m.size[1]);
    for i in 0..old.len() {
        let (a, b) = (seg(&old, i), seg(&new, i));
        let delta = (0..4).map(|i| length(sub(a[i], b[i]))).fold(0., f32::max);
        if delta < 0.01 {
            continue;
        }
        let band = (delta * 2.3 + 5. + feather * 1.5).min(220.);
        for q in b {
            bounds[0] = bounds[0].min((q[0] - band) as usize);
            bounds[1] = bounds[1].min((q[1] - band) as usize);
            bounds[2] = bounds[2].max(((q[0] + band) as usize + 1).min(w));
            bounds[3] = bounds[3].max(((q[1] + band) as usize + 1).min(h));
        }
        arcs.push((a, b, delta, band));
    }
    let [lx, ly, hx, hy] = bounds;
    if lx >= hx || ly >= hy {
        return;
    }
    let width = hx - lx;
    let mut nearest = vec![f32::MAX; width * (hy - ly)];
    let mut dst = Vec::with_capacity(nearest.len());
    for j in ly..hy {
        dst.extend_from_slice(&field.a[j * w + lx..j * w + hx])
    }

    let alpha = |p: V| -> f32 {
        let [x, y] = p;
        let (ix, iy) = (x.floor() as i32, y.floor() as i32);
        let at = |a: i32, b: i32| {
            if a < 0 || a >= w as i32 || b < 0 || b >= h as i32 {
                0.
            } else {
                field.a[b as usize * w + a as usize]
            }
        };
        let mix = |a: f32, b: f32, z: f32| a + z * (b - a);
        mix(
            mix(at(ix, iy), at(ix + 1, iy), x - ix as f32),
            mix(at(ix, iy + 1), at(ix + 1, iy + 1), x - ix as f32),
            y - iy as f32,
        )
    };
    for (a, b, delta, band) in arcs {
        let len = b.windows(2).map(|v| length(sub(v[1], v[0]))).sum::<f32>();
        let count = ((len + delta) / 6.).ceil().clamp(4., 128.) as usize;
        let mut prev = b[0];
        for k in 1..=count {
            let end = cubic(b, k as f32 / count as f32);
            let d = sub(end, prev);
            let il = 1. / dot(d, d).max(EPS);
            let l = (prev[0].min(end[0]) - band) as usize;
            let r = ((prev[0].max(end[0]) + band) as usize + 1).min(w);
            let u = (prev[1].min(end[1]) - band) as usize;
            let btm = ((prev[1].max(end[1]) + band) as usize + 1).min(h);
            for y in u.max(ly)..btm.min(hy) {
                for x in l.max(lx)..r.min(hx) {
                    let pos = [x as f32 + 0.5, y as f32 + 0.5];
                    let t = (dot(sub(pos, prev), d) * il).clamp(0., 1.);
                    let d = sub(pos, mix(prev, end, t));
                    let dist2 = dot(d, d);
                    let index = (y - ly) * width + x - lx;
                    if dist2 >= band * band || dist2 >= nearest[index] {
                        continue;
                    }
                    nearest[index] = dist2;
                    let dist = dist2.sqrt();
                    let u = (k as f32 - 1. + t) / count as f32;
                    let strength = (1. - dist / band).clamp(0., 1.);
                    let ease = (strength * strength * (3. - 2. * strength) * 1.33).min(1.);
                    let src = add(
                        [x as f32, y as f32],
                        mul(sub(cubic(a, u), cubic(b, u)), ease * m.opacity),
                    );
                    dst[index] = alpha(src)
                }
            }
            prev = end;
        }
    }
    for j in ly..hy {
        field.a[j * w + lx..j * w + hx]
            .copy_from_slice(&dst[(j - ly) * width..(j - ly + 1) * width]);
    }
}
pub(crate) struct Mask {
    pub(super) tile: Tile,
}
impl Mask {
    #[inline]
    pub fn at(&self, x: u32, y: u32) -> f32 {
        self.tile.at(x, y)
    }
}
pub(crate) fn mask(
    c: &Clip,
    t: i64,
    dims: (u32, u32),
    clip: [u32; 4],
    base: Option<&RgbaImage>,
) -> Option<Mask> {
    let stack = c.touch.as_ref()?;
    if !stack.paths() && !stack.empty {
        return None;
    }
    let sz = [dims.0 as f32, dims.1 as f32];
    let [x, y, w, h] = clip;
    let mut tile = Tile::new(x, y, w, h, if stack.empty { 0. } else { 1. });
    if let Some(bg) = base
        && !stack.empty
    {
        for (a, p) in tile.a.iter_mut().zip(bg.pixels()) {
            *a = p[3] as f32 / 255.
        }
    }
    let mut init = base.is_some() || stack.empty;
    let mut protects = vec![];
    for m in &stack.marks {
        if m.mode.paint() || (m.mode == Mode::Reshape && m.at(time(c, t)) == m.original) {
            continue;
        }
        let Some(warp) = m.visible(c, t) else {
            continue;
        };
        let k = m.display(c, t, &warp);
        if m.mode == Mode::Reshape {
            reshape(m, &warp, &k, sz, &mut tile);
            continue;
        }
        let shape = raster(m, &k, sz, clip, 1.);
        if m.mode == Mode::Protect {
            protects.push((m, shape));
            continue;
        }
        if !init && m.mode == Mode::Add {
            tile.a.fill(0.)
        }
        init = true;
        let everywhere = m.invert || matches!(m.mode, Mode::Replace | Mode::Intersect);
        let (l, u, r, b) = if everywhere {
            (0, 0, w, h)
        } else if let Some(s) = &shape {
            (s.x - x, s.y - y, s.x - x + s.w as u32, s.y - y + s.h as u32)
        } else {
            continue;
        };
        for j in u..b {
            for i in l..r {
                let q = shape
                    .as_ref()
                    .map_or(0., |a| a.at(x + i, y + j))
                    .clamp(0., 1.);
                let v = if m.invert { 1. - q } else { q };
                let p = &mut tile.a[(j * w + i) as usize];
                let out = match m.mode {
                    Mode::Add => p.max(v),
                    Mode::Subtract => *p * (1. - v),
                    Mode::Intersect => *p * v,
                    Mode::Replace => v,
                    _ => *p,
                };
                *p += m.opacity * (out - *p)
            }
        }
    }
    for (m, shape) in protects {
        for (i, v) in tile.a.iter_mut().enumerate() {
            let a = shape
                .as_ref()
                .map_or(0., |r| r.at(x + i as u32 % w, y + i as u32 / w));
            let bg = base
                .filter(|_| !stack.empty)
                .map_or(0., |b| b.as_raw()[i * 4 + 3] as f32 / 255.);
            *v += m.opacity * (if m.invert { 1. - a } else { a }) * (bg - *v)
        }
    }
    Some(Mask { tile })
}
pub(crate) fn cut(im: &RgbaImage, c: &Clip, t: i64) -> RgbaImage {
    cut_alpha(im, c, t, None)
}
pub(crate) fn cut_alpha(
    im: &RgbaImage,
    c: &Clip,
    t: i64,
    alpha: Option<&mut Vec<f32>>,
) -> RgbaImage {
    let Some(s) = &c.touch else {
        return crate::render::uncorrected(im, c, t);
    };
    if !s.paths() && !s.empty {
        return crate::render::uncorrected(im, c, t);
    }
    let region = crate::coords::pixel_rect(im.dimensions(), c.region(t));
    let old = if s.empty {
        RgbaImage::default()
    } else {
        crate::render::uncorrected(im, c, t)
    };
    subset_alpha(im, c, t, region, &old, alpha)
}
pub(super) fn subset(
    im: &RgbaImage,
    c: &Clip,
    t: i64,
    [x, y, w, h]: [u32; 4],
    old: &RgbaImage,
) -> RgbaImage {
    subset_alpha(im, c, t, [x, y, w, h], old, None)
}
fn subset_alpha(
    im: &RgbaImage,
    c: &Clip,
    t: i64,
    [x, y, w, h]: [u32; 4],
    old: &RgbaImage,
    alpha: Option<&mut Vec<f32>>,
) -> RgbaImage {
    let s = c.touch.as_ref().unwrap();
    let mut dst = imageops::crop_imm(im, x, y, w, h).to_image();
    let [bx, by, _, _] = crate::coords::pixel_rect(im.dimensions(), c.base_region(t));
    for p in dst.pixels_mut() {
        p[3] = 0
    }
    if !s.empty {
        imageops::replace(&mut dst, old, bx as i64 - x as i64, by as i64 - y as i64)
    }
    if let Some(field) = mask(c, t, im.dimensions(), [x, y, w, h], Some(&dst)) {
        for (i, (p, &a)) in dst.pixels_mut().zip(&field.tile.a).enumerate() {
            let src = im[(x + i as u32 % w, y + i as u32 / w)];
            let v = (255. * a + 0.5) as u8;
            if v > p[3] {
                for k in 0..3 {
                    p[k] = ((p[k] as f32 * p[3] as f32 + src[k] as f32 * (v - p[3]) as f32)
                        / v as f32
                        + 0.5) as u8
                }
            }
            p[3] = v.min(src[3]);
        }
        if let Some(alpha) = alpha {
            *alpha = field.tile.a;
        }
    }
    dst
}
