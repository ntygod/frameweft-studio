//! Register a small moving region against the user's clean frame. A car
//! behind a caption can expose too little area for a whole-object fit.
//! Compare only the visible side of each block, then require neighbouring
//! blocks to agree before sampling through the hidden side.
use super::*;
use rayon::prelude::*;

const R: i32 = 20;
const SEARCH: i32 = 116;

#[derive(Clone, Copy)]
struct Shift {
    dx: i32,
    dy: i32,
    cost: f32,
}

fn find(target: &View, reference: &[u8], x: i32, y: i32) -> Option<Shift> {
    let (width, height) = target.dims();
    let mut samples = Vec::with_capacity(121);
    let (mut sum, mut square) = (0., 0.);
    for v in (y - R..=y + R).step_by(4) {
        for u in (x - R..=x + R).step_by(4) {
            if target.clear_pixel(u as f32, v as f32) {
                let k = v as usize * width + u as usize;
                let q = target.gray[k] as i32;
                samples.push((k, q));
                sum += q as f32;
                square += (q * q) as f32;
            }
        }
    }
    let n = samples.len() as f32;
    if n < 13. || square * n - sum * sum < 36. * n * n {
        return None;
    }
    let error = |dx: i32, dy: i32, limit: i32| {
        let shift = dy as isize * width as isize + dx as isize;
        let mut e = 0;
        for &(k, q) in &samples {
            e += (reference[k.wrapping_add_signed(shift)] as i32 - q).pow(2);
            if e >= limit {
                break;
            }
        }
        e
    };
    let steady = (error(0, 0, i32::MAX) as f32 / n).sqrt();
    if steady < 7. {
        return None;
    }
    let mx = width as i32 - x - R - 1;
    let my = height as i32 - y - R - 1;
    let mut best = Shift {
        dx: 0,
        dy: 0,
        cost: steady.min(34.),
    };
    for (radius, step) in [(SEARCH, 4), (3, 1)] {
        let prior = best;
        for dy in (R - y).max(prior.dy - radius)..=my.min(prior.dy + radius) {
            if (dy - prior.dy) % step != 0 {
                continue;
            }
            let low = (R - x).max(prior.dx - radius);
            for dx in (low..=mx.min(prior.dx + radius)).step_by(step as usize) {
                let penalty = 0.03 * ((dx * dx + dy * dy) as f32).sqrt();
                let limit = ((best.cost - penalty).max(0.).powi(2) * n).ceil() as i32;
                let e = error(dx, dy, limit);
                if e < limit {
                    best = Shift {
                        dx,
                        dy,
                        cost: (e as f32 / n).sqrt() + penalty,
                    };
                }
            }
        }
    }
    let gain = steady - best.cost;
    if gain < 3. || best.dx * best.dx + best.dy * best.dy < 9 {
        return None;
    }
    best.cost -= (gain * 0.25).min(14.);
    Some(best)
}

pub(super) struct Blocks {
    step: usize,
    cols: usize,
    rows: usize,
    field: Vec<Option<Shift>>,
}
impl Blocks {
    pub(super) fn new(target: &View, still: &Still, hole: &Hole) -> Self {
        let step = (((hole.w * hole.h) as f32 / 3000.).sqrt().ceil() as usize).max(8);
        let (cols, rows) = (hole.w.div_ceil(step), hole.h.div_ceil(step));
        let mut cells = vec![false; cols * rows];
        for &i in &hole.pixels {
            cells[i / hole.w / step * cols + i % hole.w / step] = true;
        }
        let gray: Vec<_> = still
            .image
            .pixels()
            .map(|p| lum(color(p)).round() as u8)
            .collect();
        let x0 = (hole.x - target.left) as usize + step / 2;
        let y0 = (hole.y - target.top) as usize + step / 2;
        let field = cells
            .par_iter()
            .enumerate()
            .map(|(i, &used)| {
                if !used {
                    return None;
                }
                find(
                    target,
                    &gray,
                    (x0 + i % cols * step) as i32,
                    (y0 + i / cols * step) as i32,
                )
            })
            .collect();
        let mut grid = Self {
            step,
            cols,
            rows,
            field,
        };
        let supported = grid
            .field
            .iter()
            .enumerate()
            .map(|(i, &v)| {
                let a = v?;
                let mut votes = 0;
                grid.near(i % cols, i / cols, 2, |_, _, b| {
                    if (a.dx - b.dx).pow(2) + (a.dy - b.dy).pow(2) <= 25 {
                        votes += 1;
                    }
                });
                (votes >= 3).then_some(a)
            })
            .collect();
        grid.field = supported;
        grid
    }

    fn near(&self, x: usize, y: usize, r: usize, mut visit: impl FnMut(usize, usize, Shift)) {
        for j in y.saturating_sub(r)..=(y + r).min(self.rows - 1) {
            for i in x.saturating_sub(r)..=(x + r).min(self.cols - 1) {
                if let Some(value) = self.field[j * self.cols + i] {
                    visit(i, j, value);
                }
            }
        }
    }

    pub(super) fn sample(
        &self,
        x: usize,
        y: usize,
        u: u32,
        v: u32,
        still: &Still,
        target: &View,
    ) -> Option<((u32, u32), f32)> {
        let mut best = None;
        let mut cost = 25.;
        self.near(x / self.step, y / self.step, 3, |i, j, v| {
            let dx = (i * self.step + self.step / 2).abs_diff(x) as f32;
            let dy = (j * self.step + self.step / 2).abs_diff(y) as f32;
            let e = v.cost.max(2.) + 0.7 * (dx * dx + dy * dy).sqrt();
            if e < cost {
                cost = e;
                best = Some(v);
            }
        });
        let a = best?;
        // Two moving surfaces can share a block. Check the selected motion
        // against the visible pixels closest to this stroke as well.
        let mut residual = 0.;
        let mut n = 0;
        for r in [3, 6, 10, 15] {
            for (i, j) in [
                (0, r),
                (0, -r),
                (r, 0),
                (-r, 0),
                (r, r),
                (-r, r),
                (r, -r),
                (-r, -r),
            ] {
                let (px, py) = (u as i32 + i, v as i32 + j);
                if !target.clear_pixel(px as f32, py as f32) {
                    continue;
                }
                let Some(q) = still
                    .image
                    .get_pixel_checked((px + a.dx) as u32, (py + a.dy) as u32)
                else {
                    continue;
                };
                let e =
                    super::synthesis::error(color(&target.image[(px as u32, py as u32)]), color(q));
                n += 1;
                residual += if e > 30. { e + 20. } else { e };
            }
        }
        if n < 2 {
            return None;
        }
        let (u, v) = (u as i32 + a.dx, v as i32 + a.dy);
        still.image.get_pixel_checked(u as u32, v as u32)?;
        Some(((u as u32, v as u32), 0.42 * (cost + residual / n as f32)))
    }
}
