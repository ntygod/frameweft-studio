//! On textured plates, a tiny misregistration can dominate a point fit.
//! Accumulate the normal equations for d = marked - clean = P - alpha * b.
//! Within a small part of one stroke both P and alpha should be similar.
use super::*;

#[derive(Default, Clone, Copy)]
struct Observation {
    b: Rgb,
    d: Rgb,
    stats: Moments,
    quiet: f32, // smallest change on any one exposure, squared
}

fn norm(a: Rgb) -> f32 {
    dot(a, a) / 3.
}

impl Observation {
    fn at(pairs: &[Pair], i: usize, side: usize) -> Self {
        let mut s = Self {
            quiet: f32::MAX,
            ..Default::default()
        };
        let n = 1. / pairs.len() as f32;

        for pair in pairs {
            let sample = |im: &image::RgbaImage| {
                if side == 1 {
                    return read(im, i);
                }
                let mut rgb = [0u32; 3];
                for y in 0..side {
                    let k = (i + y * im.width() as usize) * 4;
                    for p in im.as_raw()[k..k + side * 4].chunks_exact(4) {
                        for j in 0..3 {
                            rgb[j] += p[j] as u32
                        }
                    }
                }
                rgb.map(|v| v as f32 / (side * side) as f32)
            };
            let b = sample(&pair.clean);
            let d = sub(sample(&pair.marked), b);
            s.quiet = s.quiet.min(norm(d));
            for k in 0..3 {
                s.b[k] += b[k] * n;
                s.d[k] += d[k] * n;
            }
            s.stats.xx += norm(b) * n;
            s.stats.xy -= dot(b, d) * n / 3.;
            s.stats.yy += norm(d) * n;
        }
        s.stats.xx = (s.stats.xx - norm(s.b)).max(0.);
        s.stats.xy += dot(s.b, s.d) / 3.;
        s.stats.yy = (s.stats.yy - norm(s.d)).max(0.);
        s
    }
    fn error(&self, a: f32) -> f32 {
        self.stats.error(a)
    }
    fn color(&self, a: f32) -> Rgb {
        std::array::from_fn(|k| self.d[k] + self.b[k] * a)
    }
}

#[derive(Default, Clone, Copy)]
struct Moments {
    // Per-channel variance of clean pixels, negative covariance with
    // the change, and variance of the change across registered pairs.
    xx: f32,
    xy: f32,
    yy: f32,
}

impl Moments {
    fn error(self, a: f32) -> f32 {
        (self.yy + a * (self.xx * a - 2. * self.xy)).max(0.)
    }
}

// Keep only the sufficient statistics needed after the initial fit.
struct Patch {
    energy: f32,
    quiet: f32,
    stats: Moments,
}

// Check the shared graphic hypothesis on 5x5 means. Sub-pixel alignment
// errors largely cancel within a patch. Most of the signal must be
// explained by one physically possible slope per patch, and some of it
// must be supported by independently varying backgrounds.
fn support(pairs: &[Pair], w: usize, h: usize, eps: f32) -> Result<Vec<Patch>> {
    let low: Vec<_> = (0..w * h)
        .into_par_iter()
        .with_min_len(512)
        .map(|i| {
            let x = (i % w).saturating_sub(2).min(w - 5);
            let y = (i / w).saturating_sub(2).min(h - 5);
            let f = Observation::at(pairs, y * w + x, 5);
            Patch {
                energy: norm(f.d) + f.stats.yy,
                quiet: f.quiet,
                stats: f.stats,
            }
        })
        .collect();
    let mut all = 0.;
    let mut good = 0.;
    let mut independent = 0.;
    for p in &low {
        let mass = p.energy;
        if mass < eps.max(50.) {
            continue;
        }
        all += mass;
        let a = (p.stats.xy / (p.stats.xx + 0.0001)).clamp(0., 1.);
        if p.stats.error(a) < (eps * 1.6).min(0.20 * mass) {
            good += mass;
            if p.stats.xx > 40. {
                independent += mass
            }
        }
    }
    ensure!(
        all > 1. && good > 0.62 * all && independent > 0.08 * all,
        "参考中没有足够证据支持同一个固定图形，请换参考或分段处理"
    );
    Ok(low)
}

