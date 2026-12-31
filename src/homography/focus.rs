//! Occasionally focus changes while a narrow printed line is locked off.
//! Only retain the old position when the letters and several independent
//! patches OUTSIDE the chart both match this exposure. No extrapolation.
use super::*;
use crate::plane::Hit;

struct Patch {
    samples: Vec<([f32; 2], f32, f32)>,
}

impl Patch {
    fn new(key: &Pyramid, points: impl Iterator<Item = V>) -> Self {
        Self {
            samples: points
                .filter_map(|[x, y]| {
                    Some((
                        [x * 0.5, y * 0.5],
                        sample(&key.0[0], [x, y])?,
                        sample(&key.0[2], [x * 0.25, y * 0.25])?,
                    ))
                })
                .collect(),
        }
    }

    fn compare(&self, current: &GrayImage) -> Option<Match> {
        let n = self.samples.len() as f32;
        if n < 28. {
            return None;
        }
        let mut sharp = Contrast::default();
        let mut soft = Contrast::default();
        let mut error = 0.;
        for &(point, a, b) in &self.samples {
            let now = sample(current, point)?;
            sharp.add(a, now);
            soft.add(b, now);
            error += (now - b).abs();
        }
        let (full, power, raw) = sharp.covariance();
        let (blurred, _, cross) = soft.covariance();
        if full < 20. * n || blurred < 5. * n || power < 4. * n {
            return None;
        }
        let score = cross / (blurred * power).sqrt();
        Some(Match {
            score,
            gain: score - raw / (full * power).sqrt(),
            full: full / n,
            blurred: blurred / n,
            power: power / n,
            error: error / n,
            centered: ((power + full - 2. * raw) / n).max(0.).sqrt(),
        })
    }
}

struct Match {
    full: f32,
    blurred: f32,
    power: f32,
    error: f32,
    centered: f32,
    score: f32,
    gain: f32,
}

pub(crate) struct FixedPrint {
    quad: Quad,
    inside: Vec<Patch>,
    outside: Vec<Patch>,
}

impl FixedPrint {
    pub fn new(key: &Pyramid, quad: Quad, history: impl Iterator<Item = Hit>) -> Option<Self> {
        let [w, h] = [key.0[0].width() as f32, key.0[0].height() as f32];
        let q = sized(quad, w, h);
        let [width, height] = size(q);
        if !(9.0..42.).contains(&height) || width < 2.4 * height || width > 172. {
            return None;
        }
        let steady = history
            .take(5)
            .take_while(|row| {
                row.score >= 0.60
                    && sized(row.q, w, h)
                        .iter()
                        .zip(q)
                        .all(|(p, r)| (p[0] - r[0]).hypot(p[1] - r[1]) < 1.4)
            })
            .count();
        if steady < 5 {
            return None;
        }
        let map = H::new(q);
        let inside = (0..6)
            .map(|part| {
                Patch::new(
                    key,
                    (0..32).map(|i| {
                        let u = ((part * 4 + i % 4) as f32 + 0.5) / 12. - 1.;
                        let v = ((i / 4) as f32 + 0.5) / 4. - 1.;
                        map.at(u, v)
                    }),
                )
            })
            .collect();
        Some(Self {
            quad,
            inside,
            outside: Self::surround(key, map, width),
        })
    }

    fn surround(key: &Pyramid, map: H, width: f32) -> Vec<Patch> {
        let [x, y] = map.at(0., 0.);
        let tile = (width * 0.38).max(18.);
        let mut outside = Vec::new();
        for row in -3i32..=3 {
            for col in -3i32..=3 {
                if row.abs().max(col.abs()) < 2 {
                    continue;
                }
                outside.push(Patch::new(
                    key,
                    (0..49).map(|i| {
                        [
                            x + tile * (col as f32 + (i % 7 - 3) as f32 / 7.),
                            y + tile * (row as f32 + (i / 7 - 3) as f32 / 7.),
                        ]
                    }),
                ));
            }
        }
        outside
    }

