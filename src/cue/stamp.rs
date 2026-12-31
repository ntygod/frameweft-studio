//! Inverse compositing for measured source ink and independent new content.
use super::*;
use image::{Rgba, RgbaImage};
use rayon::prelude::*;
use trace::{Map, read};
type Rgb = [f32; 3];
fn diff(a: Rgb, b: Rgb) -> f32 {
    (0..3).map(|j| (a[j] - b[j]).abs()).sum::<f32>() / 3.
}
fn apply(a: Rgb, b: Rgb, k: f32) -> Rgb {
    std::array::from_fn(|j| a[j] + (b[j] - a[j]) * k)
}
fn px(im: &RgbaImage, i: u32, j: u32) -> Rgb {
    let p = im[(i, j)];
    [p[0] as f32, p[1] as f32, p[2] as f32]
}
fn u8s(a: Rgb) -> [u8; 3] {
    a.map(|v| v.round().clamp(0., 255.) as u8)
}
// Solve I=F+(1-alpha)B over aligned observations. Reject the fit when
// the backgrounds are too similar. The same pass distinguishes a moving
// glint in the negative space from a stroke that follows the print.
pub(super) fn refine(
    s: &mut Source,
    im: &[Rgb],
    p: &Project,
    parent: &Clip,
    c: &Clip,
    m: &mut Media,
    t: i64,
    center: Pt,
    angle: f64,
) -> Result<()> {
    let mut stats = vec![[0f32; 9]; im.len()];
    let (w, h) = (s.w as usize, s.h as usize);
    let list = s
        .track
        .iter()
        .filter(|e| {
            e.pose.show > 0.98
                && e.quality > 0.72
                && e.pose.alpha > 0.28
                && e.protected.is_empty()
                && e.lighting.is_none()
        })
        .collect::<Vec<_>>();
    if list.len() < 4 {
        return Ok(());
    }
    let step = (list.len() / 9).max(1);
    for e in list.into_iter().step_by(step).take(11) {
        let at = if c.warp.is_none() {
            t + e.f - s.base
        } else {
            c.time_edge(e.f as f64).round() as i64
        };
        if !parent.active(at) {
            continue;
        }
        let img = m.source(p, parent, at)?;
        let map = Map::new(center, angle, e.pose);
        let a = e.pose.alpha as f32;
        for i in 0..im.len() {
            let [x, y] = map.at(
                (i % w) as f32 + 0.5 - w as f32 * 0.5,
                (i / w) as f32 + 0.5 - h as f32 * 0.5,
            );
            if x < 0. || y < 0. || x >= img.width() as f32 - 1. || y >= img.height() as f32 - 1. {
                continue;
            }
            let v = read(&img, x, y);
            let bg = apply(
                apply(
                    read(&img, x, map.y - h as f32 * 0.50),
                    read(&img, x, map.y + h as f32 * 0.50),
                    0.5,
                ),
                apply(
                    read(&img, map.x - w as f32 * 0.50, y),
                    read(&img, map.x + w as f32 * 0.50, y),
                    0.5,
                ),
                0.18,
            );
            let out = &mut stats[i];
            out[0] += 1.;
            for j in 0..3 {
                out[1 + j] += bg[j];
                out[4 + j] += (v[j] - bg[j]) / a;
                out[7] += bg[j] * bg[j];
                out[8] += bg[j] * (v[j] - bg[j]) / a
            }
        }
    }
    let image = &mut Arc::make_mut(&mut s.image).pixels;
    for (i, z) in stats.into_iter().enumerate() {
        if z[0] < 4. {
            continue;
        }
        let mut den = z[7];
        let mut num = z[8];
        for j in 0..3 {
            den -= z[1 + j].powi(2) / z[0];
            num -= z[1 + j] * z[4 + j] / z[0]
        }
        if den < z[0] * 680. {
            continue;
        }
        let a = (-num / den).clamp(0., 1.);
        let old = image[4 * i + 3] as f32 / 255.;
        if old < 0.03 && a < 0.62 || a < 0.16 || a > old + 0.6 && old > 0.15 {
            continue;
        }
        let fg = std::array::from_fn(|j| (z[4 + j] / a + z[1 + j]) / z[0]);
        if !fg.iter().all(|x| (-30.0..282.).contains(x)) {
            continue;
        }
        let residual = diff(
            im[i],
            apply(std::array::from_fn(|j| z[1 + j] / z[0]), fg, a),
        );
        if residual > 32. || old < 0.03 && residual > 12. {
            continue;
        }
        let strength = if old < 0.1 { 0.84 } else { 0.65 };
        let before = std::array::from_fn(|j| image[i * 4 + j] as f32);
        image[4 * i..4 * i + 3].copy_from_slice(&u8s(apply(before, fg, strength)));
        image[4 * i + 3] = ((old * (1. - strength) + a * strength) * 255.) as u8;
    }
    Ok(())
}

