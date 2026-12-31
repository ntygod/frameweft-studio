//! Refine coarse scale bins against the reference, without accumulating drift.
use super::{Rect, RgbaImage};

/// The interior colour component of a printed badge can stop several pixels
/// short of its rim. Snap only if all four long edges have a common solid rim.
pub(crate) fn framed(im: &RgbaImage, r: Rect) -> Option<Rect> {
    let size = [im.width() as i32, im.height() as i32];
    let lengths = [r[2] * size[0] as f64, r[3] * size[1] as f64];
    let short = lengths[0].min(lengths[1]);
    if short < 20. || r[2] * r[3] > 0.21 {
        return None;
    }
    let radius = (short * 0.086).round().clamp(3., 12.) as i32;
    let mut edges = [0.; 4];
    let mut colors = [[0i32; 3]; 4];
    for side in 0..4 {
        let axis = side % 2;
        let sign = if side >= 2 { -1 } else { 1 };
        let origin = ((r[axis] + if side >= 2 { r[axis + 2] } else { 0. }) * size[axis] as f64)
            .round() as i32;
        let mut ridge = None;
        for d in -radius..=radius {
            let b = origin + sign * d;
            if b <= 0 || b >= size[axis] {
                continue;
            }
            let mut avg = [0; 3];
            let mut sq = 0;
            let mut good = 0;
            let mut energy = 0;
            for j in 0..32 {
                let v = ((r[1 - axis] * size[1 - axis] as f64
                    + lengths[1 - axis] * (j as f64 + 1.) / 33.) as u32)
                    .min(size[1 - axis] as u32 - 1);
                let at = |i: i32| {
                    if axis == 0 {
                        im[(i as u32, v)]
                    } else {
                        im[(v, i as u32)]
                    }
                };
                let inside = b - (sign < 0) as i32;
                let (a, z) = (at(inside), at(inside - sign));
                let mut diff = 0;
                for k in 0..3 {
                    let x = a[k] as i32;
                    avg[k] += x;
                    sq += x * x;
                    diff += (x - z[k] as i32).pow(2);
                }
                energy += diff.min(160 * 160);
                good += (diff >= 32 * 32) as i32;
            }
            let variance = sq - avg.iter().map(|v| v * v / 32).sum::<i32>();
            let score = energy as f32 * (1. - 0.025 * d as f32) / (1. + variance as f32 / 24576.);
            if good >= 29 && variance < 32 * 32 * 32 && ridge.is_none_or(|(v, _, _)| score > v) {
                ridge = Some((score, b, avg.map(|x| x / 32)))
            }
        }
        let (_, b, c) = ridge?;
        edges[side] = b as f64 / size[axis] as f64;
        colors[side] = c;
    }
    for k in 0..3 {
        let tone = colors.map(|c| c[k]);
        if tone.iter().max()? - tone.iter().min()? > 52 {
            return None;
        }
    }
    let [l, t, r, b] = edges;
    Some([l, t, r - l, b - t])
}

// A common border can account for most of the high-gradient stencil.
// Compare the printed interiors separately once registration has converged.
// Center each channel independently so exposure and tint changes are cheap.
pub(super) struct Interior {
    values: [[f32; 3]; 144],
    power: f32,
}
impl Interior {
    pub(super) fn sample(im: &RgbaImage, [x, y, w, h]: Rect) -> Self {
        let mut mean = [0.; 3];
        let mut values: [[f32; 3]; 144] = std::array::from_fn(|i| {
            let u = (x + (2.5 + (i % 12) as f64) * w / 16.) * im.width() as f64;
            let v = (y + (2.5 + (i / 12) as f64) * h / 16.) * im.height() as f64;
            let pixel = im[(u as u32, v as u32)];
            std::array::from_fn(|k| {
                mean[k] += pixel[k] as f32;
                pixel[k] as f32
            })
        });
        let mean = mean.map(|x| x / values.len() as f32);
        let mut power = 0.;
        for pixel in &mut values {
            for k in 0..3 {
                pixel[k] -= mean[k];
                power += pixel[k] * pixel[k];
            }
        }
        Self { values, power }
    }
    pub(super) fn agrees(&self, im: &RgbaImage, rect: Rect) -> bool {
        if self.power < 144. * 3. * 14. * 14. {
            return true;
        }
        let other = Self::sample(im, rect);
        let dot: f32 = self
            .values
            .iter()
            .flatten()
            .zip(other.values.iter().flatten())
            .map(|(a, b)| a * b)
            .sum();
        other.power > self.power * 0.025 && dot > 0.38 * (self.power * other.power).sqrt()
    }
}

struct Sample {
    x: f32,
    y: f32,
    channel: usize,
    value: f32,
    jac: [f32; 3],
}
pub(super) struct Patch {
    points: Vec<Sample>,
    moments: [[f32; 3]; 3],
    size: [f32; 2],
}

// The last coordinate is a change of radius, in analysis pixels.
fn step(m: [[f32; 4]; 3]) -> Option<[f32; 3]> {
    let [[a, b, c, x], [_, d, e, y], [_, _, f, z]] = m;
    let (d, e, y) = (d - b * b / a, e - c * b / a, y - x * b / a);
    let g = f - c * c / a - e * e / d;
    if d < 1. || g < 1. {
        return None;
    }
    let ds = (z - x * c / a - y * e / d) / g;
    let dy = (y - ds * e) / d;
    let dx = (x - ds * c - dy * b) / a;
    Some([dx, dy, ds])
}

