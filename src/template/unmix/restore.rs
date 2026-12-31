//! Undo only the supported foreground. Near opacity, inversion would
//! amplify a single code value into an arbitrary colour. Continue the
//! surrounding recovered plate at those pixels, with explicit review flags.
use super::{Clip, Layer, Rgb};
use crate::linear::Film;
use image::{Rgba, RgbaImage};

struct Level {
    width: usize,
    height: usize,
    // Weighted RGB, evidence mass, and second moment of luma. Keeping
    // variance here avoids a second pass over the entire source frame.
    samples: Vec<[f32; 5]>,
}
impl Level {
    fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            samples: vec![[0.; 5]; width * height],
        }
    }
    fn coarse(&self) -> Self {
        let mut next = Self::new(self.width.div_ceil(2), self.height.div_ceil(2));
        for (i, px) in self.samples.iter().enumerate() {
            let bin = &mut next.samples[i / self.width / 2 * next.width + i % self.width / 2];
            for k in 0..5 {
                bin[k] += px[k];
            }
        }
        next
    }
    fn read(&self, i: usize) -> Option<Rgb> {
        let q = self.samples[i];
        (q[3] > 0.).then(|| [q[0] / q[3], q[1] / q[3], q[2] / q[3]])
    }
    // Feed the coarse estimate back as missing evidence. Abruptly
    // switching levels on a nearly opaque pixel creates square seams.
    fn complete(&mut self, mass: f32) {
        if self.samples.len() == 1 || self.samples.iter().all(|s| s[3] >= mass) {
            return;
        }
        let mut next = self.coarse();
        next.complete(mass * 4.);
        self.borrow(&next, mass);
    }
    fn borrow(&mut self, next: &Level, mass: f32) {
        for (i, p) in self.samples.iter_mut().enumerate() {
            let missing = mass - p[3];
            if missing > 0.
                && let Some((bg, variance)) =
                    next.sample((i % self.width) as u32, (i / self.width) as u32, 2.)
            {
                for k in 0..3 {
                    p[k] += bg[k] * missing;
                }
                p[3] = mass;
                p[4] += (super::luma(bg).powi(2) + variance) * missing;
            }
        }
    }
    // Bilinear interpolation of weighted cell sums. Interpolating the
    // ratios would give a nearly opaque cell the same vote as clear plate.
    fn sample(&self, x: u32, y: u32, size: f32) -> Option<(Rgb, f32)> {
        let (u, v) = (
            ((x as f32 + 0.5) / size - 0.5).max(0.),
            ((y as f32 + 0.5) / size - 0.5).max(0.),
        );
        let (l, t) = (u as usize, v as usize);
        let (r, b) = ((l + 1).min(self.width - 1), (t + 1).min(self.height - 1));
        let (dx, dy) = (u.fract(), v.fract());
        let row = |j: usize| {
            let a = self.samples[j * self.width + l];
            let b = self.samples[j * self.width + r];
            std::array::from_fn::<f32, 5, _>(|k| a[k] + (b[k] - a[k]) * dx)
        };
        let (a, b) = (row(t), row(b));
        let s = a[3] + (b[3] - a[3]) * dy;
        (s > 0.0001).then(|| {
            let channel = |k: usize| (a[k] + (b[k] - a[k]) * dy) / s;
            let bg = std::array::from_fn(channel);
            let variance = (channel(4) - super::luma(bg).powi(2)).max(0.);
            (bg, variance)
        })
    }
}
// Flat backgrounds reveal even a slight colour fringe. Estimate the
// smoothness from actual unmarked pixels. Near a dense mark, consult
// only low-variance neighbourhoods on the same side of a colour edge.
struct Smooth {
    cells: Vec<(Rgb, f32)>,
    amount: f32,
    w: usize,
    h: usize,
}
impl Smooth {
    fn from_plate(full: &Level, coarse: &Level) -> Option<Self> {
        let mut total = 0.;
        let mut n = 0.;
        for (i, q) in full
            .samples
            .iter()
            .enumerate()
            .step_by((full.samples.len() / 1024).max(1))
        {
            if q[3] < 0.999
                || i % full.width + 3 >= full.width
                || i + 3 * full.width >= full.samples.len()
            {
                continue;
            }
            for j in [i + 3, i + 3 * full.width] {
                let v = full.samples[j];
                if v[3] < 0.999 {
                    continue;
                }
                total += super::luma([v[0] - q[0], v[1] - q[1], v[2] - q[2]])
                    .abs()
                    .min(15.);
                n += 1.;
            }
        }
        if n < 48. || total / n >= 4. {
            return None;
        }
        let cells = coarse
            .samples
            .iter()
            .map(|q| {
                let avg = [q[0], q[1], q[2]].map(|v| v / q[3].max(0.001));
                let var = (q[4] / q[3].max(0.001) - super::luma(avg).powi(2)).max(0.);
                (avg, q[3] / (36. + var))
            })
            .collect();
        Some(Self {
            cells,
            amount: ((4. - total / n) / 2.5).min(1.),
            w: coarse.width,
            h: coarse.height,
        })
    }
    fn guided(&self, x: u32, y: u32, base: Rgb, a: f32) -> Rgb {
        if a < 0.57 {
            return base;
        }
        let (u, v) = (x as f32 / 8. - 0.4375, y as f32 / 8. - 0.4375);
        let (i, j) = ((x / 8) as usize, (y / 8) as usize);
        let mut sum = [0.; 3];
        let mut weight = 0.;
        let radius = if a > 0.84 { 3 } else { 2 };
        let range = (12. + (a - 0.57) * 55.).powi(2);
        for row in j.saturating_sub(radius)..=(j + radius).min(self.h - 1) {
            for col in i.saturating_sub(radius)..=(i + radius).min(self.w - 1) {
                let (q, s) = self.cells[row * self.w + col];
                let diff =
                    (q[0] - base[0]).powi(2) + (q[1] - base[1]).powi(2) + (q[2] - base[2]).powi(2);
                if diff > 27. * range {
                    continue;
                }
                let space = (col as f32 - u).powi(2) + (row as f32 - v).powi(2);
                let k = s / ((1. + space * 0.5) * (1. + diff / (3. * range))).powi(2);
                weight += k;
                for k1 in 0..3 {
                    sum[k1] += q[k1] * k;
                }
            }
        }
        let mix = self.amount * ((a - 0.57) * 3.2).min(0.965);
        std::array::from_fn(|k| base[k] + mix * (sum[k] - weight * base[k]) / (weight + 0.0002))
    }
}