// When a light, nearly uniform print is lifted as pixels instead of type,
// the inverse composite in a low-variance region is ill-conditioned. A
// common shadow is a shifted, softened copy of the ink. Estimate that
// transfer over the entire line instead of carrying a rectangular patch of
// dark background along with every letter.
pub(super) fn separate_print(s: &mut Source, raw: &[Rgb]) {
    let (w, h) = (s.w as usize, s.h as usize);
    if w * 2 < h * 3 || h < 12 || w * h > 900_000 {
        return;
    }
    let luma = |a: Rgb| a[0] * 0.24 + a[1] * 0.64 + a[2] * 0.12;
    let mut hist = [[0f32; 4]; 512];
    let bin = |[r, g, b]: Rgb| {
        ((r as usize >> 5) * 64 + (g as usize >> 5) * 8 + (b as usize >> 5)).min(511)
    };
    for (i, &v) in raw.iter().enumerate() {
        if s.image.pixels[i * 4 + 3] > 215 {
            let a = &mut hist[bin(v)];
            for k in 0..3 {
                a[k] += v[k]
            }
            a[3] += 1.
        }
    }
    let Some(b) = hist.iter().max_by(|a, b| a[3].total_cmp(&b[3])) else {
        return;
    };
    let n = b[3];
    if n < (w * h) as f32 * 0.044 || n > (w * h) as f32 * 0.64 {
        return;
    }
    let ink = [b[0] / n, b[1] / n, b[2] / n];
    let light = luma(ink);
    if light < 165. {
        return;
    }
    let mut body = vec![0f32; w * h];
    let mut shade = body.clone();
    let mut rim = 0;
    let mut other = 0;
    let mut edge = 0;
    for (i, &v) in raw.iter().enumerate() {
        let (x, y) = (i % w, i / w);
        let near = x.min(w - 1 - x).min(y.min(h - 1 - y)) <= 1;
        if near {
            rim += 1;
            if diff(v, ink) < 30. {
                edge += 1
            }
        }
        let base = trace::border(raw, w, h, x, y);
        let (y0, y1) = (luma(base), luma(v));
        if y0 > 28. {
            shade[i] = ((y0 - y1 - 4.) / y0).clamp(0., 0.93)
        }
        if y0 + 24. > light {
            continue;
        }
        if y1 > y0 + 12.
            && diff(v, ink) > 48.
            && s.image.pixels[4 * i + 3] > 198
            && diff(
                v,
                apply(base, ink, ((y1 - y0) / (light - y0)).clamp(0., 1.)),
            ) > 34.
        {
            other += 1
        }
        if diff(v, ink) < 30. {
            body[i] = 1.
        }
    }
    if edge * 14 > rim || other as f32 > n * 0.22 {
        return;
    }
    // Keep subpixel coverage only where the opaque core corroborates it.
    let seed = body.clone();
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let i = y * w + x;
            let mut sum = 0.;
            for j in [i - w, i, i + w] {
                sum += seed[j - 1] + seed[j] + seed[j + 1]
            }
            if sum < 1.5 {
                body[i] = 0.;
                continue;
            }
            if seed[i] > 0. {
                continue;
            }
            let base = luma(trace::border(raw, w, h, x, y));
            let low = [i - 1, i + 1, i - w, i + w]
                .map(|m| luma(raw[m]))
                .into_iter()
                .fold(base, f32::min)
                .max(0.);
            body[i] = ((luma(raw[i]) - low - 4.) / (light - low).max(38.)).clamp(0., 1.);
        }
    }
    let gray = image::GrayImage::from_raw(
        w as u32,
        h as u32,
        body.iter().map(|v| (v * 255.) as u8).collect(),
    )
    .unwrap();
    let soft = image::imageops::blur(&gray, (h as f32 * 0.032).clamp(0.8, 4.)).into_raw();
    let d = (h as i32 / 7).clamp(2, 11);
    let samples: Vec<_> = (0..w * h)
        .filter(|&i| body[i] < 0.16)
        .step_by((w * h / 6400).max(1))
        .collect();
    let coverage = |i: usize, x: i32, y: i32| {
        let u = (i % w) as i32 - x;
        let v = (i / w) as i32 - y;
        if u < 0 || v < 0 || u >= w as i32 || v >= h as i32 {
            0.
        } else {
            soft[v as usize * w + u as usize] as f32 / 255.
        }
    };
    let mut best = (0f32, 0, 0, 0.);
    for dy in -d..=d {
        for dx in -d..=d {
            let (mut xy, mut xx, mut av, mut yy) = (0., 0., 0., 0.);
            for &i in &samples {
                let m = coverage(i, dx, dy);
                xy += shade[i] * m;
                xx += m * m;
                av += m;
                yy += shade[i]
            }
            let n = samples.len().max(1) as f32;
            let xy = (xy - yy * av / n).max(0.);
            let xx = (xx - av * av / n).max(2.);
            let arg = (xy / xx).min(0.93);
            let score = arg * xy;
            if score > best.0 {
                best = (score, dx, dy, arg)
            }
        }
    }
    if best.3 < 0.14 || best.0 < samples.len() as f32 * 0.0015 {
        if n < (w * h) as f32 * 0.11 || light < 222. {
            return;
        }
        best.3 = 0.;
    }
    best.3 = best.3.min(0.82);
    let pix = &mut Arc::make_mut(&mut s.image).pixels;
    for i in 0..body.len() {
        let a = body[i];
        let b = best.3 * coverage(i, best.1, best.2) * (1. - a);
        let alpha = a + b;
        for k in 0..3 {
            pix[4 * i + k] = ((ink[k] * a + 6. * b) / alpha.max(0.001)).round() as u8
        }
        pix[4 * i + 3] = (alpha * 255.).round() as u8
    }
}

