//! Separate the contribution of a partially hidden print from a smooth,
//! out-of-focus foreground. Work only on the small rectified guide.
//! In linear light I = T * print + (1 - T) * foreground.
use super::{Color, Field, add, average, d, dot, length, lerp, lum, mul, norm, smooth};

/// Low-contrast ink may disappear behind a similarly dark object without
/// appreciably changing luminance. Bound the *whole* reference palette,
/// including neutral colours and mixtures of ink and paper. This makes the
/// test insensitive to small registration errors and blur at a stroke.
#[derive(Debug)]
pub(super) struct Palette {
    limits: [(f32, f32); 3],
}

fn opponent(rgb: Color, k: usize) -> f32 {
    rgb[k] - rgb[(k + 1) % 3]
}

impl Palette {
    pub(super) fn new(points: &[Color]) -> Option<Self> {
        let mean = points.iter().copied().map(lum).sum::<f32>() / points.len() as f32;
        let variance = points.iter().map(|&p| (lum(p) - mean).powi(2)).sum::<f32>();
        if variance > 30. * 30. * points.len() as f32 {
            return None;
        }
        let limits = std::array::from_fn(|k| {
            let axis = points.iter().map(|&p| opponent(p, k)).collect::<Vec<_>>();
            let lo = super::quantile(axis.clone(), 0.01).min(0.);
            let hi = super::quantile(axis, 0.99).max(0.);
            (lo, hi)
        });
        Some(Self { limits })
    }

    pub(super) fn protect(
        &self,
        obs: &[Color],
        guide: &super::Guide,
        grid: &mut [Field],
        strength: f32,
    ) {
        let radius = guide.radius.min((guide.w / 12).max(2));
        let small = radius < guide.radius && guide.pigment.is_some();
        let mut limits = self.limits;
        if small {
            // Allow a bounded cast supported over the centre of an
            // already matched mark. Keep the outer occluder out.
            for (axis, (lo, hi)) in limits.iter_mut().enumerate() {
                let mut colors = Vec::new();
                for j in guide.h / 4..guide.h * 3 / 4 {
                    for i in guide.w / 4..guide.w * 3 / 4 {
                        colors.push(opponent(obs[j * guide.w + i], axis));
                    }
                }
                *lo = super::quantile(colors.clone(), 0.22).clamp(*lo - 7., *lo);
                *hi = super::quantile(colors, 0.78).clamp(*hi, *hi + 7.);
            }
        }
        let alien: Vec<_> = obs
            .iter()
            .map(|&p| {
                let mut excess = 0f32;
                for (k, &(lo, hi)) in limits.iter().enumerate() {
                    let c = opponent(p, k);
                    excess = excess.max(lo - c).max(c - hi);
                }
                smooth((excess - 0.5) / 7.)
            })
            .collect();
        // Demand a coherent patch first. Carry protection across small gaps
        // within it, including dark details indistinguishable from the sign.
        // On a single glyph the normal radius can span most of the
        // edit. Keep foreground support local to the measured edge.
        let near = average(&alien, guide.w, radius);
        if near.iter().filter(|&&x| x > 0.7).count() * 40 < grid.len() {
            return;
        }
        let coherent: Vec<_> = near
            .into_iter()
            .map(|v| smooth((v - 0.28) / 0.36))
            .collect();
        // On a small glyph the chroma sample covers a substantial part
        // of the remaining border. Include its two-pixel footprint
        // when the support was narrowed above.
        let reach = if radius < guide.radius {
            (2. / guide.div).round() as usize
        } else {
            0
        };
        let band = average(&coherent, guide.w, radius * 2 + reach);
        // In a very small, low-contrast mark the expansion can jump
        // across a bare strip and cover the next stem. Stop there if
        // this chroma footprint still fits the photographed substrate.
        let local = small.then(|| average(&alien, guide.w, 1));
        for (i, (cell, support)) in grid.iter_mut().zip(band).enumerate() {
            let edge = local.as_ref().map_or(1., |m| smooth(m[i] / 0.035));
            cell.lost = cell
                .lost
                .max(strength * smooth((support - 0.035) / 0.14) * edge);
        }
    }
}

fn linear(c: Color) -> Color {
    c.map(|v| v.max(0.).powi(2) / 255.)
}