// Some plates (a tinted wall, sky, paper) have a predictable relation
// between brightness and chroma. Use this only if the uncovered pixels
// support it. Never impose a constant fill over a multicolour background.
struct ColorLine {
    mean_y: f32,
    mean_c: Rgb,
    slope: Rgb,
    strength: f32,
}
impl ColorLine {
    fn fit(plate: &Level) -> Option<Self> {
        let mut n = 0.;
        let (mut y, mut yy) = (0., 0.);
        let (mut c, mut yc, mut cc) = ([0.; 3], [0.; 3], [0.; 3]);
        for px in plate
            .samples
            .iter()
            .step_by((plate.samples.len() / 1500).max(1))
        {
            if px[3] < 0.999 {
                continue;
            }
            let l = super::luma([px[0], px[1], px[2]]);
            n += 1.;
            y += l;
            yy += l * l;
            for k in 0..3 {
                let v = px[k] - l;
                c[k] += v;
                yc[k] += l * v;
                cc[k] += v * v;
            }
        }
        if n < 100. {
            return None;
        }
        let mean_y = y / n;
        let mean_c = c.map(|v| v / n);
        let variance = (yy / n - mean_y * mean_y).max(0.);
        let mut error = 0.;
        let slope = std::array::from_fn(|k| {
            let cov = yc[k] / n - mean_y * mean_c[k];
            let slope = (cov / (variance + 16.)).clamp(-0.6, 0.6);
            error += (cc[k] / n - mean_c[k].powi(2) - slope * cov).max(0.);
            slope
        });
        let strength = (1. - error / 96.).max(0.);
        (strength > 0.).then_some(Self {
            mean_y,
            mean_c,
            slope,
            strength,
        })
    }
    fn regularize(&self, y: f32, chroma: Rgb, a: f32) -> Rgb {
        let predicted: Rgb =
            std::array::from_fn(|k| self.mean_c[k] + self.slope[k] * (y - self.mean_y));
        let error = (0..3)
            .map(|k| (chroma[k] - predicted[k]).abs())
            .fold(0., f32::max);
        let weight = self.strength * (a * 2. + 0.21).min(1.) * ((38. - error) / 17.).clamp(0., 1.);
        std::array::from_fn(|k| chroma[k] + weight * (predicted[k] - chroma[k]))
    }
}

