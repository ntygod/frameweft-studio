//! Motion-compensated synthesis. Match only the photograph. Titles, patches
//! and captions are evaluated independently by the compositor after this pass.
use anyhow::Result;
use image::RgbaImage;
use rayon::prelude::*;
use std::sync::Arc;
type Image = Arc<RgbaImage>;
#[derive(Default)]
pub(crate) struct Deck {
    rgb: std::collections::VecDeque<(i64, Image)>,
    field: Option<Pair>,
    held: Option<(f32, Image)>,
    limit: usize,
}
pub(crate) fn span(w: u32, h: u32) -> i64 {
    ((48 << 20) / (w as usize * h as usize * 4).max(1)).clamp(3, 24) as i64 - 2
}
impl Deck {
    pub fn has(&self, t: i64) -> bool {
        self.rgb.iter().any(|p| p.0 == t)
    }
    pub fn keep(&mut self, t: i64, im: Image, n: usize) {
        self.limit = self.limit.max(n);
        self.rgb.push_back((t, im));
        while self.rgb.len() > self.limit {
            self.rgb.pop_front();
        }
    }
    pub fn recall(&mut self, t: i64) -> Option<Image> {
        let k = self.rgb.iter().position(|p| p.0 == t)?;
        let item = self.rgb.remove(k)?;
        let im = item.1.clone();
        self.rgb.push_back(item);
        Some(im)
    }
    pub fn fetch(&mut self, t: i64, f: impl FnOnce() -> Result<RgbaImage>) -> Result<Image> {
        if let Some(im) = self.recall(t) {
            return Ok(im);
        }
        let im = Arc::new(f()?);
        self.keep(t, im.clone(), 2);
        Ok(im)
    }
    pub fn between(&mut self, l: i64, r: i64, a: Image, b: Image, t: f32, hold: bool) -> Image {
        if self.field.as_ref().is_none_or(|x| x.frames != [l, r]) {
            self.held = None;
            self.field = Some(Pair::between(self.field.take(), [l, r], &a, &b))
        }
        let field = &self.field.as_ref().unwrap().motion;
        if field.cut {
            return if t < 0.5 { a } else { b };
        }
        if let Some((phase, picture)) = &self.held
            && t == *phase
        {
            return picture.clone();
        }
        let picture = Arc::new(field.draw(&a, &b, t));
        self.held = hold.then(|| (t, picture.clone()));
        picture
    }
}
#[derive(Clone, Copy, Default, Debug)]
pub struct Vector {
    pub x: f32,
    pub y: f32,
    pub confidence: f32,
}
impl Vector {
    fn diff(self, b: Self) -> f32 {
        (self.x - b.x).abs() + (self.y - b.y).abs()
    }
    fn scale(self, k: f32) -> Self {
        Self {
            x: self.x * k,
            y: self.y * k,
            ..self
        }
    }
}
const STEP: usize = 5;
const PAD: usize = 8;
struct Plane {
    w: usize,
    h: usize,
    pitch: usize,
    data: Vec<u8>,
}
impl Plane {
    fn make(w: usize, h: usize, sample: impl Fn(usize, usize) -> u8 + Sync) -> Self {
        let pitch = w + 2 * PAD;
        let mut data = vec![0; pitch * (h + 2 * PAD)];
        data.par_chunks_mut(pitch)
            .enumerate()
            .with_min_len(32)
            .for_each(|(y, row)| {
                let y = y.saturating_sub(PAD).min(h - 1);
                for (x, p) in row[PAD..PAD + w].iter_mut().enumerate() {
                    *p = sample(x, y)
                }
                let (a, b) = (row[PAD], row[PAD + w - 1]);
                row[..PAD].fill(a);
                row[PAD + w..].fill(b);
            });
        Self { w, h, pitch, data }
    }
    fn stack<T: Depth>(im: &Frame<T>, div: usize) -> Vec<Self>
    where
        image::Rgba<T>: image::Pixel<Subpixel = T>,
    {
        let (w, h) = (im.width() as usize, im.height() as usize);
        let mut a = vec![Self::make(w.div_ceil(div), h.div_ceil(div), |x, y| {
            let mut s = 0;
            for dy in 0..div {
                for dx in 0..div {
                    let i = (w * (y * div + dy).min(h - 1) + (x * div + dx).min(w - 1)) * 4;
                    let rgb = &im.as_raw()[i..i + 3];
                    s += 77 * rgb[0].code() + 150 * rgb[1].code() + 29 * rgb[2].code();
                }
            }
            (s / ((div * div) as u32 * 256)) as u8
        })];
        while a.len() < 6 {
            let p = a.last().unwrap();
            if p.w.min(p.h) < 58 {
                break;
            }
            a.push(Self::make(p.w.div_ceil(2), p.h.div_ceil(2), |x, y| {
                let i = p.at(x * 2, y * 2);
                let row = &p.data;
                ((row[i] as u32
                    + row[i + 1] as u32
                    + row[i + p.pitch] as u32
                    + row[i + p.pitch + 1] as u32
                    + 2)
                    >> 2) as u8
            }));
        }
        a
    }
    #[inline]
    fn at(&self, x: usize, y: usize) -> usize {
        (y + PAD) * self.pitch + x + PAD
    }
}
// Both directions land on the same lattice. Cache the horizontal phase
// and compute a single set of weights for the two projected fields.
#[derive(Clone, Copy)]
struct Tap {
    at: usize,
    next: usize,
    closest: usize,
    fraction: f32,
}
impl Tap {
    #[inline]
    fn new(x: f32, n: usize) -> Self {
        let a = (x / STEP as f32).clamp(0., (n - 1) as f32);
        let i = a as usize;
        Self {
            at: i,
            next: (i + 1).min(n - 1),
            closest: ((a + 0.5) as usize).min(n - 1),
            fraction: a - i as f32,
        }
    }
}
struct Grid {
    w: usize,
    h: usize,
    v: Vec<Vector>,
}
impl Grid {
    fn empty(p: &Plane) -> Self {
        let w = (p.w - 1) / STEP + 1;
        let h = (p.h - 1) / STEP + 1;
        Self {
            w,
            h,
            v: vec![Vector::default(); w * h],
        }
    }
    #[inline]
    fn near(&self, x: f32, y: f32) -> Vector {
        let x = ((x / STEP as f32 + 0.5) as usize).min(self.w - 1);
        let y = ((y / STEP as f32 + 0.5) as usize).min(self.h - 1);
        self.v[y * self.w + x]
    }
    #[inline]
    fn weights(&self, x: f32, y: f32) -> [(usize, f32); 4] {
        self.taps(Tap::new(x, self.w), Tap::new(y, self.h))
    }
    #[inline]
    fn taps(&self, x: Tap, y: Tap) -> [(usize, f32); 4] {
        let (u, v) = (x.fraction, y.fraction);
        let k = x.at + y.at * self.w;
        let l = x.next + y.at * self.w;
        let n = (y.next - y.at) * self.w;
        [
            (k, (1. - u) * (1. - v)),
            (l, u * (1. - v)),
            (k + n, (1. - u) * v),
            (l + n, u * v),
        ]
    }
    #[inline]
    fn at(&self, x: f32, y: f32) -> Vector {
        self.mix(self.weights(x, y))
    }
    #[inline]
    fn mix(&self, taps: [(usize, f32); 4]) -> Vector {
        let mut out = Vector::default();
        for (i, f) in taps {
            let d = self.v[i];
            out.x += f * d.x;
            out.y += f * d.y;
            out.confidence += f * d.confidence
        }
        out
    }
}
// SSE2 is part of the x86-64 baseline. The cost is still exactly the
// per-channel truncated SAD used by the portable implementation.
#[cfg(target_arch = "x86_64")]
#[inline]
fn cost(a: &Plane, b: &Plane, i: usize, j: usize) -> u32 {
    use std::arch::x86_64::*;
    let left = &a.data[i..i + 7 * a.pitch + 8];
    let right = &b.data[j..j + 7 * b.pitch + 8];
    // SAFETY: the slices include the eight bytes at each of the eight
    // row offsets; loadl_epi64 accepts unaligned input.
    unsafe {
        let mut sum = _mm_setzero_si128();
        let max = _mm_set1_epi8(52);
        for y in 0..8 {
            let x = _mm_loadl_epi64(left.as_ptr().add(a.pitch * y).cast());
            let z = _mm_loadl_epi64(right.as_ptr().add(b.pitch * y).cast());
            let diff = _mm_or_si128(_mm_subs_epu8(x, z), _mm_subs_epu8(z, x));
            // loadl clears the upper half. PSADBW reduces each clipped
            // row into the low word; 64 * 52 fits without saturation.
            sum = _mm_add_epi16(
                sum,
                _mm_sad_epu8(_mm_min_epu8(diff, max), _mm_setzero_si128()),
            );
        }
        _mm_cvtsi128_si32(sum) as u32
    }
}
#[cfg(not(target_arch = "x86_64"))]
fn cost(a: &Plane, b: &Plane, mut i: usize, mut j: usize) -> u32 {
    let mut s = 0;
    for _ in 0..8 {
        let l = &a.data[i..i + 8];
        let r = &b.data[j..j + 8];
        for n in 0..8 {
            s += l[n].abs_diff(r[n]).min(52) as u32
        }
        i += a.pitch;
        j += a.pitch
    }
    s
}
// Sub-pixel inverse compositional update with a robust brightness constancy loss.
fn refine(a: &Plane, b: &Plane, i: usize, j: usize) -> (f32, f32) {
    let p = a.pitch;
    let (mut xx, mut xy, mut yy, mut xt, mut yt) = (160., 0., 160., 0., 0.);
    for v in 0..8 {
        for u in 0..8 {
            let n = v * p + u;
            let z = j + n;
            let x = (b.data[z + 1] as f32 - b.data[z - 1] as f32) * 0.5;
            let y = (b.data[z + p] as f32 - b.data[z - p] as f32) * 0.5;
            let t = (a.data[i + n] as f32 - b.data[z] as f32).clamp(-30., 30.);
            xx += x * x;
            xy += x * y;
            yy += y * y;
            xt += x * t;
            yt += y * t;
        }
    }
    let d = xx * yy - xy * xy;
    (
        ((xt * yy - yt * xy) / d).clamp(-0.75, 0.75),
        ((yt * xx - xt * xy) / d).clamp(-0.75, 0.75),
    )
}
// Reconsider isolated block matches using actual matches of neighbouring
// blocks. Truncating the agreement cost lets two coherent surfaces meet
// without forcing the foreground and background to share a motion.
fn propagate(a: &Plane, b: &Plane, g: &mut Grid, subpixel: bool) {
    let prev = g.v.clone();
    let w = g.w;
    let h = g.h;
    g.v.par_iter_mut()
        .enumerate()
        .with_min_len(128)
        .for_each(|(i, out)| {
            let (x, y) = (i % w, i / w);
            if x == 0 || x + 1 == w || y == 0 || y + 1 == h || out.confidence > 0.994 {
                return;
            }
            let peers = [
                i - 1,
                i + 1,
                i - w,
                i + w,
                i - w - 1,
                i - w + 1,
                i + w - 1,
                i + w + 1,
            ]
            .map(|j| prev[j]);
            let current = *out;
            if peers.iter().filter(|&&p| p.diff(current) < 1.4).count() >= 5 {
                return;
            }
            let (x, y) = (x * STEP, y * STEP);
            let corner = 4 * a.pitch + 4;
            let orig = a.at(x, y) - corner;
            let evaluate = |v: Vector| {
                let (dx, dy) = (v.x.round() as i32, v.y.round() as i32);
                let (u, v) = ((x as i32 + dx) as usize, (y as i32 + dy) as usize);
                if u >= b.w || v >= b.h {
                    return (f32::INFINITY, 0, 0, 0, 0);
                }
                let target = b.at(u, v) - corner;
                let data = cost(a, b, orig, target);
                let force = peers
                    .iter()
                    .map(|p| {
                        (0.25 + 0.75 * p.confidence)
                            * ((p.x - dx as f32).abs() + (p.y - dy as f32).abs()).min(3.)
                    })
                    .sum::<f32>();
                (data as f32 + force * 14., data, target, dx, dy)
            };
            let mut best = evaluate(current);
            for q in peers {
                if q.confidence < 0.18 || q.diff(current) < 0.8 {
                    continue;
                }
                let candidate = evaluate(q);
                if candidate.0 + 10. < best.0 {
                    best = candidate
                }
            }
            if !best.0.is_finite() {
                return;
            }
            let (_, s, target, u, v) = best;
            if u != current.x.round() as i32 || v != current.y.round() as i32 {
                let (rx, ry) = if subpixel {
                    refine(a, b, orig, target)
                } else {
                    (0., 0.)
                };
                *out = Vector {
                    x: u as f32 + rx,
                    y: v as f32 + ry,
                    confidence: 1. / (1. + (s as f32 / 640.).powi(2)),
                }
            }
        });
}
fn solve(aa: &[Plane], bb: &[Plane]) -> Grid {
    let mut prior: Option<Grid> = None;
    for (level, (a, b)) in aa.iter().zip(bb).enumerate().rev() {
        let mut g = Grid::empty(a);
        let step = STEP as f32;
        g.v.par_iter_mut()
            .enumerate()
            .with_min_len(96)
            .for_each(|(idx, vec)| {
                let x = (idx % g.w * STEP) as i32;
                let y = (idx / g.w * STEP) as i32;
                let corner = 4 * a.pitch + 4;
                let i = a.at(x as usize, y as usize) - corner;
                let mut best = (cost(a, b, i, i), 0i32, 0i32);
                if best.0 <= 30 {
                    vec.confidence = 1.;
                    return;
                }
                let guess = prior.as_ref().map_or(Vector::default(), |q| {
                    q.near(x as f32 * 0.5, y as f32 * 0.5).scale(2.)
                });
                let score = |dx: i32, dy: i32, best: &mut (u32, i32, i32)| {
                    let u = x + dx;
                    let v = y + dy;
                    if (u as usize) >= a.w || (v as usize) >= a.h {
                        return;
                    }
                    let d = cost(a, b, i, b.at(u as usize, v as usize) - corner);
                    let penalty =
                        ((dx as f32 - guess.x).abs() + (dy as f32 - guess.y).abs()).min(12.) * 3.;
                    if d + (penalty as u32) < best.0 {
                        *best = (d + penalty as u32, dx, dy)
                    }
                };
                if let Some(q) = &prior {
                    for (dx, dy) in [(0., 0.), (-step, 0.), (step, 0.), (0., -step), (0., step)] {
                        let d = q.near(x as f32 * 0.5 + dx, y as f32 * 0.5 + dy);
                        score(
                            (d.x * 2.).round() as i32,
                            (d.y * 2.).round() as i32,
                            &mut best,
                        )
                    }
                } else {
                    for dy in -5..=5 {
                        for dx in -5..=5 {
                            score(dx, dy, &mut best)
                        }
                    }
                }
                for k in [2, 1, 1] {
                    if best.0 < 46 {
                        break;
                    }
                    let (_, u, v) = best;
                    for (dx, dy) in [
                        (-k, 0),
                        (k, 0),
                        (0, k),
                        (0, -k),
                        (-k, -k),
                        (k, k),
                        (k, -k),
                        (-k, k),
                    ] {
                        score(u + dx, v + dy, &mut best)
                    }
                }
                let (s, u, v) = best;
                let (rx, ry) = if level == 0 {
                    refine(a, b, i, b.at((x + u) as usize, (y + v) as usize) - corner)
                } else {
                    (0., 0.)
                };
                *vec = Vector {
                    x: u as f32 + rx,
                    y: v as f32 + ry,
                    confidence: 1. / (1. + (s as f32 / 640.).powi(2)),
                };
            });
        propagate(a, b, &mut g, level == 0);
        prior = Some(g)
    }
    prior.unwrap()
}

