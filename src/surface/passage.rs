//! A slender foreground can have exactly the same colour as the ink.
//! Continue its profile from the two exposed sides of a flat inscription.
//! The centre is never reconstructed. Broad occlusions, clutter and poor
//! registration stay with the normal local visibility field.
use super::*;

const OFFSET: f32 = 0.17;

#[derive(PartialEq)]
pub(super) struct Strips {
    edges: [Vec<Color>; 2],
    span: f32,
    pad: f32,
    focus_match: bool,
}

#[derive(Clone, Copy)]
struct Peak {
    x: f32,
    width: f32,
    strength: f32,
}

pub(super) struct Passage {
    peaks: Option<[Peak; 2]>,
    paper: Color,
    sign: f32,
    pub contrast: f32,
    pub soft: f32,
}

#[derive(Default)]
pub(super) struct Observation {
    pub crossing: bool,
    pub defocus: bool,
    pub segment_mismatch: bool,
    pub weak_segment: bool,
    pub bright_border: bool,
}

impl Strips {
    pub fn read(frame: &RgbaImage, warp: H, focus_match: bool) -> Option<Self> {
        let [w, h] = size(warp.quad());
        if h < 27. || w < 2.25 * h {
            return None;
        }
        let span = w.min(480.);
        let pad = (span * h / w).ceil();
        let (iw, ih) = frame.dimensions();
        let trace = |v: f32| {
            (0..(span + 2. * pad).ceil() as usize)
                .map(|i| {
                    let u = (i as f32 - pad) / span;
                    let mut s = [0.; 3];
                    for j in -2..=2 {
                        let [x, y] = warp.at(2. * u - 1., 2. * (v + 0.016 * j as f32) - 1.);
                        if !(0.5..iw as f32 - 0.5).contains(&x)
                            || !(0.5..ih as f32 - 0.5).contains(&y)
                        {
                            return None;
                        }
                        s = add(s, rgb4(read(frame, x - 0.5, y - 0.5)));
                    }
                    Some(mul(s, 0.2))
                })
                .collect::<Option<Vec<_>>>()
        };
        Some(Self {
            edges: [trace(-OFFSET)?, trace(1. + OFFSET)?],
            span,
            pad,
            focus_match,
        })
    }

    fn peak(&self, side: &[Color], paper: Color, sign: f32) -> Option<Peak> {
        let value = |i: usize| sign * lum(d(side[i], paper));
        let i = (0..side.len()).max_by(|&a, &b| value(a).total_cmp(&value(b)))?;
        let strength = value(i);
        if strength < 31. {
            return None;
        }
        let (mut l, mut r) = (i, i);
        while l > 0 && value(l) > strength * 0.53 {
            l -= 1;
        }
        while r + 1 < side.len() && value(r) > strength * 0.53 {
            r += 1;
        }
        let width = (r - l) as f32;
        if l == 0
            || r + 1 == side.len()
            || width < 3.
            || width > self.pad * if self.focus_match { 0.65 } else { 0.44 }
        {
            return None;
        }
        Some(Peak {
            x: (r + l) as f32 * 0.5,
            width,
            strength,
        })
    }

