//! Direct registration against an immutable manual reference. Every patch is
//! extracted from the anchor, never from a previous resampling of the object.
//! This keeps forward and reverse passes deterministic and bounds drift.
use crate::model::Matte;
use image::GrayImage;
use rayon::prelude::*;

type P = [f32; 2];
fn add(a: P, b: P) -> P {
    [a[0] + b[0], a[1] + b[1]]
}
fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1]]
}
fn mul(a: P, b: f32) -> P {
    [a[0] * b, a[1] * b]
}
fn norm(a: P) -> f32 {
    a[0] * a[0] + a[1] * a[1]
}
fn rot(a: P, b: P) -> P {
    [a[0] * b[0] - a[1] * b[1], a[1] * b[0] + a[0] * b[1]]
}
fn conj(a: P) -> P {
    [a[0], -a[1]]
}

#[derive(Clone, Copy, Debug)]
pub struct Pose {
    pub center: P,
    // complex scale and rotation in square image pixels
    pub z: P,
}
impl Pose {
    pub(crate) fn apply(&self, u: P) -> P {
        add(self.center, rot(self.z, u))
    }
    pub fn scale(&self) -> f32 {
        norm(self.z).sqrt()
    }
    pub fn angle(&self) -> f32 {
        self.z[1].atan2(self.z[0]).to_degrees()
    }
    fn predict(self, prev: Self) -> Self {
        Self {
            center: add(self.center, mul(sub(self.center, prev.center), 0.88)),
            z: add(self.z, mul(sub(self.z, prev.z), 0.86)),
        }
    }
}
pub struct Estimate {
    pub pose: Pose,
    pub quality: f32,
    pub support: u16,
    pub grid: Vec<P>,
}
pub struct Pyramid(pub(crate) [GrayImage; 3]);
impl Pyramid {
    pub fn new(gray: GrayImage) -> Self {
        fn half(im: &GrayImage) -> GrayImage {
            let (w, h) = im.dimensions();
            let (n, m) = ((w / 2).max(1), (h / 2).max(1));
            let mut out = GrayImage::new(n, m);
            let row = |y: u32| {
                let i = (y * w) as usize;
                &im.as_raw()[i..i + w as usize]
            };
            // Drop a trailing odd row/column as before. Tight contiguous
            // pairs let the compiler vectorize without per-pixel clamping.
            for (y, dst) in out.as_mut().chunks_exact_mut(n as usize).enumerate() {
                let a = row(y as u32 * 2);
                let b = row((y as u32 * 2 + 1).min(h - 1));
                if w == 1 {
                    dst[0] = ((a[0] as u16 + b[0] as u16 + 1) / 2) as u8;
                    continue;
                }
                for ((p, top), bottom) in dst
                    .iter_mut()
                    .zip(a.as_chunks::<2>().0)
                    .zip(b.as_chunks::<2>().0)
                {
                    let sum = top[0] as u16 + top[1] as u16 + bottom[0] as u16 + bottom[1] as u16;
                    *p = ((sum + 2) / 4) as u8;
                }
            }
            out
        }
        let a = half(&gray);
        let b = half(&a);
        Self([gray, a, b])
    }
}
#[inline]
pub(crate) fn sample(im: &GrayImage, x: f32, y: f32) -> f32 {
    let u = x as usize;
    let v = y as usize;
    let w = im.width() as usize;
    let i = u + v * w;
    let data = im.as_raw();
    let a = data[i] as f32;
    let d = data[i + w] as f32;
    let k = x - u as f32;
    let top = a + (data[i + 1] as f32 - a) * k;
    let bot = d + (data[i + w + 1] as f32 - d) * k;
    top + (bot - top) * (y - v as f32)
}
const R: i32 = 5;
const COUNT: usize = ((R * 2 + 1) * (R * 2 + 1)) as usize;
#[derive(Clone)]
struct Pixel {
    l: f32,
    g: P,
}
pub(crate) struct Patch {
    pixels: Vec<Pixel>,
    h: [f32; 3],
    energy: f32,
}
impl Patch {
    pub(crate) fn create(im: &GrayImage, p: P) -> Option<Self> {
        let mut px = Vec::with_capacity(COUNT);
        let mut mean = 0.;
        let mut grad = [0., 0.];
        if p[0] < 7.
            || p[1] < 7.
            || p[0] + 8. >= im.width() as f32
            || p[1] + 8. >= im.height() as f32
        {
            return None;
        }
        for y in -R..=R {
            for x in -R..=R {
                let (x, y) = (p[0] + x as f32, p[1] + y as f32);
                let g = [
                    (sample(im, x + 1., y) - sample(im, x - 1., y)) * 0.5,
                    (sample(im, x, y + 1.) - sample(im, x, y - 1.)) * 0.5,
                ];
                let l = sample(im, x, y);
                mean += l;
                grad = add(grad, g);
                px.push(Pixel { l, g });
            }
        }
        grad = mul(grad, 1. / COUNT as f32);
        mean /= COUNT as f32;
        let (mut a, mut b, mut c, mut energy) = (0., 0., 0., 0.);
        for v in &mut px {
            v.l -= mean;
            v.g = sub(v.g, grad);
            energy += v.l * v.l;
            a += v.g[0] * v.g[0];
            b += v.g[0] * v.g[1];
            c += v.g[1] * v.g[1]
        }
        let det = a * c - b * b;
        if det < 25. * (a + c).max(1.) || energy < COUNT as f32 * 6. {
            return None;
        }
        Some(Self {
            pixels: px,
            h: [c / det, -b / det, a / det],
            energy,
        })
    }
    // Inverse-compositional translation step. Zero-mean patch gradients
    // eliminate constant brightness shifts without a second pass.
    pub(crate) fn align(&self, im: &GrayImage, mut q: P, z: P) -> Option<(P, f32)> {
        let bound = (z[0].abs() + z[1].abs()) * R as f32 + 0.1;
        let mut score = 0.;
        for _ in 0..9 {
            if q[0] < bound
                || q[1] < bound
                || q[0] + bound >= im.width() as f32 - 1.
                || q[1] + bound >= im.height() as f32 - 1.
            {
                return None;
            }
            let (mut rhs, mut sum, mut sumsq, mut dot) = ([0f32; 2], 0., 0., 0.);
            let mut i = 0;
            for y in -R..=R {
                let p = add(q, rot(z, [-(R as f32), y as f32]));
                for x in 0..2 * R + 1 {
                    let v = &self.pixels[i];
                    i += 1;
                    let t = sample(im, p[0] + x as f32 * z[0], p[1] + x as f32 * z[1]);
                    rhs = add(rhs, mul(v.g, v.l - t));
                    sum += t;
                    sumsq += t * t;
                    dot += t * v.l
                }
            }
            let energy = (sumsq - sum * sum / COUNT as f32).max(1.);
            score = dot / (self.energy * energy).sqrt();
            let [a, b, c] = self.h;
            let delta = [a * rhs[0] + b * rhs[1], b * rhs[0] + c * rhs[1]];
            let len = norm(delta);
            if len > 15. || !len.is_finite() {
                return None;
            }
            q = add(q, rot(z, delta));
            if len < 0.0025 {
                break;
            }
        }
        Some((q, score.min(1.)))
    }
}
struct Feature {
    u: P,
    levels: [Option<Patch>; 3],
}
#[derive(Clone, Copy)]
pub(crate) struct Pair {
    pub(crate) u: P,
    pub(crate) v: P,
    pub(crate) corr: f32,
}