// Grow the search only where the local background has poor contrast.
// Pool neighbouring slopes and the difference between their means.
// Reject neighbours whose inferred premultiplied colour does not match.
fn seed(samples: &[Observation], w: usize, h: usize, i: usize, eps: f32, noise: f32) -> f32 {
    let f = samples[i];
    if norm(f.d) + f.stats.yy < eps * 0.8 {
        return 0.;
    }
    let mut xx = 0.;
    let mut xy = 0.;
    let mut total = 0.;
    let mut sure = 0.;
    let (x, y) = (i % w, i / w);
    for (r, step) in [(4, 1), (10, 2), (18, 3)] {
        for v in (y.saturating_sub(r)..=(y + r).min(h - 1)).step_by(step) {
            for u in (x.saturating_sub(r)..=(x + r).min(w - 1)).step_by(step) {
                let p = samples[v * w + u];
                let db = sub(p.b, f.b);
                let dd = sub(p.d, f.d);
                let var = p.stats.xx + 0.3 * norm(db);
                let cov = p.stats.xy - 0.1 * dot(db, dd);
                let a =
                    ((cov + f.stats.xy * 0.22) / (var + f.stats.xx * 0.22 + 0.001)).clamp(0., 1.);
                let cost = norm(sub(f.color(a), p.color(a)));
                let dist = (u.abs_diff(x).pow(2) + v.abs_diff(y).pow(2)) as f32;
                let weight = (eps * 3. / (eps * 3. + cost + 1.8 * p.error(a) + 0.45 * f.error(a)))
                    .powi(2)
                    / (1. + 0.08 * dist / (step * step) as f32);
                let strength = (p.quiet / (eps * 3.)).min(1.);
                sure += strength * weight;
                let balance = weight / (var + 1300.);
                xx += balance * var;
                xy += balance * cov;
                total += weight;
            }
        }
        if xx > 0.15 * total && total > 4. || f.quiet < eps {
            break;
        }
    }
    let strength = norm(f.d) + f.stats.yy;
    let weak = if strength > 18. * eps && f.quiet > eps * 2. {
        -1.
    } else {
        0.
    };
    if sure < 1. || f.quiet < eps * 0.45 && sure < total * 0.55 {
        return weak;
    }
    if xx < 0.003 * total {
        return -1.;
    }
    let a = (xy / xx).clamp(0., 1.);
    let residual = f.error(a).sqrt();
    if a < 0.04 || residual > noise * 3. || residual * residual > strength * 0.56 {
        return weak;
    }
    a
}

pub(super) fn solve(
    pairs: &[Pair],
    w: usize,
    h: usize,
    noise: f32,
    flags: &mut [u8],
) -> Result<Vec<Estimate>> {
    let eps = noise.clamp(4., 8.).powi(2);
    let low = support(pairs, w, h, eps)?;
    let samples: Vec<_> = (0..w * h)
        .into_par_iter()
        .with_min_len(2048)
        .map(|i| Observation::at(pairs, i, 1))
        .collect();
    let first: Vec<_> = (0..w * h)
        .into_par_iter()
        .with_min_len(256)
        .map(|i| seed(&samples, w, h, i, eps, noise))
        .collect();
    Ok(flags
        .par_iter_mut()
        .enumerate()
        .with_min_len(256)
        .map(|(i, flag)| {
            // Activity at one edge in just one exposure is usually parallax.
            let s = &low[i];
            let energy = s.energy;
            if energy < 16. || s.quiet < 6. && energy < 120. {
                return Estimate::default();
            }
            let mut q = consensus(&samples, &first, w, h, i, eps);
            if q.alpha <= 0. {
                return q;
            }
            let ratio = (s.stats.error(q.alpha) / (energy + eps * 0.4)).min(1.);
            if ratio > 0.4 && s.quiet < eps && energy < 500. {
                return Estimate::default();
            }
            if q.alpha < 0.45 && energy < 200. {
                let shrink = (energy / 80.).min(1.) * (1. - ratio).powi(2);
                q.alpha *= shrink;
                q.chroma = q.alpha;
                q.delta = q.delta.map(|v| v * shrink);
            }

            // Attenuate detached texture only if it lacks nearby changes
            // supported on every exposure. Ignore the strongest strokes.
            if s.quiet < eps * 6. {
                let (x, y) = (i % w, i / w);
                let mut support = 0.;
                let mut mass = 0.;
                for v in (y.saturating_sub(8)..=(y + 8).min(h - 1)).step_by(4) {
                    for u in (x.saturating_sub(8)..=(x + 8).min(w - 1)).step_by(4) {
                        let score = low[v * w + u].quiet;
                        support += (score / (eps * 3.2)).min(1.);
                        mass += 1.;
                    }
                }
                let confidence = (support / mass * 4.5).min(1.);
                if confidence < 0.4 {
                    return Estimate::default();
                }
                let gain = confidence.powi(3);
                q.alpha *= gain;
                q.chroma = q.alpha;
                q.delta = q.delta.map(|v| v * gain);
            }
            // The inverse still uses these coefficients. Preserve the weaker
            // evidence in the project so the editor can inspect it at any time.
            let p = samples[i];
            if q.alpha > 0.
                && (p.stats.xx < eps * 3.
                    || first[i] <= 0.
                    || p.error(q.alpha) > eps * 1.6
                    || s.stats.error(q.alpha) > eps)
            {
                *flag = 128;
            }
            q
        })
        .collect())
}

