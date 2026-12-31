//! Motion hints for a partially covered moving surface. Form a local
//! velocity hypothesis from independently matched feature tracks at
//! different times. No projected pixel is accepted on this evidence alone.
use super::*;

const STEP: usize = 24;
pub(super) struct Field {
    cols: usize,
    cells: Vec<Vec<Track>>,
}
#[derive(Default, Clone, Copy)]
struct Track {
    u: f32,
    v: f32,
    mass: f32,
    frames: u32,
}
impl Field {
    pub(super) fn new<'a>(
        target: &View,
        hole: &Hole,
        input: impl Iterator<Item = (i64, &'a [crate::flow::Pair])>,
    ) -> Self {
        let cols = hole.w.div_ceil(STEP);
        let rows = hole.h.div_ceil(STEP);
        let mut cells = vec![Vec::<Track>::new(); cols * rows];
        let mut active = vec![false; cols * rows];
        for &i in &hole.pixels {
            active[i % hole.w / STEP + i / hole.w / STEP * cols] = true
        }
        let dx = (hole.x - target.left) as f32;
        let dy = (hole.y - target.top) as f32;
        let width = STEP as f32;
        // Image-space displacements grow with time. Compare them in
        // pixels per source frame, not per sampled view.
        for (idx, (source, pairs)) in input.enumerate() {
            let age = (source - target.source) as f32;
            if age.abs() < 1. {
                continue;
            }
            for pair in pairs {
                if pair.corr < 0.68 {
                    continue;
                }
                let u = (pair.v[0] - pair.u[0]) / age;
                let v = (pair.v[1] - pair.u[1]) / age;
                let p = u.hypot(v);
                if !(0.17..=40.).contains(&p) {
                    continue;
                }
                let x = (pair.u[0] - dx) / width;
                let y = (pair.u[1] - dy) / width;
                let rx = x.floor() as i32;
                let ry = y.floor() as i32;
                for b in (ry - 3).max(0)..=(ry + 3).min(rows as i32 - 1) {
                    for a in (rx - 3).max(0)..=(rx + 3).min(cols as i32 - 1) {
                        let i = a as usize + b as usize * cols;
                        if !active[i] {
                            continue;
                        }
                        let d = (a as f32 + 0.5 - x).powi(2) + (b as f32 + 0.5 - y).powi(2);
                        if d > 12. {
                            continue;
                        }
                        let mass =
                            pair.corr.powi(4) / (1. + 0.7 * d).powi(2) * age.abs().min(6.) * 0.2;
                        let tol = (0.28 + 0.065 * p + 0.5 / age.abs()).powi(2);
                        let list = &mut cells[i];
                        if let Some(c) = list
                            .iter_mut()
                            .find(|t| (t.u - u).powi(2) + (t.v - v).powi(2) < tol)
                        {
                            c.mass += mass;
                            c.u += (u - c.u) * mass / c.mass;
                            c.v += (v - c.v) * mass / c.mass;
                            c.frames |= 1 << idx;
                        } else {
                            list.push(Track {
                                u,
                                v,
                                mass,
                                frames: 1 << idx,
                            });
                        }
                    }
                }
            }
        }
        // A single accidental match cannot supply a speed hypothesis.
        for list in &mut cells {
            list.retain(|q| q.frames.count_ones() >= 2 && q.mass > 0.035);
            list.sort_unstable_by(|a, b| b.mass.total_cmp(&a.mass));
            list.truncate(4);
        }
        Self { cols, cells }
    }

    // Prefer a short transport consistent with the motion of nearby
    // features. With two crossing objects either track can be right.
    pub(super) fn penalty(&self, x: usize, y: usize, du: f32, dv: f32, dt: f32) -> f32 {
        let length = du.hypot(dv);
        let distance = 0.4 * dt.abs() + 0.06 * length;
        if dt == 0. {
            return distance;
        }
        let list = &self.cells[x / STEP + y / STEP * self.cols];
        let Some(strong) = list.first() else {
            return distance;
        };
        let strength =
            (strong.mass / (0.6 + strong.mass)) * (strong.frames.count_ones() as f32 / 4.).min(1.);
        let tol = 1.6 + dt.abs() * 0.28 + 0.075 * length;
        let mut cost = 1.;
        for m in list {
            let d = (du - m.u * dt).powi(2) + (dv - m.v * dt).powi(2);
            let diff = d / (tol * tol + d);
            let weak = 0.25 * (1. - (m.mass / strong.mass).sqrt());
            cost = diff.mul_add(1. - weak, weak).min(cost);
        }
        distance + cost * strength * 10.0
    }

    pub(super) fn shifts(&self, x: usize, y: usize, dt: f32, hints: &mut Vec<(i32, i32)>) {
        let list = &self.cells[x / STEP + y / STEP * self.cols];
        for c in list {
            let (a, b) = ((c.u * dt).round() as i32, (c.v * dt).round() as i32);
            if (5..180 * 180).contains(&(a * a + b * b)) {
                hints.push((a, b));
            }
        }
    }
}