impl Feature {
    fn search(&self, pyr: &Pyramid, pose: Pose, depth: usize) -> Option<Pair> {
        let expected = pose.apply(self.u);
        let mut v = expected;
        let mut corr = 0.;
        for i in (0..=depth).rev() {
            let Some(reference) = &self.levels[i] else {
                continue;
            };
            let div = (1 << i) as f32;
            let q = sub(mul(v, 1. / div), [0.5; 2]);
            if let Some((r, k)) = reference.align(&pyr.0[i], q, pose.z) {
                if k > 0.32 {
                    v = mul(add(r, [0.5; 2]), div);
                    if i == 0 {
                        corr = k
                    }
                }
            }
        }
        if corr < 0.67 || norm(sub(v, expected)) > 40. * 40. {
            None
        } else {
            Some(Pair { u: self.u, v, corr })
        }
    }
}
/// Confidence uses spatial support, residuals and match quality rather
/// than just counting pixels on a region's bounding box.
pub struct Tracker {
    samples: Vec<Feature>,
    size: P,
    previous: Pose,
    pose: Pose,
    age: usize,
    signature: Vec<i16>,
}
fn scene(im: &GrayImage) -> Vec<i16> {
    let mut a = vec![];
    for y in 0..16 {
        for x in 0..24 {
            a.push(
                im[(
                    (2 * x + 1) * im.width() / 48,
                    (2 * y + 1) * im.height() / 32,
                )][0] as i16,
            )
        }
    }
    a
}
impl Tracker {
    pub fn new(first: GrayImage, r: [f64; 4], matte: &Matte) -> Self {
        Self::build(first, r, matte, false)
    }
    pub fn lettering(first: GrayImage, r: [f64; 4], matte: &Matte) -> Self {
        Self::build(first, r, matte, true)
    }
    fn build(first: GrayImage, r: [f64; 4], matte: &Matte, letters: bool) -> Self {
        let (iw, ih) = first.dimensions();
        let (width, height) = (iw as f32, ih as f32);
        let origin = [
            (r[0] + r[2] * 0.5) as f32 * width,
            (r[1] + r[3] * 0.5) as f32 * height,
        ];
        let size = [r[2] as f32 * width, r[3] as f32 * height];
        let pose = Pose {
            center: origin,
            z: [1., 0.],
        };
        let w = size[0].round().max(1.) as u32;
        let h = size[1].round().max(1.) as u32;
        let mask = matte.raster(w, h);
        let pyr = Pyramid::new(first);
        let gray = &pyr.0[0];
        let signature = scene(gray);
        let mut ranked = vec![];
        let x0 = (r[0] * width as f64).round() as u32;
        let y0 = (r[1] * height as f64).round() as u32;
        let step = ((w * h) as f32 / 26000.).sqrt().ceil().max(1.) as usize;
        for j in (0..h).step_by(step) {
            for i in (0..w).step_by(step) {
                if mask[(i, j)][0] < 160 {
                    continue;
                }
                let (x, y) = (x0 + i, y0 + j);
                if x < 8 || y < 8 || x + 9 >= iw || y + 9 >= ih {
                    continue;
                }
                let (mut a, mut b, mut c) = (0f32, 0f32, 0f32);
                for v in y - 2..=y + 2 {
                    for u in x - 2..=x + 2 {
                        let dx = gray[(u + 1, v)][0] as f32 - gray[(u - 1, v)][0] as f32;
                        let dy = gray[(u, v + 1)][0] as f32 - gray[(u, v - 1)][0] as f32;
                        a += dx * dx;
                        b += dx * dy;
                        c += dy * dy;
                    }
                }
                let s = (a * c - b * b) / (a + c).max(1.);
                if s > 210. {
                    ranked.push((s, [x as f32 + 0.5, y as f32 + 0.5]));
                }
            }
        }
        ranked.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
        let radius = if letters {
            ((w * h) as f32 / 1000.).sqrt().clamp(2.5, 14.)
        } else {
            ((w * h) as f32 / 320.).sqrt().clamp(5., 44.)
        };
        let mut samples: Vec<Feature> = vec![];
        let mut cells = [0; 64];
        for (_, p) in ranked {
            let u = sub(p, origin);
            let cell = (((u[0] / size[0] + 0.5) * 8.) as usize).min(7)
                + 8 * (((u[1] / size[1] + 0.5) * 8.) as usize).min(7);
            if cell >= 64
                || cells[cell] >= (if letters { 10 } else { 4 })
                || samples.iter().any(|a| norm(sub(a.u, u)) < radius * radius)
            {
                continue;
            }
            let levels = std::array::from_fn(|i| {
                Patch::create(&pyr.0[i], sub(mul(p, 1. / (1 << i) as f32), [0.5; 2]))
            });
            if levels[0].is_some() {
                samples.push(Feature { u, levels });
                cells[cell] += 1;
                if samples.len() >= 100 {
                    break;
                }
            }
        }
        Self {
            samples,
            size,
            previous: pose,
            pose,
            age: 0,
            signature,
        }
    }
    #[cfg(test)]
    fn advance(&mut self, gray: GrayImage) -> Option<Estimate> {
        self.advance_from(gray, None)
    }
    pub(crate) fn advance_from(
        &mut self,
        gray: GrayImage,
        recovery: Option<([i32; 2], usize)>,
    ) -> Option<Estimate> {
        self.advance_verified(gray, recovery, |_, _| true)
    }
    /// Keep the previous pose and velocity intact when the caller's
    /// foreground check rejects an otherwise plausible geometric fit.
    pub(crate) fn advance_verified(
        &mut self,
        gray: GrayImage,
        recovery: Option<([i32; 2], usize)>,
        accept: impl FnOnce(Pose, &GrayImage) -> bool,
    ) -> Option<Estimate> {
        let signature = scene(&gray);
        let jump = signature
            .iter()
            .zip(&self.signature)
            .map(|(a, b)| (b - a).unsigned_abs() as u32)
            .sum::<u32>() as f32
            / signature.len() as f32;
        if jump > 46. {
            return None;
        }
        let pyr = Pyramid::new(gray);
        let lead = if let Some((delta, _)) = recovery {
            Pose {
                center: add(self.pose.center, delta.map(|x| x as f32)),
                z: self.pose.z,
            }
        } else {
            self.pose.predict(self.previous)
        };
        let found: Vec<_> = self
            .samples
            .par_iter()
            .with_min_len(12)
            .filter_map(|f| {
                let coarse = f.search(&pyr, lead, 2);
                if self.age > 0
                    && coarse.is_none_or(|p| p.corr < 0.84 || norm(sub(p.v, lead.apply(f.u))) > 16.)
                {
                    let close = f.search(&pyr, lead, 0);
                    if close.is_some_and(|p| p.corr > coarse.map_or(0., |a| a.corr) - 0.02) {
                        return close;
                    }
                }
                coarse
            })
            .collect();
        let len = self.samples.len();
        let min_count = (len as f32 * 0.30).ceil().max(5.) as usize;
        if found.len() < min_count {
            return None;
        }
        let tol = (norm(self.size).sqrt() * self.pose.scale() * 0.010).clamp(2.2, 5.0);
        let (pose, count, quality) = consensus(&found, self.size, self.pose, tol, len)?;
        if count < min_count || quality < 0.43 {
            return None;
        }
        if norm(sub(pose.center, lead.center)) > 42. * 42. || !(0.25..=4.0).contains(&pose.scale())
        {
            return None;
        }
        if recovery.is_some()
            && (quality < 0.58 || norm(sub(pose.center, lead.center)) > (tol * 3.).powi(2))
        {
            return None;
        }
        if !accept(pose, &pyr.0[0]) {
            return None;
        }
        let grid = deformation(&found, pose, self.size, tol);
        self.signature = signature;
        self.previous = if let Some((_, elapsed)) = recovery {
            // The next prediction wants a single step of motion.
            let step = 1. / elapsed as f32;
            Pose {
                center: sub(pose.center, mul(sub(pose.center, self.pose.center), step)),
                z: sub(pose.z, mul(sub(pose.z, self.pose.z), step)),
            }
        } else {
            self.pose
        };
        self.pose = pose;
        self.age += 1;
        Some(Estimate {
            pose,
            quality,
            support: count as u16,
            grid,
        })
    }
}

