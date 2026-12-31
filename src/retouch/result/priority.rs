//! Rank only corrections with a saved record of their observations.
//! A gap is most useful as a signal when there is texture to lose.
use super::*;
use std::collections::VecDeque;

pub(super) const LOSS: f32 = 0.12;

/// Occupancy of the new lettering, measured on the final canvas. A small
/// displacement can leave the total amount of paint almost unchanged.
#[derive(Default)]
pub(super) struct Trace {
    previous: VecDeque<(i64, Vec<u8>)>,
}

impl Trace {
    /// Return a measurement for the middle frame, never across a gap.
    pub fn push(&mut self, t: i64, plate: &[u8], result: &[u8]) -> Option<f32> {
        let mask: Vec<u8> = plate
            .iter()
            .zip(result)
            .map(|(a, b)| a.abs_diff(*b).min(24))
            .collect();
        if self.previous.back().is_some_and(|(last, _)| *last != t - 1) {
            self.previous.clear();
        }
        let mut jump = None;
        if self.previous.len() == 2 {
            let (_, first) = self.previous.pop_front().unwrap();
            let mid = &self.previous[0].1;
            let (mut changed, mut total) = (0u32, 0u32);
            for ((a, &b), &c) in first.into_iter().zip(mid).zip(&mask) {
                // Compare with the whole interval between the two neighbours.
                // A monotone fade, even a very quick one, has no overshoot.
                changed += b.abs_diff(b.clamp(a.min(c), a.max(c))) as u32;
                total += a.max(b).max(c) as u32;
            }
            if total >= 24 * 64 {
                jump = Some(changed as f32 / total as f32);
            }
        }
        self.previous.push_back((t, mask));
        jump
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Support {
    observed_pixels: usize,
    sampled_area: usize,
    risk: f32,
}

impl Support {
    pub(super) fn measure(c: &Clip, t: i64, texture: [f32; 3]) -> Option<Self> {
        let view = reveal::at(c, t)?;
        let sampled_area = view.footprint_pixels().filter(|&n| n > 0)?;
        let observed_pixels = view.observed;
        let gap = 1. - observed_pixels as f32 / sampled_area as f32;
        // A completely unobserved area adds at most the existing texture
        // threshold in each of the three strips. Avoid magnifying small gaps.
        let loss = texture.iter().sum::<f32>();
        let risk = loss + (3. * LOSS * gap * gap).min(2. * loss);
        Some(Self {
            observed_pixels,
            sampled_area,
            risk,
        })
    }
}

fn median(v: &mut [f32]) -> f32 {
    v.sort_by(f32::total_cmp);
    (v[(v.len() - 1) / 2] + v[v.len() / 2]) * 0.5
}

/// Work relative to this shot's usual texture. Adjacent peaks on opposite
/// sides of the same travelling object should not consume all three stops.
pub(super) fn peaks(p: &Project, c: &Clip, readings: &[Reading]) -> Result<Vec<Stop>> {
    let mut values: Vec<_> = readings
        .iter()
        .filter_map(|r| r.samples.as_ref().map(|s| s.risk))
        .collect();
    if values.is_empty() {
        return Ok(vec![]);
    }
    let mid = median(&mut values);
    for v in &mut values {
        *v = (*v - mid).abs();
    }
    let threshold = (mid + median(&mut values)).max(LOSS);
    let mut events: Vec<Stop> = Vec::new();
    let mut previous = None;
    for row in readings {
        let Some(s) = &row.samples else {
            previous = None;
            continue;
        };
        let t = row.t;
        let adjacent = previous == Some(t - 1);
        previous = Some(t);
        if s.risk < threshold || row.erased == 0. {
            continue;
        }
        let strip = row
            .texture
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .unwrap()
            .0;
        let x = -1. + strip as f32 * 2. / 3.;
        let mark = Stop {
            kind: ["left", "middle", "right"][strip],
            reason: "去字后纹理减弱，核对邻帧补底与运动轮廓",
            t,
            start: t,
            end: t + 1,
            rect: Grid::at(p, c, t)?.region(p, x, x + 2. / 3.),
            score: 1. + s.risk / (1. + s.risk),
        };
        if adjacent
            && let Some(last) = events.last_mut()
            && t <= last.end + 1
        {
            if mark.score > last.score {
                *last = Stop {
                    start: last.start,
                    ..mark
                };
            } else {
                last.end = t + 1;
            }
        } else {
            events.push(mark);
        }
    }
    events.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut result = Vec::new();
    let duration = (p.rate().hz() * 0.12).round().max(2.) as u64;
    for mark in events {
        if result
            .iter()
            .all(|other: &Stop| other.t.abs_diff(mark.t) >= duration)
        {
            result.push(mark);
        }
    }
    Ok(result)
}
