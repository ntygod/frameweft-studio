//! Interactive, training-free rotoscoping. All estimates are on one source
//! lattice per interval. Re-sampling, transforms and grade remain downstream.
use crate::{
    matte_track::{Sample, build},
    media::{Media, fit},
    model::*,
    motion::{Rig, Shape, report},
    reacquire::{self, Pattern, Search},
    soft,
};
use anyhow::{Context, Result, ensure};
use image::{RgbaImage, imageops};
use rayon::prelude::*;
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::Arc, time::Instant};
#[path = "roto_energy.rs"]
mod energy;
#[path = "roto_ink.rs"]
mod ink;
#[path = "roto_patches.rs"]
mod patches;
use energy::{Local, Palette};
pub use ink::surface;

type Point = [f32; 3];
type Box4 = [usize; 4];

fn bbox(m: &[u8], w: usize) -> Option<Box4> {
    let mut r = [w, m.len() / w, 0, 0];
    for (y, line) in m.chunks_exact(w).enumerate() {
        if let Some(l) = line.iter().position(|v| *v >= 128) {
            r[0] = r[0].min(l);
            r[1] = r[1].min(y);
            r[2] = r[2].max(line.iter().rposition(|v| *v >= 128).unwrap() + 1);
            r[3] = y + 1;
        }
    }
    (r[2] > r[0] + 1 && r[3] > r[1] + 1).then_some(r)
}
fn pad([l, t, r, b]: Box4, d: usize, [w, h]: [u32; 2]) -> Box4 {
    [
        l.saturating_sub(d),
        t.saturating_sub(d),
        (r + d).min(w as usize),
        (b + d).min(h as usize),
    ]
}
fn lattice(src: &RgbaImage, d: usize) -> [u32; 2] {
    [
        src.width().div_ceil(d as u32),
        src.height().div_ceil(d as u32),
    ]
}
fn crop(src: &RgbaImage, [x, y, r, b]: Box4, grid: [u32; 2]) -> RgbaImage {
    let (w, h) = ((r - x) as u32, (b - y) as u32);
    if grid == [src.width(), src.height()] {
        return imageops::crop_imm(src, x as u32, y as u32, w, h).to_image();
    }
    let steps = [
        src.width() as f32 / grid[0] as f32,
        src.height() as f32 / grid[1] as f32,
    ];
    let mut out = RgbaImage::new(w, h);
    out.as_mut()
        .par_chunks_mut(w as usize * 4)
        .enumerate()
        .with_min_len(24)
        .for_each(|(j, row)| {
            let v = ((y + j) as f32 + 0.5) * steps[1] - 0.5;
            let top = v as u32;
            let dy = v.fract();
            let (hi, lo) = (
                (top * src.width()) as usize * 4,
                ((top + 1).min(src.height() - 1) * src.width()) as usize * 4,
            );
            let data = src.as_raw();
            for (i, c) in row.chunks_exact_mut(4).enumerate() {
                let u = ((x + i) as f32 + 0.5) * steps[0] - 0.5;
                let (l, r, dx) = (
                    u as usize * 4,
                    (u as usize + 1).min(src.width() as usize - 1) * 4,
                    u.fract(),
                );
                for k in 0..3 {
                    let a = data[hi + l + k] as f32 * (1. - dx) + data[hi + r + k] as f32 * dx;
                    let b = data[lo + l + k] as f32 * (1. - dx) + data[lo + r + k] as f32 * dx;
                    c[k] = (a + (b - a) * dy + 0.5) as u8
                }
                c[3] = 255;
            }
        });
    out
}
fn encode(mask: &[u8], w: usize, [l, t, r, b]: Box4) -> Result<Matte> {
    let mut runs = Vec::new();
    for y in t..b {
        let mut x = l;
        while x < r {
            if mask[y * w + x] < 128 {
                x += 1;
                continue;
            }
            let a = x;
            while x < r && mask[y * w + x] >= 128 {
                x += 1
            }
            runs.push([(y - t) as u32, (a - l) as u32, (x - l) as u32])
        }
    }
    let m = Matte {
        w: (r - l) as u32,
        h: (b - t) as u32,
        runs,
    };
    ensure!(m.valid(), "请贴近主体边缘框选，并排除背景碎片");
    Ok(m)
}
// Fit a low-order displacement to the frame around the subject.
// Forward/backward confidence and robust residuals keep foreground
// points out of the camera estimate. When the two motions cannot be
// distinguished, return no cue rather than erasing a stationary subject.
fn relative(im: &RgbaImage, other: &RgbaImage, seed: &[u8]) -> Vec<f32> {
    let flow = crate::inbetween::Motion::new(im, other);
    let w = im.width() as usize;
    let n = seed.len();
    let mut evidence = vec![0f32; n];
    if flow.cut {
        return evidence;
    }
    let xyz = |i: usize| {
        [
            (i % w) as f32 / w as f32 - 0.5,
            (i / w) as f32 / im.height() as f32 - 0.5,
            1.,
        ]
    };
    let vector = |i: usize| flow.motion((i % w) as f32, (i / w) as f32, false);
    let mut rows = vec![];
    for i in (0..n).step_by(19) {
        let q = vector(i);
        if seed[i] == 2 && q.confidence > 0.30 {
            rows.push((xyz(i), q))
        }
    }
    if rows.len() < 24 {
        return evidence;
    }
    let mut coeff = [[0f32; 3]; 2];
    let diff = |p: [f32; 3], q: crate::inbetween::Vector, coeff: &[[f32; 3]; 2]| {
        let axis = |[x, y, v]: [f32; 3]| x * p[0] + y * p[1] + v;
        (q.x - axis(coeff[0])).powi(2) + (q.y - axis(coeff[1])).powi(2)
    };
    for iter in 0..4 {
        let mut a = [[0f32; 9]; 8];
        for &(p, q) in &rows {
            let wt = q.confidence / (1. + diff(p, q, &coeff) / if iter == 0 { 900. } else { 3. });
            for axis in 0..2 {
                for i in 0..3 {
                    let row = &mut a[axis * 3 + i];
                    for j in 0..3 {
                        row[axis * 3 + j] += p[j] * p[i] * wt
                    }
                    row[8] += [q.x, q.y][axis] * p[i] * wt;
                }
            }
        }
        for (i, v) in a.iter_mut().enumerate() {
            v[i] += 0.08
        }
        let Some(v) = crate::homography::solve(a) else {
            return evidence;
        };
        for k in 0..2 {
            coeff[k].copy_from_slice(&v[3 * k..3 * k + 3])
        }
    }
    let mut noise: Vec<_> = rows.iter().map(|&(p, q)| diff(p, q, &coeff)).collect();
    let mid = noise.len() * 7 / 10;
    let floor = (noise
        .select_nth_unstable_by(mid, |a, b| a.total_cmp(b))
        .1
        .to_owned()
        * 2.5
        + 1.6)
        .max(2.);
    let mut possible = 0;
    let mut active = 0;
    for i in (0..n).step_by(19) {
        let q = vector(i);
        if seed[i] != 2 && q.confidence > 0.32 {
            possible += 1;
            if diff(xyz(i), q, &coeff) > floor * 3.5 {
                active += 1
            }
        }
    }
    if active < 8 || active * 16 < possible {
        return evidence;
    }
    let influence = (active as f32 / (possible as f32 * 0.30)).min(1.);
    evidence
        .par_iter_mut()
        .enumerate()
        .with_min_len(4096)
        .for_each(|(i, z)| {
            if seed[i] != 3 {
                return;
            }
            let q = vector(i);
            let d = diff(xyz(i), q, &coeff);
            *z = influence * q.confidence * ((d - floor * 1.7) / (d + 1.7 * floor));
        });
    evidence
}
struct SourcePair {
    origin: crate::dependency::Source,
    f: i64,
    near: i64,
    im: Arc<RgbaImage>,
    other: Option<Arc<RgbaImage>>,
}
fn frames(
    p: &Project,
    c: &Clip,
    t: i64,
    m: &mut Media,
    pair: bool,
) -> Result<(Arc<RgbaImage>, Option<Arc<RgbaImage>>)> {
    use std::sync::Mutex;
    static LAST: Mutex<Option<SourcePair>> = Mutex::new(None);
    let origin = crate::dependency::Source::of(p, c)?;
    let asset = p.asset(&c.asset)?;
    let (w, h) = fit(p, asset);
    let (l, r) = c.bounds();
    let f = c.local(t);
    let lag = (p.rate().frames(1) / 6).clamp(3, 9);
    let near = if !pair || asset.kind == "image" {
        f
    } else if f + lag < r {
        f + lag
    } else if f - lag >= l {
        f - lag
    } else {
        f
    };
    if let Some(pair) = LAST.lock().unwrap().as_ref().filter(|s| {
        s.origin == origin && s.f == f && (!pair || s.near == near) && s.im.dimensions() == (w, h)
    }) {
        return Ok((pair.im.clone(), pair.other.clone()));
    }
    let (im, other) = if near < f {
        let other = m.measured(asset, near, p.rate(), w, h, false).ok();
        (m.measured(asset, f, p.rate(), w, h, false)?, other)
    } else {
        let im = m.measured(asset, f, p.rate(), w, h, false)?;
        let other = if near > f {
            m.measured(asset, near, p.rate(), w, h, false).ok()
        } else {
            None
        };
        (im, other)
    };
    if w * h <= 10000000 {
        *LAST.lock().unwrap() = Some(SourcePair {
            origin,
            f,
            near,
            im: im.clone(),
            other: other.clone(),
        })
    }
    Ok((im, other))
}
pub fn segment(p: &Project, id: &str, t: i64, v: &Value) -> Result<Value> {
    let c = p.clip(id)?;
    ensure!(
        matches!(c.kind.as_str(), "video" | "image" | "cutout") && c.active(t),
        "请选择播放头处的视频或图像"
    );
    let points: Vec<Point> = serde_json::from_value(v.clone())?;
    let (src, other) = frames(p, c, t, &mut Media::default(), true)?;
    prompt(&src, other.as_deref(), &points)
}
fn prompt(src: &RgbaImage, other: Option<&RgbaImage>, points: &[Point]) -> Result<Value> {
    ensure!(
        (1..=512).contains(&points.len())
            && points.iter().all(|&[x, y, k]| (0.0..=1.).contains(&x)
                && (0.0..=1.).contains(&y)
                && matches!(k, 0. | 1. | 2. | 3.)),
        "请在画面内点选或框选"
    );
    let corner = |q| points.iter().find(|p| p[2] == q);
    let click = corner(2.).is_none();
    let mut bounds = if let (Some(a), Some(b)) = (corner(2.), corner(3.)) {
        [a[0], a[1], b[0], b[1]]
    } else {
        let &[x, y, _] = corner(1.).context("请先框选或点击要保留的部分")?;
        let r = src.width().min(src.height()) as f32 * 0.49;
        let dx = r / src.width() as f32;
        let dy = r / src.height() as f32;
        [
            (x - dx).max(0.),
            (y - dy).max(0.),
            (x + dx).min(1.),
            (y + dy).min(1.),
        ]
    };
    for &[x, y, s] in points {
        if s == 1. {
            bounds[0] = bounds[0].min((x - 0.01).max(0.));
            bounds[1] = bounds[1].min((y - 0.01).max(0.));
            bounds[2] = bounds[2].max((x + 0.01).min(1.));
            bounds[3] = bounds[3].max((y + 0.01).min(1.));
        }
    }
    let dx = (bounds[2] - bounds[0]) * src.width() as f32;
    let dy = (bounds[3] - bounds[1]) * src.height() as f32;
    ensure!(dx >= 4. && dy >= 4., "请框出完整主体");
    let grid = lattice(src, (dx.max(dy) / 720.).ceil() as usize);
    let [gw, gh] = grid.map(|v| v as f32);
    let [l, t, r, b] = [
        bounds[0] * gw,
        bounds[1] * gh,
        bounds[2] * gw,
        bounds[3] * gh,
    ];
    let area = pad(
        [l as usize, t as usize, r.ceil() as usize, b.ceil() as usize],
        (((r - l).min(b - t) * 0.29) as usize).clamp(14, 105),
        grid,
    );
    let [x0, y0, x1, y1] = area;
    let im = crop(src, area, grid);
    let w = x1 - x0;
    let h = y1 - y0;
    let mut seed = vec![2u8; w * h];
    let mut prior = vec![0f32; w * h];
    let mut paint = Vec::new();
    let [cx, cy] = [(l + r) * 0.5, (t + b) * 0.5];
    for y in 0..h {
        let v = (y0 + y) as f32 + 0.5;
        let a = (v - cy) * 2. / (b - t);
        for x in 0..w {
            let i = y * w + x;
            let u = (x0 + x) as f32 + 0.5;
            let z = (u - cx) * 2. / (r - l);
            if u >= l && v >= t && u < r && v < b {
                seed[i] = 3;
                let d = a * a + z * z;
                prior[i] = if click {
                    0.63 - 1.55 * d.min(1.4)
                } else {
                    0.59 - 0.78 * d.min(1.65)
                }
            }
        }
    }
    let size = (((r - l).min(b - t) * 0.025).round() as i32).clamp(1, 7);
    for &[x, y, k] in points {
        if k > 1. {
            continue;
        }
        let x = (x * gw) as i32 - x0 as i32;
        let y = (y * gh) as i32 - y0 as i32;
        for yy in (y - size).max(0)..=(y + size).min(h as i32 - 1) {
            for xx in (x - size).max(0)..=(x + size).min(w as i32 - 1) {
                if (xx - x).pow(2) + (yy - y).pow(2) <= size * size {
                    seed[yy as usize * w + xx as usize] = k as u8;
                }
            }
        }
    }
    let relative = other
        .map(|img| relative(&im, &crop(img, area, grid), &seed))
        .unwrap_or_else(|| vec![0.; w * h]);
    let mut mask = energy::initial(&im, &seed, &prior, &relative, click);
    if click {
        keep_marked(&mut mask, w, &seed)
    }
    let mass = mask.iter().filter(|v| **v > 127).count();
    ensure!(mass >= 14, "请沿边缘拖框，再点主体内部");
    let tight = bbox(&mask, w).context("没有找到轮廓，请重新框选")?;
    let [x, y, right, bottom] = pad(tight, 20, [w as u32, h as u32]);
    for yy in y..bottom {
        let mut u = x;
        while u < right {
            let s = seed[yy * w + u];
            if s > 1 {
                u += 1;
                continue;
            }
            let a = u;
            while u < right && seed[yy * w + u] == s {
                u += 1
            }
            paint.push([(yy - y) as u32, (a - x) as u32, (u - x) as u32, s as u32])
        }
    }
    let matte = encode(&mask, w, [x, y, right, bottom])?;
    let rect = [
        (x + x0) as f64 / grid[0] as f64,
        (y + y0) as f64 / grid[1] as f64,
        matte.w as f64 / grid[0] as f64,
        matte.h as f64 / grid[1] as f64,
    ];
    let frac = mass as f32 / ((r - l) * (b - t));
    let score = if frac < 0.055 || frac > 0.945 || click {
        0.58
    } else {
        0.78
    };
    Ok(
        json!([{"rect":rect,"matte":matte,"paint":paint,"score":score,"area":mass as f32/(gw*gh),"engine":"adaptive"}]),
    )
}
fn keep_marked(mask: &mut [u8], w: usize, seed: &[u8]) {
    let mut stack = Vec::new();
    for (i, s) in seed.iter().enumerate() {
        if *s == 1 && mask[i] > 0 {
            mask[i] = 1;
            stack.push(i)
        }
    }
    while let Some(i) = stack.pop() {
        for r in [i.wrapping_sub(w), i, i + w] {
            for j in [r.wrapping_sub(1), r, r.wrapping_add(1)] {
                if j < mask.len() && (i % w).abs_diff(j % w) <= 1 && mask[j] == 255 {
                    mask[j] = 1;
                    stack.push(j)
                }
            }
        }
    }
    for v in mask {
        *v = if *v == 1 { 255 } else { 0 }
    }
}

