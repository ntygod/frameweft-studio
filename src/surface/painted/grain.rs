//! Isolated paint on a textured surface. Use exposed material on both sides
//! of a stroke to estimate the grain direction and any transmitted colour.
use super::*;

// Dark knots can have the same brightness as a blue inscription. Compare
// hue as well, allowing the whole pigment to move with the illumination.
pub(super) fn distance(p: Color, ink: Color) -> f32 {
    let delta = d(p, ink);
    let gray = delta.iter().sum::<f32>() / 3.;
    (norm(delta) + 5. * norm(d(delta, [gray; 3]))).sqrt()
}

// A bright stripe of varnish should not truncate a stroke. Look for a
// distinct pigment on the inside of the whole quad before fitting a band.
pub(super) fn isolated(chart: &Chart, raw: &[Color], ink: Color, close: f32, auto: bool) -> bool {
    let Chart { w, h, pad } = *chart;
    let (mut hits, mut similar, mut border, mut core) = (0, 0, 0, 0);
    let mut columns = vec![0; w];
    for (i, &p) in raw.iter().enumerate() {
        if !chart.inside(i) {
            continue;
        }
        let distance = distance(p, ink);
        if distance < close {
            hits += 1;
            let (x, y) = (i % w, i / w);
            columns[x] += 1;
            core += usize::from(distance < close * 0.5);
            if x < pad + 2 || y < pad + 2 || x + pad + 2 >= w || y + pad + 2 >= h {
                border += 1;
            }
        } else if distance < 2. * close {
            similar += 1;
        }
    }
    let (width, height) = (w - 2 * pad, h - 2 * pad);
    let area = width * height;
    // Automatic selection needs a line of well-separated pigment.
    // A compact highlight or a lone dark knot cannot establish polarity.
    if auto {
        let occupied = columns[pad..w - pad]
            .iter()
            .filter(|&&c| c * 10 > height)
            .count();
        if occupied * 3 < width || core * 2 < hits {
            return false;
        }
    }
    hits * 25 > area && hits * 5 < area * 2 && similar * 3 < hits && border * 10 < width + height
}

pub(super) struct Grain {
    horizontal: bool,
    slope: f32,
    pub strength: f32,
}

impl Grain {
    // A long seam may disappear behind several letters. A local tensor in
    // the middle of a letter cannot see either end. Pool gradients over
    // the rectified surface, excluding every tap that could sample ink.
    pub fn read(chart: &Chart, raw: &[Color], bare: &[f32]) -> Self {
        let w = chart.w;
        let (mut a, mut b, mut power) = (0., 0., 0.);
        for (i, &p) in bare.iter().enumerate() {
            if p == 0. || bare[i - 1] * bare[i + 1] * bare[i - w] * bare[i + w] == 0. {
                continue;
            }
            let x = lum(d(raw[i + 1], raw[i - 1]));
            let y = lum(d(raw[i + w], raw[i - w]));
            let k = (x * x + y * y + 400.).sqrt().recip();
            a += k * (y * y - x * x);
            b -= k * (2. * x * y);
            power += k * (x * x + y * y);
        }
        let (y, x) = (0.5 * b.atan2(a)).sin_cos();
        let horizontal = x.abs() > y.abs();
        let slope = if horizontal { y / x } else { x / y };
        let strength = a.hypot(b) / power.max(1.);
        Self {
            horizontal,
            slope,
            strength,
        }
    }

