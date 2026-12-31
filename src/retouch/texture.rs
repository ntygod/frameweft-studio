//! Subpixel continuation of a line across an occlusion. Estimate the
//! tangent from visible gradients only. Also compare the two sides of the
//! profile to avoid turning two different edges into a single stripe.
use super::*;
use rayon::prelude::*;

pub(super) struct Sum {
    stride: usize,
    rows: Vec<[f32; 3]>,
}
impl Sum {
    pub(super) fn new(w: usize, h: usize, mut value: impl FnMut(usize, usize) -> Color) -> Self {
        let stride = w + 1;
        let mut rows = vec![[0.; 3]; stride * (h + 1)];
        for y in 0..h {
            let mut acc = [0.; 3];
            for x in 0..w {
                acc = add(acc, value(x, y));
                let i = y * stride + x + 1;
                rows[i + stride] = add(rows[i], acc);
            }
        }
        Self { stride, rows }
    }
    pub(super) fn at(&self, x: usize, y: usize, r: usize) -> Color {
        let (l, t) = (x.saturating_sub(r), y.saturating_sub(r));
        let (r, b) = (
            (x + r + 1).min(self.stride - 1),
            (y + r + 1).min(self.rows.len() / self.stride - 1),
        );
        let row = |j: usize| {
            sub(
                self.rows[j * self.stride + r],
                self.rows[j * self.stride + l],
            )
        };
        sub(row(b), row(t))
    }
}

pub(super) fn error(a: Color, b: Color) -> f32 {
    let [r, g, b] = sub(a, b);
    ((r.abs() + g.abs() + b.abs()) / 3.).min(64.)
}

pub(crate) fn guide(
    w: usize,
    h: usize,
    data: &[Color],
    mask: &[f32],
    pixels: &[usize],
) -> Vec<Option<(Color, f32)>> {
    let tensor = Sum::new(w, h, |x, y| {
        let i = y * w + x;
        if x < 1
            || y < 1
            || x + 1 >= w
            || y + 1 >= h
            || [i, i - 1, i + 1, i - w, i + w]
                .iter()
                .any(|&j| mask[j] != 0.)
        {
            return [0.; 3];
        }
        let dx = lum(sub(data[i + 1], data[i - 1]));
        let dy = lum(sub(data[i + w], data[i - w]));
        let energy = dx * dx + dy * dy;
        let k = 1. / (energy + 100.).sqrt();
        [(dy * dy - dx * dx) * k, -2. * dx * dy * k, energy * k]
    });
    let line = |&i: &usize| {
        let (x, y) = (i % w, i / w);
        let mut m = tensor.at(x, y, 14);
        if m[2] < 320. || m[0].hypot(m[1]) < m[2] * 0.4 {
            m = tensor.at(x, y, 27);
        }
        let strength = m[0].hypot(m[1]) / m[2].max(1.);
        if m[2] < 64. || strength < 0.2 {
            return None;
        }
        let mid = 0.5 * m[1].atan2(m[0]);
        let mut total = 0.;
        let mut rgb = [0.; 3];
        let mut best = 80.;
        let sample = |u: f32, v: f32| {
            if u < 0. || v < 0. || u >= (w - 1) as f32 || v >= (h - 1) as f32 {
                return None;
            }
            let j = v as usize * w + u as usize;
            if [j, j + 1, j + w, j + w + 1].iter().any(|&k| mask[k] > 0.) {
                return None;
            }
            let row = |k| add(data[k], scale(sub(data[k + 1], data[k]), u.fract()));
            Some(add(row(j), scale(sub(row(j + w), row(j)), v.fract())))
        };
        for q in -3i32..=3 {
            let (v, u) = (mid + 0.055 * q as f32).sin_cos();
            let ray = |sign: f32| {
                for distance in 1..=52 {
                    let d = distance as f32;
                    let a = x as f32 + u * d * sign;
                    let b = y as f32 + v * d * sign;
                    if let Some(c) = sample(a, b)
                        && let Some(l) = sample(a - 3. * v, b + 3. * u)
                        && let Some(r) = sample(a + 3. * v, b - 3. * u)
                    {
                        return Some((c, l, r, d));
                    }
                }
                None
            };
            let (Some((a, l, r, s)), Some((b, ll, rr, t))) = (ray(-1.), ray(1.)) else {
                continue;
            };
            let contrast = error(l, r).min(error(ll, rr));
            let cost = 0.6 * error(a, b)
                + 0.20 * (error(l, ll) + error(r, rr))
                + 0.13 * (s + t)
                + 1.3 * q.abs() as f32
                - 0.06 * contrast;
            if cost > 30. {
                continue;
            }
            let k = (-0.32 * cost).exp();
            rgb = add(rgb, scale(add(scale(a, t), scale(b, s)), k / (s + t)));
            total += k;
            best = cost.min(best);
        }
        (total > 0.).then(|| {
            (
                scale(rgb, 1. / total),
                ((strength - 0.10) * 3.5).min(1.) * ((30. - best) / 15.).min(1.),
            )
        })
    };
    pixels.par_iter().map(line).collect()
}
