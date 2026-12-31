//! A source-clock observation cache. Only grey thumbnails and compact
//! colour/motion summaries live here; no output sizes or user crops.
use super::*;
use crate::blueprint::{Signature, shots};
use image::RgbaImage;
use rayon::prelude::*;
use std::{
    collections::VecDeque,
    hash::{DefaultHasher, Hash, Hasher},
    sync::{Mutex, OnceLock},
};
const W: usize = 96;
const H: usize = 54;
const X: usize = 24;
const Y: usize = 14;
#[derive(Clone)]
pub(super) struct Sample {
    pub f: i64,
    energy: [u8; X * Y],
    pub flow: Pt,
    pub stills: Vec<(Rect, Kind, f32, u128, u8)>,
    pix: Vec<u8>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Kind {
    Word,
    Bug,
    Inset,
}
pub(super) struct Scan {
    pub shots: Vec<i64>,
    pub data: Vec<Sample>,
    pub key: u64,
}
/// An in-session pin adjustment needs just one shot, with no extra
/// thumbnail copies and no edits to surrounding camera locks.
pub(super) struct Window<'a> {
    pub shots: &'a [i64],
    pub data: &'a [Sample],
    pub local: bool,
}
impl Scan {
    pub fn view(&self, at: Option<i64>) -> Window<'_> {
        let mut shots = self.shots.as_slice();
        if let Some(t) = at {
            let i = shots.partition_point(|&f| f <= t);
            if i > 0 && i < shots.len() {
                shots = &shots[i - 1..=i]
            }
        }
        let l = self.data.partition_point(|s| s.f < shots[0]);
        let r = self.data.partition_point(|s| s.f < shots[shots.len() - 1]);
        Window {
            shots,
            data: &self.data[l..r],
            local: shots.len() != self.shots.len(),
        }
    }
}
type Cache = Mutex<VecDeque<Arc<Scan>>>;
fn cache() -> &'static Cache {
    static STORE: OnceLock<Cache> = OnceLock::new();
    STORE.get_or_init(Default::default)
}
pub fn clear() {
    cache().lock().unwrap().clear()
}
fn sketch(im: &RgbaImage) -> Vec<u8> {
    let mut a = Vec::with_capacity(W * H);
    for y in 0..H {
        for x in 0..W {
            let lx = (2 * x + 1) * im.width() as usize / (2 * W);
            let ly = (2 * y + 1) * im.height() as usize / (2 * H);
            let mut sum = 0u32;
            for i in [lx.saturating_sub(1), lx] {
                for j in [ly.saturating_sub(1), ly] {
                    let p = im[(i as u32, j as u32)];
                    sum += p[0] as u32 * 5 + p[1] as u32 * 9 + p[2] as u32 * 2;
                }
            }
            a.push((sum / 64) as u8)
        }
    }
    a
}
// Search textured blocks rather than following absolute frame difference
// during a pan. Median consensus rejects moving players and corner graphics.
fn translation(a: &[u8], b: &[u8]) -> (i32, i32) {
    let mut dxs = vec![];
    let mut dys = vec![];
    for y in (9..H - 8).step_by(7) {
        for x in (14..W - 13).step_by(8) {
            let base = y * W + x;
            let mut l = 255;
            let mut r = 0;
            for j in 0..5 {
                for i in 0..5 {
                    let v = a[base + (j * W + i) - (2 * W + 2)];
                    l = l.min(v);
                    r = r.max(v)
                }
            }
            if r - l < 18 {
                continue;
            }
            let mut best = (i32::MAX, 0, 0);
            let mut check = |dx: i32, dy: i32| {
                let k = (base as i32 + dy * W as i32 + dx) as usize;
                let mut cost = dx.abs() + dy.abs();
                let off = (b[k] as i32 - a[base] as i32).clamp(-24, 24);
                for j in 0..5 {
                    for i in 0..5 {
                        let p = j * W + i;
                        cost += (a[base + p - (2 * W + 2)] as i32 + off
                            - b[k + p - (2 * W + 2)] as i32)
                            .abs()
                            .min(42)
                    }
                    if cost >= best.0 {
                        return;
                    }
                }
                if cost < best.0 {
                    best = (cost, dx, dy)
                }
            };
            check(0, 0);
            for j in -3..=3 {
                for i in -5..=5 {
                    check(2 * i, 2 * j)
                }
            }
            let p = best;
            for j in -1..=1 {
                for i in -1..=1 {
                    let (dx, dy) = (p.1 + i, p.2 + j);
                    let k = (base as i32 + dy * W as i32 + dx) as usize;
                    let mut cost = dx.abs() + dy.abs();
                    let off = (b[k] as i32 - a[base] as i32).clamp(-24, 24);
                    for j in 0..5 {
                        for i in 0..5 {
                            let p = j * W + i;
                            cost += (a[base + p - (2 * W + 2)] as i32 + off
                                - b[k + p - (2 * W + 2)] as i32)
                                .abs()
                                .min(42)
                        }
                    }
                    if cost < best.0 {
                        best = (cost, dx, dy)
                    }
                }
            }
            if best.0 < 265 {
                dxs.push(best.1);
                dys.push(best.2)
            }
        }
    }
    if dxs.len() < 7 {
        return (0, 0);
    }
    dxs.sort_unstable();
    dys.sort_unstable();
    (dxs[dxs.len() / 2], dys[dys.len() / 2])
}
// Normalized edge-sign stencil. Test both spatial and photometric
// stationarity: camera shake on leaves otherwise creates persistent-looking
// runs of "letters" that don't have any actual common ink.
fn print(im: &RgbaImage, r: Rect) -> (u128, u8) {
    let mut data = [0u8; 128];
    let mut avg = 0;
    for (n, x) in data.iter_mut().enumerate() {
        let u = r[0] + (n % 16) as f64 * r[2] / 16. + 0.03125 * r[2];
        let v = r[1] + (n / 16) as f64 * r[3] / 8. + 0.0625 * r[3];
        let p = im.get_pixel(
            ((u * im.width() as f64) as u32).min(im.width() - 1),
            ((v * im.height() as f64) as u32).min(im.height() - 1),
        );
        *x = ((p[0] as u16 * 5 + p[1] as u16 * 9 + p[2] as u16 * 2) / 16) as u8;
        avg += *x as u32
    }
    avg /= 128;
    let mut mask = 0;
    for (n, &x) in data.iter().enumerate() {
        mask |= u128::from(x as u32 > avg) << n
    }
    (mask, avg as u8)
}
fn summarize(f: i64, im: &RgbaImage, pix: Vec<u8>, prev: Option<&[u8]>, detail: bool) -> Sample {
    let (iw, ih) = im.dimensions();
    let mut stills = vec![];
    if detail {
        let small = (iw.max(ih) > 520).then(|| {
            image::imageops::resize(
                im,
                (iw * 2 / 3).max(48),
                (ih * 2 / 3).max(48),
                image::imageops::FilterType::Triangle,
            )
        });
        for plane in std::iter::once(im).chain(small.as_ref()) {
            let (iw, ih) = plane.dimensions();
            let gray = plane
                .pixels()
                .map(|p| ((5 * p[0] as u16 + 9 * p[1] as u16 + 2 * p[2] as u16) / 16) as u8)
                .collect::<Vec<_>>();
            for b in crate::reading::ink::detect(&gray, iw as usize, ih as usize)
                .iter()
                .take(16)
            {
                if b.strength < 6. || b.w < 1.4 * b.h || b.h < 5. || b.slope.abs() > 0.28 {
                    continue;
                }
                let pad = (0.12 * b.h).max(1.5);
                let r = clip_box([
                    (b.x - 0.5 * b.w - pad) as f64 / iw as f64,
                    (b.y - 0.5 * b.h - pad) as f64 / ih as f64,
                    (b.w + 2. * pad) as f64 / iw as f64,
                    (b.h + 2. * pad) as f64 / ih as f64,
                ]);
                if valid_rect(r) {
                    let (m, g) = print(im, r);
                    stills.push((r, Kind::Word, b.strength, m, g))
                }
            }
        }
        for (r, window, ink) in crate::blueprint::layout_shapes(im) {
            if window && r[2] * r[3] >= 0.024
                || !window && r[2] * r[3] > 0.0025 && r[2] * r[3] < 0.05
            {
                let (m, g) = print(im, r);
                let mut support = 0;
                // Large components in foliage have little perfectly flat ink;
                // favour genuine overlaid graphics over similarly shaped detail.
                if !window {
                    for j in 0..12 {
                        for i in 0..12 {
                            let x = ((r[0] + (i as f64 + 0.5) * r[2] / 12.) * iw as f64) as u32;
                            let y = ((r[1] + (j as f64 + 0.5) * r[3] / 12.) * ih as f64) as u32;
                            let q = im.get_pixel(x.min(iw - 1), y.min(ih - 1));
                            if (0..3).all(|u| ink[u].abs_diff(q[u]) < 16) {
                                support += 1
                            }
                        }
                    }
                    if support < 19 {
                        continue;
                    }
                }
                stills.push((
                    r,
                    if window { Kind::Inset } else { Kind::Bug },
                    support as f32,
                    m,
                    g,
                ))
            }
        }
    }
    let (dx, dy) = prev.map_or((0, 0), |a| translation(a, &pix));
    let mut tone = [[0f32; 3]; X * Y];
    let mut mean = [0.; 3];
    let mut edge = [0.; X * Y];
    let mut change = [0f32; X * Y];
    let mut counts = [0f32; X * Y];
    for y in 1..H - 1 {
        for x in 1..W - 1 {
            let k = x * X / W + y * Y / H * X;
            let p = im[(
                ((x * 2 + 1) * iw as usize / (W * 2)) as u32,
                ((y * 2 + 1) * ih as usize / (H * 2)) as u32,
            )];
            let i = x + y * W;
            for j in 0..3 {
                tone[k][j] += p[j] as f32
            }
            let g = pix[i - 1].abs_diff(pix[i + 1]) as f32 + pix[i - W].abs_diff(pix[i + W]) as f32;
            edge[k] += g.min(128.);
            counts[k] += 1.;
            if let Some(a) = prev {
                let (u, v) = ((x as i32 - dx) as usize, (y as i32 - dy) as usize);
                if u < W && v < H {
                    change[k] += pix[i].abs_diff(a[u + v * W]).min(102) as f32
                }
            }
        }
    }
    for k in 0..X * Y {
        for j in 0..3 {
            tone[k][j] /= counts[k];
            mean[j] += tone[k][j] / (X * Y) as f32
        }
        edge[k] /= counts[k];
        change[k] /= counts[k];
    }
    let baseline = change.iter().sum::<f32>() / (X * Y) as f32;
    let mut energy = [0f32; X * Y];
    for k in 0..X * Y {
        let v = tone[k];
        let a = (v[0] - mean[0], v[1] - mean[1], v[2] - mean[2]);
        let pop = (a.0.abs() + a.1.abs() + a.2.abs()) * 0.11
            + ((a.0 - a.1).abs() + (a.1 - a.2).abs()) * 0.27;
        let residual = (change[k] - baseline * 0.8 - 3.).max(0.);
        let shadow = (-(a.0 * 0.3 + a.1 * 0.6 + a.2 * 0.1) - 10.)
            .max(0.)
            .min(84.);
        let local = 0.53 * shadow + edge[k].min(85.) * 0.36;
        let u = (k % X) as f32 / X as f32;
        let y = (k / X) as f32 / Y as f32;
        let center = (1. - 1.2 * ((u - 0.48).powi(2) + (y - 0.46).powi(2))).max(0.25);
        let weight = if k % X == 0 || k % X == X - 1 || k / X == 0 || k / X == Y - 1 {
            0.27
        } else {
            1.
        };
        energy[k] = weight
            * center.powf(1.35)
            * (local + edge[k].min(78.) * 0.49 + residual.min(72.) * 2.15 + pop.min(51.) * 0.67);
    }
    Sample {
        f,
        pix,
        stills,
        flow: [dx as f64 / W as f64, dy as f64 / H as f64],
        energy: energy.map(|v| v.round() as u8),
    }
}
pub(super) type Peaks = Vec<(Pt, f64)>;
impl Sample {
    /// Remove the complete footprint before pooling or peak suppression.
    /// Otherwise even a removed inset can win in a neighbouring cell.
    pub(super) fn peaks(&self, decor: &[Rect]) -> Peaks {
        let mut energy = self.energy;
        for &[x, y, w, h] in decor {
            let left = (x - 0.004) * X as f64;
            let top = (y - 0.006) * Y as f64;
            let right = (x + w + 0.004) * X as f64;
            let bottom = (y + h + 0.006) * Y as f64;
            for j in top as usize..(bottom.ceil() as usize).min(Y) {
                let h = (bottom.min((j + 1) as f64) - top.max(j as f64)).max(0.);
                for i in left as usize..(right.ceil() as usize).min(X) {
                    let w = (right.min((i + 1) as f64) - left.max(i as f64)).max(0.);
                    // Suppress cells containing artwork, while a grazing
                    // edge must not erase the nearby moving subject.
                    let f = (1. - w * h * 2.7).clamp(0., 1.);
                    let v = &mut energy[j * X + i];
                    *v = (*v as f64 * f * f).round() as u8
                }
            }
        }
        let mut mass = [0f32; X * Y];
        for i in 0..X * Y {
            if energy[i] == 0 {
                continue;
            }
            let (u, v) = (i % X, i / X);
            for j in v.saturating_sub(2)..(v + 3).min(Y) {
                for k in u.saturating_sub(2)..(u + 3).min(X) {
                    mass[i] += energy[j * X + k] as f32
                        / (1. + 0.46 * ((k.abs_diff(u).pow(2) + j.abs_diff(v).pow(2)) as f32))
                }
            }
        }
        let mut peaks = vec![];
        let avg = mass.iter().sum::<f32>() / (X * Y) as f32;
        for _ in 0..7 {
            let (k, &score) = mass
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .unwrap();
            if score <= avg.max(12.) {
                break;
            }
            let (x, y) = (k % X, k / X);
            peaks.push((
                [(x as f64 + 0.5) / X as f64, (y as f64 + 0.5) / Y as f64],
                ((score - avg) / (avg + 66.)).min(3.) as f64,
            ));
            for j in y.saturating_sub(3)..(y + 4).min(Y) {
                for i in x.saturating_sub(3)..(x + 4).min(X) {
                    mass[j * X + i] = 0.
                }
            }
        }
        peaks
    }
}
pub(super) fn scan(
    p: &Project,
    c: &Clip,
    cb: &mut dyn FnMut(f64, &str) -> Result<()>,
) -> Result<(Arc<Scan>, bool)> {
    let a = p.asset(&c.asset)?;
    let (l, r) = c.bounds();
    ensure!(r > l, "该片段当前没有可见画面");
    let mut h = DefaultHasher::new();
    (
        &a.path,
        crate::media::signature(a),
        a.w,
        a.h,
        a.display_rotation,
        p.rate().to_string(),
        l,
        r,
    )
        .hash(&mut h);
    let key = h.finish();
    if let Some(found) = cache()
        .lock()
        .unwrap()
        .iter()
        .find(|s| s.key == key)
        .cloned()
    {
        return Ok((found, true));
    }
    let mut media = Media::linear();
    let scale = (688. / a.w.max(a.h) as f64).min(1.);
    let (w, h) = (
        ((a.w as f64 * scale).round() as u32).max(96),
        ((a.h as f64 * scale).round() as u32).max(96),
    );
    // A still has only one visual sample, but manual camera locks
    // on it still use the clip clock, including offsets after a trim.
    if a.kind == "image" {
        let img = media.get(&a.id, a, 0, p.rate(), w, h)?;
        let scan = Arc::new(Scan {
            shots: vec![l, r],
            data: vec![summarize(l, &img, sketch(&img), None, true)],
            key,
        });
        let mut pool = cache().lock().unwrap();
        pool.push_front(scan.clone());
        pool.truncate(64);
        return Ok((scan, false));
    }
    let mut data = vec![];
    let mut cuts = vec![l];
    let step = ((p.rate().hz() / 6.).round() as i64).max(1);
    let mut from = l;
    let mut origin = l;
    let mut sigs = vec![];
    let mut prev: Option<Vec<u8>> = None;
    let mut jobs = vec![];

    // Overlap signature windows across long takes. A chunk edge is never
    // a reason to jump the crop. Only the shot detector can create a cut.
    while from < r {
        let to = (from + 3072).min(r);
        let mut pending = vec![];
        for f in origin + sigs.len() as i64..(to + 46).min(r) {
            if (f - l) % 12 == 0 {
                cb(
                    (f - l) as f64 / (r - l) as f64,
                    "分析镜头、局部运动与画面文字",
                )?;
            }
            let im = media.get(&a.id, a, f, p.rate(), w, h)?;
            sigs.push(Signature::new(&im));
            if (f - l) % step == 0 || f == r - 1 {
                pending.push((f, im))
            }
            if pending.len() == 12 || f + 1 == (to + 46).min(r) {
                for (n, frame) in pending.drain(..) {
                    let grey = sketch(&frame);
                    let old = prev.replace(grey.clone());
                    jobs.push((n, frame, grey, old))
                }
                let batch: Vec<_> = jobs
                    .par_drain(..)
                    .map(|(t, img, pix, old)| summarize(t, &img, pix, old.as_deref(), true))
                    .collect();
                let skip = ((r - l) as usize / (step as usize * 8500)).saturating_add(1);
                data.extend(batch.into_iter().map(|mut s| {
                    if ((s.f - l) / step) as usize % skip != 0 {
                        s.pix = vec![]
                    }
                    s
                }));
            }
        }
        let (list, _) = shots(&sigs, origin);
        cuts.extend(list.into_iter().filter(|f| *f >= from && *f < to && *f > l));
        from = to;
        let next = (from - 46).max(l);
        sigs.drain(..(next - origin) as usize);
        origin = next;
    }
    cuts.push(r);
    cuts.sort_unstable();
    cuts.dedup();
    // At least one observation per short title/shot, even under two sample intervals.
    let mut extra = vec![];
    for pair in cuts.windows(2) {
        let z = data.partition_point(|s| s.f < pair[0]);
        if data.get(z).is_none_or(|v| v.f >= pair[1]) {
            let f = (pair[0] + pair[1] - 1) / 2;
            let im = media.get(&a.id, a, f, p.rate(), w, h)?;
            extra.push(summarize(f, &im, sketch(&im), None, true));
        }
    }
    data.extend(extra);
    data.sort_by_key(|s| s.f);
    // For long programmes preserve the motion evidence, release most tiny
    // rasters. Only manual appearance tracking uses those thumbnails.
    let info = Arc::new(Scan {
        shots: cuts,
        data,
        key,
    });
    let mut store = cache().lock().unwrap();
    store.push_front(info.clone());
    let mut remain = 80usize << 20;
    store.retain(|v| {
        let bytes = v
            .data
            .iter()
            .map(|s| s.pix.len() + s.energy.len() + s.stills.len() * 72 + 96)
            .sum::<usize>();
        if bytes <= remain {
            remain -= bytes;
            true
        } else {
            false
        }
    });
    Ok((info, false))
}