// Only a compact matte and a short run of source images are kept. RGB
// never propagates. Every output pixel is sampled at its own source time.
fn anchor(s: &Shape, grid: [u32; 2]) -> Sample {
    let [w, h] = grid;
    let l = (s.rect[0] * w as f64).round() as u32;
    let t = (s.rect[1] * h as f64).round() as u32;
    let r = ((s.rect[0] + s.rect[2]) * w as f64).round() as u32;
    let b = ((s.rect[1] + s.rect[3]) * h as f64).round() as u32;
    let width = (r - l).max(1);
    let height = (b - t).max(1);
    let image = s.matte.raster(width, height);
    // Painted references use a roomy canvas. Do not grow the tracking
    // window and lower its resolution at every round-trip to the brush.
    let [a, b0, c, d] =
        bbox(image.as_raw(), width as usize).unwrap_or([0, 0, width as usize, height as usize]);
    let data = if c - a == width as usize && d - b0 == height as usize {
        image.into_raw()
    } else {
        image::imageops::crop_imm(&image, a as u32, b0 as u32, (c - a) as u32, (d - b0) as u32)
            .to_image()
            .into_raw()
    };
    let marks = crate::brush::Brush::new(s, grid, [0, 0]).marks(grid, [0, 0]);
    Sample {
        grid,
        f: s.f,
        key: s.id,
        distance: 0,
        region: [
            l as usize + a,
            t as usize + b0,
            l as usize + c,
            t as usize + d,
        ],
        data,
        info: [1.; 3],
        score: 1.,
        scale: 1.,
        paired: false,
        marks,
    }
}
fn patch(s: &Sample, [x, y, r, b]: Box4) -> Vec<u8> {
    let mut mask = vec![0; (r - x) * (b - y)];
    let [l, t, right, bottom] = s.region;
    let lo = x.max(l);
    let hi = r.min(right);
    if lo < hi {
        for v in y.max(t)..b.min(bottom) {
            let a = (v - y) * (r - x) + lo - x;
            let k = (v - t) * (right - l) + lo - l;
            mask[a..a + hi - lo].copy_from_slice(&s.data[k..k + hi - lo]);
        }
    }
    mask
}
fn size(m: &[u8]) -> usize {
    m.iter().filter(|v| **v >= 128).count()
}
struct Target {
    appearance: energy::Identity,
    features: patches::Landmarks,
    extent: [f32; 4],
}
fn reference(a: &Sample, im: &RgbaImage) -> Target {
    let region = pad(a.region, 30, a.grid);
    let m = patch(a, region);
    let img = crop(im, region, a.grid);
    let [l, t, r, b] = bbox(&m, img.width() as usize).unwrap_or([0, 0, 1, 1]);
    let [w, h] = [img.width() as f32, img.height() as f32];
    Target {
        features: patches::Landmarks::new(&img, &m, [region[0], region[1]]),
        appearance: energy::Identity::new(&img, &m),
        extent: [
            l as f32 / w,
            t as f32 / h,
            (r - l) as f32 / w,
            (b - t) as f32 / h,
        ],
    }
}
fn remap_marks(p: &Sample, flow: &crate::inbetween::Motion, area: Box4) -> Vec<crate::brush::Mark> {
    let [w, h] = p.grid.map(|v| v as f32);
    p.marks
        .iter()
        .filter_map(|m| {
            let [x, y] = m.origin;
            let q = flow.motion(x * w - area[0] as f32, y * h - area[1] as f32, false);
            let (dx, dy) = (q.x / w, q.y / h);
            let weight = m.weight * (0.60 + 0.36 * q.confidence);
            if weight < 0.23 || !(0.0..=1.).contains(&(x + dx)) || !(0.0..=1.).contains(&(y + dy)) {
                return None;
            }
            let [l, t, r, b] = m.bounds;
            Some(crate::brush::Mark {
                weight,
                origin: [x + dx, y + dy],
                bounds: [l + dx, t + dy, r + dx, b + dy],
                ..*m
            })
        })
        .collect()
}

