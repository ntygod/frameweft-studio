//! Find independently moving surfaces on the two sides of a fixed title.
//! Correspondences are reciprocal. A patch containing the title in either
//! view must never vote for a background motion.
use super::View;
use crate::flow::{Pair, Pose, consensus};

type Point = [f32; 2];
const R: usize = 7;
const SIDE: usize = 2 * R + 1;
const LIMIT: u32 = 24 * 24 * 49;

pub(super) struct Feature {
    i: usize,
    patch: [u8; 49],
}

fn patch(g: &[u8], i: usize, w: usize) -> [u8; 49] {
    std::array::from_fn(|j| g[i + (j / 7 * w + j % 7) * 2 - 6 * (w + 1)])
}

fn error(a: &[u8; 49], b: &[u8; 49]) -> u32 {
    a.iter()
        .zip(b)
        .map(|(&x, &y)| (x as i32 - y as i32).pow(2) as u32)
        .sum()
}

fn square(a: &[u32], w: usize, i: usize, r: usize) -> u32 {
    let l = i - r * (w + 1);
    let b = l + (2 * r + 1) * w;
    let d = 2 * r + 1;
    (a[b + d] - a[l + d]) - (a[b] - a[l])
}

impl View {
    pub(super) fn features(&self) -> Vec<Feature> {
        let (w, h) = self.dims();
        let g = &self.gray;
        let mut candidates = Vec::new();
        // Keep distinct corners, not a long edge repeated at many points.
        for y in (R..h - R).step_by(2) {
            for x in (R..w - R).step_by(2) {
                let i = y * w + x;
                if square(&self.block, w + 1, y * (w + 1) + x, R) != 0 {
                    continue;
                }
                let (mut xx, mut yy, mut xy) = (0f32, 0f32, 0f32);
                for v in (y - 4..=y + 4).step_by(2) {
                    for u in (x - 4..=x + 4).step_by(2) {
                        let p = v * w + u;
                        let dx = g[p + 1] as f32 - g[p - 1] as f32;
                        let dy = g[p + w] as f32 - g[p - w] as f32;
                        xx += dx * dx;
                        yy += dy * dy;
                        xy += dx * dy;
                    }
                }
                let strength = (xx * yy - xy * xy) / (xx + yy + 1.);
                if strength > 300. {
                    candidates.push((strength as u32, i));
                }
            }
        }
        candidates.sort_unstable_by(|a, b| b.cmp(a));
        let mut occupied = vec![false; w * h];
        let mut found = Vec::new();
        for (_, i) in candidates {
            if occupied[i] {
                continue;
            }
            found.push(Feature {
                i,
                patch: patch(g, i, w),
            });
            if found.len() >= 650 {
                break;
            }
            let first = i - R * (w + 1);
            for j in (first..first + SIDE * w).step_by(w) {
                occupied[j..j + SIDE].fill(true);
            }
        }
        found
    }

    fn point(&self, i: usize) -> Point {
        let (w, _) = self.dims();
        [(i % w) as f32, (i / w) as f32]
    }

    fn refine(&self, target: &Feature, i: usize) -> (u32, usize) {
        let (w, h) = self.dims();
        let (x, y) = (i % w, i / w);
        let mut best = (error(&target.patch, &patch(&self.gray, i, w)), i);
        for v in (y - 2).max(R)..=(y + 2).min(h - 1 - R) {
            for u in (x - 2).max(R)..=(x + 2).min(w - 1 - R) {
                if square(&self.block, w + 1, v * (w + 1) + u, R) == 0 {
                    let j = v * w + u;
                    best = best.min((error(&target.patch, &patch(&self.gray, j, w)), j));
                }
            }
        }
        best
    }

    fn pairs(&self, source: &View) -> Vec<Pair> {
        let mut forward = vec![(LIMIT, usize::MAX); self.corners.len()];
        let mut backward = vec![(LIMIT, usize::MAX); source.corners.len()];
        for (i, a) in self.corners.iter().enumerate() {
            let [x, y] = self.point(a.i);
            for (j, b) in source.corners.iter().enumerate() {
                let [u, v] = source.point(b.i);
                if (x - u).abs() > 180. || (y - v).abs() > 180. {
                    continue;
                }
                let e = error(&a.patch, &b.patch);
                forward[i] = forward[i].min((e, j));
                backward[j] = backward[j].min((e, i));
            }
        }
        forward
            .into_iter()
            .enumerate()
            .filter_map(|(i, (e, j))| {
                if e >= LIMIT || backward[j].1 != i {
                    return None;
                }
                let a = &self.corners[i];
                let (score, k) = source.refine(a, source.corners[j].i);
                Some(Pair {
                    u: self.point(a.i),
                    v: source.point(k),
                    corr: 1. - 0.5 * score as f32 / LIMIT as f32,
                })
            })
            .collect()
    }
}

pub(super) struct Motion {
    pub pose: Pose,
    pub support: Vec<Point>,
}

fn distance(a: Point, b: Point) -> f32 {
    (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)
}

pub(super) fn moving(target: &View, source: &View) -> (Vec<Motion>, Vec<Pair>) {
    let raw = target.pairs(source);
    let mut pairs: Vec<_> = raw.iter().copied().filter(|p| p.corr > 0.78).collect();
    let (w, h) = target.dims();
    // Estimate spread relative to the moving object. A small car can
    // cross a wide view while most corners belong to stationary scenery.
    let size = [w as f32, h as f32];
    let local = size.map(|v| v.min(260.));
    let mut models = Vec::new();
    let identity = Pose {
        center: [0.; 2],
        z: [1., 0.],
    };
    while pairs.len() >= 4 && models.len() < 4 {
        let Some((pose, _, _)) = consensus(&pairs, size, identity, 3., pairs.len())
            .filter(|(_, n, _)| *n >= 6)
            .or_else(|| consensus(&pairs, local, identity, 3., pairs.len()))
        else {
            break;
        };
        let mut support = Vec::new();
        pairs.retain(|a| {
            let matches = distance(pose.apply(a.u), a.v) <= 9.;
            if matches {
                support.push(a.u)
            }
            !matches
        });
        // Discard the stationary scene after removing its inliers. Only a
        // relative displacement can expose a pixel hidden by a fixed title.
        if support.len() < 4 {
            break;
        }
        if support.iter().any(|&p| distance(pose.apply(p), p) > 16.) {
            models.push(Motion { pose, support });
        }
    }
    (models, raw)
}