// Inverting a bright graphic baked over a dark background can amplify a
// single 8-bit error by tens of levels in just one channel. Predict the
// marked RGB from the nearby plate, then fit a shared brightness correction
// and three smaller colour corrections. A channel without transmission
// carries no weight. The luma observation survives 4:2:0 chroma filtering.
fn exposed(
    curve: &super::Curve,
    fg: &[u8],
    inv: &[u8],
    observed: Rgb,
    near: Rgb,
    variance: f32,
    noise: f32,
) -> Rgb {
    let a = fg[3] as f32 / 255.;
    let t = 1. - a;
    let mut delta = [0.; 3];
    let mut gain = [0.; 3];
    let mut chroma = [0.; 3];
    let sigma = variance.sqrt();
    let spatial = (0.67 * sigma).clamp(4., 45.);
    let color = (0.2 * sigma).clamp(1.6, 12.).powi(2);
    let mut rhs = 0.;
    let mut power = 1. / spatial.powi(2);
    for k in 0..3 {
        let p = a * curve.light(fg[k]) + (inv[k] as f32 - 128.) / 32.;
        let pred = curve.code(p + t * curve.decode(near[k]));
        let slope = t * curve.slope(near[k]) / curve.slope(pred).max(0.06);
        let weight = slope / (4. * noise * noise + color * slope * slope);
        gain[k] = slope;
        delta[k] = observed[k] - pred;
        rhs += weight * delta[k];
        power += weight * slope;
        chroma[k] = weight * color;
    }
    let dy = super::luma(gain);
    let weight = 0.4 * dy / (noise * noise);
    let light = (rhs + weight * super::luma(delta)) / (power + weight * dy);
    std::array::from_fn(|k| {
        (near[k] + light + chroma[k] * (delta[k] - gain[k] * light)).clamp(0., 255.)
    })
}

impl Layer {
    /// Downsample premultiplied colour and alpha together. The display
    /// preview may be smaller than the source grid used for recovery.
    pub(super) fn scaled(&self, w: u32, h: u32) -> RgbaImage {
        let mut im = RgbaImage::from_raw(self.w, self.h, self.rgba.to_vec()).unwrap();
        if let Some(curve) = self.curve() {
            let light = image::Rgba32FImage::from_fn(self.w, self.h, |x, y| {
                let p = im[(x, y)];
                let a = p[3] as f32 / 255.;
                let ink = |k: usize| curve.light(p[k]) * a / 255.;
                Rgba([ink(0), ink(1), ink(2), a])
            });
            let tile = image::imageops::resize(&light, w, h, image::imageops::FilterType::Triangle);
            return RgbaImage::from_fn(w, h, |x, y| {
                let p = tile[(x, y)];
                let alpha = (p[3] * 255.).round() as u8;
                if alpha == 0 {
                    return Rgba([0; 4]);
                }
                let code = |k: usize| curve.code(255. * p[k] / p[3]).round() as u8;
                Rgba([code(0), code(1), code(2), alpha])
            });
        }
        for px in im.pixels_mut() {
            for k in 0..3 {
                px[k] = ((px[k] as u16 * px[3] as u16 + 127) / 255) as u8;
            }
        }
        let mut tile = image::imageops::resize(&im, w, h, image::imageops::FilterType::Triangle);
        for px in tile.pixels_mut() {
            if px[3] == 0 {
                *px = Rgba([0; 4]);
                continue;
            }
            let a = px[3] as f32 / 255.;
            for k in 0..3 {
                px[k] = (px[k] as f32 / a).round() as u8;
            }
        }
        tile
    }