// Measure flow both ways inside a moving window. A backwards sample carries
// shape only in proportion to its photometric and cycle consistency. An
// occlusion or newly revealed part instead gets mostly appearance evidence.
// An independent, longer baseline. Match at half resolution and reject
// weak or occluded evidence. Sampling the *original* seed periodically
// resists ratcheting outwards; the recent reference handles large moves.
fn center(s: &Sample) -> [i32; 2] {
    let [x, y, r, _] = s.region;
    let mut sum = [0u64; 3];
    for (i, v) in s.data.iter().enumerate().step_by(7) {
        if *v > 127 {
            sum[0] += (i % (r - x)) as u64;
            sum[1] += (i / (r - x)) as u64;
            sum[2] += 1;
        }
    }
    [
        x as i32 + (sum[0] / sum[2].max(1)) as i32,
        y as i32 + (sum[1] / sum[2].max(1)) as i32,
    ]
}
fn verify(
    other: &Sample,
    image: &RgbaImage,
    here: &RgbaImage,
    area: Box4,
    prev: &Sample,
) -> Option<Vec<f32>> {
    let [x, y, r, b] = area;
    let w = r - x;
    let h = b - y;
    if w.min(h) < 32 {
        return None;
    }
    // Remove object translation before matching an older reference. The
    // supporting patches around a hand or wing may be several ROIs away.
    let [ox, oy] = center(other);
    let [px, py] = center(prev);
    let l = (x as i32 + ox - px).clamp(0, other.grid[0] as i32 - w as i32) as usize;
    let t = (y as i32 + oy - py).clamp(0, other.grid[1] as i32 - h as i32) as usize;
    let (a, z) = rayon::join(
        || crop(image, [l, t, l + w, t + h], other.grid),
        || half(here),
    );
    let flow = crate::inbetween::Motion::new(&half(&a), &z);
    if flow.cut {
        return None;
    }
    let mut out = vec![0.; w * h];
    out.par_chunks_mut(w)
        .enumerate()
        .with_min_len(24)
        .for_each(|(j, row)| {
            for (i, v) in row.iter_mut().enumerate() {
                let q = flow.motion(i as f32 / 2., j as f32 / 2., true);
                if q.confidence < 0.18 {
                    continue;
                }
                let u = (i as f32 + 2. * q.x).round() as isize;
                let v0 = (j as f32 + 2. * q.y).round() as isize;
                if u as usize >= w || v0 as usize >= h {
                    continue;
                }
                let c = here[(i as u32, j as u32)].0;
                let d = a[(u as u32, v0 as u32)].0;
                let err = (0..3)
                    .map(|k| (c[k] as f32 - d[k] as f32).powi(2))
                    .sum::<f32>();
                let s = other.at(l + u as usize, t + v0 as usize);
                *v = (s as f32 / 127.5 - 1.) * q.confidence / (1. + err / 610.);
            }
        });
    Some(out)
}
fn half(im: &RgbaImage) -> RgbaImage {
    RgbaImage::from_fn(im.width() / 2, im.height() / 2, |x, y| {
        let i = ((y * 2 * im.width() + 2 * x) * 4) as usize;
        let j = i + 4 * im.width() as usize;
        let v = im.as_raw();
        image::Rgba(std::array::from_fn(|k| {
            ((v[i + k] as u16 + v[i + 4 + k] as u16 + v[j + k] as u16 + v[j + 4 + k] as u16 + 2)
                / 4) as u8
        }))
    })
}
enum Step {
    Visible(Sample, [f32; 2]),
    Gap,
    Cut,
}
fn advance(
    prev: &Sample,
    guide: Option<(&Sample, &RgbaImage)>,
    target: &mut Target,
    base: usize,
    a: &RgbaImage,
    b: &RgbaImage,
    f: i64,
    mut shift: [i32; 2],
) -> Step {
    let grid = prev.grid;
    let key = &target.appearance.palette;
    let [l, t, r, bottom] = prev.region;
    let margin = ((r - l).max(bottom - t) / 5).clamp(32, 104);
    // Align the windows before estimating residual flow. Intersect the
    // padding with both frames so neither edge needs synthetic pixels.
    let mut area = pad(prev.region, margin, grid);
    for i in 0..2 {
        shift[i] = shift[i].clamp(
            -(prev.region[i] as i32),
            (grid[i] as usize - prev.region[i + 2]) as i32,
        );
        area[i] = area[i].max((-shift[i]).max(0) as usize);
        area[i + 2] = area[i + 2].min((grid[i] as i32 - shift[i]) as usize);
    }
    let translate = |rect: Box4| std::array::from_fn(|i| (rect[i] as i32 + shift[i % 2]) as usize);
    let [x, y, right, end] = area;
    let w = right - x;
    let h = end - y;
    let (aa, bb) = rayon::join(|| crop(a, area, grid), || crop(b, translate(area), grid));
    let m = patch(prev, area);
    let n = size(&m);
    let (flow, (local, colors)) = rayon::join(
        || crate::inbetween::Motion::new(&aa, &bb),
        || {
            let c = energy::colours(&aa);
            let mut class = m.clone();
            for (s, d) in class.iter_mut().zip(energy::band(&m, w)) {
                if d < 4 {
                    *s = 128
                }
            }
            (Local::fit(&c, &class, w), energy::colours(&bb))
        },
    );
    if flow.cut && reacquire::change(a, b) > 35. {
        return Step::Cut;
    }
    let long = guide.and_then(|(q, z)| verify(q, z, &bb, area, prev));
    let mut shifts = Vec::new();
    for i in (0..w * h).step_by(17) {
        if m[i] < 128 {
            continue;
        }
        let v = flow.motion((i % w) as f32, (i / w) as f32, false);
        if v.confidence > 0.35 {
            shifts.push([v.x, v.y])
        }
    }
    let mut median = [0.; 2];
    if shifts.len() > 5 {
        let half = shifts.len() / 2;
        for k in 0..2 {
            median[k] = shifts
                .select_nth_unstable_by(half, |a, b| a[k].total_cmp(&b[k]))
                .1[k];
        }
    }
    let registered = target.features.track(&bb, [x, y], median, &flow);
    let offset = |i: usize, dx: f32, dy: f32| -> usize {
        let x = ((i % w) as f32 + dx).round().clamp(0., (w - 1) as f32);
        let y = ((i / w) as f32 + dy).round().clamp(0., (h - 1) as f32);
        y as usize * w + x as usize
    };
    let mut pred = vec![0u8; w * h];
    let mut proof = vec![0f32; w * h];
    let mut field = vec![0u32; w * h];
    pred.par_iter_mut()
        .zip(&mut proof)
        .zip(&mut field)
        .enumerate()
        .with_min_len(3072)
        .for_each(|(i, ((dst, c), idx))| {
            let v = flow.motion((i % w) as f32, (i / w) as f32, true);
            let k = offset(i, v.x, v.y);
            let g = offset(i, -median[0], -median[1]);
            let diff = |j: usize| -> f32 {
                let p = &aa.as_raw()[4 * j..];
                let q = &bb.as_raw()[4 * i..];
                (p[0].abs_diff(q[0]) as f32
                    + p[1].abs_diff(q[1]) as f32
                    + p[2].abs_diff(q[2]) as f32)
                    / 3.
            };
            let err = diff(k);
            let edge_match = 1. / (1. + (err / 18.).powi(2));
            let mut stability = (0.23 + 0.77 * v.confidence) * edge_match;
            let j = if stability < 0.28 && diff(g) + 2. < err {
                stability = 0.37 / (1. + (diff(g) / 18.).powi(2));
                g
            } else {
                k
            };
            *idx = j as u32;
            *dst = m[j];
            *c = stability;
        });
    let dist = energy::band(&pred, w);
    let reach = (margin as f32 * 0.66).clamp(19., 57.);
    let [xl, yt, xr, yb] = bbox(&pred, w).unwrap_or([0, 0, w, h]);
    let [u0, v0, du, dv] = target.extent;
    let (sx, sy) = (du / (xr - xl) as f32, dv / (yb - yt) as f32);
    let mut score = vec![0f32; w * h];
    score
        .par_iter_mut()
        .enumerate()
        .with_min_len(2048)
        .for_each(|(i, s)| {
            let inside = pred[i] >= 128;
            let d = dist[i] as f32 / 3.;
            if !inside && d > reach {
                *s = -32.;
                return;
            }
            let c = colors[i];
            let global = key.at(c);
            let cert = proof[i];
            let side = if inside { 1. } else { -1. };
            let older = long.as_ref().map_or(0., |m| m[i]);
            let (reference, support) = registered.support(i % w, i / w);
            let exterior = support * ((-reference - 3.) / 8.).clamp(0., 1.);
            if inside && d > 8. && cert > 0.45 && global > -0.55 && older > -0.31 && exterior < 0.23
            {
                *s = 3.;
                return;
            }
            let colour = local.evidence(field[i] as usize, c);
            let shape = (0.26 + 0.74 * (d / 5.).min(1.)) * (0.36 + 1.8 * cert);
            let trust = if inside && d > 3. && cert > 0.36 {
                1.
            } else {
                0.
            };
            let loc = target.appearance.vote(
                u0 + ((i % w) as f32 - xl as f32) * sx,
                v0 + ((i / w) as f32 - yt as f32) * sy,
                c,
            );
            let appearance =
                0.98 * colour + (1.66 - 0.93 * trust) * global + 0.93 * loc + 1.66 * older;
            let unfamiliar = if key.absent(c) < 0.03 && cert < 0.15 {
                0.85
            } else {
                0.
            };
            *s = appearance + side * shape - 0.065 - unfamiliar;
            // Background creep can be locally self-consistent across many
            // steps. Correct it only near stable, *independent* texture.
            if exterior > 0. {
                let novel = (1. - global.max(0.) * 0.48).max(0.52);
                *s -= exterior * novel * if inside { 5.9 } else { 4.5 };
            } else if reference > 4. && global > -0.37 {
                *s += support * ((reference - 4.) / 9.).min(1.) * if inside { 1.8 } else { 0.45 };
            }
            // A background patch verified in the earlier view must be
            // allowed to escape even when the last mask absorbed it. Do
            // not use this penalty on a sharp, thin structure or on a new
            // surface with a poor photometric match.
            if older < -0.31 && global < 0.66 && (loc < 0.35 || colour < 0.25) {
                *s -= 4.0 * (-older - 0.31).min(0.48);
            }
            if !inside {
                *s -= 1.87 * (d / reach).powi(2);
                // A stationary, already visible surface must not grow into
                // the subject just because the two have a colour in common.
                if older <= 0.1 && d > 1. && cert > 0.34 {
                    *s -= cert * 1.05;
                }
                if older < -0.50 && global < 0.55 {
                    *s -= 1.4;
                }
                if loc < -0.55 && colour < 0.2 && global < 0.6 {
                    *s -= 0.92
                }
                if cert > 0.45 && older <= 0. && (colour < 0.24 || loc < -0.2) {
                    *s -= 1.62 * cert
                }
            }
        });
    let mut marks = remap_marks(prev, &flow, area);
    let mut explicit = vec![2; m.len()];
    for mark in &marks {
        let [l, t, r, b] = mark.bounds;
        for v in ((t * grid[1] as f32).round() as usize).max(y)
            ..((b * grid[1] as f32).round() as usize).min(end)
        {
            for u in ((l * grid[0] as f32).round() as usize).max(x)
                ..((r * grid[0] as f32).round() as usize).min(right)
            {
                let i = (v - y) * w + u - x;
                score[i] += if mark.keep { 7. } else { -7. } * mark.weight;
                explicit[i] = u8::from(mark.keep);
            }
        }
    }
    let mut mask = energy::refine(&bb, &score);
    energy::pockets(
        &mut mask,
        &pred,
        &explicit,
        &proof,
        w,
        (n / 106).clamp(20, 950),
        &registered,
        &flow,
    );
    let mut support = vec![0.; w * h];
    for i in 0..mask.len() {
        if mask[i] > 0 && pred[i] >= 128 {
            support[i] = 0.65 + proof[i];
        }
    }
    energy::prune(&mut mask, w, &support, &explicit, false);
    let Some([l, t, r, b]) = bbox(&mask, w) else {
        return Step::Gap;
    };
    let mass = size(&mask);
    if mass * 3 < n || mass > n * 3 || mass * 14 < base || mass > base * 15 || mass < 12 {
        return Step::Gap;
    }
    let mut intersection = 0usize;
    let mut stable = 0.;
    for i in 0..mask.len() {
        if mask[i] > 0 && pred[i] >= 128 {
            intersection += 1;
            stable += proof[i]
        }
    }
    let overlap = intersection as f32 / (mass + size(&pred) - intersection).max(1) as f32;
    let reliable = stable / intersection.max(1) as f32;
    let similarity = key.similarity(&Palette::fit(&colors, &mask));
    let quality = (0.44 * overlap + 0.26 * reliable + 0.30 * similarity).clamp(0., 1.);
    if quality < 0.40
        || (f.abs_diff(prev.f) > 1 && (quality < 0.57 || overlap < 0.5))
        || overlap < 0.26
        || similarity < 0.19
        || (similarity < 0.32 && reliable < 0.36)
    {
        return Step::Gap;
    }
    // Boundary support is distinct from mass overlap. A large, stable
    // interior can otherwise conceal very poor matches on a moving rim.
    let mut boundary = 0u32;
    let mut good = 0.;
    for i in (0..mask.len()).step_by(2) {
        if mask[i] == 0 || i < w * 2 || i + 2 * w >= mask.len() || i % w < 2 || i % w + 2 >= w {
            continue;
        }
        for (j, k) in [
            (i + 1, i + 2),
            (i + w, i + w * 2),
            (i - 1, i - 2),
            (i - w, i - w * 2),
        ] {
            if mask[j] >= 128 {
                continue;
            }
            let a = &bb.as_raw()[i * 4..];
            let b = &bb.as_raw()[k * 4..];
            let color = (0..3).map(|u| a[u].abs_diff(b[u]) as f32).sum::<f32>();
            good += 0.42 * (color / 72.).min(1.)
                + 0.42 * proof[i]
                + 0.16 * (pred[i] > 127) as u8 as f32;
            boundary += 1;
        }
    }
    let edge = good / boundary.max(1) as f32;
    let review = (quality * 0.54 + edge * 0.46).min(quality);
    let mut data = Vec::with_capacity((r - l) * (b - t));
    for row in t..b {
        data.extend_from_slice(&mask[row * w + l..row * w + r])
    }
    let updates = registered.next;
    target.features.accept(updates, shift);
    if shift != [0, 0] {
        let [dx, dy] = [
            shift[0] as f32 / grid[0] as f32,
            shift[1] as f32 / grid[1] as f32,
        ];
        for mark in &mut marks {
            mark.origin[0] += dx;
            mark.origin[1] += dy;
            let [l, t, r, b] = mark.bounds;
            mark.bounds = [l + dx, t + dy, r + dx, b + dy];
        }
    }
    let movement =
        std::array::from_fn(|i| (shift[i] as f32 + median[i]) / f.abs_diff(prev.f) as f32);
    Step::Visible(
        Sample {
            grid,
            key: prev.key,
            distance: prev.distance + f.abs_diff(prev.f) as i64,
            f,
            region: translate([x + l, y + t, x + r, y + b]),
            data,
            info: [overlap, reliable, similarity],
            score: review,
            scale: (mass as f32 / base as f32).sqrt().clamp(0.1, 5.),
            paired: false,
            marks,
        },
        movement,
    )
}