/// Deterministic two-point minimal hypotheses followed by robust, weighted
/// Procrustes fits. Spatially concentrated inliers are rejected.
pub(crate) fn consensus(
    points: &[Pair],
    size: P,
    prev: Pose,
    tol: f32,
    all: usize,
) -> Option<(Pose, usize, f32)> {
    let sep = norm(size) * 0.012;
    let maxerr = tol * tol;
    let mut best = None;
    let mut best_score = 0.;
    for (i, a) in points.iter().enumerate().take(26) {
        for b in points.iter().skip(i + 1).step_by(2) {
            let delta = sub(b.u, a.u);
            let len = norm(delta);
            if len < sep {
                continue;
            }
            let z = mul(rot(sub(b.v, a.v), conj(delta)), 1. / len);
            if norm(sub(z, prev.z)) > 0.065 * norm(prev.z) {
                continue;
            }
            let candidate = Pose {
                z,
                center: sub(a.v, rot(z, a.u)),
            };
            let score = points
                .iter()
                .map(|p| {
                    let e = norm(sub(candidate.apply(p.u), p.v)) / maxerr;
                    if e > 1. { 0. } else { p.corr * (1. - 0.5 * e) }
                })
                .sum::<f32>();
            if score > best_score {
                best_score = score;
                best = Some(candidate)
            }
        }
    }
    let mut model = best?;
    let mut count = 0;
    let mut confidence = 0.;
    for iter in 0..3 {
        let mut su = [0.; 2];
        let mut sv = [0.; 2];
        let mut z = [0.; 2];
        let mut radius = 0.;
        let mut n = 0.;
        let mut sum = 0.;
        count = 0;
        for p in points {
            let d = norm(sub(model.apply(p.u), p.v));
            if d > maxerr {
                continue;
            }
            let wt = (p.corr * p.corr) / (1. + d / maxerr * (iter as f32 + 1.));
            su = add(su, mul(p.u, wt));
            sv = add(sv, mul(p.v, wt));
            z = add(z, mul(rot(p.v, conj(p.u)), wt));
            radius += norm(p.u) * wt;
            n += wt;
            sum += p.corr * (1. - 0.35 * d / maxerr);
            count += 1;
        }
        if n < 1. || count < 4 {
            return None;
        }
        let spread = radius - norm(su) / n;
        if spread / n < norm(size) * 0.004 {
            return None;
        }
        let z = mul(sub(z, mul(rot(sv, conj(su)), 1. / n)), 1. / spread);
        model = Pose {
            z,
            center: mul(sub(sv, rot(z, su)), 1. / n),
        };
        confidence = (sum / count as f32) * (count as f32 / all as f32).sqrt();
    }
    Some((model, count, confidence.min(1.)))
}

