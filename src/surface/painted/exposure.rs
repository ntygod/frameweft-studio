//! Paint that changes colour with the angle of view (a glossy sign, for
//! example) needs current-frame endpoints. Projecting a fixed colour pair
//! onto it also mistakes the edge of the old stroke for an occluder.
use super::*;

#[derive(Clone, Copy)]
pub(in crate::surface) struct Tones {
    pub paper: Color,
    pub ink: Color,
    rim: f32,
    edge: f32,
}

pub(in crate::surface) struct Exposure {
    columns: Vec<Tones>,
    paper: Vec<Color>,
    rim: Vec<f32>,
}

impl Exposure {
    pub fn measure(g: &Guide, reference: &[Color], obs: &[Color], inside: &[bool]) -> Option<Self> {
        let (w, h) = (g.w, g.h);
        let first = (0..w).find(|&x| (x..inside.len()).step_by(w).any(|i| inside[i]))?;
        let last = (0..w).rfind(|&x| (x..inside.len()).step_by(w).any(|i| inside[i]))?;
        let n = ((last - first) * 3 / h).clamp(1, 32);
        let mut stops = Vec::with_capacity(n + 1);
        let mut samples = Vec::new();
        let mut total = 0.;
        let mut weakest = 1.0_f32;
        for j in 0..=n {
            let center = first + (last - first) * j / n;
            let radius = (h * 2 / 3).max(8);
            samples.clear();
            let mut match_sum = crate::homography::Contrast::default();
            for y in 0..h {
                for x in center.saturating_sub(radius)..w.min(center + radius + 1) {
                    let i = y * w + x;
                    if inside[i] {
                        match_sum.add(lum(reference[i]), lum(obs[i]));
                        samples.push(obs[i]);
                    }
                }
            }
            if samples.len() < 64 {
                return None;
            }
            // Optical blur can reduce variance below the tracking
            // threshold. Still require the same pattern and strong
            // measured contrast in the current exposure.
            let (a, b, ab) = match_sum.covariance();
            if a.min(b) < 80. * samples.len() as f32 || b > 3. * a {
                return None;
            }
            let corr = ab / (a * b).sqrt();
            if corr < 0.18 {
                return None;
            }
            total += corr;
            weakest = weakest.min(corr);
            let level =
                |q| std::array::from_fn(|k| quantile(samples.iter().map(|p| p[k]).collect(), q));
            let (paper, ink) = (level(0.065), level(0.97));
            // A coherent third colour or a missing group of strokes needs
            // the normal foreground solver, even when the rest aligns.
            if lum(d(ink, paper)) < 48.
                || samples
                    .iter()
                    .filter(|&&p| separation(p, paper, ink) > 25.)
                    .count()
                    * 20
                    > samples.len()
            {
                return None;
            }
            stops.push(Tones {
                paper,
                ink,
                rim: 0.,
                edge: 0.,
            });
        }
        // Allow lower overall contrast on a partial exposure only
        // when *every* visible group still agrees with the reference.
        let partial = first > 0 || last + 1 < w;
        let minimum = if partial && weakest > 0.28 && stops.len() >= 4 {
            0.45
        } else {
            0.51
        };
        if total < minimum * stops.len() as f32 {
            return None;
        }
        let columns: Vec<_> = (0..w)
            .map(|x| {
                let pos = x.saturating_sub(first) as f32 * n as f32 / (last - first).max(1) as f32;
                let i = (pos as usize).min(n - 1);
                let t = (pos - i as f32).min(1.);
                let (a, b) = (stops[i], stops[i + 1]);
                Tones {
                    rim: 0.,
                    edge: 0.,
                    paper: lerp(a.paper, b.paper, t),
                    ink: lerp(a.ink, b.ink, t),
                }
            })
            .collect();
        // Estimate the substrate across the stroke, not at the stroke.
        // A single dark percentile leaves an inverted copy of the word on
        // a glossy panel. Combine broad support inside a stem with local
        // support beside its edges. Outside the film there is no evidence.
        // Find the local lower envelope. A reflection can lift the
        // whole top of a panel well above the dark end of a column.
        let low: Vec<_> = obs
            .iter()
            .zip(inside)
            .map(|(&p, &ok)| if ok { lum(p) } else { 255. })
            .collect();
        let r = (h / 5).max(3);
        let horizontal: Vec<_> = (0..w * h)
            .map(|i| {
                let x = i % w;
                low[i - r.min(x)..=i + r.min(w - 1 - x)]
                    .iter()
                    .copied()
                    .fold(255., f32::min)
            })
            .collect();
        let seed: Vec<_> = obs
            .iter()
            .enumerate()
            .map(|(i, &p)| {
                let pair = columns[i % w];
                if !inside[i] {
                    return 0.;
                }
                let y = i / w;
                let local = (i - w * r.min(y)..=i + w * r.min(h - 1 - y))
                    .step_by(w)
                    .map(|k| horizontal[k])
                    .fold(255., f32::min);
                let span = lum(d(pair.ink, pair.paper));
                let base =
                    local.clamp(lum(pair.paper) - 0.18 * span, lum(pair.paper) + 0.22 * span);
                let a = (lum(p) - base) / span;
                1. - smooth((a - 0.035) / 0.075)
            })
            .collect();
        let mut paper: Vec<_> = (0..w * h).map(|i| columns[i % w].paper).collect();
        ground::fill(&mut paper, obs, w, &seed);
        // A reflection crossing the rim can be brighter than any
        // substrate visible through the counters. Propagate light from
        // an exposed edge, only where the key shows unprinted material.
        // A clipped edge and a fully lit stroke are not donors.
        let depth = (h / 4).max(2);
        for (start, across, along, count, extent) in [
            (0, w, 1, w, h),
            ((h - 1) * w, w, 1, w, h),
            (0, 1, w, h, w),
            (w - 1, 1, w, h, w),
        ] {
            let end = start != 0;
            for n in 0..count {
                let i = start + n * along;
                if !inside[i] || !g.bare[i] {
                    continue;
                }
                let correction = d(obs[i], paper[i]);
                let range = lum(d(columns[i % w].ink, columns[i % w].paper));
                let strength = 1. - smooth((lum(correction).abs() / range - 0.42) / 0.28);
                for j in 0..depth.min(extent / 2) {
                    let k = if end { i - j * across } else { i + j * across };
                    let fade = 1. - smooth(j as f32 / depth as f32);
                    paper[k] = add(paper[k], mul(correction, strength * fade));
                }
            }
        }
        // Keep camera detail on bare paint. Fade over a narrow shoulder
        // around a bright stroke, including its dark compression fringe.
        let mask: Vec<_> = obs
            .iter()
            .enumerate()
            .map(|(i, &p)| {
                if inside[i] {
                    smooth((lum(d(p, paper[i])) - 14.) / 30.)
                } else {
                    0.
                }
            })
            .collect();
        let rim = average(&mask, w, (h / 9).max(2));
        Some(Self {
            columns,
            paper,
            rim,
        })
    }