struct Stream<'a> {
    media: Media,
    asset: &'a Asset,
    rate: crate::clock::Rate,
    w: u32,
    h: u32,
    grid: [u32; 2],
    cuts: Vec<i64>,
    gaps: Vec<i64>,
    done: f64,
    total: f64,
    decode: f64,
    solve: f64,
    progress: &'a mut dyn FnMut(f64) -> Result<()>,
}
impl Stream<'_> {
    fn read(&mut self, f: i64, back: bool) -> Result<Arc<RgbaImage>> {
        let t = Instant::now();
        let im = self
            .media
            .measured(self.asset, f, self.rate, self.w, self.h, back)?;
        self.decode += t.elapsed().as_secs_f64();
        Ok(im)
    }
    // After recovering a clear match, work backwards over just the newly
    // exposed edge. Only emit actual, contracting mattes verified against
    // each frame. Do not cross the unresolved middle of the occlusion.
    fn reveal(
        &mut self,
        entry: &Sample,
        image: &Arc<RgbaImage>,
        step: i64,
        count: usize,
        mass: usize,
        emit: &mut impl FnMut(&Sample, &Arc<RgbaImage>) -> Result<()>,
    ) -> Result<()> {
        let mut prior = image.clone();
        let mut key = reference(entry, image);
        let mut samples: Vec<Sample> = Vec::new();
        for k in 1..=count.min(6) {
            (self.progress)((self.done / self.total * 0.985).min(0.987))?;
            let f = entry.f - step * k as i64;
            let now = self.read(f, step > 0)?;
            let last = samples.last().unwrap_or(entry);
            let start = Instant::now();
            let result = advance(last, None, &mut key, mass, &prior, &now, f, [0, 0]);
            self.solve += start.elapsed().as_secs_f64();
            let Step::Visible(mut q, _) = result else {
                break;
            };
            if q.scale > last.scale * 1.02 || q.score < 0.60 || q.info[2] < 0.45 {
                break;
            }
            q.distance = entry.distance - k as i64;
            q.score = q.score.min(0.53);
            samples.push(q);
            prior = now;
        }
        // Keep only small lattice masks, not up to six extra 4K images.
        for q in samples.iter().rev() {
            emit(q, &self.read(q.f, step < 0)?)?;
        }
        Ok(())
    }
    fn run(
        &mut self,
        s: &Shape,
        im: &Arc<RgbaImage>,
        stop: i64,
        mut emit: impl FnMut(&Sample, &Arc<RgbaImage>) -> Result<()>,
    ) -> Result<()> {
        let mut old = im.clone();
        let mut sample = anchor(s, self.grid);
        let mut key = reference(&sample, &old);
        let mass = size(&sample.data);
        ensure!(mass >= 8, "请适当放大主体或补画保留笔触");
        let step = (stop - s.f).signum();
        let mut search = Search::new(self.rate);
        let pixel = [
            self.w as f32 / self.grid[0] as f32,
            self.h as f32 / self.grid[1] as f32,
        ];
        let mut before_shrink: Option<(Sample, Arc<RgbaImage>)> = None;
        let mut partly_hidden = false;
        let mut weak = 0;
        let initial = sample.clone();
        let mut recent = None;
        for i in 1..=s.f.abs_diff(stop) {
            let f = s.f + step * i as i64;
            self.done += 1.;
            (self.progress)((self.done / self.total * 0.985).min(0.987))?;
            let now = self.read(f, step < 0)?;
            let tick = Instant::now();
            let guide = if i % 6 == 4 || search.misses > 0 {
                Some((&initial, im.as_ref()))
            } else if i % 3 == 0 || sample.score < 0.68 {
                recent
                    .as_ref()
                    .map(|(q, z): &(Sample, Arc<RgbaImage>)| (q, z.as_ref()))
            } else {
                None
            };
            let wide = reacquire::change(&old, &now);
            let result = if wide > 65. || (search.misses > 0 && wide > 35.) {
                Step::Cut
            } else if let Some(delta) = search.offset(&now, &old, f.abs_diff(sample.f), [0.; 2]) {
                let shift = std::array::from_fn(|i| (delta[i] as f32 / pixel[i]).round() as i32);
                advance(&sample, guide, &mut key, mass, &old, &now, f, shift)
            } else {
                Step::Gap
            };
            if i % 11 == 1 && sample.score > 0.65 {
                recent = Some((sample.clone(), old.clone()))
            }
            self.solve += tick.elapsed().as_secs_f64();
            match result {
                Step::Cut => {
                    self.cuts.push(f);
                    break;
                }
                Step::Visible(mut next, movement) => {
                    if next.info[0] < 0.50 || next.info[2] < 0.32 {
                        weak += 1
                    } else {
                        weak = 0
                    }
                    if weak > 3 {
                        self.gaps.push(f);
                        break;
                    }
                    if search.misses > 0 {
                        if partly_hidden || next.scale < sample.scale * 0.96 {
                            self.reveal(&next, &now, step, search.misses, mass, &mut emit)?;
                        }
                        partly_hidden = false;
                        next.score = next.score.min(0.53);
                    } else if next.scale < sample.scale * 0.96 && before_shrink.is_none() {
                        before_shrink = Some((sample.clone(), old.clone()));
                    }
                    if before_shrink
                        .as_ref()
                        .is_some_and(|(q, _)| next.scale >= q.scale * 0.98 || f.abs_diff(q.f) > 10)
                    {
                        before_shrink = None;
                    }
                    // A shrinking mask can have an apparent centroid velocity
                    // opposite to the motion of its surviving texture.
                    if before_shrink.is_none() {
                        search.accept(std::array::from_fn(|i| movement[i] * pixel[i]));
                    }
                    emit(&next, &now)?;
                    sample = next;
                    old = now;
                }
                Step::Gap => {
                    if search.misses == 0 {
                        self.gaps.push(f);
                        if let Some(clear) = before_shrink.take() {
                            partly_hidden = true;
                            (sample, old) = clear;
                            key.features = reference(&sample, &old).features;
                        }
                    }
                    if !search.miss(
                        || Pattern::new(&old, self.grid, sample.region, |i| sample.data[i] >= 180),
                        || Pattern::new(&im, self.grid, initial.region, |i| initial.data[i] >= 180),
                    ) {
                        break;
                    }
                }
            }
        }
        Ok(())
    }
}