    pub fn fit(&self, g: &Guide, obs: &[Color], paper: Color, ink: Color) -> Option<Passage> {
        let sign = lum(d(ink, paper)).signum();
        // Validate the uniform sides independently. Another row of printed
        // text must not be propagated through the requested repair.
        for side in &self.edges {
            if side.iter().filter(|&&p| length(d(p, paper)) < 13.).count() * 10 < side.len() * 7 {
                return None;
            }
        }
        let probe = |n: usize| self.peak(&self.edges[n], paper, sign);
        let peaks = probe(0).zip(probe(1)).and_then(|(a, b)| {
            if (a.x - b.x).abs() > 1.35 * self.pad
                || a.width.max(b.width) > 2.1 * a.width.min(b.width)
                || a.strength.max(b.strength) > 2.0 * a.strength.min(b.strength)
            {
                return None;
            }
            // Require a real trace between the two end points. Do not infer
            // a straight obstruction between disconnected marks.
            let mut supported = 0;
            let mut different = 0;
            for row in 0..g.h {
                let v = (row as f32 + 0.5) / g.h as f32;
                let f = (v + OFFSET) / (1. + 2. * OFFSET);
                let u = (a.x + f * (b.x - a.x) - self.pad) / self.span;
                if !(0.0..1.).contains(&u) {
                    continue;
                }
                let idx = row * g.w + (u * g.w as f32) as usize;
                let present = sign * lum(d(obs[idx], paper));
                if present < 0.43 * a.strength.min(b.strength) {
                    return None;
                }
                supported += 1;
                if sign * lum(d(obs[idx], g.points[idx])) > 24. {
                    different += 1;
                }
            }
            (supported * 9 >= g.h && different * 4 >= supported).then_some([a, b])
        });
        // Loss of focus can make entire strokes disappear from the
        // per-pixel correlation. Check the low frequencies without the
        // crossing first, and measure the remaining native contrast.
        let ys = obs.iter().map(|&p| lum(p)).collect::<Vec<_>>();
        let filtered = average(&ys, g.w, g.radius);
        let (mut ab, mut aa, mut bb) = (0., 0., 0.);
        let (mut a_sum, mut b_sum) = (0., 0.);
        let mut before = vec![];
        let mut after = vec![];
        let base = lum(paper);
        for i in (0..obs.len()).step_by(3) {
            let v = ((i / g.w) as f32 + 0.5) / g.h as f32;
            let x = ((i % g.w) as f32 + 0.5) * self.span / g.w as f32 + self.pad;
            if let Some([l, r]) = peaks {
                let f = (v + OFFSET) / (1. + 2. * OFFSET);
                if (x - l.x - f * (r.x - l.x)).abs() < l.width.max(r.width) * 1.45 {
                    continue;
                }
            }
            let a = g.mean[i] - base;
            let b = filtered[i] - base;
            ab += a * b;
            aa += a * a;
            bb += b * b;
            a_sum += a;
            b_sum += b;
            before.push(sign * (lum(g.points[i]) - base));
            after.push(sign * (ys[i] - base));
        }
        let n = before.len() as f32;
        if n < 96. {
            return None;
        }
        ab -= a_sum * b_sum / n;
        aa -= a_sum * a_sum / n;
        bb -= b_sum * b_sum / n;
        // A second, independent match across the inscription and its
        // surroundings lets us measure a less conspicuous line here.
        let (variation, similarity, contrast) = if self.focus_match {
            (9., 0.54, 19.)
        } else {
            (40., 0.70, 53.)
        };
        if aa < variation * n || ab < similarity * (aa * bb).sqrt() || bb < 0.16 * aa {
            return None;
        }
        let high = quantile(before, 0.96);
        let ratio = quantile(after, 0.96) / high.max(1.);
        let soft = if self.focus_match {
            1.
        } else {
            smooth((0.8 - ratio) / 0.24)
        };
        if high < contrast || ratio < 0.24 || peaks.is_none() && soft < 0.1 {
            return None;
        }
        Some(Passage {
            peaks,
            paper,
            sign,
            contrast: ratio,
            soft,
        })
    }

    #[inline]
    fn sample(&self, side: usize, x: f32) -> Color {
        let row = &self.edges[side];
        let x = x.clamp(0., (row.len() - 1) as f32 - 0.001);
        lerp(row[x as usize], row[x as usize + 1], x.fract())
    }
}

impl Passage {
    pub fn observation(&self) -> Observation {
        Observation {
            crossing: self.peaks.is_some(),
            defocus: self.soft > 0.,
            ..Observation::default()
        }
    }

    // Interpolate the penumbra in coordinates attached to the foreground.
    // Background exposure travels with the inscription, not the occluder.
    pub fn at(&self, strips: &Strips, u: f32, v: f32, bg: Color) -> (Color, f32) {
        let f = (v + OFFSET) / (1. + 2. * OFFSET);
        let x = u * strips.span + strips.pad;
        let (mut tone, protect) = if let Some([a, b]) = self.peaks {
            let width = a.width + f * (b.width - a.width);
            let z = (x - a.x - f * (b.x - a.x)) / width;
            // Do not carry either endpoint's unshifted image into the repair.
            let shift = |peak: Peak| peak.x + z * peak.width;
            let tone = lerp(strips.sample(0, shift(a)), strips.sample(1, shift(b)), f);
            (tone, 1. - smooth((z.abs() - 0.41) / 0.49))
        } else {
            // Once a hand leaves the sign it can still be visible on
            // one side. Reject that endpoint *before* interpolating it.
            let bare = |side| {
                let tone = strips.sample(side, x);
                let dist = length(d(tone, self.paper));
                lerp(tone, self.paper, smooth((dist - 7.) / 11.))
            };
            (lerp(bare(0), bare(1), f), 0.)
        };
        // Erasing ink must not introduce more of it. Retain the original
        // grain wherever the live plate agrees with the exposed sides.
        let signal = self.sign * lum(d(bg, tone));
        tone = lerp(bg, tone, smooth((signal - 1.) / 4.));
        (tone, protect)
    }
}