impl Patch {
    pub(super) fn new(im: &RgbaImage, rect: Rect) -> Self {
        let [x, y, w, h] = std::array::from_fn(|i| {
            (rect[i] * if i % 2 == 0 { im.width() } else { im.height() } as f64) as f32
        });
        let (cx, cy) = (x + w * 0.5, y + h * 0.5);
        let radius = w.max(h) * 0.5;
        let mut points = vec![];
        let stride = ((w * h / 440.).sqrt().ceil() as u32).max(1);
        // Take the most informative colour channel in each small grid cell.
        // Leave the moving background just outside the box out of the fit.
        let (right, bottom) = ((x + w - 1.5) as u32, (y + h - 1.5) as u32);
        for v in ((y + 1.5) as u32..bottom).step_by(stride as usize) {
            for u in ((x + 1.5) as u32..right).step_by(stride as usize) {
                let mut best = None;
                let mut energy = 160.;
                for j in v..(v + stride).min(bottom) {
                    for i in u..(u + stride).min(right) {
                        for k in 0..3 {
                            let gx = (im[(i + 1, j)][k] as f32 - im[(i - 1, j)][k] as f32) * 0.5;
                            let gy = (im[(i, j + 1)][k] as f32 - im[(i, j - 1)][k] as f32) * 0.5;
                            let power = gx * gx + gy * gy;
                            if power <= energy {
                                continue;
                            }
                            let (dx, dy) = (i as f32 + 0.5 - cx, j as f32 + 0.5 - cy);
                            energy = power;
                            best = Some(Sample {
                                x: dx,
                                y: dy,
                                channel: k,
                                value: im[(i, j)][k] as f32,
                                jac: [gx, gy, (dx * gx + dy * gy) / radius],
                            });
                        }
                    }
                }
                points.extend(best)
            }
        }
        let mut moments = [[0.; 3]; 3];
        for p in &points {
            let q = &mut moments[p.channel];
            q[0] += 1.;
            q[1] += p.value;
            q[2] += p.value * p.value;
        }
        Self {
            points,
            moments,
            size: [w, h],
        }
    }
    pub(super) fn refine(&self, im: &RgbaImage, guess: Rect) -> Rect {
        if self.points.len() < 24 {
            return guess;
        }
        let [w, h] = self.size;
        let (iw, ih) = (im.width() as f32, im.height() as f32);
        let (x0, y0) = (
            (guess[0] + guess[2] * 0.5) as f32 * iw,
            (guess[1] + guess[3] * 0.5) as f32 * ih,
        );
        let k0 = (guess[2] as f32 * iw + guess[3] as f32 * ih) / (w + h);
        let (mut x, mut y, mut k) = (x0, y0, k0);
        let radius = w.max(h) * 0.5;
        let raw = im.as_raw();
        let pitch = 4 * im.width() as usize;
        let mut best = (f32::INFINITY, guess);
        let mut values = Vec::with_capacity(self.points.len());
        for iteration in 0..7 {
            let mut sums = [[0.; 2]; 3];
            values.clear();
            let mut m = [[0.; 4]; 3];
            let mut err = 0.;
            for p in &self.points {
                let (u, v) = (x + k * p.x - 0.5, y + k * p.y - 0.5);
                if u < 0. || v < 0. || u >= iw - 1. || v >= ih - 1. {
                    return best.1;
                }
                let i = v as usize * pitch + u as usize * 4 + p.channel;
                let (a, b) = (u - u.floor(), v - v.floor());
                let row = |o| raw[o] as f32 * (1. - a) + raw[o + 4] as f32 * a;
                let sample = row(i) * (1. - b) + row(i + pitch) * b;
                values.push(sample);
                sums[p.channel][0] += sample;
                sums[p.channel][1] += sample * sample;
            }
            // A new backing plate under translucent artwork changes per-channel
            // bias and contrast. Re-estimate both inside each geometric update.
            let norm: [_; 3] = std::array::from_fn(|i| {
                let [n, s, q] = self.moments[i];
                let [a, b] = sums[i];
                if n < 5. {
                    return [1., 0.];
                }
                let gain = ((q - s * s / n).max(1.) / (b - a * a / n).max(1.))
                    .sqrt()
                    .clamp(0.45, 2.2);
                [gain, (s - gain * a) / n]
            });
            for (p, &value) in self.points.iter().zip(&values) {
                let [gain, bias] = norm[p.channel];
                let residual = p.value - (gain * value + bias);
                let wt = 1. / (1. + residual * residual / 1600.);
                err += 1. - wt;
                for (j, &d) in p.jac.iter().enumerate() {
                    for t in j..3 {
                        m[j][t] += d * wt * p.jac[t]
                    }
                    m[j][3] += d * wt * residual;
                }
            }
            if err < best.0 {
                let (a, b) = (w * k, h * k);
                if x < a * 0.5 || y < b * 0.5 || x + a * 0.5 > iw || y + b * 0.5 > ih {
                    break;
                }
                best = (
                    err,
                    [(x - a * 0.5) / iw, (y - b * 0.5) / ih, a / iw, b / ih].map(f64::from),
                );
            }
            if iteration == 6 || err > best.0 * 1.08 {
                break;
            }
            for i in 0..3 {
                m[i][i] += 800.
            }
            let Some([dx, dy, ds]) = step(m) else {
                break;
            };
            if dx.abs().max(dy.abs()).max(ds.abs()) < 0.007 {
                break;
            }
            x += dx * k;
            y += dy * k;
            k += ds * k / radius;
            if (k / k0 - 1.).abs() > 0.13 || (x - x0).abs().max((y - y0).abs()) > 4. {
                break;
            }
        }
        best.1
    }
}