    pub fn bridge(&self, i: usize, chart: &Chart, raw: &[Color], bare: &[f32]) -> Option<Color> {
        let Chart { w, h, pad } = *chart;
        let (x, y, dx, dy, width, height) = if self.horizontal {
            (i % w, i / w, 1, w, w, h)
        } else {
            (i / w, i % w, w, 1, h, w)
        };
        let end = |sign: isize| {
            let mut edge = None;
            let mut farther = [0.; 3];
            let mut count = 0;
            for n in 1..=144 {
                let step = n * sign;
                let Some(u) = x.checked_add_signed(step) else {
                    break;
                };
                let v = y as f32 + step as f32 * self.slope;
                if u < pad || u >= width - pad || v < pad as f32 || v >= (height - pad - 1) as f32 {
                    break;
                }
                let j = u * dx + v as usize * dy;
                if bare[j] * bare[j + dy] > 0.9 {
                    let sample = lerp(raw[j], raw[j + dy], v.fract());
                    if edge.is_none() {
                        edge = Some((n as f32, sample));
                    } else {
                        farther = add(farther, sample);
                        count += 1;
                        if count == 5 {
                            break;
                        }
                    }
                } else if edge.is_some() {
                    break;
                }
            }
            // Chroma subsampling can tint the first exposed pixel. Compare
            // only within this run, never across the next stroke. A change
            // in brightness alone is evidence for keeping a real wood seam.
            let (distance, first) = edge?;
            if count == 0 {
                return edge;
            }
            let mean = mul(farther, 1. / count as f32);
            let delta = d(first, mean);
            let chroma = length(d(delta, [lum(delta); 3]));
            Some((distance, lerp(first, mean, smooth(chroma / 8.))))
        };
        let (l, p) = end(-1)?;
        let (r, q) = end(1)?;
        Some(lerp(p, q, l / (l + r)))
    }
}

// A thin coat adds a colour offset and transmits some of the substrate.
// Fit one gain with separate offsets. A single luma correction leaves a
// coloured ghost where a stroke crosses from pale to dark wood.
pub(super) struct Dye {
    gain: f32,
    shift: Color,
    color: f32,
    pub trust: f32,
}

impl Dye {
    fn at(&self, p: Color) -> Color {
        add(mul(p, self.gain), self.shift)
    }

    pub fn restore(&self, p: Color, prior: Color) -> Color {
        let observed = self.at(p).map(|v| v.clamp(0., 255.));
        let light = add(prior, [lum(d(observed, prior)); 3]);
        lerp(prior, lerp(light, observed, self.color), self.trust)
    }

    pub fn fit(chart: &Chart, raw: &[Color], coated: &[f32], bare: &[f32]) -> Option<Self> {
        let w = chart.w;
        let mut points = Vec::new();
        // The core is inset by a pixel, in addition to the chart's
        // five-pixel minimum padding. Never sample the antialiased fringe.
        for (i, &v) in coated.iter().enumerate() {
            if v == 0. {
                continue;
            }
            for offset in [6, 6 * w, 4 * w - 4, 4 * w + 4] {
                for j in [i + offset, i - offset] {
                    if bare[j] > 0.8 {
                        points.push((raw[i], raw[j]));
                    }
                }
            }
        }
        if points.len() < 60 {
            return None;
        }
        let mut weights = vec![1.; points.len()];
        let mut model = Self {
            gain: 0.,
            shift: [0.; 3],
            color: 0.,
            trust: 0.,
        };
        let mut r2 = 0.;
        // Both measurements have noise. Use the ratio of their spreads,
        // downweighting pairs that straddle a crack or strong shadow.
        for pass in 0..5 {
            let (mut a, mut b, mut n) = ([0.; 3], [0.; 3], 0.);
            for (&(p, q), &k) in points.iter().zip(&weights) {
                a = add(a, mul(p, k));
                b = add(b, mul(q, k));
                n += k;
            }
            a = mul(a, 1. / n);
            b = mul(b, 1. / n);
            let (mut aa, mut ab, mut bb) = (0., 0., 0.);
            for (&(p, q), &k) in points.iter().zip(&weights) {
                let x = d(p, a);
                let y = d(q, b);
                aa += k * dot(x, x);
                ab += k * dot(x, y);
                bb += k * dot(y, y);
            }
            if aa < n || bb <= n || ab <= 0. {
                return None;
            }
            r2 = ab * ab / (aa * bb);
            model.gain = (bb / aa).sqrt();
            model.shift = d(b, mul(a, model.gain));
            if pass != 4 {
                for (&(p, q), k) in points.iter().zip(&mut weights) {
                    *k = 1. / (1. + norm(d(model.at(p), q)) / 16.);
                }
            }
        }
        if r2 < 0.8 || !(1.2..11.).contains(&model.gain) {
            return None;
        }
        // A subsampled edge can retain good contrast but very little
        // colour information. Check the fitted pairs in restored RGB.
        let noise = quantile(
            points
                .iter()
                .map(|&(p, q)| length(d(model.at(p), q)))
                .collect(),
            0.25,
        );
        model.color = smooth((8. - noise) / 4.);
        model.trust = smooth((22. - noise) / 15.);
        (model.trust > 0.).then_some(model)
    }
}
