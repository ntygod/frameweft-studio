//! With motion between the on and off frames, an isolated fit can follow
//! the background texture. Let nearby pixels propose colour and opacity,
//! then test each proposal on the centre pixel's own exposures.
use super::super::MAX_PAIRS;
use super::*;

#[derive(Clone, Copy, Default)]
struct Ink {
    premul: Rgb,
    alpha: f32,
    weight: f32,
}

#[derive(Clone, Copy, Default)]
struct Exposure {
    base: Rgb,
    delta: Rgb,
    precision: Rgb,
}

fn load(pairs: &[Pair], i: usize, curve: &space::Curve) -> [Exposure; MAX_PAIRS] {
    let mut data = [Exposure::default(); MAX_PAIRS];
    for (entry, pair) in data.iter_mut().zip(pairs) {
        let weight = 16. / (9. + pair.info.border_error.powi(2));
        for k in 0..3 {
            let b = curve.light(pair.clean.as_raw()[4 * i + k]);
            let m = curve.light(pair.marked.as_raw()[4 * i + k]);
            entry.base[k] = b;
            entry.delta[k] = m - b;
            // Approximate variance in light for quantised camera RGB.
            entry.precision[k] = weight * 105. / (m + 3.);
        }
    }
    data
}

// Parallax in just one shot must not turn into a movable piece of the
// background. Require a change in multiple observations. A one-pixel
// stroke may satisfy this by itself even if its 3x3 mean is nearly clear.
fn repeated(pairs: &[Pair], i: usize, w: usize, h: usize) -> bool {
    let x = (i % w).saturating_sub(1).min(w - 3);
    let y = (i / w).saturating_sub(1).min(h - 3);
    let mut hits = 0;
    for pair in pairs {
        let delta = |j| sub(read(&pair.marked, j), read(&pair.clean, j));
        let center = delta(i);
        let mut sum = [0.; 3];
        for v in y..y + 3 {
            for u in x..x + 3 {
                let d = delta(v * w + u);
                for k in 0..3 {
                    sum[k] += d[k];
                }
            }
        }
        if dot(center, center) > 3. * 14. * 14. || dot(sum, sum) > 3. * 54. * 54. {
            hits += 1;
        }
    }
    hits >= pairs.len().div_ceil(2).max(2)
}

fn cost(data: &[Exposure], ink: Ink) -> f32 {
    let mut total = 0.;
    for e in data {
        let mut rgb = 0.;
        for k in 0..3 {
            let diff = ink.premul[k] - ink.alpha * e.base[k] - e.delta[k];
            rgb += e.precision[k] * diff * diff;
        }
        total += rgb.min(3. * 32. * 32.);
    }
    total / (3. * data.len() as f32)
}

fn seed(pairs: &[Pair], i: usize, curve: &space::Curve) -> Ink {
    let (energy, spread) = space::strength(pairs, i);
    if energy < 2. || spread < 7. {
        return Ink::default();
    }
    let Some(fit) = space::estimate(pairs, i, curve, false, true) else {
        return Ink::default();
    };
    let alpha = fit.alpha.clamp(0., 1.);
    let premul = std::array::from_fn(|k| {
        (fit.delta[k] + alpha * fit.background[k]).clamp(-0.4, 255. * alpha + 0.4)
    });
    let mut q = Ink {
        premul,
        alpha,
        weight: 0.,
    };
    let data = load(pairs, i, curve);
    let err = cost(&data[..pairs.len()], q);
    q.weight = 1. / ((20. + err) * (1. + (20. / spread).powi(2)));
    q
}

fn vote(data: &[Exposure], field: &[Ink], w: usize, h: usize, i: usize, scale: f32) -> Ink {
    let x = i % w;
    let y = i / w;
    let mut ink = Ink::default();
    let mut add = |p: Ink| {
        if p.weight <= 0. {
            return;
        }
        let agreement = scale / (scale + cost(data, p));
        let weight = p.weight * agreement * agreement * agreement;
        ink.alpha += weight * p.alpha;
        ink.weight += weight;
        for k in 0..3 {
            ink.premul[k] += weight * p.premul[k];
        }
    };
    add(field[i]);
    for r in [1, 2, 3, 5, 8] {
        let ys = [y.wrapping_sub(r), y, y + r];
        let xs = [x.wrapping_sub(r), x, x + r];
        for v in ys {
            for u in xs {
                if (u != x || v != y) && v < h && u < w {
                    add(field[v * w + u])
                }
            }
        }
    }
    if ink.weight > 0. {
        ink.alpha /= ink.weight;
        ink.premul = ink.premul.map(|v| v / ink.weight);
    }
    ink
}

pub(super) fn solve(
    pairs: &[Pair],
    w: usize,
    h: usize,
    curve: &space::Curve,
    flags: &mut [u8],
) -> Vec<Estimate> {
    let first: Vec<_> = (0..w * h)
        .into_par_iter()
        .with_min_len(1024)
        .map(|i| seed(pairs, i, curve))
        .collect();
    let consensus: Vec<_> = (0..w * h)
        .into_par_iter()
        .with_min_len(256)
        .map(|i| {
            if !repeated(pairs, i, w, h) {
                return Ink::default();
            }
            let observations = load(pairs, i, curve);
            let data = &observations[..pairs.len()];
            let mut ink = vote(data, &first, w, h, i, 20.);
            if ink.weight > 0. {
                ink.weight = 1. / (20. + cost(data, ink));
            }
            ink
        })
        .collect();
    flags
        .par_iter_mut()
        .enumerate()
        .with_min_len(256)
        .map(|(i, flag)| {
            if consensus[i].weight == 0. {
                return Estimate::default();
            }
            let observations = load(pairs, i, curve);
            let data = &observations[..pairs.len()];
            let blank = cost(data, Ink::default());
            if blank < 12. {
                return Estimate::default();
            }
            let ink = vote(data, &consensus, w, h, i, 15.);
            let err = cost(data, ink);
            // An isolated weak vote on a moving edge is usually a piece
            // of the plate. Keep thin strokes with a clear direct match.
            if err > 4. && ink.alpha < 0.64 {
                let (x, y) = (i % w, i / w);
                let count = (y.saturating_sub(1)..=(y + 1).min(h - 1))
                    .map(|v| {
                        (x.saturating_sub(1)..=(x + 1).min(w - 1))
                            .filter(|&u| consensus[v * w + u].alpha > 0.035)
                            .count()
                    })
                    .sum::<usize>();
                if count < 4 {
                    return Estimate::default();
                }
            }
            if ink.alpha < 0.02 || err > blank * 0.84 {
                return if blank > 120. {
                    Estimate::UNKNOWN
                } else {
                    Estimate::default()
                };
            }
            if err > 16. || (ink.alpha - first[i].alpha).abs() > 0.03 {
                *flag = 128;
            }
            Estimate {
                background: [0.; 3],
                delta: ink.premul,
                alpha: ink.alpha,
                chroma: ink.alpha,
                residual: err.sqrt(),
            }
        })
        .collect()
}