    // One small glyph has too few independent edges to solve perspective.
    // Try the unchanged position only. Require both the original glyph and
    // independent structure around it on this frame, including after a gap.
    pub fn mark(key: &Pyramid, quad: Quad) -> Option<Self> {
        let q = sized(quad, key.0[0].width() as f32, key.0[0].height() as f32);
        let [w, h] = size(q);
        if w.max(h) > 48. || w.min(h) < 10. || w > 2.4 * h {
            return None;
        }
        let map = H::new(q);
        // Sample the core separately on the left and right. A moving
        // cast shadow can cover the margin before touching the mark.
        let inside = (0..2)
            .map(|k| {
                Patch::new(
                    key,
                    (0..96).map(|i| {
                        let u = ((i % 8) as f32 - 3.5) / 8.;
                        let v = ((i / 8) as f32 - 5.5) / 6.;
                        map.at(0.7 * u + 0.5 * (k as f32 - 0.5), 0.8 * v)
                    }),
                )
            })
            .collect();
        Some(Self {
            quad,
            inside,
            outside: Self::surround(key, map, w),
        })
    }

    pub fn stationary(&self, frame: &Pyramid) -> Option<(Quad, f32, u16)> {
        let im = &frame.0[1];
        let mut score = 0.;
        for patch in &self.inside {
            let m = patch.compare(im)?;
            let corr = m.score.max(m.score - m.gain);
            // A passing shadow offsets the whole mark before the
            // foreground reaches it. Require the original stroke shape
            // on both sides after removing the brightness offset.
            let shadow = corr >= 0.75 && m.centered < 9. && m.error <= 42.;
            if corr < 0.6
                || m.power < 0.24 * m.blurred
                || m.power > 3. * m.full
                || (m.error > 26. && !shadow)
            {
                return None;
            }
            score += 0.5 * corr;
        }
        let support = self
            .outside
            .iter()
            .filter_map(|p| p.compare(im))
            .filter(|m| m.error < 21. && m.blurred >= 36. && m.score.max(m.score - m.gain) > 0.8)
            .count() as u16;
        // A weaker edge is useful only while a large, independent
        // neighbourhood still agrees with this exact position.
        (support >= 6 && score >= if support >= 12 { 0.65 } else { 0.72 }).then_some((
            self.quad,
            0.5 * score,
            support,
        ))
    }

    pub fn observe(&self, frame: &Pyramid, f: i64) -> Option<Hit> {
        let mut reliable = 0;
        let mut sum = 0.;
        let mut textured = 0;
        let mut crossing = false;
        for part in &self.inside {
            let Some(m) = part.compare(&frame.0[1]) else {
                continue;
            };
            textured += 1;
            if m.power < 0.65 * m.full && m.error < 10. && m.score > 0.72 {
                reliable += 1;
                sum += m.score;
            } else if m.power > 2. * m.blurred && m.error > 10. {
                crossing = true;
            }
        }
        // A half-empty label is not an occlusion. Permit fewer matching
        // segments only in the presence of a strong current foreground.
        if textured < 5 || reliable < if crossing { 3 } else { 5 } || sum < 0.82 * reliable as f32 {
            return None;
        }
        let mut support = 0;
        let mut gain = 0.;
        for part in &self.outside {
            let Some(m) = part.compare(&frame.0[1]) else {
                continue;
            };
            if m.blurred >= 36.
                && m.power >= 20.
                && m.power > 0.22 * m.blurred
                && m.power < 3.2 * m.blurred
                && m.error < 10.
                && m.score > 0.80
            {
                support += 1;
                gain += m.gain;
            }
        }
        // A sharp cut to a similar number cannot pass on its silhouette
        // alone. The surroundings must favour the same focus change.
        (support >= 6 && gain > 0.028 * support as f32).then_some(Hit {
            f,
            q: self.quad,
            key: false,
            score: 0.48 * sum / reliable as f32,
            support,
            focus_match: true,
        })
    }
}
