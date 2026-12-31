//! Fit O = P + (1-a) B in the selected blend domain. Centre the samples
//! first, so neither the foreground colour nor a colour key is needed.
use super::{Layer, Matte, Pair, Rgb, luma, space};
use anyhow::{Result, ensure};
use rayon::prelude::*;
#[path = "coherent.rs"]
mod coherent;
#[path = "support.rs"]
mod support;

#[derive(Default, Clone, Copy)]
struct Estimate {
    background: Rgb,
    delta: Rgb,
    alpha: f32,
    chroma: f32,
    residual: f32,
}
impl Estimate {
    const UNKNOWN: Self = Self {
        alpha: -1.,
        chroma: 0.,
        background: [0.; 3],
        delta: [0.; 3],
        residual: 0.,
    };
    fn color(self) -> ([u8; 4], [u8; 4]) {
        let by = luma(self.background);
        let dy = luma(self.delta);
        let a = self.alpha;
        let c = self.chroma;
        let y = by * a + dy;
        let cc: Rgb = std::array::from_fn(|k| (self.background[k] - by) * c + (self.delta[k] - dy));
        // The exported straight RGB is constrained by the gamut. Preserve
        // the fitted coefficients separately for the inverse operation.
        let rgb = cc.map(|v| (y / a.max(0.018) + v / c.max(0.035)).round() as u8);
        let alpha = (a * 255.).round() as u8;
        let rgba = if alpha > 0 {
            [rgb[0], rgb[1], rgb[2], alpha]
        } else {
            [0; 4]
        };
        let coeff = [
            y.round() as u8,
            (128. + cc[2] * 0.564).round() as u8,
            (128. + cc[0] * 0.713).round() as u8,
            (c * 255.).round() as u8,
        ];
        (rgba, coeff)
    }
    fn linear_color(self, curve: &space::Curve) -> ([u8; 4], [u8; 4]) {
        let alpha = (self.alpha * 255.).round() as u8;
        let mut fg = [0, 0, 0, alpha];
        let mut inverse = [128, 128, 128, alpha];
        if alpha > 0 {
            for k in 0..3 {
                let color = self.background[k] + self.delta[k] / self.alpha;
                fg[k] = curve.code(color).round() as u8;
                // Quantising bright ink makes large errors when uncovering
                // dark surfaces. Store the premultiplied remainder for undo.
                let error =
                    self.delta[k] + alpha as f32 / 255. * (self.background[k] - curve.light(fg[k]));
                inverse[k] = (128. + 32. * error).round() as u8;
            }
        }
        (fg, inverse)
    }
}
fn read(im: &image::RgbaImage, i: usize) -> Rgb {
    let p = &im.as_raw()[4 * i..4 * i + 3];
    [p[0] as f32, p[1] as f32, p[2] as f32]
}
fn dot(a: Rgb, b: Rgb) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn sub(a: Rgb, b: Rgb) -> Rgb {
    std::array::from_fn(|k| a[k] - b[k])
}

fn pixel(pairs: &[Pair], i: usize, noise: f32, subsampled: bool) -> Estimate {
    let mut bg = [0.; 3];
    let mut delta = [0.; 3];
    let n = pairs.len() as f32;
    let mut energy = 0.;
    for pair in pairs {
        let b = read(&pair.clean, i);
        let d = sub(read(&pair.marked, i), b);
        energy += dot(d, d);
        for k in 0..3 {
            bg[k] += b[k];
            delta[k] += d[k];
        }
    }
    let strength = (energy / (3. * n)).sqrt();
    if strength < noise {
        return Estimate::default();
    }
    let bg = bg.map(|v| v / n);
    let delta = delta.map(|v| v / n);
    let (mut var, mut cov, mut vy, mut cy, mut vc, mut cc) = (0., 0., 0., 0., 0., 0.);
    for pair in pairs {
        let b = read(&pair.clean, i);
        let r = sub(b, bg);
        let d = sub(delta, sub(read(&pair.marked, i), b));
        let (ry, dy) = (luma(r), luma(d));
        let rc = r.map(|q| q - ry);
        let dc = d.map(|q| q - dy);
        var += dot(r, r);
        cov += dot(r, d);
        vy += ry * ry;
        cy += ry * dy;
        vc += dot(rc, rc);
        cc += dot(rc, dc);
    }
    // A repeated frame or identical backing contains no extra constraint.
    if var < n * 3. * (noise * 1.8).max(7.).powi(2) {
        return Estimate::UNKNOWN;
    }
    let joint = cov / var;
    // With 4:2:x, the boundaries in the luma and chroma planes need not
    // coincide. Shrink each least-squares solution towards the RGB fit when
    // the independent contrast in that plane is low (e.g. grey backings).
    let (ay, ac) = if subsampled {
        let prior = n * 22. * 22.;
        (
            (cy + joint * prior) / (vy + prior),
            (cc + joint * prior) / (vc + prior),
        )
    } else {
        (joint, joint)
    };
    if !(-0.12..=1.2).contains(&joint) {
        return Estimate::UNKNOWN;
    }
    let alpha = ay.clamp(0., 1.);
    let chroma = ac.clamp(0., 1.);
    if alpha.max(chroma) < 0.016 {
        return if strength <= noise * 2. {
            Estimate::default()
        } else {
            Estimate::UNKNOWN
        };
    }
    let mut energy = 0.;
    for pair in pairs {
        let b = read(&pair.clean, i);
        let d = sub(sub(read(&pair.marked, i), b), delta);
        let diff = sub(b, bg);
        let y = luma(diff) * (alpha - chroma);
        let err: Rgb = std::array::from_fn(|k| d[k] + diff[k] * chroma + y);
        energy += dot(err, err);
    }
    let residual = (energy / (3. * n)).sqrt();
    if residual > (noise * 2.25).max(10.) || residual > strength * 0.69 {
        return if strength < noise * 1.6 {
            Estimate::default()
        } else {
            Estimate::UNKNOWN
        };
    }
    Estimate {
        background: bg,
        delta,
        alpha,
        chroma,
        residual,
    }
}

