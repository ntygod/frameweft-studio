//! Subpixel registration of a line which stops matching under translation.
//! Fit to the clicked exposure on both sides. A predicted pose never writes a
//! key by itself. The low-resolution strip is usually not square-pixel.
use super::{Probe, Window};
use crate::plane::Quad;
use anyhow::Result;

#[derive(Clone, Copy)]
pub(super) struct Pose {
    // displacement in strip pixels, complex rotation/scale in source aspect
    pub shift: [f32; 2],
    z: [f32; 2],
}
impl Pose {
    pub const STILL: Self = Self {
        shift: [0., 0.],
        z: [1., 0.],
    };
    pub fn translation([x, y]: [f64; 2]) -> Self {
        Self {
            shift: [x as f32, y as f32],
            ..Self::STILL
        }
    }
    fn predict(self, last: Self) -> Self {
        Self {
            shift: std::array::from_fn(|i| {
                self.shift[i] + (self.shift[i] - last.shift[i]).clamp(-9., 9.)
            }),
            z: std::array::from_fn(|i| self.z[i] + (self.z[i] - last.z[i]).clamp(-0.06, 0.06)),
        }
    }
    #[inline]
    fn at(self, p: &Probe, x: f32, y: f32) -> [f32; 2] {
        let [a, b] = self.z;
        let [cx, cy] = p.center;
        [
            cx + self.shift[0] + a * x - b * y / p.aspect,
            cy + self.shift[1] + b * x * p.aspect + a * y,
        ]
    }
    pub fn quad(self, p: &Probe, h: usize) -> Quad {
        let [_, _, a, b] = p.area;
        crate::homography::CORNERS.map(|[u, v]| {
            let [x, y] = self.at(p, u * a as f32 * 0.5, v * b as f32 * 0.5);
            [(x + 0.5) / p.stride as f32, (y + 0.5) / h as f32]
        })
    }
    pub fn profile(self, p: &Probe, im: &[u8]) -> Vec<u8> {
        let [_, _, a, b] = p.area;
        let nx = ((a / b * 24.).round() as usize).clamp(24, 384);
        let mut out = Vec::with_capacity(24 * nx);
        for j in 0..24 {
            for i in 0..nx {
                let u = ((i as f32 + 0.5) / nx as f32 - 0.5) * a as f32;
                let v = ((j as f32 + 0.5) / 24. - 0.5) * b as f32;
                let [x, y] = self.at(p, u, v);
                let x = x.clamp(0., p.stride as f32 - 1.001);
                let y = y.clamp(0., (im.len() / p.stride) as f32 - 1.001);
                out.push((bilinear(im, p.stride, x, y) + 0.5) as u8);
            }
        }
        out
    }
}

#[inline]
fn bilinear(im: &[u8], w: usize, x: f32, y: f32) -> f32 {
    let (i, j) = (x as usize, y as usize);
    let row = j * w + i;
    let k = x - i as f32;
    let read = |u| im[u] as f32 * (1. - k) + im[u + 1] as f32 * k;
    let a = read(row);
    a + (read(row + w) - a) * (y - j as f32)
}

struct Point {
    x: f32,
    y: f32,
    l: f32,
    jac: [f32; 4],
}
struct Template {
    points: Vec<Point>,
    strength: f32,
    radius: f32,
}
impl Template {
    fn new(p: &Probe, im: &[u8]) -> Option<Self> {
        let w = p.stride;
        let mut points = Vec::with_capacity(p.offsets.len());
        let radius = p.area[2].max(p.area[3]) as f32 * 0.5;
        for (&k, &l) in p.offsets.iter().zip(&p.centered) {
            let (u, v) = (k % w, k / w);
            if u == 0 || u + 1 == w || v == 0 || k + w >= im.len() {
                continue;
            }
            let x = u as f32 - p.center[0];
            let y = v as f32 - p.center[1];
            let gx = (im[k + 1] as f32 - im[k - 1] as f32) * 0.5;
            let gy = (im[k + w] as f32 - im[k - w] as f32) * 0.5;
            let jac = [
                gx,
                gy,
                (gx * x + gy * y) / radius,
                (gy * x * p.aspect - gx * y / p.aspect) / radius,
            ];
            points.push(Point { x, y, l, jac });
        }
        if points.len() < 60 {
            return None;
        }
        let mean = points.iter().map(|v| v.l).sum::<f32>() / points.len() as f32;
        let mut strength = 0.;
        for v in &mut points {
            v.l -= mean;
            strength += v.l * v.l;
        }
        (strength > 144. * points.len() as f32).then_some(Self {
            points,
            strength,
            radius,
        })
    }