fn certify(f: &mut Grid, b: &Grid) {
    f.v.par_iter_mut()
        .enumerate()
        .with_min_len(256)
        .for_each(|(i, d)| {
            let x = (i % f.w * STEP) as f32 + d.x;
            let y = (i / f.w * STEP) as f32 + d.y;
            let other = b.at(x, y);
            let roundtrip = d.diff(other.scale(-1.));
            d.confidence /= 1. + (roundtrip / (1.8 + 0.04 * (d.x.abs() + d.y.abs()))).powi(2);
        });
}
fn project(g: &Grid, t: f32, sign: f32) -> Grid {
    let mut out = Grid {
        w: g.w,
        h: g.h,
        v: vec![Vector::default(); g.v.len()],
    };
    let mut energy = vec![0.; g.v.len()];
    for (i, v) in g.v.iter().enumerate() {
        let x = (i % g.w * STEP) as f32 + t * v.x;
        let y = (i / g.w * STEP) as f32 + t * v.y;
        let weight = (v.confidence + 0.02).powi(2);
        for (k, r) in g.weights(x, y) {
            let d = &mut out.v[k];
            let w = r * weight;
            // Preserve a discontinuity rather than averaging opposing displacements.
            if energy[k] > 0. && v.scale(sign).diff(d.scale(1. / energy[k])) > 4. {
                if w < energy[k] {
                    continue;
                }
                *d = Vector::default();
                energy[k] = 0.;
            }
            d.x += w * v.x * sign;
            d.y += w * v.y * sign;
            d.confidence += w * v.confidence;
            energy[k] += w;
        }
    }
    for (i, d) in out.v.iter_mut().enumerate() {
        if energy[i] > 1e-6 {
            d.x /= energy[i];
            d.y /= energy[i];
            d.confidence /= energy[i]
        } else {
            *d = g.v[i].scale(sign);
            d.confidence = 0.
        }
    }
    out
}
pub struct Motion {
    f: Grid,
    b: Grid,
    div: f32,
    pub cut: bool,
}
/// Local to a decoder and its interpretation. Reuse either end of a
/// neighbouring pair on forward *and* reverse runs. Never round the
/// actual interpolation input to the precision of the matching cost.
pub(crate) struct Pair {
    pub frames: [i64; 2],
    pub motion: Motion,
    features: [Vec<Plane>; 2],
}
impl Pair {
    pub fn between<T: Depth>(
        mut prev: Option<Self>,
        frames: [i64; 2],
        a: &Frame<T>,
        b: &Frame<T>,
    ) -> Self
    where
        image::Rgba<T>: image::Pixel<Subpixel = T>,
    {
        let div = ((a.width().max(a.height()) as usize).div_ceil(1380)).clamp(1, 8);
        let mut take = |key| {
            prev.as_mut().and_then(|p| {
                p.frames
                    .iter()
                    .position(|&t| t == key)
                    .map(|i| std::mem::take(&mut p.features[i]))
            })
        };
        let (left, right) = (take(frames[0]), take(frames[1]));
        drop(prev);
        let (aa, bb) = rayon::join(
            || left.unwrap_or_else(|| Plane::stack(a, div)),
            || right.unwrap_or_else(|| Plane::stack(b, div)),
        );
        let motion = Motion::estimate(a, b, &aa, &bb, div);
        Self {
            frames,
            motion,
            features: [aa, bb],
        }
    }
}
impl Motion {
    pub fn new(a: &RgbaImage, b: &RgbaImage) -> Self {
        Pair::between(None, [0, 1], a, b).motion
    }
    fn estimate<T: Depth>(
        a: &Frame<T>,
        b: &Frame<T>,
        aa: &[Plane],
        bb: &[Plane],
        div: usize,
    ) -> Self
    where
        image::Rgba<T>: image::Pixel<Subpixel = T>,
    {
        let (mut f, mut r) = rayon::join(|| solve(aa, bb), || solve(bb, aa));
        certify(&mut f, &r);
        certify(&mut r, &f);
        let reliable = f.v.iter().filter(|p| p.confidence > 0.32).count();
        let mut bins = [0i32; 32];
        let mut sum = 0usize;
        let mut n = 0;
        for (u, v) in a
            .as_raw()
            .chunks_exact(4)
            .zip(b.as_raw().chunks_exact(4))
            .step_by(31)
        {
            let y = |c: &[T]| ((c[0].code() + 2 * c[1].code() + c[2].code()) / 4) as i32;
            bins[(y(u) / 8) as usize] += 1;
            bins[(y(v) / 8) as usize] -= 1;
            sum += u[0].code().abs_diff(v[0].code()) as usize
                + u[1].code().abs_diff(v[1].code()) as usize
                + u[2].code().abs_diff(v[2].code()) as usize;
            n += 1;
        }
        let cut = reliable * 6 < f.v.len()
            || sum > n * 86
                && (reliable * 3 < f.v.len() * 2
                    || bins
                        .iter()
                        .map(|x| x.unsigned_abs() as usize)
                        .sum::<usize>()
                        > n);
        Self {
            f,
            b: r,
            cut,
            div: div as f32,
        }
    }
    pub fn motion(&self, x: f32, y: f32, backwards: bool) -> Vector {
        let grid = if backwards { &self.b } else { &self.f };
        grid.at(x / self.div, y / self.div).scale(self.div)
    }
    pub fn draw(&self, a: &RgbaImage, b: &RgbaImage, t: f32) -> RgbaImage {
        self.interpolate(a, b, t)
    }
    pub(crate) fn interpolate<T: Depth>(&self, a: &Frame<T>, b: &Frame<T>, t: f32) -> Frame<T>
    where
        image::Rgba<T>: image::Pixel<Subpixel = T>,
    {
        if self.cut {
            return if t < 0.5 { a.clone() } else { b.clone() };
        }
        let (left, right) =
            rayon::join(|| project(&self.f, t, 1.), || project(&self.b, 1. - t, -1.));
        let (w, h) = a.dimensions();
        let mut out = Frame::<T>::new(w, h);
        let columns = (0..w)
            .map(|x| Tap::new(x as f32 / self.div, left.w))
            .collect::<Vec<_>>();
        let pitch = w as usize * 4;
        out.as_mut()
            .par_chunks_mut(pitch)
            .enumerate()
            .with_min_len(6)
            .for_each(|(y, row)| {
                let ty = Tap::new(y as f32 / self.div, left.h);
                for (x, (z, &tx)) in row.chunks_exact_mut(4).zip(&columns).enumerate() {
                    let i = y * pitch + x * 4;
                    let (u, v) = (&a.as_raw()[i..i + 4], &b.as_raw()[i..i + 4]);
                    let same = distance(u, v);

                    let taps = left.taps(tx, ty);
                    let (l, r) = (left.mix(taps), right.mix(taps));
                    let mut d = if l.diff(r) < 2.5 {
                        let k = l.confidence / (l.confidence + r.confidence + 0.0001);
                        Vector {
                            x: l.x * k + r.x * (1. - k),
                            y: l.y * k + r.y * (1. - k),
                            confidence: l.confidence.max(r.confidence),
                        }
                    } else if l.confidence > r.confidence {
                        l
                    } else {
                        r
                    };
                    // Biased to a reliable single side in uncovered regions and over cuts.
                    if same == 0 && d.x.abs() + d.y.abs() < 0.2 {
                        z.copy_from_slice(u);
                        continue;
                    }
                    let (x, y) = (x as f32, y as f32);
                    let sample = |v: Vector| {
                        let v = v.scale(self.div);
                        (
                            colour(a, x - t * v.x, y - t * v.y),
                            colour(b, x + (1. - t) * v.x, y + (1. - t) * v.y),
                        )
                    };
                    let (mut from, mut to) = sample(d);
                    let mut err = distance(&from, &to);
                    // At a silhouette, a bilinearly averaged vector may fall between two
                    // unrelated motions. Compare actual photometric support for the
                    // unaveraged hypotheses. Consistent occluders can cross a static pixel.
                    if err > 28 || d.confidence < 0.14 {
                        let mut best = (err as f32).min(144.) + 32. * (1. - d.confidence);
                        let nearest = tx.closest + ty.closest * left.w;
                        for alt in [l, r, left.v[nearest], right.v[nearest]] {
                            if alt.confidence < 0.12 || d.diff(alt) < 0.35 {
                                continue;
                            }
                            let (u, v) = sample(alt);
                            let e = distance(&u, &v);
                            let cost = (e as f32).min(144.) + 32. * (1. - alt.confidence) + 3.;
                            if cost < best {
                                best = cost;
                                err = e;
                                from = u;
                                to = v;
                                d = alt
                            }
                        }
                    }
                    if d.confidence < 0.045 && err > 38 {
                        z.copy_from_slice(if t < 0.5 { u } else { v });
                        continue;
                    }

                    if same + 12 < err && same < 21 {
                        z.copy_from_slice(if t < 0.5 { u } else { v });
                        continue;
                    }
                    if err > 73 {
                        let score = l.confidence * (1. - t) - r.confidence * t;
                        z.copy_from_slice(if score >= 0. { &from } else { &to });
                    } else {
                        let q = ((err as f32 - 24.) / 49.).clamp(0., 1.);
                        let side = if (1. - t) * l.confidence >= t * r.confidence {
                            0.
                        } else {
                            1.
                        };
                        let k = t + q * (side - t);
                        for j in 0..4 {
                            z[j] = T::pack(from[j].float() * (1. - k) + to[j].float() * k + 0.5)
                        }
                    }
                }
            });
        out
    }
}
type Frame<T> = image::ImageBuffer<image::Rgba<T>, Vec<T>>;
pub(crate) trait Depth: image::Primitive + Sync + Send {
    fn code(self) -> u32;
    fn float(self) -> f32;
    fn pack(x: f32) -> Self;
    fn dist(a: Self, b: Self) -> u32;
}
impl Depth for u8 {
    fn code(self) -> u32 {
        self as u32
    }
    fn float(self) -> f32 {
        self as f32
    }
    fn pack(x: f32) -> Self {
        x as u8
    }
    fn dist(a: Self, b: Self) -> u32 {
        a.abs_diff(b) as u32
    }
}
impl Depth for u16 {
    fn code(self) -> u32 {
        (self as u32 + 128) / 257
    }
    fn float(self) -> f32 {
        self as f32
    }
    fn pack(x: f32) -> Self {
        x as u16
    }
    fn dist(a: Self, b: Self) -> u32 {
        (u32::from(a.abs_diff(b)) + 128) / 257
    }
}
#[inline]
fn distance<T: Depth>(a: &[T], b: &[T]) -> u32 {
    T::dist(a[0], b[0]) + T::dist(a[1], b[1]) + T::dist(a[2], b[2])
}
#[inline]
fn colour<T: Depth>(im: &Frame<T>, x: f32, y: f32) -> [T; 4]
where
    image::Rgba<T>: image::Pixel<Subpixel = T>,
{
    let (w, h) = (im.width() as usize, im.height() as usize);
    let (x, y) = (x.clamp(0., (w - 1) as f32), y.clamp(0., (h - 1) as f32));
    let (a, b) = (x as usize, y as usize);
    let (u, v) = (x - a as f32, y - b as f32);
    let i = a + b * w;
    let j = if a + 1 < w { i + 1 } else { i };
    let k = if b + 1 < h { w } else { 0 };
    let p = im.as_raw().as_chunks::<4>().0;
    std::array::from_fn(|q| {
        let line = |n: usize| p[i + n][q].float() * (1. - u) + p[j + n][q].float() * u;
        T::pack(line(0) * (1. - v) + line(k) * v + 0.5)
    })
}