#[derive(Default, Clone, Copy)]
pub enum Scope {
    #[default]
    All,
    Between,
    Adjacent,
    Nearby,
    Range([i64; 2]),
    Frame,
}

/// Two manual keys can be many minutes apart. Keep a small, hot tail
/// and page out dense forward votes, which are consumed in reverse order.
/// Only the local opaque masks live here, never a video or completed edit.
#[derive(Default)]
struct Votes {
    index: BTreeMap<i64, (Sample, Option<(u64, u32, usize)>)>,
    resident: usize,
    temp: Option<std::fs::File>,
}
impl Votes {
    fn push(&mut self, s: &Sample) -> Result<()> {
        use std::{
            io::{Seek, Write},
            os::windows::fs::OpenOptionsExt,
        };
        let mut value = s.clone();
        let slot = if self.resident + s.data.len() <= 24 << 20 {
            self.resident += s.data.len();
            None
        } else {
            if self.temp.is_none() {
                use windows::Win32::Storage::FileSystem::{
                    FILE_ATTRIBUTE_TEMPORARY, FILE_FLAG_DELETE_ON_CLOSE,
                };
                let folder = crate::proxy::home().join("Scratch");
                std::fs::create_dir_all(&folder)?;
                self.temp = Some(
                    std::fs::OpenOptions::new()
                        .create_new(true)
                        .read(true)
                        .write(true)
                        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE.0 | FILE_ATTRIBUTE_TEMPORARY.0)
                        .open(folder.join(format!("{}.votes", crate::model::uid())))?,
                );
            }
            let file = self.temp.as_mut().unwrap();
            let offset = file.stream_position()?;
            let raw = std::mem::take(&mut value.data);
            let body = miniz_oxide::deflate::compress_to_vec(&raw, 1);
            file.write_all(&body)
                .context("磁盘空间不足，无法暂存双向蒙版")?;
            Some((offset, body.len() as u32, raw.len()))
        };
        self.index.insert(s.f, (value, slot));
        Ok(())
    }
    fn take(&mut self, f: i64) -> Result<Option<Sample>> {
        use std::io::{Read, Seek, SeekFrom};
        let Some((mut s, slot)) = self.index.remove(&f) else {
            return Ok(None);
        };
        if let Some((pos, size, n)) = slot {
            let file = self.temp.as_mut().context("缺少蒙版暂存")?;
            if file.stream_position()? != pos {
                file.seek(SeekFrom::Start(pos))?;
            }
            let mut raw = vec![0; size as usize];
            file.read_exact(&mut raw)?;
            s.data = miniz_oxide::inflate::decompress_to_vec_with_limit(&raw, n)
                .ok()
                .filter(|v| v.len() == n)
                .context("双向蒙版读取失败")?;
        } else {
            self.resident -= s.data.len()
        }
        Ok(Some(s))
    }
}
fn fetch_hits(id: &str) -> Option<(Vec<crate::motion::Hit>, Vec<i64>, Vec<i64>)> {
    let (count, cuts, gaps): (usize, Vec<i64>, Vec<i64>) =
        serde_json::from_slice(&crate::memo::get(id)?).ok()?;
    let mut hits = Vec::with_capacity(count);
    for i in 0..count.div_ceil(24) {
        let raw = crate::memo::get(&crate::memo::key(&format!("{id}.{i}")))?;
        hits.extend(serde_json::from_slice::<Vec<crate::motion::Hit>>(&raw).ok()?);
    }
    (hits.len() == count).then_some((hits, cuts, gaps))
}
fn save_hits(
    id: &str,
    hits: &[crate::motion::Hit],
    cuts: &[i64],
    gaps: &[i64],
    mut check: impl FnMut() -> Result<()>,
) -> Result<()> {
    let mut written = 0;
    for (i, part) in hits.chunks(24).enumerate() {
        check()?;
        let raw = serde_json::to_vec(part)?;
        written += raw.len();
        if written > 112 << 20 {
            return Ok(());
        }
        crate::memo::put(&crate::memo::key(&format!("{id}.{i}")), &raw);
    }
    crate::memo::put(id, &serde_json::to_vec(&(hits.len(), cuts, gaps))?);
    Ok(())
}
fn references<'a>(rig: &'a Rig, c: &Clip) -> Result<Vec<&'a Shape>> {
    let mut keys: Vec<_> = rig
        .shapes
        .iter()
        .filter(|s| rig.keys.contains(&s.id) && s.f >= c.bounds().0 && s.f < c.bounds().1)
        .collect();
    keys.sort_by_key(|s| s.f);
    ensure!(!keys.is_empty(), "请在范围内设一个参考帧");
    Ok(keys)
}