// Use a second, immutable pass. Evaluate every neighbouring model on
// this pixel's own exposures before letting it contribute colour.
fn consensus(
    samples: &[Observation],
    seed: &[f32],
    w: usize,
    h: usize,
    i: usize,
    eps: f32,
) -> Estimate {
    let f = samples[i];
    let alpha = seed[i];
    let q = if alpha <= 0. {
        Estimate {
            alpha,
            ..Default::default()
        }
    } else {
        Estimate {
            background: f.b,
            delta: f.d,
            alpha,
            chroma: alpha,
            residual: f.error(alpha).sqrt(),
        }
    };
    if q.alpha == 0. && f.stats.yy + norm(f.d) < eps * 0.4 {
        return q;
    }
    let (x, y) = (i % w, i / w);
    let mut out = Estimate::default();
    let mut total = 0.;
    let mut count = 0;
    let anchor = 3. * eps;
    let r = 5;
    for v in y.saturating_sub(r)..=(y + r).min(h - 1) {
        for u in x.saturating_sub(r)..=(x + r).min(w - 1) {
            let j = v * w + u;
            let p = samples[j];
            let a = seed[j];
            if a <= 0. {
                continue;
            }
            let diff = sub(f.color(a), p.color(a));
            let cost = norm(diff) + p.error(a) * 0.8 + f.error(a);
            if cost > 16. * anchor {
                continue;
            }
            let dist = (u.abs_diff(x).pow(2) + v.abs_diff(y).pow(2)) as f32;
            let weight = (anchor / (anchor + cost)).powi(2) / (1. + 0.08 * dist);
            let confidence = 0.35 + p.stats.xx / (p.stats.xx + 320.);
            let wa = weight * confidence;
            total += wa;
            count += usize::from(cost < 3. * anchor);
            out.alpha += wa * a;
            let color = p.color(a);
            for k in 0..3 {
                out.delta[k] += wa * color[k];
            }
        }
    }
    if total < 0.5 || count < 4 {
        return if q.alpha > 0. && f.quiet < eps * 3. && count < 3 {
            Estimate::default()
        } else {
            q
        };
    }
    let pooled = out.alpha / total;
    if q.alpha <= 0. && (count < 10 || f.error(pooled) > 7. * eps) {
        return q;
    }
    let keep = if q.alpha > 0. {
        (0.09 + f.stats.xx / (f.stats.xx + 320.) * 0.28).max(2. / (total + 2.))
    } else {
        0.
    };
    let a = pooled + (q.alpha - pooled) * keep;
    let delta = std::array::from_fn(|k| {
        let d = out.delta[k] / total - pooled * f.b[k];
        (1. - keep) * d + keep * f.d[k]
    });
    Estimate {
        alpha: a,
        chroma: a,
        background: f.b,
        delta,
        residual: f.error(a).sqrt(),
    }
}