fn evidence(s: &Source, f: i64) -> Option<&Observation> {
    s.track
        .binary_search_by_key(&f, |o| o.f)
        .ok()
        .map(|i| &s.track[i])
}
fn lit(v: f32, j: usize, e: &Observation) -> f32 {
    e.lighting
        .map_or(v, |light| (v * light[0] + light[j + 1]).clamp(0., 255.))
}
fn gate(e: &Observation, u: f32, v: f32) -> f32 {
    if e.protected.is_empty() {
        return 1.;
    }
    let i = (u * 16. - 0.5).clamp(0., 15.);
    let j = (v * 2. - 0.5).clamp(0., 1.);
    let l = i as usize;
    let r = (l + 1).min(15);
    let f = |y: usize| {
        e.protected[y + l] as f32 * (1. - i.fract()) + e.protected[y + r] as f32 * i.fract()
    };
    ((f(0) * (1. - j) + f(16) * j) / 255. * 2. - 0.75).clamp(0., 1.)
}
fn exposure(v: f32, show: f64, w: f32) -> f32 {
    if show >= 1. {
        1.
    } else if show <= 0. {
        0.
    } else {
        ((show as f32 - v) * w + 0.5).clamp(0., 1.)
    }
}
// Fill only atlas-supported pixels. Interpolate a small correction field
// in the holes and use the recovered donor texture above it where reliable.
fn tile(c: &Clip, t: i64, w: u32, h: u32) -> Option<(Map, f32, f32, [u32; 4])> {
    mapped_tile(c, t, w, h, 9.)
}
fn mapped_tile(c: &Clip, t: i64, w: u32, h: u32, pad: f32) -> Option<(Map, f32, f32, [u32; 4])> {
    let s = c.cue.as_ref()?.source.as_ref()?;
    let e = evidence(s, c.local(t))?;
    if e.pose.alpha < 0.015 {
        return None;
    }
    let [x, y, r, b] = c.rect;
    let orig = [(x + r * 0.5) * w as f64, (y + b * 0.5) * h as f64];
    let m = Map::new(orig, c.tilt, e.pose);
    let (rw, rh) = ((r * w as f64) as f32, (b * h as f64) as f32);
    let rx = (rw * m.c.abs() + rh * m.s.abs()) * 0.5 + pad;
    let ry = (rh * m.c.abs() + rw * m.s.abs()) * 0.5 + pad;
    let (x0, y0) = (
        (m.x - rx).floor().max(0.) as u32,
        (m.y - ry).floor().max(0.) as u32,
    );
    let (x1, y1) = (
        w.min((m.x + rx).ceil() as u32),
        h.min((m.y + ry).ceil() as u32),
    );
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some((m, rw, rh, [x0, y0, x1 - x0, y1 - y0]))
}
/// Painted extent excludes the repair collar: even a one-pixel
/// overlap of the collar can discard an entire saliency cell.
pub(crate) fn footprint(c: &Clip, t: i64, w: u32, h: u32) -> Option<[u32; 4]> {
    Some(mapped_tile(c, t, w, h, 0.)?.3)
}
pub(crate) fn bounds(c: &Clip, t: i64, w: u32, h: u32) -> Option<[u32; 4]> {
    Some(tile(c, t, w, h)?.3)
}
// Bilinear resample of the premultiplied reference. An alpha-weighted
// foreground is critical at subpixel positions on thin, moving strokes.
fn ink(s: &Source, u: f32, v: f32, e: &Observation) -> (Rgb, f32) {
    let (x, y) = (
        (u * s.w as f32 - 0.5).max(0.),
        (v * s.h as f32 - 0.5).max(0.),
    );
    let (i, j) = (x as u32, y as u32);
    let (r, b) = ((i + 1).min(s.w - 1), (j + 1).min(s.h - 1));
    let (dx, dy) = (x.fract(), y.fract());
    let mut alpha = 0.;
    let mut color = [0.; 3];
    for (xx, yy, weight) in [
        (i, j, (1. - dx) * (1. - dy)),
        (r, j, dx * (1. - dy)),
        (i, b, (1. - dx) * dy),
        (r, b, dx * dy),
    ] {
        let p = 4 * (yy * s.w + xx) as usize;
        let a = s.image[p + 3] as f32 * weight;
        alpha += a;
        for k in 0..3 {
            color[k] += a * s.image[p + k] as f32
        }
    }
    if alpha < 0.01 {
        return ([0.; 3], 0.);
    }
    (
        std::array::from_fn(|k| lit(color[k] / alpha, k, e)),
        alpha / 255.,
    )
}
// Register each available plate against a sparse collar around the actual
// moving print. The winning offset must explain the *visible* texture.
// Flat or inconsistent collars use the low-frequency reconstruction.
fn register(plate: &RgbaImage, rim: &[(f32, f32, Rgb)]) -> Option<(f32, f32, Rgb, f32)> {
    if rim.len() < 12 {
        return None;
    }
    let mut pairs = Vec::with_capacity(rim.len());
    let mut cost = |x: f32, y: f32| {
        let mut offset = [0.; 3];
        pairs.clear();
        for &(u, v, c) in rim {
            let (a, b) = (u + x, v + y);
            if a < 0. || b < 0. || a >= plate.width() as f32 - 1. || b >= plate.height() as f32 - 1.
            {
                continue;
            }
            let r = read(plate, a, b);
            let d: [f32; 3] = std::array::from_fn(|k| c[k] - r[k]);
            for j in 0..3 {
                offset[j] += d[j].clamp(-32., 32.)
            }
            pairs.push(d)
        }
        if pairs.len() * 3 < rim.len() * 2 {
            return (1000., offset);
        }
        let n = pairs.len() as f32;
        for b in &mut offset {
            *b /= n
        }
        let mut s = 0.;
        for &d in &pairs {
            s += diff(d, offset).min(30.)
        }
        (
            s / n + 0.036 * x.hypot(y) + 0.02 * diff(offset, [0.; 3]),
            offset,
        )
    };
    let (err, offset) = cost(0., 0.);
    let mut best = (0., 0., offset, err);
    if err > 3.5 {
        for step in [6., 2., 1., 0.5] {
            let (x, y, _, _) = best;
            let r = if step == 6. {
                4
            } else if step == 2. {
                2
            } else {
                1
            };
            for j in -r..=r {
                for i in -r..=r {
                    if i == 0 && j == 0 {
                        continue;
                    }
                    let u = x + i as f32 * step;
                    let v = y + j as f32 * step;
                    let (err, offset) = cost(u, v);
                    if err < best.3 {
                        best = (u, v, offset, err)
                    }
                }
            }
            if best.3 < 1.9 {
                break;
            }
        }
        if best.3 > 0.89 * err {
            best = (0., 0., offset, err)
        }
    }
    (best.3 < 12.).then_some(best)
}
// A clear frame for one line can still contain an adjacent badge or
// window. Never transfer another known print from the donor at its old
// position, or derive the missing texture from those pixels on this frame.
struct Obstacle {
    bounds: [f32; 4],
    stride: usize,
    clearance: Vec<u8>,
}
// Adjacent titles often slide across a badge during their reveal. The
// rectangle encloses unpainted pixels too. Retain the live background in
// these gaps; derive a soft guard just around the visible strokes.
fn stroke_guard(v: &Clip, t: i64, w: u32, h: u32, roi: [f32; 4]) -> Option<Obstacle> {
    let s = v.cue.as_ref()?.source.as_deref()?;
    let e = evidence(s, v.local(t))?;
    let (map, rw, rh, [x, y, bw, bh]) = mapped_tile(v, t, w, h, 6.)?;
    let l = x.max((roi[0] - 6.).floor() as u32);
    let top = y.max((roi[1] - 6.).floor() as u32);
    let r = (x + bw).min((roi[2] + 6.).ceil() as u32);
    let bot = (y + bh).min((roi[3] + 6.).ceil() as u32);
    if l >= r || top >= bot {
        return None;
    }
    let (a, b) = ((r - l) as usize, (bot - top) as usize);
    let mut d = vec![8u8; a * b];
    for i in 0..d.len() {
        let [u, v] = map.inv((l + (i % a) as u32) as f32, (top + (i / a) as u32) as f32);
        let (u, v) = (u / rw + 0.5, v / rh + 0.5);
        if (0.0..1.).contains(&u)
            && (0.0..1.).contains(&v)
            && ink(s, u, v, e).1
                * e.pose.alpha as f32
                * exposure(if s.reverse { 1. - u } else { u }, e.pose.show, rw)
                > 0.014
        {
            d[i] = 0;
        } else {
            if i % a != 0 {
                d[i] = d[i].min(d[i - 1] + 1)
            }
            if i >= a {
                d[i] = d[i].min(d[i - a] + 1)
            }
        }
    }
    for i in (0..d.len()).rev() {
        if i % a + 1 < a {
            d[i] = d[i].min(d[i + 1] + 1)
        }
        if i + a < d.len() {
            d[i] = d[i].min(d[i + a] + 1)
        }
    }
    Some(Obstacle {
        bounds: [l as f32, top as f32, r as f32, bot as f32],
        stride: a,
        clearance: d,
    })
}
fn occupied(
    p: &Project,
    parent: &Clip,
    c: &Clip,
    now: i64,
    t: i64,
    w: u32,
    h: u32,
    roi: [f32; 4],
) -> Vec<Obstacle> {
    let mut exclude = vec![];
    for v in &p.clips {
        if v.parent != parent.id
            || v.id == c.id
            || v.hidden
            || !v.active(now)
            || !v.applies(t)
            || v.slot.as_ref().is_some_and(|s| s.role == "shot")
        {
            continue;
        }
        let [l, u, r, b] = if v.captured() {
            let Some([x, y, d, e]) = footprint(v, t, w, h) else {
                continue;
            };
            [x as f32, y as f32, (x + d) as f32, (y + e) as f32]
        } else {
            let [x, y, d, e] = v.region(t);
            [
                x as f32 * w as f32,
                y as f32 * h as f32,
                (x + d) as f32 * w as f32,
                (y + e) as f32 * h as f32,
            ]
        };
        if l < roi[2] + 5. && r > roi[0] - 5. && u < roi[3] + 5. && b > roi[1] - 5. {
            exclude.push(stroke_guard(v, t, w, h, roi).unwrap_or_else(|| Obstacle {
                bounds: [l - 2., u - 2., r + 2., b + 2.],
                stride: 0,
                clearance: vec![],
            }));
        }
    }
    exclude
}
fn clear_weight(exclude: &[Obstacle], x: f32, y: f32) -> f32 {
    exclude.iter().fold(1f32, |d, c| {
        let [l, u, r, b] = c.bounds;
        if c.stride == 0 {
            return d.min(((l - x).max(x - r).max(u - y).max(y - b) / 3.).max(0.));
        }
        if x < l || y < u || x >= r || y >= b {
            return d;
        }
        let distance = c.clearance[(x - l) as usize + (y - u) as usize * c.stride];
        d.min((distance.saturating_sub(3) as f32) / 3.)
    })
}
pub(crate) fn erase(
    p: &Project,
    parent: &Clip,
    c: &Clip,
    t: i64,
    dst: &mut RgbaImage,
    media: &mut Media,
    mut film: Option<&mut crate::linear::Film>,
    source: &mut crate::linear::Sources,
) -> Result<()> {
    use crate::linear::local;
    let Some(src) = c.cue.as_ref().and_then(|q| q.source.as_ref()) else {
        return Ok(());
    };
    let Some(e) = evidence(src, c.local(t)) else {
        return Ok(());
    };
    let (w, h) = dst.dimensions();
    let Some((map, rw, rh, [x0, y0, bw, bh])) = tile(c, t, w, h) else {
        return Ok(());
    };
    let (bw, bh) = (bw as usize, bh as usize);
    let mut mask = vec![0f32; bw * bh];
    let mut true_alpha = mask.clone();
    let mut guess = vec![[0f32; 3]; bw * bh];
    let mut protect = vec![1f32; bw * bh];
    let xy = |i: usize| (x0 + (i % bw) as u32, y0 + (i / bw) as u32);
    for i in 0..bw * bh {
        let (x, y) = xy(i);
        let [a, b] = map.inv(x as f32, y as f32);
        let (u, v) = (a / rw + 0.5, b / rh + 0.5);
        let value = film
            .as_ref()
            .map_or_else(|| px(dst, x, y), |f| f.code(x, y));
        guess[i] = value;
        if !(0.0..1.).contains(&u) || !(0.0..1.).contains(&v) {
            continue;
        }
        let (fg, coverage) = ink(src, u, v, e);
        let alpha = coverage
            * (e.pose.alpha as f32)
            * exposure(if src.reverse { 1. - u } else { u }, e.pose.show, rw);
        let gate = gate(e, u, v);
        protect[i] = gate;
        if alpha < 0.02 || gate < 0.03 {
            continue;
        }
        let inverse = std::array::from_fn(|k| (value[k] - fg[k] * alpha) / (1. - alpha).max(0.13));
        if alpha < 0.68 && inverse.iter().all(|&s| (-22.0..=277.).contains(&s)) {
            guess[i] = inverse
        }
        mask[i] = gate;
        true_alpha[i] = alpha;
    }
    // Soft halo outside the print covers motion blur and encoder bleed.
    let rad = (2.45 * e.pose.scale).round().clamp(2., 5.) as usize;
    for n in 0..=rad {
        let prev = mask.clone();
        for i in bw..bw * (bh.saturating_sub(1)) {
            if i % bw == 0 || i % bw == bw - 1 {
                continue;
            }
            let k = prev[i - 1]
                .max(prev[i + 1])
                .max(prev[i - bw])
                .max(prev[i + bw])
                .max(prev[i - bw - 1])
                .max(prev[i - bw + 1])
                .max(prev[i + bw - 1])
                .max(prev[i + bw + 1]);
            mask[i] = prev[i]
                .max(if n == rad { k * 0.48 } else { k })
                .min(protect[i]);
        }
    }
    let roi = |u: f32, v: f32| {
        [
            x0 as f32 + u,
            y0 as f32 + v,
            (x0 as usize + bw) as f32 + u,
            (y0 as usize + bh) as f32 + v,
        ]
    };
    let busy = occupied(p, parent, c, t, t, w, h, roi(0., 0.));
    let open = |i: usize| {
        let (x, y) = xy(i);
        clear_weight(&busy, x as f32, y as f32) > 0.
    };
    let mut rim = Vec::new();
    for i in (0..mask.len()).step_by((mask.len() / 488).max(1)) {
        if mask[i] > 0. || protect[i] < 1. || !open(i) {
            continue;
        }
        let (x, y) = xy(i);
        rim.push((x as f32, y as f32, guess[i]))
    }
    let mut donors = Vec::with_capacity(2);
    let mut choices = src.plate.into_iter().flatten().collect::<Vec<_>>();
    // Donors refer to the original asset even after the parent is slipped
    // or trimmed past the clear exposure. Never reapply the patch clock.
    let now = parent.local(t);
    choices.sort_by_key(|n| n.abs_diff(now));
    let manual = crate::retouch::source_frame(parent, c, t);
    if let Some(f) = manual {
        choices.retain(|v| *v != f);
        choices.insert(0, f)
    }
    let asset = p.asset(&parent.asset)?;
    for f in choices {
        if f < 0 || f >= p.frames(asset) {
            continue;
        }
        let native = if film.is_some() {
            Some(source.reference(p, parent, f)?)
        } else {
            None
        };
        let plate = if let Some(bg) = &native {
            std::sync::Arc::new(crate::linear::proxy(bg.rgb()))
        } else {
            media.get(&parent.id, asset, f, p.rate(), w, h)?
        };
        if let Some((u, v, offset, err)) = register(&plate, &rim) {
            let distance = f.abs_diff(now) as f32;
            let exclude = occupied(p, parent, c, t, parent.timeline(f), w, h, roi(u, v));
            let clear = exclude.is_empty();
            donors.push((plate, u, v, offset, err, distance, exclude, native));
            if (clear && err < 2.) || manual == Some(f) {
                break;
            }
        }
    }
    donors.sort_by(|a, b| (a.4 + 0.016 * a.5.min(90.)).total_cmp(&(b.4 + 0.016 * b.5.min(90.))));
    let reference = donors.first();
    // Reconstruct a low-frequency guide only from real, visible pixels.
    // Inverse compositing can amplify codec ringing on moving edges. It
    // contributes texture below only when independently confirmed.
    let mut raw = vec![[0f32; 4]; mask.len()];
    for i in 0..mask.len() {
        if mask[i] == 0. && protect[i] > 0.8 && open(i) {
            raw[i] = [guess[i][0], guess[i][1], guess[i][2], 1.]
        }
    }
    if !raw.iter().any(|v| v[3] > 0.) && reference.is_none() {
        return Ok(());
    }
    pull(&mut raw, bw, bh);
    for i in 0..mask.len() {
        if mask[i] <= 0. {
            continue;
        }
        let (x, y) = xy(i);
        let mut fill = [raw[i][0], raw[i][1], raw[i][2]];
        if let Some((img, u, v, offset, err, _, avoid, native)) = reference {
            let shade = |img: &RgbaImage,
                         u: f32,
                         v: f32,
                         offset: Rgb,
                         high: Option<&crate::linear::Native>|
             -> Rgb {
                let (sx, sy) = (x as f32 + u, y as f32 + v);
                let rgb = if let (Some(f), Some(bg)) = (&film, high) {
                    let s = f.space.frame(bg).sample(sx, sy);
                    f.space.code(local::rgb(s))
                } else {
                    read(img, sx, sy)
                };
                std::array::from_fn(|j| rgb[j] + offset[j])
            };
            let value = shade(img, *u, *v, *offset, native.as_deref());
            // Colour thresholding a single donor leaves bright rings at
            // texture boundaries. Combine measurements on both sides of
            // the reveal. Allow real highlights through on agreement, but
            // use the collar model where a moving object crosses the hole.
            let mut trust = ((14. - *err) / 10.).clamp(0., 1.);
            let available = clear_weight(avoid, x as f32 + u, y as f32 + v);
            let mut target = value;
            if let Some((im, du, dv, bias, cost, _, reserved, other)) = donors.get(1) {
                let alt = shade(im, *du, *dv, *bias, other.as_deref());
                let agreement = 1. / (1. + (diff(value, alt) / 29.).powi(2));
                let confidence = clear_weight(reserved, x as f32 + du, y as f32 + dv);
                let credibility = confidence * agreement * ((15. - cost) / 7.).clamp(0., 1.);
                let fallback = confidence * (1. - available) * ((14. - cost) / 10.).clamp(0., 1.);
                trust = available * (trust + (1. - trust) * credibility) + fallback;
                target = apply(
                    value,
                    alt,
                    (fallback + 0.45 * available * credibility).min(trust) / trust.max(1e-6),
                );
            } else {
                trust *= available
            }
            let limit = 14. + trust.powi(5) * 520.;
            let delta = diff(fill, target) / limit;
            fill = apply(fill, target, trust / (1. + delta * delta).sqrt());
        }
        if true_alpha[i] > 0. && true_alpha[i] < 0.65 && guess[i] != px(dst, x, y) && open(i) {
            let k = ((13. - diff(fill, guess[i])) / 9.).clamp(0., 1.);
            fill = apply(fill, guess[i], k * k * (1. - true_alpha[i]) * 0.60)
        }
        let known = px(dst, x, y);
        let k = if diff(fill, known) > 16. {
            mask[i].mul_add(2.2, 0.).min(protect[i])
        } else {
            mask[i]
        };
        if let Some(f) = film.as_deref_mut() {
            f.tint(x, y, &mut dst[(x, y)], f.space.light(fill), k)
        } else {
            let v = apply(known, fill, k);
            dst[(x, y)].0[..3].copy_from_slice(&u8s(v))
        }
    }
    Ok(())
}
fn pull(a: &mut [[f32; 4]], w: usize, h: usize) {
    if w * h == 1 || w == 0 || h == 0 {
        return;
    }
    let (u, v) = (w.div_ceil(2), h.div_ceil(2));
    let mut low = vec![[0.; 4]; u * v];
    for i in 0..a.len() {
        let p = &mut low[i / w / 2 * u + i % w / 2];
        for j in 0..4 {
            p[j] += a[i][j] * 0.25
        }
    }
    pull(&mut low, u, v);
    for (i, d) in a.iter_mut().enumerate() {
        let (x, y) = (
            ((i % w) as f32 * 0.5 - 0.25).max(0.),
            ((i / w) as f32 * 0.5 - 0.25).max(0.),
        );
        let l = x as usize;
        let r = (l + 1).min(u - 1);
        let t = y as usize;
        let b = (t + 1).min(v - 1);
        let k = x.fract();
        let z = y.fract();
        for j in 0..3 {
            let at = |i: usize| low[i][j] / low[i][3].max(0.000001);
            let value = (1. - z) * ((1. - k) * at(t * u + l) + k * at(t * u + r))
                + z * ((1. - k) * at(b * u + l) + k * at(b * u + r));
            d[j] += value * (1. - d[3])
        }
        d[3] = 1.;
    }
}
fn vector(im: &mut RgbaImage, s: &Shape) {
    let (w, h) = im.dimensions();
    let fill = rgb(&s.fill);
    let stroke = rgb(&s.stroke);
    let (a, b) = (w as f64 * 0.5, h as f64 * 0.5);
    let rad = s.radius.min(a.min(b));
    for (i, j, p) in im.enumerate_pixels_mut() {
        let x = (i as f64 + 0.5 - w as f64 * 0.5).abs();
        let y = (j as f64 + 0.5 - h as f64 * 0.5).abs();
        let d = if s.kind == "ellipse" {
            let k = (x / a).hypot(y / b);
            k * (k - 1.) / (x / a / a).hypot(y / b / b).max(1e-6) - if k < 1e-6 { b } else { 0. }
        } else {
            let (x, y) = (x - a + rad, y - b + rad);
            x.max(0.).hypot(y.max(0.)) + x.max(y).min(0.) - rad
        };
        let alpha = (0.5 - d).clamp(0., 1.);
        let f = if s.border > 0. {
            (0.5 + d + s.border).clamp(0., 1.)
        } else {
            0.
        };
        *p = Rgba([0, 0, 0, (255. * alpha).round() as u8]);
        for k in 0..3 {
            p[k] = mix(fill[k] as f64, stroke[k] as f64, f) as u8
        }
    }
}
pub(crate) fn mark(
    c: &Clip,
    t: i64,
    dst: &mut RgbaImage,
    film: Option<&mut crate::linear::Film>,
) -> Result<()> {
    let q = c.cue.as_ref().unwrap();
    let s = c.slot.as_ref().unwrap();
    let d = s.dock;
    let z = d.map_or(1., |v| v.zoom);
    let (w, h) = d.map_or(dst.dimensions(), |v| (v.size[0], v.size[1]));
    let [x, y, b, r] = c.rect;
    let (iw, ih) = (b * w as f64, r * h as f64);

    let (mut im, zoom) = if let Some(v) = q.shape.as_ref().filter(|v| v.kind != "source") {
        let (rw, rh) = (iw * v.width, ih * v.height);
        let density = (4096. / rw.max(rh)).min(2.);
        let mut tile = RgbaImage::new(
            (rw * density).round().max(1.) as u32,
            (rh * density).round().max(1.) as u32,
        );
        let mut vector_shape = v.clone();
        vector_shape.radius *= density;
        vector_shape.border *= density;
        vector(&mut tile, &vector_shape);
        (tile, 1. / density)
    } else {
        let source = q.source.as_ref().context("缺少原图形")?;
        (
            RgbaImage::from_raw(source.w, source.h, source.image.pixels.clone())
                .context("无法读取原图形")?,
            iw / source.w as f64,
        )
    };
    if film.is_none() {
        animate_bitmap(&mut im, c, t, None, zoom);
    }
    let (si, co) = c.tilt.to_radians().sin_cos();
    let dx = c.val("x", t);
    let dy = c.val("y", t);
    let cx = ((x + b * 0.5) * w as f64 + co * dx - si * dy) * z + d.map_or(0., |v| v.x);
    let cy = ((y + r * 0.5) * h as f64 + si * dx + co * dy) * z + d.map_or(0., |v| v.y);
    let pose = Clip {
        kind: "cutout".into(),
        scale: c.val("scale", t) * zoom * z,
        angle: c.val("angle", t) + c.tilt,
        opacity: c.val("opacity", t) * c.fade(t),
        ..Default::default()
    };
    if let Some(f) = film {
        let motion = Motion::new(c, t, None, zoom, im.dimensions());
        // A measured sprite retains the source's encoding, while the
        // colour picker authors vector strokes at sRGB reference white.
        let space = if q.shape.as_ref().is_some_and(|v| v.kind != "source") {
            crate::linear::Space::new(crate::grade::Input::Srgb)
        } else {
            f.space
        };
        let read = |x, y| motion.ink(x, y, &im, space);
        crate::render::draw_sampled(
            dst,
            &im,
            &pose,
            t,
            cx,
            cy,
            false,
            Some(f),
            Some(crate::render::Sampler::Native(motion.extent(), &read)),
        )
    } else {
        crate::render::draw(dst, &im, &pose, t, cx, cy, false)
    }
    Ok(())
}
// Occlusion lives at the observed position, not in the replacement
// artwork. Only retain pixels touched by an occluder in the small tile.
pub(crate) struct Occlusion(Vec<(u32, u32, Rgba<u8>, f32, Option<crate::linear::local::Pixel>)>);
impl Occlusion {
    pub(crate) fn preserve(
        im: &RgbaImage,
        film: Option<&crate::linear::Film>,
        mask: impl Iterator<Item = (u32, u32, f32)>,
    ) -> Self {
        Self(
            mask.map(|(x, y, a)| (x, y, im[(x, y)], 1. - a, film.map(|f| f.at(x, y))))
                .collect(),
        )
    }