/// Estimate transmission from high-frequency contrast, then alternate
/// a smooth foreground estimate and a bounded per-pixel colour-line fit.
/// Opaque foreground and fully exposed samples retain exact endpoints.
pub(super) fn fit(grid: &mut [Field], w: usize, pairs: &[(Color, Color)]) -> bool {
    let reference: Vec<_> = pairs
        .iter()
        .zip(grid.iter())
        .map(|(&(p, _), g)| add(mul(p, g.gain), g.bias))
        .collect();
    let signal: Vec<_> = reference.iter().copied().map(linear).collect();
    let mixed: Vec<_> = pairs.iter().map(|&(_, q)| linear(q)).collect();
    let high = |x: &[Color]| {
        let mut l = x.iter().copied().map(lum).collect::<Vec<_>>();
        let mean = average(&l, w, 2);
        for (v, s) in l.iter_mut().zip(mean) {
            *v -= s;
        }
        l
    };
    let a = high(&signal);
    let b = high(&mixed);
    let moment = |x: &[f32], y: &[f32]| {
        average(
            &x.iter().zip(y).map(|(x, y)| x * y).collect::<Vec<_>>(),
            w,
            3,
        )
    };
    let xx = moment(&a, &a);
    let yy = moment(&b, &b);
    let xy = moment(&a, &b);
    let hidden = xx
        .iter()
        .zip(&yy)
        .filter(|&(u, v)| *u > 60. && *v < 0.05 * *u)
        .count();
    if hidden * 14 < grid.len() {
        return false;
    }
    let err = average(
        &pairs
            .iter()
            .zip(&reference)
            .map(|(&(_, p), &q)| length(d(p, q)))
            .collect::<Vec<_>>(),
        w,
        3,
    );
    let mut mask = vec![0.; pairs.len()];
    for i in 0..mask.len() {
        let corr = xy[i] / ((xx[i] + 1.) * (yy[i] + 1.)).sqrt();
        let contrast = ((yy[i] + 0.05) / (xx[i] + 0.05)).sqrt();
        let flat = 1. - smooth((err[i] - 6.) / 31.);
        let stroke = contrast * smooth((corr - 0.06) / 0.75);
        mask[i] = (flat + (stroke - flat) * smooth((xx[i] - 4.) / 48.)).clamp(0., 1.);
    }
    let mut t = average(&mask, w, 1);
    let prior = average(&t, w, 3);
    let mut foreground = vec![[0.; 3]; mask.len()];
    let mut tmp = vec![0.; mask.len()];
    for _ in 0..3 {
        let mean = average(&t, w, 3);
        for (m, a) in tmp.iter_mut().zip(&t) {
            *m = (1. - a).powi(2);
        }
        let mass = average(&tmp, w, 3);
        for k in 0..3 {
            for i in 0..t.len() {
                tmp[i] = (mixed[i][k] - signal[i][k] * t[i]) * (1. - t[i]);
            }
            for (i, v) in average(&tmp, w, 3).into_iter().enumerate() {
                foreground[i][k] = v / (mass[i] + 0.0005);
            }
        }
        for i in 0..t.len() {
            let f = foreground[i];
            let ray = d(signal[i], f);
            let power = norm(ray);
            let alpha = (dot(ray, d(mixed[i], f)) / (3. * power + 0.3)).clamp(0., 1.);
            let trust = smooth((power - 50.) / 280.) * smooth((mass[i] - 0.016) / 0.1);
            tmp[i] = t[i] + (alpha - t[i]) * (0.92 * trust);
        }
        t = average(&tmp, w, 1);
        for (v, m) in t.iter_mut().zip(mean) {
            *v = v.clamp(m - 0.18, m + 0.18);
        }
    }
    let supported = average(
        &grid
            .iter()
            .map(|g| g.visible * (1. - g.lost))
            .collect::<Vec<_>>(),
        w,
        4,
    );
    for (i, g) in grid.iter_mut().enumerate() {
        let v = ((t[i] - 0.065) / 0.865).clamp(0., 1.);
        let opaque = supported[i] < 0.03 || v < 0.16 && prior[i] < 0.13;
        g.visible = if opaque { 0. } else { v };
        g.lost = 0.;
        g.foreground = Some((foreground[i].map(|c| (c.max(0.) * 255.).sqrt()), 0.));
    }
    true
}

// The original print is already present in the mixed pixel. Replace
// its contribution once, in the same light space as the compositor.
impl Field {
    #[inline]
    pub(super) fn composite_edge(
        self,
        bg: Color,
        base: Color,
        out: Color,
        ink: f32,
        plate: Color,
        light: impl Fn(Color) -> Color,
    ) -> (Color, f32) {
        let t = self.visible;
        let foreground = self.foreground.unwrap().0;
        let fg = light(foreground);
        let source = add(mul(plate, self.gain), self.bias);
        let behind = light(source);
        let ray = d(behind, fg);
        let power = dot(ray, ray);
        let measured = (dot(d(base, fg), ray) / power.max(1e-8)).clamp(0., 1.);
        let close = smooth((0.36 - (measured - t).abs()) / 0.24);
        let confidence = (power / (power + norm(fg) * 0.07 + 1e-5)) * close;
        let fraction = t + (measured - t) * confidence;
        // Near the dark side of a wide edge the spatial
        // estimate may extend beyond the mixed colour. Require
        // decoded evidence before introducing a bright stroke.
        let separation = length(d(source, foreground));
        let contrast = length(d(bg, foreground));
        let revealed = smooth((fraction - 0.21) / 0.31)
            .max(smooth((contrast - 9.) / 16.))
            .max(1. - smooth((separation - 12.) / 22.));
        // Foreground light is nonnegative. No original
        // channel can contribute more light than we see.
        let limit = (0..3)
            .map(|i| (bg[i] + 5.) / (source[i].max(0.) + 5.))
            .fold(1., f32::min);
        let exposed = revealed * smooth((limit - 0.4) / 0.24);
        let plane = lerp(lerp(base, fg, ink), out, fraction);
        (plane, exposed * smooth((fraction - 0.068) / 0.16))
    }
}
