//! Match the camera's point spread, in sensor pixels. Never infer exposure
//! from timeline speed: a hold, reverse pass and a seek must look identical.
use super::{Print, PrintMap, smooth};
use crate::{
    homography::H,
    plane::{Optics, Plane},
};
use image::RgbaImage;

#[derive(Default)]
struct Width {
    votes: [f32; 32],
    mass: f32,
}
impl Width {
    // Integrate the edge up to the first opposing slope on either side.
    // For a Gaussian step, contrast / peak derivative ≈ sqrt(2π) σ.
    fn add(&mut self, y: impl Fn(i32) -> f32, slope: f32, cross: f32) {
        if slope.abs() < 5. || cross.abs() > slope.abs() * 0.58 {
            return;
        }
        let sign = slope.signum();
        let peak = slope.abs();
        let (l, r) = (y(0), y(1));
        let mut total = peak;
        for (step, start, mut last) in [(-1, 0, l), (1, 1, r)] {
            for k in 1..=7 {
                let next = y(start + k * step);
                let d = (next - last) * sign * step as f32;
                if k == 1 && (d > peak || (step < 0 && d == peak)) {
                    return;
                }
                if d < -1.5 || d > peak * 1.09 {
                    break;
                }
                total += d.max(0.);
                last = next;
            }
        }
        if total < 15. {
            return;
        }
        let cosine = peak / (peak * peak + cross * cross).sqrt();
        let bin = (3.989423 * cosine * total / peak).clamp(0., 30.99);
        let i = bin as usize;
        let vote = total.min(86.) * cosine;
        self.votes[i] += vote * (1. - bin.fract());
        self.votes[i + 1] += vote * bin.fract();
        self.mass += vote;
    }
    fn estimate(&self, fallback: f32) -> f32 {
        let mut area = 0.;
        let mut sum = 0.;
        // Trim tiny texture, ringing and wide ramps. Integrate a band of
        // quantiles rather than letting one edge choose a different mip.
        for (i, &v) in self.votes.iter().enumerate() {
            let k = ((area + v).min(0.82 * self.mass) - area.max(0.34 * self.mass)).max(0.);
            sum += k * i as f32;
            area += v;
        }
        let sigma = sum / (4.8 * self.mass).max(1.);
        fallback + (sigma - fallback) * smooth(self.mass / 710.)
    }
}

pub(super) fn measure(im: &RgbaImage, warp: H, span: [f32; 2]) -> [f32; 2] {
    let [w, h] = span;
    let (width, height) = im.dimensions();
    let (mut x, mut y) = (Width::default(), Width::default());
    // Sample the native image. Measuring the rectified atlas here would
    // count resampling blur twice when a sign recedes into the distance.
    let spacing = (w * h / 5600.).sqrt().max(1.);
    let nx = (w / spacing).round().clamp(2., 384.) as i32;
    let ny = (h / spacing).round().clamp(2., 384.) as i32;
    let stride = width as i32;
    let raw = im.as_raw();
    for j in 0..ny {
        let v = (j as f32 + 0.5) * (2. / ny as f32) - 1.;
        for i in 0..nx {
            let [u, b] = warp.at((i as f32 + 0.5) * (2. / nx as f32) - 1., v);
            let (l, t) = (u as i32, b as i32);
            if l < 7 || t < 7 || l + 8 >= width as i32 || t + 8 >= height as i32 {
                continue;
            }
            let origin = t * stride + l;
            let read = |off: i32| {
                let a = (origin + off) as usize * 4;
                (raw[a] as f32 * 0.299 + raw[a + 1] as f32 * 0.587) + raw[a + 2] as f32 * 0.114
            };
            let p = read(0);
            let dx = read(1) - p;
            let dy = read(stride) - p;
            if dx.abs() >= 5. {
                x.add(
                    read,
                    dx,
                    (read(stride) + read(stride + 1) - read(-stride) - read(1 - stride)) * 0.25,
                );
            }
            if dy.abs() >= 5. {
                y.add(
                    |o| read(o * stride),
                    dy,
                    (read(1) + read(1 + stride) - read(-1) - read(stride - 1)) * 0.25,
                );
            }
        }
    }
    let shared = (x.estimate(0.53) + y.estimate(0.53)) * 0.5;
    [x.estimate(shared), y.estimate(shared)]
}