    pub(crate) fn capture(
        im: &RgbaImage,
        c: &Clip,
        t: i64,
        film: Option<&crate::linear::Film>,
    ) -> Option<Self> {
        let src = c.cue.as_ref()?.source.as_ref()?;
        let e = evidence(src, c.local(t))?;
        if e.protected.is_empty() {
            return None;
        }
        let (m, rw, rh, [x, y, w, h]) = tile(c, t, im.width(), im.height())?;
        let mut pixels = vec![];
        for j in y..y + h {
            for i in x..x + w {
                let [a, b] = m.inv(i as f32, j as f32);
                let (u, v) = (a / rw + 0.5, b / rh + 0.5);
                if !(0.0..=1.).contains(&u) || !(0.0..=1.).contains(&v) {
                    continue;
                }
                let k = gate(e, u, v);
                if k < 1. {
                    pixels.push((i, j, im[(i, j)], k, film.map(|f| f.at(i, j))))
                }
            }
        }
        Some(Self(pixels))
    }
    pub(crate) fn crop(&mut self, [x, y]: [u32; 2], (w, h): (u32, u32)) {
        self.0.retain_mut(|(i, j, ..)| {
            if *i < x || *j < y || *i >= x + w || *j >= y + h {
                return false;
            }
            *i -= x;
            *j -= y;
            true
        });
    }

