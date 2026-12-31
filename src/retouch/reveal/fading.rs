//! A fading title can retain detail from the current exposure. Calibrate
//! against registered observations before inverting the mix. In particular,
//! a uniform opacity measured on asphalt may not fit a white car at all.
use super::*;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Signal {
    opacity: f32,
    weight: f32,
    pixels: usize,
    #[serde(
        default,
        rename = "lumaPixels",
        skip_serializing_if = "Option::is_none"
    )]
    luma_pixels: Option<usize>,
    #[serde(
        default,
        rename = "localPixels",
        skip_serializing_if = "Option::is_none"
    )]
    local_pixels: Option<usize>,
}

impl Signal {
    pub(super) fn valid(&self, area: u64) -> bool {
        self.pixels as u64 <= area
            && self.luma_pixels.is_none_or(|n| n <= self.pixels)
            && self.local_pixels.is_none_or(|n| n <= self.pixels)
            && (0.0..1.).contains(&self.opacity)
            && (0.0..=1.).contains(&self.weight)
    }
}

fn median(values: &mut [(f32, f32)]) -> f32 {
    let mid = values.len() / 2;
    let (_, m, _) = values.select_nth_unstable_by(mid, |a, b| a.1.total_cmp(&b.1));
    m.1
}

// A clean mix agrees in all three channels. Estimate the common opacity
// again using a robust fit around the median. A mismatch in registration
// should not determine the inverse for the whole title. Count the samples
// whose RMS error stays close to one code value before trusting a small
// amount of transmission.
fn refine(samples: &[[f32; 3]], start: f32) -> (f32, f32) {
    if samples.is_empty() {
        return (start, 0.);
    }
    let mut a = start;
    let mut accepted = 0;
    for _ in 0..3 {
        accepted = 0;
        let (mut sum, mut total) = (0., 0.);
        for &[cross, axis, change] in samples {
            let error = (change + a * (a * axis - 2. * cross)).max(0.) / 3.;
            let weight = (1. / (1. + error / (1.5 * 1.5))).powi(2) as f64;
            sum += weight * cross as f64;
            total += weight * axis as f64;
            accepted += usize::from(error < 1.3 * 1.3);
        }
        a = (sum / total) as f32;
    }
    let fraction = accepted as f32 / samples.len() as f32;
    let target = a.clamp(start - 0.015, start + 0.015).clamp(0., 1.);
    (
        start + (target - start) * (fraction / 0.06).min(1.),
        fraction,
    )
}

// In a subsampled source the colour of a stroke leaks across its
// boundary. Estimate the colour offset and noise on the stroke interiors.
// Use the lower quartile so that registration misses do not set the scale.
struct Residual {
    bias: Color,
    noise: f32,
}

impl Residual {
    fn fit(mut values: Vec<Color>) -> Self {
        let mid = values.len() / 2;
        let bias = std::array::from_fn(|c| {
            let (_, point, _) = values.select_nth_unstable_by(mid, |a, b| a[c].total_cmp(&b[c]));
            point[c].clamp(-4., 4.)
        });
        for v in &mut values {
            *v = sub(*v, bias).map(f32::abs);
        }
        let errors = values.as_flattened_mut();
        let (_, floor, _) = errors.select_nth_unstable_by(errors.len() / 4, f32::total_cmp);
        Self {
            bias,
            noise: *floor,
        }
    }

    fn detail(&self, change: Color, transmission: f32) -> Color {
        let energy = 3. * (5. * self.noise / transmission).powi(2);
        let y = [lum(change); 3];
        let tint = sub(change, y);
        let keep = |v, k| norm(v) / (norm(v) + k + 0.001);
        let signal = add(y, scale(tint, keep(tint, energy)));
        scale(signal, keep(signal, energy * 0.25))
    }
}

mod spatial;