fn velocity(a: &Plane, f: i64, im: &RgbaImage) -> Option<[f32; 2]> {
    let mid = |q| {
        H::new(crate::homography::sized(
            q,
            im.width() as f32,
            im.height() as f32,
        ))
        .at(0., 0.)
    };
    let start = mid(a.at(f - 1)?.q);
    let end = mid(a.at(f + 1)?.q);
    Some([(end[0] - start[0]) * 0.5, (end[1] - start[1]) * 0.5])
}

// A weak inscription loses its sharpest edges first. Compare actual
// exposures of the photographed word before attributing that loss to
// camera motion. Fast motion alone does not imply a long exposure.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Sweep {
    pub sigma: [f32; 2],
    pub step: [f32; 2],
    pub radius: i32,
}

pub(super) fn sweep(im: &RgbaImage, a: &Plane, f: i64, warp: H) -> Option<Sweep> {
    use super::{lum, read, rgb4};
    if !a.atlas.graded_paper
        || a.mesh.is_some()
        || a.optics != Optics::Lens
        || crate::homography::size(warp.quad())
            .into_iter()
            .all(|n| n >= 72.)
    {
        return None;
    }
    let velocity = velocity(a, f, im)?;
    let [dx, dy] = velocity;
    if dx.hypot(dy) < 3. {
        return None;
    }
    let old = &a.atlas.layers().ok()?.old;
    let [x, y] = warp.at(0., 0.);
    let [du, dv] = warp.inverse().at(x + dx, y + dy);
    let mut trials = [crate::homography::Contrast::default(); 5];
    for j in -5..=5 {
        for i in -9..=9 {
            let (u, v) = (i as f32 * 0.09, j as f32 * 0.16);
            let [x, y] = warp.at(u, v);
            let seen = lum(rgb4(read(im, x - 0.5, y - 0.5)));
            let stock = |t: f32| {
                let x = (1. + u + t * du) * old.width() as f32 * 0.5;
                let y = (1. + v + t * dv) * old.height() as f32 * 0.5;
                lum(rgb4(read(old, x - 0.5, y - 0.5)))
            };
            let mut integral = stock(0.);
            trials[0].add(integral, seen);
            for (k, trial) in trials.iter_mut().enumerate().skip(1) {
                let t = k as f32 / 9.;
                integral += stock(t) + stock(-t);
                trial.add(integral / (2 * k + 1) as f32, seen);
            }
        }
    }
    let baseline = trials[0].agreement().unwrap_or(0.);
    let (k, score) = trials
        .into_iter()
        .enumerate()
        .filter_map(|(k, t)| Some((k, t.agreement()?)))
        .max_by(|a, b| a.1.total_cmp(&b.1))?;
    // Standard deviation of an evenly exposed segment.
    let width = ((k * (k + 1)) as f32 / 3.).sqrt() / 9.;
    (score > 0.72 && score > baseline + 0.08).then(|| Sweep {
        sigma: velocity.map(|v| v.abs() * width),
        step: [du / 18., dv / 18.],
        radius: k as i32,
    })
}