// Keep planning and propagation on the same source clock. Two visits may
// show the same matte; a scene-wide donor may also enlarge the edit.
struct LocalWindow {
    key: usize,
    source: [i64; 2],
    composite: [i64; 2],
}

fn local_window(
    p: &Project,
    c: &Clip,
    t: i64,
    keys: &[&Shape],
    scope: Scope,
) -> Result<LocalWindow> {
    let current = c.local(t);
    let key = keys
        .iter()
        .position(|s| s.f == current)
        .context("先把修改处存为参考帧")?;
    let (mut lo, mut hi) = if let Scope::Range([a, b]) = scope {
        ensure!(
            c.start <= a && a <= t && t < b && b <= c.end(),
            "请在指定范围内选择参考帧"
        );
        c.source_window(a, b)
    } else {
        let (l, h) = c.bounds();
        let distance = p.rate().frames(1).clamp(6, 48);
        (l.max(current - distance), h.min(current + distance + 1))
    };
    if key > 0 {
        lo = lo.max(keys[key - 1].f + 1);
    }
    if key + 1 < keys.len() {
        hi = hi.min(keys[key + 1].f);
    }
    let source = [lo, hi];
    let composite = c
        .lift
        .as_ref()
        .map_or(source, |s| s.book.refresh_span(source));
    if let Scope::Range([a, b]) = scope {
        let [first, end] = presented(c, composite);
        ensure!(
            a <= first && end <= b,
            "该范围的素材或共享底图还用于其他帧，请先分开经过或调整范围"
        );
    }
    Ok(LocalWindow {
        key,
        source,
        composite,
    })
}