    // Normalized correlation handles a fade. Reweight large residuals when
    // computing the inverse-compositional step, then verify the entire line.
    fn fit(
        &self,
        p: &Probe,
        im: &[u8],
        mut pose: Pose,
        samples: &mut Vec<f32>,
    ) -> Option<(Pose, f32)> {
        let w = p.stride;
        let h = im.len() / w;
        let n = self.points.len() as f32;
        let mut best = (pose, 0.);
        for _ in 0..9 {
            samples.clear();
            let (mut sum, mut sq, mut dot) = (0., 0., 0.);
            for v in &self.points {
                let [x, y] = pose.at(p, v.x, v.y);
                if x < 0. || y < 0. || x >= (w - 1) as f32 || y >= (h - 1) as f32 {
                    return None;
                }
                let l = bilinear(im, w, x, y);
                sum += l;
                sq += l * l;
                dot += l * v.l;
                samples.push(l);
            }
            let var = sq - sum * sum / n;
            if var < (self.strength * 0.015).max(18. * n) {
                break;
            }
            let score = (dot / (self.strength * var).sqrt()).min(1.);
            if score > best.1 {
                best = (pose, score);
            }
            if score > 0.997 || score < best.1 - 0.04 || score < 0.16 {
                break;
            }
            let gain = (self.strength / var).sqrt();
            let mut h = [[0f32; 5]; 4];
            for (v, &l) in self.points.iter().zip(samples.iter()) {
                let residual = v.l - (l - sum / n) * gain;
                let weight = 1. / (1. + residual.abs() / 48.);
                for i in 0..4 {
                    let a = v.jac[i] * weight;
                    for j in i..4 {
                        h[i][j] += a * v.jac[j];
                    }
                    h[i][4] += a * residual;
                }
            }
            let Some([dx, dy, dr, ds]) = crate::homography::solve(h) else {
                break;
            };
            let step = dx * dx + dy * dy + dr * dr + ds * ds;
            if !(0.0002..=36.).contains(&step) {
                break;
            }
            let [a, b] = pose.z;
            pose.shift[0] += a * dx - b * dy / p.aspect;
            pose.shift[1] += b * dx * p.aspect + a * dy;
            pose.z[0] += (a * dr - b * ds) / self.radius;
            pose.z[1] += (a * ds + b * dr) / self.radius;
        }
        let (pose, score) = best;
        let scale = pose.z[0].hypot(pose.z[1]);
        (score >= 0.72 && (0.5..=2.).contains(&scale) && crate::plane::valid(pose.quad(p, h)))
            .then_some(best)
    }
}

pub(super) struct Track {
    pub from: i64,
    pub to: i64,
    pub hits: Vec<(Pose, f32)>,
}

pub(super) fn follow(
    win: &Window,
    p: &Probe,
    translation: &Track,
    mut check: impl FnMut() -> Result<()>,
) -> Result<Option<Track>> {
    let at = |f: i64| &win.strip[(f - win.first) as usize];
    let Some(template) = Template::new(p, at(win.t)) else {
        return Ok(None);
    };
    let [a, b] = win.motion_span;
    let mut refined = Track {
        from: win.t,
        to: win.t + 1,
        hits: vec![(Pose::STILL, 1.); (b - a) as usize],
    };
    let mut samples = Vec::with_capacity(template.points.len());
    let mut turned = 0;
    for d in [-1, 1] {
        let mut last = Pose::STILL;
        let mut next = win.t + d;
        let mut pred = if (translation.from..translation.to).contains(&next) {
            translation.hits[(next - a) as usize].0
        } else {
            last
        };
        while (a..b).contains(&next) {
            if next % 8 == 0 {
                check()?;
            }
            let Some((pose, score)) = template.fit(p, at(next), pred, &mut samples) else {
                break;
            };
            if (pose.z[0] - last.z[0]).hypot(pose.z[1] - last.z[1]) > 0.11 {
                break;
            }
            if (pose.z[0] - 1.).hypot(pose.z[1]) * template.radius > 1.4 {
                turned += 1;
            }
            refined.hits[(next - a) as usize] = (pose, score);
            refined.from = refined.from.min(next);
            refined.to = refined.to.max(next + 1);
            pred = pose.predict(last);
            last = pose;
            next += d;
        }
    }
    Ok(
        (turned >= 3 && refined.to - refined.from >= translation.to - translation.from)
            .then_some(refined),
    )
}