pub(super) fn recover(
    fade: &ink::Fade,
    local: i64,
    view: &View,
    hole: &Hole,
    filled: &mut [Color],
    strength: &mut [f32],
    observed: impl Fn(usize) -> bool,
) -> Option<Signal> {
    let level = fade.level(local)?;
    let [left, top, width, height] = view.lettering;
    let w = width as usize;
    if level >= 0.97 || fade.width != w || fade.alpha.len() != w * height as usize {
        return None;
    }
    let edge = fade
        .edge
        .as_ref()
        .filter(|v| v.alpha.len() == fade.alpha.len());
    let rim = edge.filter(|r| !view.subsampled && r.luma.is_none());
    if rim.is_none() && level >= 0.9 {
        return None;
    }
    let sample = |i: usize| {
        let (x, y) = hole.xy(i);
        let (u, v) = (x.checked_sub(left)?, y.checked_sub(top)?);
        if u == 0 || u + 1 >= width || v == 0 || v + 1 >= height {
            return None;
        }
        let k = v as usize * w + u as usize;
        let coverage = fade.alpha[k];
        let core = coverage >= 250
            && [k - w, k + w, k - 1, k + 1]
                .iter()
                .all(|&j| fade.alpha[j] >= 230);
        Some((
            color(&view.image[(x - view.left, y - view.top)]),
            core,
            rim.map_or(coverage, |v| v.alpha[k]),
            k,
        ))
    };

    // For C = B + a(F - B), project (C - B) onto (F - B). Reject a
    // low-contrast sample, since its projected opacity is poorly determined.
    let ink = hole.ink;
    let mut pairs = Vec::new();
    let mut samples = Vec::new();
    for &i in &hole.pixels {
        if !observed(i) {
            continue;
        }
        let Some((pixel, true, _, _)) = sample(i) else {
            continue;
        };
        let base = filled[i];
        let axis = sub(ink, base);
        let d = norm(axis);
        if d > 90. * 90. {
            let change = sub(pixel, base);
            let cross = change[0] * axis[0] + change[1] * axis[1] + change[2] * axis[2];
            pairs.push((lum(base), cross / d));
            if rim.is_some() {
                samples.push([cross, d, norm(change)]);
            }
        }
    }
    // A thin stroke may have few well-aligned pixels for a single frame.
    // Allow 16 per quartile when most agree with the stroke's own curve.
    if pairs.len() < 64
        || (pairs.len() < 96
            && pairs
                .iter()
                .filter(|(_, a)| (a - level).abs() < 0.05)
                .count()
                * 3
                < pairs.len() * 2)
    {
        return None;
    }
    let q = pairs.len() / 4;
    let by_light = |a: &(f32, f32), b: &(f32, f32)| a.0.total_cmp(&b.0);
    let (low, _, rest) = pairs.select_nth_unstable_by(q, by_light);
    let pos = rest.len() - q - 1;
    let (_, _, high) = rest.select_nth_unstable_by(pos, by_light);
    let spread = (median(low) - median(high)).abs();
    let (opacity, precision) = refine(&samples, median(&mut pairs).clamp(0., 1.));
    // A brightness-dependent mix, disagreement with the stroke curve or
    // an almost opaque title would amplify noise or leave a ghost.
    let agreement = ((0.09 - (opacity - level).abs()) / 0.04).clamp(0., 1.);
    let precise =
        ((precision - 0.08) / 0.22).clamp(0., 1.) * ((0.96 - opacity) / 0.115).clamp(0., 1.);
    let calibrated = precise.max(((0.87 - opacity) / 0.32).clamp(0., 1.))
        * ((0.045 - spread) / 0.025).clamp(0., 1.);
    // Near the transparent end, the original frame already shows the
    // subject through the antialiased rim. Keep it there too, even when
    // the alignment of a passing window makes the quartiles disagree.
    let faint = ((0.18 - opacity.max(level)) / 0.10).clamp(0., 1.);
    let mut weight = calibrated.max(faint) * agreement;
    let mut opacity = opacity;
    let mut local_weight = 0.;
    if view.subsampled
        && weight < 0.97
        && level < 0.78
        && let Some((local, trust)) = spatial::measure(fade, view, hole)
        && (local - level).abs() < 0.25
        && trust > weight
    {
        local_weight = trust;
        let amount = ((trust - weight) / 0.25).min(1.);
        opacity += (local - opacity) * amount;
        weight = trust;
    }
    let luma = edge
        .and_then(|r| Some((&r.alpha, r.luma.as_ref()?)))
        .filter(|(alpha, l)| {
            view.subsampled && l.uncertainty.len() == alpha.len() && opacity < 0.84
        });
    if weight < 0.03 {
        return None;
    }
    let residual = view.subsampled.then(|| {
        let mut values = Vec::new();
        for &i in &hole.pixels {
            if observed(i)
                && let Some((pixel, true, _, _)) = sample(i)
            {
                let predicted = add(filled[i], scale(sub(ink, filled[i]), opacity));
                values.push(sub(pixel, predicted));
            }
        }
        let mut estimate = Residual::fit(values);
        // Neighbour mismatch is not camera noise when this exposure
        // independently supports the inverse.
        estimate.noise -= local_weight * (estimate.noise - 1.1).max(0.);
        estimate.bias = scale(estimate.bias, 1. - local_weight);
        estimate
    });
    let mut pixels = 0;
    let mut corrections = luma.map(|_| vec![Detail::default(); filled.len()]);
    for &i in &hole.pixels {
        let Some((pixel, core, coverage, k)) = sample(i) else {
            continue;
        };
        let (a, confidence) = if core {
            (opacity, weight)
        } else if rim.is_some() {
            (opacity * coverage as f32 / 255., weight)
        } else if coverage >= 250 {
            (
                opacity,
                (0.4 * weight)
                    .max(faint * agreement)
                    .max(0.82 * local_weight),
            )
        } else if faint > 0. {
            (opacity * coverage as f32 / 255., faint * agreement)
        } else {
            (0., 0.)
        };
        let tint = residual
            .as_ref()
            .map_or([0.; 3], |r| scale(r.bias, coverage as f32 / 255.));
        let ground = scale(sub(sub(pixel, tint), scale(ink, a)), 1. / (1. - a));
        let excess = ground
            .iter()
            .map(|&c| (-c).max(c - 255.))
            .fold(0., f32::max);
        let amount = confidence * (1. - excess / 18.).max(0.);
        if amount > 0. {
            let mut change = sub(ground, filled[i]);
            if let Some(r) = &residual {
                change = r.detail(change, 1. - a);
            } else if a > 0.55 && precise > 0. {
                // Half a quantisation step in the input can be several
                // levels in the recovered image at high opacity.
                let power = norm(change);
                change = scale(change, power / (power + 3. * (0.5 / (1. - a)).powi(2)));
            }
            filled[i] = add(filled[i], scale(change, amount));
            strength[i] = strength[i].max(amount);
            pixels += 1;
        }
        if !core
            && let Some((alpha, l)) = luma
            && let Some(detail) = &mut corrections
        {
            let fraction = opacity * alpha[k] as f32 / 255.;
            let fill = l.value(filled[i]);
            let dye = l.value(ink);
            let estimate = (l.value(pixel) - dye * fraction) / (1. - fraction);
            if !(0.0..=255.).contains(&estimate) {
                continue;
            }
            let delta = estimate - fill;
            let risk = l.uncertainty[k] as f32 / 255. * opacity;
            let noise = (7. + 1.2 * risk * (dye - fill).abs()) / (1. - fraction);
            detail[i] = Detail {
                delta,
                ratio: delta / noise,
                counted: amount > 0.,
            };
        }
    }
    let mut luma_pixels = None;
    if let Some(detail) = corrections {
        let trust = weight * ((0.84 - opacity) / 0.35).clamp(0., 1.);
        let (used, extra) = apply_luma(hole, &detail, filled, strength, trust);
        pixels += extra;
        luma_pixels = Some(used);
    }
    let mut local_pixels = None;
    if local_weight > 0. {
        let n = spatial::recover(
            fade,
            view,
            hole,
            filled,
            strength,
            opacity,
            local_weight,
            observed,
        );
        pixels = pixels.max(n);
        local_pixels = Some(n);
    }
    if pixels == 0 {
        return None;
    }
    Some(Signal {
        opacity,
        weight,
        pixels,
        luma_pixels,
        local_pixels,
    })
}