pub(crate) fn local_plan(p: &Project, c: &Clip, t: i64, scope: Scope) -> Result<Value> {
    ensure!(
        c.kind == "cutout"
            && c.mask == "subject"
            && c.active(t)
            && p.asset(&c.asset)?.kind == "video",
        "请在播放头所在的视频主体层分析"
    );
    let rig = Rig::from_clip(c, t)?;
    let keys = references(&rig, c)?;
    let LocalWindow {
        key,
        source,
        composite,
    } = local_window(p, c, t, &keys, scope)?;
    Ok(json!({
        "sourceRange":source,"matte":visits(c,source),"mayChange":visits(c,composite),
        "sharedPlate":composite != source,"anchor":c.local(t),"rect":keys[key].rect,
        "previousAnchor":key.checked_sub(1).map(|i|keys[i].f),
        "nextAnchor":keys.get(key+1).map(|k|k.f),
        "stopOn":["reference","cut","lostSubject"]
    }))
}

pub fn follow(
    p: &mut Project,
    id: &str,
    t: i64,
    scope: Scope,
    mut progress: impl FnMut(f64) -> Result<()>,
) -> Result<Value> {
    let tick = Instant::now();
    let c = p.clip(id)?;
    let asset = p.asset(&c.asset)?;
    ensure!(
        c.kind == "cutout" && c.mask == "subject" && c.active(t),
        "请在播放头所在的主体图层分析"
    );
    let mut rig = Rig::from_clip(c, t)?;
    let mut keys = references(&rig, c)?;
    let (mut lo, mut hi) = c.bounds();
    let current = c.local(t);
    ensure!(asset.kind == "video", "静态图片直接使用当前轮廓，无需跟踪");
    match scope {
        Scope::All => {}
        Scope::Between => {
            let i = keys
                .windows(2)
                .position(|v| v[0].f <= current && v[1].f >= current)
                .context("请选择两参考之间的帧")?;
            lo = keys[i].f;
            hi = keys[i + 1].f + 1;
            keys = keys[i..=i + 1].to_vec();
        }
        Scope::Frame => {
            let s = *keys
                .iter()
                .find(|s| s.f == current)
                .context("请先保存当前参考帧")?;
            lo = current;
            hi = current + 1;
            keys = vec![s];
        }
        Scope::Nearby | Scope::Range(_) => {
            let window = local_window(p, c, t, &keys, scope)?;
            [lo, hi] = window.source;
            keys = vec![keys[window.key]];
        }
        Scope::Adjacent => {
            let i = keys
                .iter()
                .position(|s| s.f == current)
                .context("在需要修改处补一个参考帧")?;
            if i > 0 {
                lo = keys[i - 1].f
            }
            if i + 1 < keys.len() {
                hi = keys[i + 1].f + 1
            }
            keys = keys[i.saturating_sub(1)..(i + 2).min(keys.len())].to_vec();
        }
    }
    ensure!(!keys.is_empty(), "范围内缺少蒙版参考");
    crate::evidence::track_budget(hi - lo, std::mem::size_of::<crate::motion::Hit>())?;
    let (w, h) = fit(p, asset);
    let factor = keys
        .iter()
        .map(|k| {
            let m = &k.matte;
            let [l, t, r, b] = m
                .runs
                .iter()
                .fold([m.w, m.h, 0, 0], |[l, t, r, b], &[y, x, end]| {
                    [l.min(x), t.min(y), r.max(end), b.max(y + 1)]
                });
            (k.rect[2] * w as f64 * r.saturating_sub(l) as f64 / m.w as f64)
                .max(k.rect[3] * h as f64 * b.saturating_sub(t) as f64 / m.h as f64)
        })
        .fold(0., f64::max);
    let div = ((factor / 585.).ceil() as u32).clamp(1, 8);
    let grid = [w.div_ceil(div), h.div_ceil(div)];
    let total = hi - lo + keys.last().unwrap().f - keys[0].f + 1 - keys.len() as i64;
    progress(0.002)?;
    let fraction = if c.lift.is_some() { 0.65 } else { 1. };
    let memo = if hi - lo >= 6 {
        let input = crate::memo::visual(p, c, || progress(0.002))?;
        Some(crate::review::object_hash(&(
            "roto-7", input, w, h, grid, lo, hi, &keys,
        ))?)
    } else {
        None
    };
    let mut step = |r: f64| progress(fraction * r);
    let mut stream = Stream {
        media: Media::default(),
        asset,
        rate: p.rate(),
        grid,
        w,
        h,
        cuts: vec![],
        gaps: vec![],
        total: total as f64,
        done: 0.,
        decode: 0.,
        solve: 0.,
        progress: &mut step,
    };
    let stored = memo.as_deref().and_then(fetch_hits);
    let reused = stored.is_some();
    let (mut hits, refine) = if let Some((hits, cuts, gaps)) = stored {
        stream.cuts = cuts;
        stream.gaps = gaps;
        (hits, 0.)
    } else {
        std::thread::scope(|pool| -> Result<_> {
            let (tx, rx) = std::sync::mpsc::sync_channel::<(Sample, Arc<RgbaImage>)>(2);
            let refs = &keys;
            let worker = pool.spawn(move || -> Result<_> {
                let mut history = None;
                let mut bases = BTreeMap::new();
                let mut guides = BTreeMap::new();
                let mut lookback = soft::Lookback::adaptive();
                let mut hits = Vec::new();
                let (mut bytes, mut cost) = (0, 0.);
                for (sample, im) in rx {
                    let start = Instant::now();
                    let manual = refs.iter().find(|s| s.f == sample.f).copied();
                    let basis = bases.entry(sample.key).or_default();
                    let guided = !sample.marks.is_empty();
                    let hit = build(sample, &im, &mut guides, &mut history, manual, basis, true)?;
                    lookback.revisit(
                        &mut hits,
                        history.as_ref().unwrap(),
                        manual.is_some() || guided,
                    )?;
                    bytes += hit.soft.as_ref().unwrap().bytes();
                    ensure!(
                        bytes < 384 << 20,
                        "精修蒙版达到 384 MiB，请从源帧 {} 附近分段处理",
                        hit.f
                    );
                    hits.push(hit);
                    cost += start.elapsed().as_secs_f64();
                }
                Ok((hits, cost))
            });
            let send = |v: Sample, im: &Arc<RgbaImage>| {
                tx.send((v, im.clone()))
                    .map_err(|_| anyhow::anyhow!("轮廓分析中断"))
            };
            let result = (|| -> Result<()> {
                let mut pending = Votes::default();
                for (i, &s) in keys.iter().enumerate() {
                    let first = stream.read(s.f, true)?;
                    send(anchor(s, grid), &first)?;
                    if i == 0 {
                        stream.run(s, &first, lo, |a, im| send(a.clone(), im))?
                    } else {
                        stream.run(s, &first, keys[i - 1].f + 1, |a, im| {
                            let next = match pending.take(a.f)? {
                                Some(v) => a.clone().combine(v),
                                None => a.clone(),
                            };
                            send(next, im)
                        })?;
                        while let Some((&f, _)) = pending.index.first_key_value() {
                            (stream.progress)((stream.done / stream.total * 0.985).min(0.987))?;
                            send(pending.take(f)?.unwrap(), &stream.read(f, false)?)?;
                        }
                        pending = Votes::default();
                    }
                    if let Some(next) = keys.get(i + 1) {
                        stream.run(s, &first, next.f - 1, |a, _| pending.push(a))?;
                    } else {
                        stream.run(s, &first, hi - 1, |a, im| send(a.clone(), im))?
                    }
                }
                Ok(())
            })();
            drop(tx);
            let v = worker
                .join()
                .map_err(|_| anyhow::anyhow!("柔边处理失败"))??;
            result?;
            Ok(v)
        })?
    };
    if let Some(k) = memo
        && !reused
    {
        save_hits(&k, &hits, &stream.cuts, &stream.gaps, || {
            (stream.progress)(0.99)
        })?
    }
    (stream.progress)(1.)?;
    let count = hits.len();
    // Preserve untouched reference pixels, and keep the exact painted alpha
    // for same-crop strokes. Working crops can change with the other keys.
    if rig.roto {
        for h in &mut hits {
            if keys.iter().any(|k| k.f == h.f && k.id == h.key)
                && let Some(old) = rig.at(h.f)
                && old.key == h.key
                && old.soft.is_some()
            {
                *h = old.clone();
            }
        }
    }
    let worst = hits
        .iter()
        .min_by(|a, b| a.score.total_cmp(&b.score))
        .map(|h| c.visit_at(h.f, t));
    let project = |frames: &[i64]| {
        let mut values = frames
            .iter()
            .flat_map(|&f| c.visits(f as f64 - 0.5, f as f64 + 0.5))
            .map(|[l, _]| l)
            .collect::<Vec<_>>();
        values.sort_unstable();
        values.dedup();
        values
    };
    let cuts = project(&stream.cuts);
    let gaps = project(&stream.gaps);
    let timing = json!({"backend":"adaptive","reused":reused,"frames":count,"lattice":grid,"readMs":stream.decode*1000.,"solveMs":stream.solve*1000.,"refineMs":refine*1000.,"elapsedMs":tick.elapsed().as_secs_f64()*1000.});
    // A local correction may stop at a cut or reacquire the subject after a
    // gap. The search window is not a deletion range for the prior take.
    let local = matches!(scope, Scope::Nearby | Scope::Range(_));
    let mut updated = Vec::new();
    if local {
        hits.sort_by_key(|h| h.f);
        for hit in &hits {
            crate::ranges::push(&mut updated, [hit.f, hit.f + 1]);
        }
        rig.frames
            .retain(|h| hits.binary_search_by_key(&h.f, |q| q.f).is_err());
    } else {
        rig.frames.retain(|h| h.f < lo || h.f >= hi);
    }
    rig.frames.extend(hits);
    rig.frames.sort_by_key(|h| h.f);
    rig.roto = true;
    let c = p.clips.iter_mut().find(|v| v.id == id).unwrap();
    rig.install(c);
    if !local {
        // This flag also controls the rendering of retained samples.
        c.raw_motion = false;
    }
    let mut info = report(c, false)?;
    info["analysis"] = timing;
    info["cuts"] = json!(cuts);
    info["gaps"] = json!(gaps);
    info["weakest"] = json!(worst);
    if !local {
        return finish_update(p, id, info, [lo, hi], fraction, progress);
    }
    let solved = [updated.first().unwrap()[0], updated.last().unwrap()[1]];
    let updated_visits =
        crate::ranges::union(updated.iter().flat_map(|&span| visits(c, span)).collect());
    info["unresolved"] = json!(crate::ranges::subtract(
        &visits(c, [lo, hi]),
        &updated_visits
    ));
    info["sourceRanges"] = json!(updated);
    let mut info = finish_update(p, id, info, solved, fraction, progress)?;
    if info.get("platesUpdated").is_none() {
        info["visits"] = json!(updated_visits);
    }
    Ok(info)
}