    pub(crate) fn restore(self, im: &mut RgbaImage, mut film: Option<&mut crate::linear::Film>) {
        for (i, j, b, k, original) in self.0 {
            if let (Some(f), Some(src)) = (film.as_deref_mut(), original) {
                let out = f.at(i, j);
                if out != src {
                    let a = src[3] * (1. - k) + out[3] * k;
                    let p = std::array::from_fn(|ch| {
                        if ch == 3 {
                            a
                        } else {
                            (src[ch] * src[3] * (1. - k) + out[ch] * out[3] * k) / a.max(1e-10)
                        }
                    });
                    f.put(i, j, &mut im[(i, j)], if k == 0. { src } else { p });
                }
                continue;
            }
            let p = &mut im[(i, j)];
            for z in 0..4 {
                p[z] = (p[z] as f32 * k + b[z] as f32 * (1. - k)).round() as u8
            }
        }
    }
}
fn aperture(c: &Clip, t: i64) -> f64 {
    let Some(q) = c.cue.as_ref() else { return 0. };
    if q.shutter <= 0. || c.warp.is_none() {
        return q.shutter;
    }
    q.shutter
        * ((c.position(t + 1) - c.position(t - 1)) * 0.5)
            .abs()
            .min(6.)
}
pub(crate) fn effect_key(c: &Clip, t: i64) -> Option<String> {
    let q = c.cue.as_ref()?;
    let at = c.position(t);
    let a = q.sample(at);
    let shutter = aperture(c, t);
    let b = q.sample(at - shutter * 0.5);
    let d = q.sample(at + shutter * 0.5);
    let obs = q.source.as_ref().and_then(|s| evidence(s, c.local(t)));
    let lighting = obs.and_then(|o| o.lighting);
    let blur = shutter > 0. && b.error(d, (c.width * 0.5).max(40.)) > 0.5;
    if a.show >= 1. && lighting.is_none() && !blur {
        return None;
    }
    Some(format!(
        "{}:{:?}:{:?}:{:?}:{:?}:{}:{:?}:{:?}",
        c.id,
        q.reveal,
        a,
        if blur { Some((b, d)) } else { None },
        q.pivot,
        q.shutter,
        if blur {
            Some((c.base_val("scale", t), c.base_val("angle", t), c.tilt))
        } else {
            None
        },
        lighting
    ))
}
// Reuse the same shutter, wipe and glyph decisions on the legacy bitmap,
// native template inserts and typeset titles. A shutter sample is a lookup
// on the *foreground* alone. Never integrate the underlying clip twice.
pub(crate) struct Motion {
    size: (u32, u32),
    margin: u32,
    ops: Vec<[f32; 4]>,
    show: f64,
    reveal: Reveal,
    visible: Option<Vec<bool>>,
    lighting: Option<[f32; 4]>,
}
impl Motion {
    pub fn new(
        c: &Clip,
        t: i64,
        page: Option<&crate::compose::Page>,
        units_per_pixel: f64,
        (w, h): (u32, u32),
    ) -> Self {
        let mut plan = Self {
            size: (w, h),
            margin: 0,
            ops: vec![],
            show: 1.,
            reveal: Reveal::Wipe,
            visible: None,
            lighting: None,
        };
        let Some(q) = &c.cue else { return plan };
        let at = c.position(t);
        let a = q.sample(at);
        plan.show = a.show;
        plan.reveal = q.reveal;
        plan.lighting = q
            .source
            .as_ref()
            .and_then(|s| evidence(s, c.local(t)))
            .and_then(|o| o.lighting);
        let mut masks = vec![];
        if let Some(p) = page.filter(|_| {
            a.show < 1. && matches!(q.reveal, Reveal::Letters | Reveal::Words | Reveal::Lines)
        }) {
            use unicode_segmentation::UnicodeSegmentation;
            let mut ends = Vec::new();
            let mut pos = 0;
            if q.reveal == Reveal::Words {
                for v in c.text.split_word_bounds() {
                    pos += v.encode_utf16().count() as u32;
                    if !v.trim().is_empty() {
                        ends.push(pos)
                    }
                }
            } else {
                for k in &p.clusters {
                    if k.start == k.end {
                        continue;
                    }
                    if q.reveal == Reveal::Lines && k.line < ends.len() {
                        ends[k.line] = k.end
                    } else if !crate::compose::slice(&c.text, k.start..k.end)
                        .trim()
                        .is_empty()
                    {
                        ends.push(k.end)
                    }
                }
            }
            let n = (a.show * ends.len() as f64 + 1e-6).floor() as usize;
            let limit = if n == 0 { 0 } else { ends[n - 1] };
            for cell in &p.clusters {
                if cell.end > limit {
                    continue;
                }
                let left = if cell.left < 12. { 0. } else { cell.left };
                let right = if w as f32 - cell.right < 12. {
                    w as f32
                } else {
                    cell.right
                };
                masks.push((left, right, cell.top - 2., cell.bottom + 2.));
            }
        }

        if a.show < 1. && page.is_some() && !matches!(q.reveal, Reveal::Wipe | Reveal::Reverse) {
            let mut visible = vec![];
            if !masks.is_empty() {
                visible = vec![false; (w * h) as usize];
                for (l, r, top, bot) in masks {
                    let x0 = (l.round() as usize).min(w as usize);
                    let x1 = (r.round() as usize).min(w as usize);
                    for j in (top as usize)..(bot.ceil() as usize).min(h as usize) {
                        visible[j * w as usize + x0..j * w as usize + x1].fill(true)
                    }
                }
            }

            plan.visible = Some(visible)
        }
        let shutter = aperture(c, t);
        if shutter <= 0. {
            return plan;
        }
        let mut b = q.sample(at - shutter * 0.5);
        let d = q.sample(at + shutter * 0.5);
        b.show = d.show;
        b.alpha = d.alpha;
        // Measurements live in the parent frame, while replacement art may
        // be decoded at another density or rendered as a supersampled vector.
        let unit = (units_per_pixel * c.base_val("scale", t)).max(1e-4);
        let turn = c.base_val("angle", t) - if page.is_some() { c.tilt } else { 0. };
        let radius = (w as f64).hypot(h as f64) * 0.5;
        let speed = b.error(d, radius * unit) / (unit * a.scale);
        if speed < 0.5 {
            return plan;
        }
        // Integrate the inverse exposure transform in a small premultiplied
        // texture. The background is sampled only once by the usual compositor.
        let margin = (speed * 0.65).ceil().min(48.) as u32 + 1;
        if (w + 2 * margin) as u64 * (h + 2 * margin) as u64 > 10000000 {
            return plan;
        }

        let samples = (speed.ceil() as usize + 1).clamp(3, 13);
        plan.margin = margin;
        plan.ops = (0..samples)
            .map(|i| {
                let b = q.sample(at + shutter * ((i as f64 + 0.5) / samples as f64 - 0.5));
                let (s, k) = (a.angle - b.angle).to_radians().sin_cos();
                let (sb, cb) = (b.angle + turn).to_radians().sin_cos();
                let (x, y) = (a.x - b.x, a.y - b.y);
                [
                    (k * a.scale / b.scale) as f32,
                    (s * a.scale / b.scale) as f32,
                    ((cb * x + sb * y) / (unit * b.scale)) as f32,
                    ((cb * y - sb * x) / (unit * b.scale)) as f32,
                ]
            })
            .collect::<Vec<_>>();

        plan
    }
    pub fn extent(&self) -> (u32, u32) {
        (self.size.0 + 2 * self.margin, self.size.1 + 2 * self.margin)
    }
    #[inline]
    fn gate(&self, x: u32, y: u32) -> f32 {
        if self.show >= 1. {
            return 1.;
        }
        if let Some(m) = &self.visible {
            return m
                .get((y * self.size.0 + x) as usize)
                .copied()
                .unwrap_or(false) as u8 as f32;
        }
        let w = self.size.0 as f32;
        let u = (x as f32 + 0.5) / w;
        exposure(
            if self.reveal == Reveal::Reverse {
                1. - u
            } else {
                u
            },
            self.show,
            w,
        )
    }
    #[inline]
    fn apply_ink(&self, im: &RgbaImage, space: crate::linear::Space, x: u32, y: u32) -> [f32; 4] {
        let p = im[(x, y)];
        let a = p[3] as f32 / 255. * self.gate(x, y);
        if a <= 0. {
            return [0.; 4];
        }
        let code = std::array::from_fn(|k| {
            self.lighting
                .map_or(p[k] as f32, |l| p[k] as f32 * l[0] + l[1 + k])
        });
        crate::linear::local::rgba(space.light(code), a)
    }
    #[inline]
    fn integrate(&self, x: f32, y: f32, read: impl Fn(f32, f32) -> [f32; 4]) -> [f32; 4] {
        if self.ops.is_empty() {
            return read(x, y);
        }
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        let (cx, cy) = ((w - 1.) * 0.5, (h - 1.) * 0.5);
        let (dx, dy) = (x - cx - self.margin as f32, y - cy - self.margin as f32);
        let mut acc = [0.; 4];
        for &[k, s, a, b] in &self.ops {
            let u = k * dx - s * dy + a + cx;
            let v = s * dx + k * dy + b + cy;
            if u <= -1. || v <= -1. || u >= w || v >= h {
                continue;
            }
            let p = read(u.clamp(0., w - 1.), v.clamp(0., h - 1.));
            let a = p[3] * (1. + u).min(w - u).min(1.) * (1. + v).min(h - v).min(1.);
            for i in 0..3 {
                acc[i] += a * p[i]
            }
            acc[3] += a;
        }
        if acc[3] <= 0. {
            return [0.; 4];
        }
        [
            acc[0] / acc[3],
            acc[1] / acc[3],
            acc[2] / acc[3],
            acc[3] / self.ops.len() as f32,
        ]
    }
    pub fn insert(
        &self,
        x: f32,
        y: f32,
        space: crate::linear::Space,
        read: impl Fn(f32, f32) -> [f32; 4],
    ) -> [f32; 4] {
        self.integrate(x, y, |u, v| {
            let mut p = read(u, v);
            if self.show < 1. {
                let width = self.size.0 as f32;
                let f = (u + 0.5) / width;
                p[3] *= exposure(
                    if self.reveal == Reveal::Reverse {
                        1. - f
                    } else {
                        f
                    },
                    self.show,
                    width,
                );
            }
            if let Some(l) = self.lighting
                && p[3] > 0.
            {
                let code = space.code(crate::linear::local::rgb(p));
                p[..3].copy_from_slice(
                    &space.light(std::array::from_fn(|k| code[k] * l[0] + l[1 + k])),
                );
            }
            p
        })
    }
    fn ink(&self, x: f32, y: f32, im: &RgbaImage, space: crate::linear::Space) -> [f32; 4] {
        self.integrate(x, y, |u, v| {
            crate::linear::local::sample(self.size, u, v, |i, j| self.apply_ink(im, space, i, j))
        })
    }
    pub fn title(&self, im: &RgbaImage) -> crate::linear::Native {
        use crate::linear::{Native, Space, Wide};
        let space = Space::new(crate::grade::Input::Srgb);
        let (w, h) = self.extent();
        let mut out = Wide::new(w, h);
        out.as_mut()
            .par_chunks_mut(4 * w as usize)
            .enumerate()
            .for_each(|(y, row)| {
                for (x, p) in row.chunks_exact_mut(4).enumerate() {
                    let s = self.ink(x as f32, y as f32, im, space);
                    if s[3] > 0. {
                        let c = space.code(crate::linear::local::rgb(s));
                        p[..3].copy_from_slice(&c.map(|v| (v * 257.).round() as u16));
                        p[3] = (s[3] * 65535.).round() as u16;
                    }
                }
            });
        Native::Rgb(out)
    }
}