    pub(in crate::template) fn undo(
        &self,
        dst: &mut RgbaImage,
        c: &Clip,
        t: i64,
        mut film: Option<&mut Film>,
    ) {
        let [x, y, w, h] = crate::vision::pixels(dst, c.region(t));
        let resized;
        let coeff;
        let reduced;
        let mut mask: Option<&[u8]> = self.trim.as_ref().map(|t| &t.mask[..]);
        let (rgba, inverse): (&[u8], &[u8]) = if (w, h) == (self.w, self.h) {
            (&self.rgba, &self.inverse)
        } else {
            resized = self.scaled(w, h);
            if let Some(coverage) = mask {
                let original =
                    image::GrayImage::from_raw(self.w, self.h, coverage.to_vec()).unwrap();
                reduced =
                    image::imageops::resize(&original, w, h, image::imageops::FilterType::Triangle);
                mask = Some(reduced.as_raw());
            }
            let src = RgbaImage::from_raw(self.w, self.h, self.inverse.to_vec()).unwrap();
            coeff = image::imageops::resize(&src, w, h, image::imageops::FilterType::Triangle);
            (resized.as_raw(), coeff.as_raw())
        };
        let mut plate = Level::new(w as usize, h as usize);
        let curve = self.curve();
        let noisy = self.residual_p95 > 1.2;
        for (i, (fg, inv)) in rgba
            .chunks_exact(4)
            .zip(inverse.chunks_exact(4))
            .enumerate()
        {
            let peak = fg[3].max(inv[3]);
            if peak >= 244 {
                continue;
            }
            let (u, v) = (x + i as u32 % w, y + i as u32 / w);
            let px = dst[(u, v)];
            let input = film.as_ref().map_or_else(
                || [px[0] as f32, px[1] as f32, px[2] as f32],
                |f| f.code(u, v),
            );
            let bg = if peak == 0 {
                input
            } else if let Some(curve) = curve {
                let a = fg[3] as f32 / 255.;
                std::array::from_fn(|k| {
                    let premul = a * curve.light(fg[k]) + (inv[k] as f32 - 128.) / 32.;
                    curve.code((curve.decode(input[k]) - premul) / (1. - a))
                })
            } else {
                let y = super::luma(input);
                let l = (y - inv[0] as f32) / (1. - fg[3] as f32 / 255.);
                let transmission = 1. - inv[3] as f32 / 255.;
                let b = (input[2] - y - (inv[1] as f32 - 128.) / 0.564) / transmission;
                let r = (input[0] - y - (inv[2] as f32 - 128.) / 0.713) / transmission;
                [l + r, l - (0.299 * r + 0.114 * b) / 0.587, l + b].map(|c| c.clamp(-10., 265.))
            };
            let transmission = 1. - peak as f32 / 255.;
            let weight = if curve.is_some() {
                transmission
            } else {
                transmission * transmission
            };
            plate.samples[i] = [
                bg[0] * weight,
                bg[1] * weight,
                bg[2] * weight,
                weight,
                super::luma(bg).powi(2) * weight,
            ];
        }
        let color = (noisy && curve.is_none())
            .then(|| ColorLine::fit(&plate))
            .flatten();
        let mut fine = plate.coarse();
        let mut middle = fine.coarse();
        let mut broad = middle.coarse();
        let smooth = (self.opaque > 0 && curve.is_none())
            .then(|| Smooth::from_plate(&plate, &broad))
            .flatten();
        if self.opaque > 0 {
            broad.complete(64. * 0.055);
            middle.borrow(&broad, 16. * 0.055);
            fine.borrow(&middle, 4. * 0.055);
        }
        for (i, (fg, inv)) in rgba
            .chunks_exact(4)
            .zip(inverse.chunks_exact(4))
            .enumerate()
        {
            let peak = fg[3].max(inv[3]);
            // Trim is a local choice of how much of the recovered plate
            // to reveal. Feeding it into the pyramid moves unpainted edges.
            let coverage = mask.map_or(255, |m| m[i]);
            if peak == 0 || coverage == 0 {
                continue;
            }
            let (u, v) = (i as u32 % w, i as u32 / w);
            let raw = plate.read(i);
            if let Some(curve) = curve {
                let prior = if noisy {
                    broad.sample(u, v, 8.)
                } else {
                    fine.sample(u, v, 2.)
                };
                let Some((avg, variance)) = prior.or(raw.map(|p| (p, 0.))) else {
                    continue;
                };
                let xy = (x + u, y + v);
                let input = film.as_ref().map_or_else(
                    || {
                        let p = dst[xy];
                        [p[0] as f32, p[1] as f32, p[2] as f32]
                    },
                    |f| f.code(xy.0, xy.1),
                );
                let noise = (self.residual_p95 * 0.39).clamp(0.55, 4.);
                let bg = exposed(curve, fg, inv, input, avg, variance, noise);
                let bg = if coverage == 255 {
                    bg
                } else {
                    std::array::from_fn(|k| {
                        let v = curve.decode(input[k]);
                        curve.code(v + (curve.decode(bg[k]) - v) * (coverage as f32 / 255.))
                    })
                };
                write(&mut dst[xy], xy.0, xy.1, bg, film.as_deref_mut());
                continue;
            }
            let local = if noisy {
                middle.sample(u, v, 4.)
            } else {
                fine.sample(u, v, 2.)
            };
            let far = if noisy || local.is_none() {
                broad.sample(u, v, 8.)
            } else {
                None
            };
            let Some((near, variance)) = local.or(far).or(raw.map(|p| (p, 0.))) else {
                continue;
            };
            let distant = far.map_or(near, |p| p.0);
            let texture = raw.unwrap_or(near);
            let (ly, fy, ty) = (
                super::luma(near),
                super::luma(distant),
                super::luma(texture),
            );
            let a = peak as f32 / 255.;
            // A uniform denoiser smears texture that actually survived
            // transmission. Keep detail when its measured variance exceeds
            // the noise amplified by the inverse at this opacity.
            let noise = self.residual_p95.clamp(1.3, 6.) * (1. + 0.52 * a / (1. - a).max(0.1));
            let detail = (1. - noise * noise / variance.max(1.)).max(0.)
                * ((variance.sqrt() - 8.) / 16.).clamp(0., 1.);
            let floor = if noisy {
                (0.72 - 1.15 * a).max(0.06)
            } else {
                (1. - 1.1 * a).max(0.15)
            };
            let keep = floor + (1. - floor) * detail;
            let y1 = ly + (ty - ly) * keep;
            let mix = if noisy {
                (1. - a * 2.5).max(0.06).max(detail * (0.88 - 0.46 * a))
            } else {
                keep
            };
            let chroma =
                std::array::from_fn(|k| (distant[k] - fy) * (1. - mix) + (texture[k] - ty) * mix);
            let chroma = color
                .as_ref()
                .map_or(chroma, |q| q.regularize(y1, chroma, a));
            let bg = chroma.map(|v| (y1 + v).clamp(0., 255.));
            let bg = smooth.as_ref().map_or(bg, |q| q.guided(u, v, bg, a));
            let bg = if coverage == 255 {
                bg
            } else {
                let input = film.as_ref().map_or_else(
                    || {
                        let p = dst[(x + u, y + v)];
                        [p[0] as f32, p[1] as f32, p[2] as f32]
                    },
                    |f| f.code(x + u, y + v),
                );
                std::array::from_fn(|k| input[k] + (bg[k] - input[k]) * (coverage as f32 / 255.))
            };
            write(
                &mut dst[(x + u, y + v)],
                x + u,
                y + v,
                bg,
                film.as_deref_mut(),
            );
        }
    }
}
fn write(px: &mut Rgba<u8>, u: u32, v: u32, bg: Rgb, film: Option<&mut Film>) {
    if let Some(f) = film {
        f.tint(u, v, px, f.space.light(bg), 1.);
    } else {
        for k in 0..3 {
            px[k] = bg[k].round() as u8;
        }
    }
}
