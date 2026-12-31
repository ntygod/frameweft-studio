//! A pedestrian may hide almost all of a word while the first or last
//! letter is still visible. A full projective fit drifts in this case.
//! Freeze the shape from the visible side and only refine translation.
//! Never use a surviving neighbour (e.g. an address) as the word itself.

use super::*;
use crate::plane::Hit;
use anyhow::Result;
use std::{collections::BTreeMap, sync::Arc};

pub(crate) struct Fringe {
    ink: Level,
    context: Template,
}

impl Fringe {
    pub fn new(reference: &Pyramid, q: Quad, margin: f32) -> Self {
        let context = Template::new(reference, q, margin);
        let ink = Level::new(
            &reference.0[0],
            H::new(context.prior),
            size(context.prior),
            [1., 1.],
        );
        Self { ink, context }
    }

    // Require matching high-contrast interior detail in several cells.
    // A blurred foreground can easily reproduce a single straight edge.
    fn support(&self, im: &GrayImage, h: H) -> f32 {
        let mut cells = [[0f32; 7]; NX * NY];
        for p in &self.ink.points {
            let Some(y) = sample(im, h.at(p.uv[0], p.uv[1])) else {
                continue;
            };
            let x = p.lum;
            let c = &mut cells[p.cell];
            c[0] += 1.;
            c[1] += x;
            c[2] += y;
            c[3] += x * x;
            c[4] += y * y;
            c[5] += x * y;
            c[6] += (x - y).abs();
        }
        let mut rows = 0u16;
        let mut evidence = 0.;
        for (i, [n, a, b, xx, yy, xy, err]) in cells.into_iter().enumerate() {
            if n < 9. || err > 25. * n {
                continue;
            }
            let u = xx - a * a / n;
            let v = yy - b * b / n;
            if u.min(v) < 150. * n || v < 0.28 * u || v > 2.6 * u {
                continue;
            }
            let corr = (xy - a * b / n) / (u * v).sqrt();
            if corr > 0.76 {
                rows |= 1 << (i / NX);
                evidence += (corr - 0.72) * n.min(30.) * (1. - err / (36. * n));
            }
        }
        if rows.count_ones() < 2 { 0. } else { evidence }
    }

    fn refine(&self, cur: &Pyramid, predicted: Quad) -> Option<(Quad, f32, u16)> {
        let [w, h] = self.context.dims;
        let mut best = sized(predicted, w, h);
        let mut peak = 0.;
        for (step, radius) in [(1., 3), (0.25, 2)] {
            let seed = best;
            for i in -radius..=radius {
                for j in -radius..=radius {
                    let q = seed.map(|[x, y]| [x + i as f32 * step, y + j as f32 * step]);
                    let matched = self.support(&cur.0[0], H::new(q));
                    if matched > peak {
                        peak = matched;
                        best = q;
                    }
                }
            }
        }
        if peak < 9. {
            return None;
        }
        let q = sized(best, 1. / w, 1. / h);
        let (score, n) = self.context.check(cur, q)?;
        (score > 0.078 && n >= 6).then_some((q, score, n))
    }

    /// Start in contiguous observations on one side only. Stop immediately
    /// on loss of stroke evidence. Never join the two sides by interpolation.
    pub fn follow(
        &self,
        frames: &mut BTreeMap<i64, Hit>,
        edge: i64,
        dir: i64,
        bounds: [i64; 2],
        mut get: impl FnMut(i64) -> Result<Arc<RgbaImage>>,
    ) -> Result<()> {
        let mut tail = Vec::new();
        for n in 0..15 {
            let f = edge - dir * n;
            if !(bounds[0]..bounds[1]).contains(&f) {
                break;
            }
            let Some(&v) = frames.get(&f) else {
                break;
            };
            tail.push(v);
            if v.key || v.score >= 0.52 {
                break;
            }
        }
        // A sustained crossing can leave a good partial pose in the
        // middle of the window, with a weaker one at its far end.
        let Some(&anchor) = tail.iter().max_by(|a, b| a.score.total_cmp(&b.score)) else {
            return Ok(());
        };
        if tail.len() < 3 || anchor.score < 0.48 || tail[0].score >= 0.4 {
            return Ok(());
        }
        // Use at most four recent weak frames to settle the translation.
        let first = (tail.len() - 1).min(4);
        let center = |q: Quad| H::new(q).at(0., 0.);
        let start = center(tail[first].q);
        let offset = |q: Quad| {
            let v = center(q);
            [start[0] - v[0], start[1] - v[1]]
        };
        let [dx, dy] = offset(anchor.q);
        let mut q = anchor.q.map(|[x, y]| [x + dx, y + dy]);
        let mut speed = [0.; 2];
        let history = tail[first].f - dir * 3;
        if (bounds[0]..bounds[1]).contains(&history)
            && let Some(previous) = frames.get(&history)
            && (1..3).all(|j| frames.contains_key(&(history + dir * j)))
        {
            speed = offset(previous.q).map(|x| x / 3.);
        }
        for step in 1..=first + 4 {
            let f = tail[first].f + dir * step as i64;
            let prediction = q.map(|[x, y]| [x + speed[0], y + speed[1]]);
            let Some((hit, score, support)) = self.refine(&pyramid(&*get(f)?), prediction) else {
                break;
            };
            let (a, b) = (center(q), center(hit));
            speed = std::array::from_fn(|i| 0.65 * speed[i] + 0.35 * (b[i] - a[i]));
            q = hit;
            if let Some(old) = frames.get(&f)
                && (old.key || old.score > score * 1.08)
            {
                continue;
            }
            frames.insert(
                f,
                Hit {
                    focus_match: false,
                    f,
                    q,
                    key: false,
                    score: score.min(0.47),
                    support,
                },
            );
        }
        Ok(())
    }
}