fn sampling_pad(c: &Clip) -> f64 {
    let blend = c
        .warp
        .as_ref()
        .is_some_and(|q| q.sampling == crate::retime::Sampling::Flow);
    if blend { 0.999 } else { 0.5 }
}

fn visits(c: &Clip, [l, h]: [i64; 2]) -> Vec<[i64; 2]> {
    let pad = sampling_pad(c);
    c.visits(l as f64 - pad, h as f64 - 1. + pad)
}

pub(crate) fn presented(c: &Clip, [l, h]: [i64; 2]) -> [i64; 2] {
    let pad = sampling_pad(c);
    let (a, b) = c.interval(l as f64 - pad, h as f64 - 1. + pad);
    [a, b]
}

// Report separately the frames whose matte was analysed and the frames
// touched by the composite. A plate can be shared by an entire shot.
fn finish_update(
    p: &mut Project,
    id: &str,
    mut info: Value,
    changed: [i64; 2],
    fraction: f64,
    mut progress: impl FnMut(f64) -> Result<()>,
) -> Result<Value> {
    info["sourceUpdated"] = json!(changed);
    info["matteUpdated"] = json!(presented(p.clip(id)?, changed));
    let (count, span) =
        crate::lift::refresh(p, id, changed, |r| progress(fraction + r * (1. - fraction)))?;
    if count > 0 {
        info["platesUpdated"] = json!(count);
    }
    info["visits"] = json!(visits(p.clip(id)?, span));
    info["affected"] = json!(presented(p.clip(id)?, span));
    progress(1.)?;
    p.check()?;
    Ok(info)
}

pub const ARGS: &str = "id t points strokes scope";
pub fn correct(
    p: &mut Project,
    v: &Value,
    progress: impl FnMut(f64) -> Result<()>,
) -> Result<Value> {
    let id = text(v, "id")?;
    let t = num(v, "t", -1);
    ensure!(
        p.clip(&id)?.kind == "cutout" && p.asset(&p.clip(&id)?.asset)?.kind == "video",
        "请选择视频主体层"
    );
    if let Some(strokes) = v.get("strokes") {
        ensure!(!v["points"].is_array(), "请先完成选取，再用画笔修正");
        let delta = ink::paint(p, &id, t, strokes)?;
        if v["scope"] == "frame" || (delta.local() && v["scope"] == "nearby") {
            return delta.update(p, &id, t, v["scope"] == "nearby", progress);
        }
    }
    if let Some(points) = v.get("points").filter(|p| p.is_array()) {
        let mut a = segment(p, &id, t, points)?[0].take();
        a["op"] = "anchor".into();
        a["t"] = t.into();
        a["id"] = json!(id);
        crate::motion::anchor(p, &a)?;
    }
    let scope = match v["scope"].as_str().unwrap_or("all") {
        "frame" => Scope::Frame,
        "nearby" => Scope::Nearby,
        "adjacent" => Scope::Adjacent,
        "between" => Scope::Between,
        "all" => Scope::All,
        _ => anyhow::bail!("未知范围"),
    };
    follow(p, &id, t, scope, progress)
}