fn linear_pixel(pairs: &[Pair], i: usize, noise: f32, curve: &space::Curve) -> Estimate {
    let (strength, spread) = space::strength(pairs, i);
    if strength < noise {
        return Estimate::default();
    }
    if spread < (noise * 1.8).max(7.) {
        return Estimate::UNKNOWN;
    }
    let Some(estimate) = space::estimate(pairs, i, curve, false, false) else {
        return Estimate::UNKNOWN;
    };
    if !(0.01..=1.2).contains(&estimate.alpha)
        || estimate.rms > (noise * 2.7).max(12.)
        || estimate.rms > strength * 0.8
    {
        return if strength <= noise * 1.8 {
            Estimate::default()
        } else {
            Estimate::UNKNOWN
        };
    }
    let alpha = estimate.alpha.min(1.);
    Estimate {
        background: estimate.background,
        delta: estimate.delta,
        alpha,
        chroma: alpha,
        residual: estimate.rms,
    }
}

// Denoise coefficients once, before any frame is rendered. Neighbours have
// to agree in the change against the plates, not just in the baked RGB.
fn refine(v: &[Estimate], i: usize, w: usize, h: usize, radius: usize, linear: bool) -> Estimate {
    let mut q = v[i];
    if q.alpha <= 0. && q.chroma <= 0. || radius == 0 {
        return q;
    }
    let (x, y) = (i % w, i / w);
    let mut sum = Estimate::default();
    let mut mass = 0.;
    let mut support = 0;
    let mut peak = 0f32;
    for row in y.saturating_sub(radius)..=(y + radius).min(h - 1) {
        for col in x.saturating_sub(radius)..=(x + radius).min(w - 1) {
            let p = v[row * w + col];
            if p.alpha <= 0. && p.chroma <= 0. {
                continue;
            }
            support += usize::from(p.alpha > 0.);
            peak = peak.max(p.alpha);
            // Two adjacent pixels on the same stroke have similar P even
            // when the background changes abruptly between them.
            let dc = if linear {
                std::array::from_fn(|k| {
                    q.delta[k] + q.alpha * q.background[k] - p.delta[k] - p.alpha * p.background[k]
                })
            } else {
                sub(q.delta, p.delta)
            };
            let distance = dot(dc, dc)
                + ((q.alpha - p.alpha) * 100.).powi(2)
                + ((q.chroma - p.chroma) * 100.).powi(2);
            if distance >= 1500. {
                continue;
            }
            let spatial = (row.abs_diff(y).pow(2) + col.abs_diff(x).pow(2)) as f32;
            let weight = (1. - distance / 1500.).powi(2)
                / (1. + 0.12 * spatial + 0.025 * p.residual * p.residual);
            mass += weight;
            sum.alpha += p.alpha * weight;
            sum.chroma += p.chroma * weight;
            for k in 0..3 {
                sum.background[k] += p.background[k] * weight;
                sum.delta[k] += p.delta[k] * weight;
            }
        }
    }
    // Quantisation noise in two plates can fit a convincing but tiny
    // coefficient. Require spatial support only in faint, low-contrast
    // areas. Keep neighbours of solid edges, fine bright lines and all
    // clean (unfiltered) observations.
    let extent = |x: usize, n: usize| (x + radius + 1).min(n) - x.saturating_sub(radius);
    if peak < 0.125
        && support * 3 < extent(x, w) * extent(y, h)
        && dot(q.delta, q.delta) < 3. * 12f32.powi(2)
    {
        return Estimate::default();
    }
    q.background = sum.background.map(|v| v / mass);
    q.delta = sum.delta.map(|v| v / mass);
    q.alpha = sum.alpha / mass;
    q.chroma = sum.chroma / mass;
    q
}