pub(crate) fn animate_bitmap(
    im: &mut RgbaImage,
    c: &Clip,
    t: i64,
    page: Option<&crate::compose::Page>,
    units_per_pixel: f64,
) {
    let plan = Motion::new(c, t, page, units_per_pixel, im.dimensions());
    let (w, h) = plan.size;
    if let Some(light) = plan.lighting {
        for p in im.pixels_mut().filter(|p| p[3] != 0) {
            for j in 0..3 {
                p[j] = (p[j] as f32 * light[0] + light[j + 1]).round() as u8;
            }
        }
    }
    if plan.show < 1. {
        for (x, y, p) in im.enumerate_pixels_mut() {
            p[3] = (plan.gate(x, y) * p[3] as f32).round() as u8
        }
    }
    let samples = plan.ops.len();
    if samples == 0 {
        return;
    }
    let margin = plan.margin;
    let ops = plan.ops;
    let mut dst = RgbaImage::new(w + 2 * margin, h + 2 * margin);
    let cx = (w as f32 - 1.) * 0.5;
    let cy = (h as f32 - 1.) * 0.5;
    let stride = dst.width() as usize * 4;
    dst.as_mut()
        .par_chunks_mut(stride)
        .enumerate()
        .with_min_len(24)
        .for_each(|(y, line)| {
            for (x, px) in line.chunks_exact_mut(4).enumerate() {
                let dx = x as f32 - cx - margin as f32;
                let dy = y as f32 - cy - margin as f32;
                let mut acc = [0f32; 4];
                for &[k, s, a, b] in &ops {
                    let u = k * dx - s * dy + a + cx;
                    let v = s * dx + k * dy + b + cy;
                    if u <= -1. || v <= -1. || u >= w as f32 || v >= h as f32 {
                        continue;
                    }
                    let (i, j) = (u.floor() as i32, v.floor() as i32);
                    let (f, g) = (u - i as f32, v - j as f32);
                    for (l, t, z) in [
                        (i, j, (1. - f) * (1. - g)),
                        (i + 1, j, f * (1. - g)),
                        (i, j + 1, (1. - f) * g),
                        (i + 1, j + 1, f * g),
                    ] {
                        if l as u32 >= w || t as u32 >= h {
                            continue;
                        }
                        let p = im[(l as u32, t as u32)];
                        let w = z * p[3] as f32;
                        for b in 0..3 {
                            acc[b] += p[b] as f32 * w
                        }
                        acc[3] += w
                    }
                }
                if acc[3] > 0. {
                    for j in 0..3 {
                        px[j] = (acc[j] / acc[3]).round() as u8
                    }
                    px[3] = (acc[3] / samples as f32).round() as u8
                }
            }
        });
    *im = dst;
}
