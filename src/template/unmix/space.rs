//! A transfer tag describes playback, not how a graphic was baked. Compare
//! source-over hypotheses on the same registered pixels in decoded RGB.
//! Keep the choice on the layer: a move, trim or export must never refit it.
use super::{Pair, Rgb};
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(super) enum Blend {
    Auto,
    Signal,
    Srgb,
    Bt709,
    Gamma24,
}

const MODES: [Blend; 4] = [Blend::Signal, Blend::Srgb, Blend::Bt709, Blend::Gamma24];

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Basis {
    pub request: Blend,
    pub selected: Blend,
    samples: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<Errors>,
    pub review: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Errors {
    signal: f64,
    srgb: f64,
    bt709: f64,
    gamma24: f64,
}

impl Basis {
    pub(super) fn linear(&self) -> Option<&'static Curve> {
        (!matches!(self.selected, Blend::Signal | Blend::Auto)).then(|| self.selected.curve())
    }
}

pub(crate) struct Curve {
    decoded: [f32; 256],
    encoded: Vec<f32>,
}
const LEVELS: usize = 16384;

/// Does the predicted mark actually appear in this observation? An
/// explicit curve must not make a missing exposure look like a valid logo.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Evidence {
    pub pixels: usize,
    pub response: f32,
}

pub(super) fn evidence(pair: &Pair, curve: &Curve, rgba: &[u8]) -> Option<Evidence> {
    let mut pixels = 0;
    let mut total = 0.;
    for (i, fg) in rgba.chunks_exact(4).enumerate() {
        if fg[3] < 16 {
            continue;
        }
        let mut power = 0.;
        let mut response = 0.;
        let a = fg[3] as f32 / 255.;
        for k in 0..3 {
            let bg = pair.clean.as_raw()[i * 4 + k];
            let marked = pair.marked.as_raw()[i * 4 + k];
            let expected =
                curve.code(curve.light(bg) * (1. - a) + curve.light(fg[k]) * a) - bg as f32;
            power += expected * expected;
            response += expected * (marked as f32 - bg as f32);
        }
        if power > 3. * 15. * 15. {
            total += (response / power).clamp(-1., 1.5);
            pixels += 1;
        }
    }
    (pixels > 0).then(|| Evidence {
        pixels,
        response: total / pixels as f32,
    })
}
impl Blend {
    pub fn curve(self) -> &'static Curve {
        static TABLES: [OnceLock<Curve>; 4] = [const { OnceLock::new() }; 4];
        let slot = match self {
            Self::Signal => 0,
            Self::Srgb => 1,
            Self::Bt709 => 2,
            Self::Gamma24 => 3,
            Self::Auto => unreachable!("a concrete curve is required"),
        };
        TABLES[slot].get_or_init(|| Curve {
            decoded: std::array::from_fn(|i| {
                let v = i as f32 / 255.;
                255. * match self {
                    Self::Srgb if v <= 0.04045 => v / 12.92,
                    Self::Srgb => ((v + 0.055) / 1.055).powf(2.4),
                    Self::Bt709 if v < 0.081 => v / 4.5,
                    Self::Bt709 => ((v + 0.099) / 1.099).powf(1. / 0.45),
                    Self::Gamma24 => v.powf(2.4),
                    _ => v,
                }
            }),
            encoded: (0..=LEVELS)
                .map(|i| {
                    let v = i as f32 / LEVELS as f32;
                    255. * match self {
                        Self::Srgb if v <= 0.0031308 => v * 12.92,
                        Self::Srgb => 1.055 * v.powf(1. / 2.4) - 0.055,
                        Self::Bt709 if v < 0.018 => 4.5 * v,
                        Self::Bt709 => 1.099 * v.powf(0.45) - 0.099,
                        Self::Gamma24 => v.powf(1. / 2.4),
                        _ => v,
                    }
                })
                .collect(),
        })
    }
}

impl Curve {
    #[inline]
    pub(crate) fn decode(&self, x: f32) -> f32 {
        let v = x.clamp(0., 255.);
        let i = v as usize;
        self.decoded[i] + (self.decoded[(i + 1).min(255)] - self.decoded[i]) * (v - i as f32)
    }
    #[inline]
    pub(crate) fn light(&self, x: u8) -> f32 {
        self.decoded[x as usize]
    }
    #[inline]
    pub(super) fn slope(&self, code: f32) -> f32 {
        let i = (code as usize).min(254);
        self.decoded[i + 1] - self.decoded[i]
    }
    #[inline]
    pub(crate) fn code(&self, x: f32) -> f32 {
        let v = (x * (LEVELS as f32 / 255.)).clamp(0., LEVELS as f32);
        let i = (v as usize).min(LEVELS - 1);
        self.encoded[i] + (self.encoded[i + 1] - self.encoded[i]) * (v - i as f32)
    }
}

// Per-channel weighted means, one shared transmission. Dark code values
// have smaller absolute quantisation error after the inverse transfer.
#[derive(Default)]
pub(super) struct Fit {
    pub alpha: f32,
    pub background: Rgb,
    pub delta: Rgb,
    pub rms: f32,
    pub error: f32,
}