// Guided foreground tracking. A motion-compensated local search must agree
// with both an adaptive patch and the immutable clicked appearance; ambiguous
// or unobservable samples lose weight instead of adopting a new identity.
fn descriptor(im: &[u8], x: i32, y: i32, rx: i32, ry: i32) -> Option<([f32; 81], f32)> {
    if x < 0 || y < 0 || x >= W as i32 || y >= H as i32 || im.is_empty() {
        return None;
    }
    let mut a = [0.; 81];
    let mut avg = 0.;
    for j in -4..=4 {
        for i in -4..=4 {
            let l = (x + i * rx / 4).clamp(0, W as i32 - 1);
            let t = (y + j * ry / 4).clamp(0, H as i32 - 1);
            let v = im[l as usize + t as usize * W] as f32;
            a[(j * 9 + i + 40) as usize] = v;
            avg += v / 81.
        }
    }
    let mut norm = 0.;
    for u in &mut a {
        *u -= avg;
        norm += *u * *u
    }
    if norm < 2000. {
        return None;
    }
    let inv = norm.sqrt().recip();
    for u in &mut a {
        *u *= inv
    }
    Some((a, avg))
}
pub(super) fn follow(s: &[Sample], f: i64, r: Rect) -> Vec<Option<(Pt, f64)>> {
    let mut out = vec![None; s.len()];
    let Some(k) = (0..s.len())
        .filter(|&i| !s[i].pix.is_empty())
        .min_by_key(|&i| s[i].f.abs_diff(f))
    else {
        return out;
    };
    let [cx, cy] = center(r);
    let (x, y) = ((cx * W as f64) as i32, (cy * H as f64) as i32);
    let (rw, rh) = (
        (r[2] * W as f64 * 0.44).round().clamp(4., 15.) as i32,
        (r[3] * H as f64 * 0.44).round().clamp(4., 11.) as i32,
    );
    out[k] = Some(([cx, cy], 1.));
    let Some((reference, level)) = descriptor(&s[k].pix, x, y, rw, rh) else {
        return out;
    };
    for sign in [-1i32, 1] {
        let mut last = [x, y];
        let mut speed = [0i32; 2];
        let mut missed = 0;
        let mut adaptive = reference;
        let mut n = k as i32 + sign;
        while n >= 0 && n < s.len() as i32 {
            let i = n as usize;
            n += sign;
            if s[i].pix.is_empty() {
                continue;
            }
            let mut best = (0f32, last, adaptive);
            let mut next = 0f32;
            let flow = s[if sign > 0 { i } else { i + 1 }].flow;
            let predict = [last[0] + speed[0], last[1] + speed[1]];
            let drift = [
                last[0] + sign * (flow[0] * W as f64).round() as i32,
                last[1] + sign * (flow[1] * H as f64).round() as i32,
            ];
            let reach = 7 + missed * 2;
            for v in -reach..=reach {
                for u in -reach..=reach {
                    let (dx, dy) = (predict[0] + u, predict[1] + v);
                    let Some((a, l)) = descriptor(&s[i].pix, dx, dy, rw, rh) else {
                        continue;
                    };
                    let mut src = 0.;
                    let mut local = 0.;
                    for j in 0..81 {
                        src += a[j] * reference[j];
                        local += a[j] * adaptive[j]
                    }
                    if src < 0.13 || local < 0.26 {
                        continue;
                    }
                    let d = (u * u + v * v).min((dx - drift[0]).pow(2) + (dy - drift[1]).pow(2));
                    let val =
                        0.55 * src + 0.45 * local - 0.0017 * d as f32 - 0.002 * (l - level).abs();
                    if val > best.0 {
                        if (best.1[0] - dx).abs() + (best.1[1] - dy).abs() > 4 {
                            next = next.max(best.0)
                        }
                        best = (val, [dx, dy], a);
                    } else if (best.1[0] - dx).abs() + (best.1[1] - dy).abs() > 4 {
                        next = next.max(val)
                    }
                }
            }
            if best.0 < 0.43 + 0.038 * missed as f32 || best.0 - next < 0.018 {
                missed += 1;
                if missed >= 5 {
                    break;
                }
                speed = [0; 2];
                continue;
            }
            let w = ((best.0 - 0.38) * 2.1).clamp(0.14, 1.) as f64;
            out[i] = Some((
                [
                    (best.1[0] as f64 + 0.5) / W as f64,
                    (best.1[1] as f64 + 0.5) / H as f64,
                ],
                w,
            ));
            for j in 0..2 {
                speed[j] = ((speed[j] + 2 * (best.1[j] - last[j])) / 3).clamp(-8, 8)
            }
            last = best.1;
            if best.0 > 0.55 {
                adaptive = best.2
            }
            missed = 0;
        }
    }
    out
}
