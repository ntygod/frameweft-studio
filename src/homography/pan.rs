//! A fast pan can smear small print for a few frames. Test a short
//! exposure of the original chart in the observed direction of travel.
//! Search only translation near a pose bracketed by two real observations.
use super::*;
use crate::plane::Hit;

#[derive(Default, Clone, Copy)]
pub(crate) struct Contrast {
    n: f32,
    x: f32,
    y: f32,
    xx: f32,
    xy: f32,
    yy: f32,
}

impl Contrast {
    pub fn add(&mut self, x: f32, y: f32) {
        self.n += 1.;
        self.x += x;
        self.y += y;
        self.xx += x * x;
        self.xy += x * y;
        self.yy += y * y;
    }

    pub(crate) fn covariance(self) -> (f32, f32, f32) {
        let Self {
            n,
            x,
            y,
            xx,
            xy,
            yy,
        } = self;
        (xx - x * x / n, yy - y * y / n, xy - x * y / n)
    }
    pub fn agreement(self) -> Option<f32> {
        let n = self.n;
        let (a, b, covariance) = self.covariance();
        (a.min(b) >= 16. * n && b >= 0.25 * a && b <= 3. * a).then(|| covariance / (a * b).sqrt())
    }
}

impl Template {
    pub fn pan(&self, key: &GrayImage, frame: &Pyramid, a: Hit, b: Hit, f: i64) -> Option<Hit> {
        let dt = (b.f - a.f) as f32;
        let [w, h] = self.dims;
        let start = sized(a.q, w, h);
        let end = sized(b.q, w, h);
        let [x, y] = H::new(start).at(0., 0.);
        let [u, v] = H::new(end).at(0., 0.);
        let (dx, dy) = ((u - x) / dt, (v - y) / dt);
        let speed = dx.hypot(dy);
        let span = size(self.prior);
        let side = span[0].min(span[1]);
        if side >= 72. || speed < 3. || speed > 0.6 * side {
            return None;
        }
        let frac = (f - a.f) as f32 / dt;
        let seed = std::array::from_fn(|i| {
            std::array::from_fn(|k| start[i][k] + frac * (end[i][k] - start[i][k]))
        });
        if !valid(sized(seed, 1. / w, 1. / h)) {
            return None;
        }
        let prior = H::new(self.prior);
        let predicted = H::new(seed);
        let mut points = Vec::with_capacity(27 * 17);
        for j in -8..=8 {
            for i in -13..=13 {
                let (s, t) = (i as f32 * 0.11, j as f32 * 0.18);
                let [x, y] = prior.at(s, t);
                let mut l = 0.;
                for p in [-0.30, -0.15, 0., 0.15, 0.30] {
                    l += sample(key, [x + dx * p, y + dy * p])?;
                }
                points.push((
                    predicted.at(s, t),
                    l / 5.,
                    usize::from(s.abs().max(t.abs()) > 1.),
                ));
            }
        }
        // Agreement of the support must not hide a change of text.
        let measure = |du, dv| -> Option<f32> {
            let mut parts = [Contrast::default(); 2];
            for &([x, y], p, part) in &points {
                parts[part].add(p, sample(&frame.0[0], [x + du, y + dv])?);
            }
            let ink = parts[0].agreement()?;
            let surround = parts[1].agreement()?;
            (ink >= 0.70 && surround >= 0.55).then_some(0.75 * ink + 0.25 * surround)
        };
        let mut best = [0., 0.];
        let mut peak = 0.;
        for (step, radius) in [(1., (speed * 0.6).min(10.).ceil() as i32), (0.25, 2)] {
            let [x, y] = best;
            for j in -radius..=radius {
                for i in -radius..=radius {
                    let (s, t) = (x + step * i as f32, y + step * j as f32);
                    if let Some(v) = measure(s, t)
                        && v > peak
                    {
                        best = [s, t];
                        peak = v;
                    }
                }
            }
        }
        if peak < 0.72 {
            return None;
        }
        let q = seed.map(|[x, y]| [(x + best[0]) / w, (y + best[1]) / h]);
        let (score, support) = self.check(frame, q)?;
        (support >= 6).then_some(Hit {
            focus_match: false,
            f,
            q,
            // Combine independent patch support and the directional fit.
            // A bridged frame still belongs in the review range.
            score: (score * peak).sqrt().min(0.47),
            support,
            key: false,
        })
    }
}