/// Low-amplitude residuals are estimated only in cells supported by several
/// independent patches. Displacements are stored in mask-local coordinates.
fn deformation(points: &[Pair], pose: Pose, size: P, tol: f32) -> Vec<P> {
    let mut grid = vec![];
    let inv = mul(conj(pose.z), 1. / norm(pose.z));
    for y in 0..3 {
        for x in 0..3 {
            let mut delta = [0.; 2];
            let mut sum = 0.;
            for p in points {
                let motion = sub(p.v, pose.apply(p.u));
                if norm(motion) > tol * tol * 7.0 || p.corr < 0.76 {
                    continue;
                }
                let a = p.u[0] / size[0] + 0.5 - x as f32 * 0.5;
                let b = p.u[1] / size[1] + 0.5 - y as f32 * 0.5;
                let weight = p.corr * (1. - (a * a + b * b) * 4.5).max(0.).powi(3);
                delta = add(delta, mul(rot(inv, motion), weight));
                sum += weight;
            }
            let d = mul(delta, 1. / (sum + 1.5));
            grid.push([
                (d[0] / size[0]).clamp(-0.08, 0.08),
                (d[1] / size[1]).clamp(-0.08, 0.08),
            ]);
        }
    }
    if grid.iter().all(|p| norm(*p) < 0.000015) {
        return vec![];
    }
    grid
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recover_scaled_rotation_with_outliers() {
        let start = Pose {
            center: [300., 210.],
            z: [1., 0.],
        };
        let goal = Pose {
            center: [306., 204.],
            z: [1.04, -0.08],
        };
        let mut p = Vec::new();
        for x in -4..=4 {
            for y in -3..=3 {
                let u = [(x * 21) as f32, (y * 17) as f32];
                let mut v = goal.apply(u);
                if (x + 3 * y) % 3 == 0 {
                    v = add(v, [27., -15.])
                }
                p.push(Pair { u, v, corr: 0.94 })
            }
        }
        let (answer, inliers, score) = consensus(&p, [176., 120.], start, 3., p.len()).unwrap();
        assert!(inliers >= 40 && score > 0.68);
        assert!(norm(sub(answer.center, goal.center)) < 0.001);
        assert!((answer.scale() - goal.scale()).abs() < 0.001);
        assert!((answer.angle() - goal.angle()).abs() < 0.01);
    }
    #[test]
    fn flat_texture_and_cuts_stop() {
        let m = Matte {
            w: 80,
            h: 80,
            runs: (0..80).map(|y| [y, 0, 80]).collect(),
        };
        let mut t = Tracker::new(GrayImage::new(80, 80), [0., 0., 1., 1.], &m);
        assert!(t.advance(GrayImage::new(80, 80)).is_none());
        let dots = GrayImage::from_fn(80, 80, |x, y| {
            image::Luma([((x * 163 + y * y * 21) % 110) as u8])
        });
        let mut t = Tracker::new(dots, [0., 0., 1., 1.], &m);
        assert!(
            t.advance(GrayImage::from_pixel(80, 80, image::Luma([240])))
                .is_none()
        )
    }
}