pub(super) fn solve(
    pairs: &[Pair],
    subsampled: bool,
    blend: Option<space::Basis>,
) -> Result<Layer> {
    let (w, h) = pairs[0].marked.dimensions();
    let n = (w * h) as usize;
    let noise =
        (pairs.iter().map(|p| p.info.border_error).sum::<f32>() / pairs.len() as f32 * 1.42 + 1.15)
            .clamp(2., 9.);
    let mut uncertain = vec![0; n];
    // Clean plates preserve the separate luma/chroma fit and the fast path.
    let linear = blend.as_ref().and_then(space::Basis::linear);
    // With several independent, well registered plates, light compression
    // alone need not switch a pixel fit to a neighbourhood estimate.
    let registered = pairs.len() >= 3
        && blend
            .as_ref()
            .is_some_and(|b| linear.is_some() || !b.review)
        && pairs
            .iter()
            .all(|p| p.info.border_error < 4. && p.info.shift.iter().all(|v| v.abs() < 0.2));
    let textured = noise > 3. && !registered;
    let noise = if noise <= 2. && linear.is_some() {
        1.05
    } else {
        noise
    };
    let pixels: Vec<_> = if textured {
        if let Some(curve) = linear {
            coherent::solve(pairs, w as usize, h as usize, curve, &mut uncertain)
        } else {
            support::solve(pairs, w as usize, h as usize, noise, &mut uncertain)?
        }
    } else if let Some(curve) = linear {
        (0..n)
            .into_par_iter()
            .with_min_len(2048)
            .map(|i| linear_pixel(pairs, i, noise, curve))
            .collect()
    } else {
        (0..n)
            .into_par_iter()
            .with_min_len(4096)
            .map(|i| pixel(pairs, i, noise, subsampled))
            .collect()
    };
    let mut errors: Vec<_> = pixels
        .iter()
        .filter(|v| v.alpha > 0.)
        .map(|v| v.residual)
        .collect();
    let visible = errors.len();
    let unresolved = pixels.iter().filter(|v| v.alpha < 0.).count();
    ensure!(
        visible >= 16 && visible * 1000 >= n && unresolved * 3 <= visible * 2 + 24,
        "背景差异不足或图形发生了变化。已解出 {visible} 个像素，另有 {unresolved} 个无法确定。请换用底色差异更大、图形完整的参考"
    );
    let residual_p95 = *errors
        .select_nth_unstable_by((visible - 1) * 95 / 100, f32::total_cmp)
        .1;
    let radius = if textured || residual_p95 < 1.2 {
        0
    } else if linear.is_some() {
        2
    } else {
        3
    };
    let mut rgba = vec![0; 4 * n];
    let mut inverse = [if linear.is_some() { 128 } else { 0 }, 128, 128, 0].repeat(n);
    rgba.par_chunks_exact_mut(4)
        .zip(inverse.par_chunks_exact_mut(4))
        .zip(uncertain.par_iter_mut())
        .enumerate()
        .with_min_len(1024)
        .for_each(|(i, ((out, inv), flag))| {
            let q = refine(&pixels, i, w as usize, h as usize, radius, linear.is_some());
            if q.alpha < 0. {
                *flag = 255;
                return;
            }
            if q.alpha == 0. && q.chroma == 0. {
                return;
            }
            let (fg, coeff) = match linear {
                Some(curve) => q.linear_color(curve),
                None => q.color(),
            };
            if fg[3].max(coeff[3]) >= 227 || fg[3] == 0 {
                *flag = 0;
            }
            out.copy_from_slice(&fg);
            inv.copy_from_slice(&coeff);
        });
    let (visible, peak) = rgba.chunks_exact(4).fold((0, 0u8), |(n, peak), p| {
        (n + usize::from(p[3] > 0), peak.max(p[3]))
    });
    ensure!(
        visible >= 16 && peak > 19,
        "图形与背景的差异太弱，请改选更清晰的参考"
    );
    let opaque = rgba
        .chunks_exact(4)
        .zip(inverse.chunks_exact(4))
        .filter(|(a, b)| a[3].max(b[3]) >= 227)
        .count();
    let mut references: Vec<_> = pairs.iter().map(|p| p.info.clone()).collect();
    if let Some(curve) = linear {
        for (info, pair) in references.iter_mut().zip(pairs) {
            info.evidence = space::evidence(pair, curve, &rgba);
            if let Some(e) = &info.evidence {
                ensure!(
                    e.pixels < 64 || e.pixels * 10 < visible || e.response > 0.35,
                    "参考帧 {} 和 {} 不支持同一图形，请核对有图与无图帧，或分开处理",
                    info.source[0],
                    info.source[1]
                );
            }
        }
    }
    Ok(Layer {
        w,
        h,
        blend,
        trim: None,
        rgba: Matte::new(rgba).into(),
        inverse: Matte::new(inverse).into(),
        inferred: uncertain.iter().filter(|&&v| v == 128).count(),
        uncertain: Matte::new(uncertain).into(),
        references,
        peak: peak as f32 / 255.,
        visible,
        opaque,
        unresolved,
        residual_p95,
    })
}