pub(super) fn estimate(
    pairs: &[Pair],
    i: usize,
    curve: &Curve,
    signal: bool,
    compare: bool,
) -> Option<Fit> {
    // The ring outside the graphic estimates registration error without
    // looking at the ink. Do not let one moving plate decide the curve.
    let confidence = |pair: &Pair| {
        if compare {
            9. / (9. + pair.info.border_error.powi(2))
        } else {
            1.
        }
    };
    let mut sum = [[0.; 5]; 3];
    for pair in pairs {
        let b = &pair.clean.as_raw()[i * 4..];
        let m = &pair.marked.as_raw()[i * 4..];
        let reliable = confidence(pair);
        for (c, s) in sum.iter_mut().enumerate() {
            let (u, v) = (curve.light(b[c]), curve.light(m[c]));
            let w = if signal {
                reliable
            } else {
                reliable / (u + v + 15.)
            };
            s[0] += w;
            s[1] += w * u;
            s[2] += w * v;
            s[3] += w * u * u;
            s[4] += w * u * v;
        }
    }
    let mut fit = Fit::default();
    let (mut power, mut cross) = (0., 0.);
    for (c, [w, x, y, xx, xy]) in sum.into_iter().enumerate() {
        let bg = x / w;
        power += xx - x * bg;
        cross += xy - y * bg;
        fit.background[c] = bg;
        fit.delta[c] = y / w - bg;
    }
    if power < 0.0001 {
        return None;
    }
    fit.alpha = 1. - cross / power;
    let a = fit.alpha.clamp(0., 1.);
    let mut mass = 0.;
    for pair in pairs {
        let b = &pair.clean.as_raw()[i * 4..];
        let m = &pair.marked.as_raw()[i * 4..];
        let reliable = confidence(pair);
        mass += reliable;
        for c in 0..3 {
            let u = curve.light(b[c]);
            let p = fit.delta[c] + a * fit.background[c];
            let predicted = (1. - a) * u
                + if compare {
                    p.clamp(-0.5, 255. * a + 0.5)
                } else {
                    p
                };
            let err = curve.code(predicted) - m[c] as f32;
            fit.rms += err * err;
            fit.error += reliable * err.abs().min(10.);
        }
    }
    let count = pairs.len() as f32 * 3.;
    fit.rms = (fit.rms / count).sqrt();
    fit.error /= 3. * mass;
    Some(fit)
}

pub(super) fn strength(pairs: &[Pair], i: usize) -> (f32, f32) {
    let mut mean = [0.; 3];
    let mut sq = 0.;
    let mut energy = 0.;
    for pair in pairs {
        let b = &pair.clean.as_raw()[i * 4..];
        let m = &pair.marked.as_raw()[i * 4..];
        for c in 0..3 {
            let v = b[c] as f32;
            energy += (m[c] as f32 - v).powi(2);
            mean[c] += v;
            sq += v * v;
        }
    }
    let n = pairs.len() as f32;
    let variance = (sq - mean.iter().map(|v| v * v).sum::<f32>() / n) / (3. * n);
    ((energy / (3. * n)).sqrt(), variance.max(0.).sqrt())
}

pub(super) fn select(pairs: &[Pair], request: Blend) -> Basis {
    let n = pairs[0].clean.len() / 4;
    let step = n.div_ceil(32768).max(1);
    let mut samples = 0;
    let mut scores = [0.; 4];
    for i in (0..n).step_by(step) {
        let (delta, spread) = strength(pairs, i);
        if delta < 18. || spread < 24. {
            continue;
        }
        let fits = MODES.map(|mode| estimate(pairs, i, mode.curve(), mode == Blend::Signal, true));
        if fits.iter().any(Option::is_none) {
            continue;
        }
        for (v, f) in scores.iter_mut().zip(fits) {
            *v += f.unwrap().error;
        }
        samples += 1;
    }
    let mut basis = Basis {
        request,
        selected: request,
        samples,
        error: None,
        review: false,
    };
    if samples < 32 {
        basis.review = true;
        if request == Blend::Auto {
            basis.selected = Blend::Signal;
        }
        return basis;
    }
    for v in &mut scores {
        *v /= samples as f32;
    }
    let mut order = [0, 1, 2, 3];
    order.sort_by(|&a, &b| scores[a].total_cmp(&scores[b]));
    let best = order[0];
    let margin = scores[order[1]] - scores[best];
    let improvement = scores[0] - scores[best];
    let clear = if pairs.len() == 2 {
        samples >= 96 && improvement > (0.3 * scores[0]).max(0.65)
    } else {
        improvement > (0.08 * scores[0]).max(0.28)
    };
    if request == Blend::Auto {
        basis.selected = if clear { MODES[best] } else { Blend::Signal };
    }
    basis.review = margin < 0.15
        || basis.selected != MODES[best]
        || best != 0 && improvement < 0.16 * scores[0];
    let [signal, srgb, bt709, gamma24] = scores.map(|v| (v as f64 * 1000.).round() / 1000.);
    basis.error = Some(Errors {
        signal,
        srgb,
        bt709,
        gamma24,
    });
    basis
}