#[derive(Clone, Copy, Default)]
struct Detail {
    delta: f32,
    ratio: f32,
    counted: bool,
}

// Do not import the smeared chroma from the edge of a subsampled stroke.
// Only carry over a light or dark line supported by a neighbourhood. Keep
// the first pass immutable while voting so that scan direction is irrelevant.
fn apply_luma(
    hole: &Hole,
    detail: &[Detail],
    filled: &mut [Color],
    strength: &mut [f32],
    trust: f32,
) -> (usize, usize) {
    let w = hole.w;
    let mut extra = 0;
    let mut used = 0;
    for &i in &hole.pixels {
        let p = detail[i];
        if p.ratio == 0. || i < w || i + w >= detail.len() || i % w == 0 || i % w + 1 == w {
            continue;
        }
        let mut votes = 0.;
        for row in [i - w, i, i + w] {
            for q in &detail[row - 1..=row + 1] {
                votes += q.ratio.clamp(-1., 1.);
            }
        }
        let support = ((votes * p.ratio.signum() / 9. - 0.15) * 2.).clamp(0., 1.);
        let power = p.ratio.powi(2);
        let amount = trust * support * power / (1. + power);
        if amount > 0. {
            filled[i] = add(filled[i], [amount * p.delta; 3]);
            strength[i] = strength[i].max(amount);
            extra += usize::from(!p.counted);
            used += 1;
        }
    }
    (used, extra)
}