pub(super) struct Filter<'a> {
    lo: &'a PrintMap,
    hi: &'a PrintMap,
    level: f32,
    weight: f32,
    delta: [f32; 2],
    local_limit: f32,
    texel: [f32; 2],
    transmission: f32,
}
impl<'a> Filter<'a> {
    pub fn new(
        im: &RgbaImage,
        a: &Plane,
        f: i64,
        print: &'a Print,
        warp: H,
        dims: [f32; 2],
        scale: f32,
        rotation: [f32; 2],
        presoft: f32,
        lens: &std::sync::OnceLock<[f32; 2]>,
    ) -> Option<Self> {
        if a.optics == Optics::Legacy {
            return None;
        }
        let [w, h] = crate::homography::size(warp.quad());
        let [cw, ch] = print.display;
        let rx = dims[0] * print.sharp.width() as f32 / (scale * w * cw);
        let ry = dims[1] * print.sharp.height() as f32 / (scale * h * ch);
        let step = rx.max(ry);
        let mut delta = [0.; 2];
        let mut local_limit = 0.;
        // Bilinear filtering of a 2x outline already integrates the native
        // pixel footprint. Reserve the ordinary anti-alias pass for minification.
        let mut sigma = if print.supersampled { 0.22 } else { 0.42 } * step;
        let mut transmission = 1.;
        if print.response.captured {
            // A photographed donor already includes the camera transfer.
            sigma = 0.5 * (step * step - 1.).max(0.).sqrt();
        } else if a.optics == Optics::Lens {
            let [sx, sy] = *lens.get_or_init(|| measure(im, warp, [w, h]));
            let small = smooth((45. - w.min(h)) / 31.);
            // Do not blur tiny photographic type as if it were a large,
            // sharply focussed print. The strokes themselves can become
            // too narrow to give a useful edge profile.
            let floor = if print.response.measured {
                0.45 + 0.24 * small
            } else {
                0.45 + 0.62 * small
            };
            let lens = (sx.min(sy) * 0.74 + sx.max(sy) * 0.26).max(floor);
            let lens = lens * (1. + 0.08 * smooth((lens - 1.6) / 1.25));
            let soft = if print.supersampled {
                // The discrete derivative of an ideal step has finite width.
                // Remove its variance before estimating additional lens blur.
                0.22 * step * step + 0.08
            } else {
                (presoft * presoft + 0.11).min(20.)
            };
            sigma = sigma.max(((lens * step).powi(2) - soft).max(0.).sqrt());
            let base = (dims[0] / w).max(dims[1] / h);
            transmission -= small * smooth((base - 1.) / 1.45) * 0.19;
            // When one direction has a wider edge response, integrate
            // across the actual direction of travel in texture space.
            let exposure = ((sx * sx - sy * sy).abs().sqrt() * 1.32).min(4.);
            local_limit = exposure.max(0.55) * step;
            if (sx - sy).abs() > 0.19
                && let Some(velocity) = velocity(a, f, im)
            {
                let speed = velocity[0].hypot(velocity[1]);
                if speed > 0.9 && (velocity[0].abs() - velocity[1].abs()) * (sx - sy) > 0. {
                    let length = exposure.min(speed * 0.36);
                    let center = warp.at(0., 0.);
                    let shift = warp.inverse().at(
                        center[0] + velocity[0] * length / speed,
                        center[1] + velocity[1] * length / speed,
                    );
                    let [x, y] = [
                        shift[0] * dims[0] * 0.5 / scale,
                        shift[1] * dims[1] * 0.5 / scale,
                    ];
                    let [si, co] = rotation;
                    delta = [(x * co + y * si) / cw, (y * co - x * si) / ch];
                }
            }
        }
        // The half-size triangle levels include bilinear reconstruction.
        let levels = &print.prefilter;
        let level = (sigma.hypot(0.5) / 0.6455)
            .log2()
            .clamp(0., levels.len() as f32);
        let at = |n: usize| if n == 0 { &print.sharp } else { &levels[n - 1] };
        Some(Self {
            lo: at(level.floor() as usize),
            hi: at(level.ceil() as usize),
            level,
            weight: level.fract(),
            delta,
            local_limit,
            texel: [
                1. / print.sharp.width() as f32,
                1. / print.sharp.height() as f32,
            ],
            transmission,
        })
    }
    // Adjust the optical spread while preserving exposure travel.
    pub(super) fn focus(&mut self, print: &'a Print, recovery: f32) {
        let level = (self.level - 0.46 * recovery).clamp(0., print.prefilter.len() as f32);
        let at = |n: usize| {
            if n == 0 {
                &print.sharp
            } else {
                &print.prefilter[n - 1]
            }
        };
        self.lo = at(level.floor() as usize);
        self.hi = at(level.ceil() as usize);
        self.weight = level.fract();
    }

    #[inline]
    pub fn sample(&self, u: f32, v: f32, travel: Option<[f32; 2]>) -> [f32; 4] {
        // A deforming surface has a different exposure direction per point.
        // Use that vector instead of the plane centre and integrate it once,
        // on the same filtered levels as the still print.
        let delta = if let Some([x, y]) = travel {
            let d2 = x * x + y * y;
            if d2 < 0.24 {
                [0.; 2]
            } else {
                let r = (self.local_limit / d2.sqrt()).min(1.);
                [x * r * self.texel[0], y * r * self.texel[1]]
            }
        } else {
            self.delta
        };
        let tap = |map: &PrintMap| {
            let w = map.width() as f32;
            let h = map.height() as f32;
            let x = u * w - 0.5;
            let y = v * h - 0.5;
            let p = map.sample(x, y);
            if delta == [0.; 2] {
                return p;
            }
            let [dx, dy] = [delta[0] * w, delta[1] * h];
            let a = map.sample(x - dx, y - dy);
            let b = map.sample(x + dx, y + dy);
            std::array::from_fn(|i| 0.4 * p[i] + 0.3 * (a[i] + b[i]))
        };
        let a = tap(self.lo);
        if self.weight < 0.002 {
            return a.map(|v| v * self.transmission);
        }
        let b = tap(self.hi);
        std::array::from_fn(|i| (a[i] + (b[i] - a[i]) * self.weight) * self.transmission)
    }
}
