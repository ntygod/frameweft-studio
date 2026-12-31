//! A single similarity transform fits the vehicle as a whole, but a
//! window post can still miss by a pixel or two. Estimate a small residual
//! displacement near the stroke from mutually visible samples only.
use super::*;

const STEP: usize = 10;

pub(super) struct Field {
    stride: usize,
    shifts: Vec<[f32; 3]>,
}

impl Field {
    pub(super) fn new(target: &View, source: &View, motion: &align::Motion, hole: &Hole) -> Self {
        let stride = hole.w.div_ceil(STEP) + 1;
        let rows = hole.h.div_ceil(STEP) + 1;
        let mut active = vec![false; stride * rows];
        for &i in &hole.pixels {
            let k = i % hole.w / STEP + i / hole.w / STEP * stride;
            for j in [k, k + 1, k + stride, k + stride + 1] {
                active[j] = true;
            }
        }
        // The residual score is measured outside the masked stroke.
        // Fit the grid on that visible rim as well as inside the hole.
        let grid = active.clone();
        for (i, used) in active.iter_mut().enumerate() {
            *used |= (i % stride > 0 && grid[i - 1])
                || (i % stride + 1 < stride && grid[i + 1])
                || (i >= stride && grid[i - stride])
                || (i + stride < grid.len() && grid[i + stride]);
        }
        let shifts = active
            .into_iter()
            .enumerate()
            .map(|(i, used)| {
                let x = (hole.x - target.left) as f32 + (i % stride * STEP) as f32;
                let y = (hole.y - target.top) as f32 + (i / stride * STEP) as f32;
                let distance = motion
                    .support
                    .iter()
                    .map(|&[u, v]| (u - x).powi(2) + (v - y).powi(2))
                    .fold(f32::MAX, f32::min)
                    .sqrt();
                let penalty = if motion.support.len() < 6 {
                    1.6 + (distance - 22.).max(0.) * 0.22
                } else {
                    (distance - 38.).max(0.) * 0.075
                };
                let [dx, dy] = if used && penalty < 14. {
                    refine(target, source, motion.pose, x, y)
                } else {
                    [0.; 2]
                };
                [dx, dy, penalty]
            })
            .collect();
        Self { stride, shifts }
    }

    #[inline]
    pub(super) fn at(&self, x: usize, y: usize) -> [f32; 3] {
        let k = x / STEP + y / STEP * self.stride;
        let s = x as f32 / STEP as f32;
        let t = y as f32 / STEP as f32;
        let row = |i| {
            add(
                self.shifts[i],
                scale(sub(self.shifts[i + 1], self.shifts[i]), s.fract()),
            )
        };
        let a = row(k);
        add(a, scale(sub(row(k + self.stride), a), t.fract()))
    }
}

pub(super) fn refine(
    target: &View,
    source: &View,
    pose: crate::flow::Pose,
    x: f32,
    y: f32,
) -> [f32; 2] {
    let w = target.dims().0;
    let g = &source.gray;
    let mut best = [0.; 2];
    // Fit the vehicle first, then the local edge. Residuals from the
    // two different supports cannot be compared with one another.
    for (r, step, iterations) in [(24, 4, 2), (14, 2, 3)] {
        let mut offset = best;
        let mut cost = f32::MAX;
        for _ in 0..iterations {
            let (mut xx, mut yy, mut xy, mut bx, mut by) = (140., 140., 0., 0., 0.);
            let (mut err, mut n) = (0., 0.);
            for j in (-r..=r).step_by(step) {
                for i in (-r..=r).step_by(step) {
                    let (px, py) = (x + i as f32, y + j as f32);
                    if !target.clear_pixel(px, py) {
                        continue;
                    }
                    let [u, v] = pose.apply([px, py]);
                    let (u, v) = (u + offset[0], v + offset[1]);
                    if !source.clear(u, v) {
                        continue;
                    }
                    let k = v as usize * w + u as usize;
                    let (a, b, c, d) = (
                        g[k] as f32,
                        g[k + 1] as f32,
                        g[k + w] as f32,
                        g[k + w + 1] as f32,
                    );
                    let du = (b - a) + (a + d - b - c) * v.fract();
                    let dv = (c - a) + (a + d - b - c) * u.fract();
                    let value = a + (b - a) * u.fract() + dv * v.fract();
                    let a = py as usize * w + px as usize;
                    let residual = target.gray[a] as f32 - value;
                    // Use the edge in both exposures. A blurred donor alone
                    // often underestimates a sharp window frame's displacement.
                    let gx = 0.5 * (target.gray[a + 1] as f32 - target.gray[a - 1] as f32);
                    let gy = 0.5 * (target.gray[a + w] as f32 - target.gray[a - w] as f32);
                    let du = du + (gx - du) * 0.5;
                    let dv = dv + (gy - dv) * 0.5;
                    let weight = 1. / (1. + (residual / 15.).powi(2));
                    xx += du * du * weight;
                    yy += dv * dv * weight;
                    xy += du * dv * weight;
                    bx += residual * du * weight;
                    by += residual * dv * weight;
                    err += residual.abs().min(32.);
                    n += 1.;
                }
            }
            if n < 12. || err / n >= cost {
                break;
            }
            best = offset;
            cost = err / n;
            let det = xx * yy - xy * xy;
            let dx = (yy * bx - xy * by) / det;
            let dy = (xx * by - xy * bx) / det;
            if dx * dx + dy * dy < 0.01 {
                break;
            }
            offset[0] = (offset[0] + dx).clamp(-4., 4.);
            offset[1] = (offset[1] + dy).clamp(-4., 4.);
        }
    }
    best
}