    pub fn at(&self, u: f32, v: f32) -> Tones {
        let w = self.columns.len();
        let x = (u * w as f32 - 0.5).clamp(0., w as f32 - 1.001);
        let y = (v * (self.paper.len() / w) as f32 - 0.5)
            .clamp(0., (self.paper.len() / w) as f32 - 1.001);
        let k = x as usize;
        let i = k + y as usize * w;
        let (a, b) = (x.fract(), y.fract());
        let paper = |i: usize| lerp(self.paper[i], self.paper[i + 1], a);
        let mask = |i: usize| self.rim[i] + a * (self.rim[i + 1] - self.rim[i]);
        let h = (self.paper.len() / w) as f32;
        let border = x.min(w as f32 - 1. - x).min(y.min(h - 1. - y));
        Tones {
            edge: 1. - smooth(border / (h * 0.19)),
            ink: lerp(self.columns[k].ink, self.columns[k + 1].ink, a),
            paper: lerp(paper(i), paper(i + w), b),
            rim: smooth((mask(i) + b * (mask(i + w) - mask(i))) / 0.28),
        }
    }
}

impl Tones {
    pub fn compatible(self, bg: Color) -> f32 {
        1. - smooth((separation(bg, self.paper, self.ink) - 23.) / 13.)
    }
    pub fn cover(self, bg: Color) -> f32 {
        let rise = lum(d(bg, self.paper));
        // The observed substrate can be darker than the interpolated one,
        // especially when only the tip of a word remains on camera.
        // A nearby bright stroke does not justify replacing that paint.
        let repair = self.rim * (1. - self.edge * smooth((9. - rise) / 12.));
        repair.max(smooth((rise - 4.) / 16.))
    }
}
