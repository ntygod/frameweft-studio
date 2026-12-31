//! Short-to-long correspondence. Short step flow moves the search windows,
//! never their templates. A few coherent texture patches give a local
//! distance to the original contour, even when the current silhouette has
//! already swallowed a stationary surface. Unmatched parts remain free.
use crate::inbetween::Motion;
use image::RgbaImage;
use rayon::prelude::*;

const STRIDE: usize = 12;
#[derive(Clone)]
pub(super) struct Patch {
    ref_xy: [i32; 2],
    xy: [i32; 2],
    sample: [u8; 25],
    misses: u16,
    weight: f32,
}
pub(super) struct Landmarks {
    patches: Vec<Patch>,
    key: Vec<i16>,
    w: usize,
}
#[derive(Default, Clone, Copy)]
struct Vote {
    x: f32,
    y: f32,
    confidence: f32,
}
pub(super) struct Field<'a> {
    cells: Vec<Vote>,
    cols: usize,
    key: &'a [i16],
    w: usize,
    pub(super) next: Vec<Patch>,
}
fn gray(p: &RgbaImage) -> Vec<u8> {
    p.as_raw()
        .chunks_exact(4)
        .map(|q| ((q[0] as u16 + 2 * q[1] as u16 + q[2] as u16) >> 2) as u8)
        .collect()
}
impl Landmarks {
    pub(super) fn new(im: &RgbaImage, mask: &[u8], offset: [usize; 2]) -> Self {
        let (w, h) = (im.width() as usize, im.height() as usize);
        let key: Vec<_> = super::energy::band(mask, w)
            .into_iter()
            .zip(mask)
            .map(|(d, &m)| if m > 127 { d as i16 } else { -(d as i16) })
            .collect();
        let mut patches = vec![];
        let g = gray(im);
        for y in (5..h.saturating_sub(4)).step_by(14) {
            for x in (5..w.saturating_sub(4)).step_by(14) {
                let mut peak = 42;
                let mut p = None;
                for v in (y..(y + 14).min(h - 4)).step_by(3) {
                    for u in (x..(x + 14).min(w - 4)).step_by(3) {
                        let i = v * w + u;
                        if key[i] < 8 || key[i] > 115 {
                            continue;
                        }
                        let dx = g[i - 2].abs_diff(g[i + 2]) as i32;
                        let dy = g[i - 2 * w].abs_diff(g[i + 2 * w]) as i32;
                        let q = dx.min(dy) + dx.max(dy) / 2;
                        if q > peak {
                            peak = q;
                            p = Some([u, v]);
                        }
                    }
                }
                if let Some([u, v]) = p {
                    patches.push(Patch {
                        ref_xy: [u as i32, v as i32],
                        xy: [(u + offset[0]) as i32, (v + offset[1]) as i32],
                        sample: std::array::from_fn(|i| {
                            g[(v - 4 + (i / 5) * 2) * w + u - 4 + (i % 5) * 2]
                        }),
                        misses: 0,
                        weight: 1.,
                    })
                }
            }
        }
        Self { patches, w, key }
    }
    pub(super) fn track(
        &self,
        im: &RgbaImage,
        origin: [usize; 2],
        movement: [f32; 2],
        flow: &Motion,
    ) -> Field<'_> {
        let (w, h) = (im.width() as usize, im.height() as usize);
        let [l, t] = origin.map(|v| v as i32);
        let g = gray(im);
        // Do not advance the landmarks if the matte later rejects this frame.
        let mut next = self.patches.clone();
        next.par_iter_mut().with_min_len(16).for_each(|p| {
            let [x, y] = [p.xy[0] - l, p.xy[1] - t];
            let q = flow.motion(x as f32, y as f32, false);
            let a = if p.misses < 4 {
                0.65 + q.confidence * 0.35
            } else {
                0.18
            };
            let px = x + (a * q.x + (1. - a) * movement[0]).round() as i32;
            let py = y + (a * q.y + (1. - a) * movement[1]).round() as i32;
            let mut best = 1000.;
            let mut pos = [px, py];
            let r = if p.misses > 0 { 7 } else { 4 };
            let mut test = |u: i32, v: i32, pos: &mut [i32; 2]| {
                if u < 4 || v < 4 || u + 4 >= w as i32 || v + 4 >= h as i32 {
                    return;
                }
                let mut err = 0i32;
                for j in 0..5 {
                    let s = (v as usize + 2 * j - 4) * w + u as usize - 4;
                    for i in 0..5 {
                        err += p.sample[j * 5 + i].abs_diff(g[s + 2 * i]).min(65) as i32;
                    }
                    if err as f32 > best * 25. {
                        return;
                    }
                }
                let e = err as f32 / 25. + 0.14 * ((u - px).pow(2) + (v - py).pow(2)) as f32;
                if e < best {
                    best = e;
                    *pos = [u, v]
                }
            };
            for v in (py - r..=py + r).step_by(2) {
                for u in (px - r..=px + r).step_by(2) {
                    test(u, v, &mut pos)
                }
            }
            let [u, v] = pos;
            for j in v - 1..=v + 1 {
                for i in u - 1..=u + 1 {
                    test(i, j, &mut pos)
                }
            }
            if best > 21. {
                p.xy = [px + l, py + t];
                p.weight = 0.;
                p.misses = p.misses.saturating_add(1)
            } else {
                p.xy = [pos[0] + l, pos[1] + t];
                p.weight = ((22. - best) / 14.).min(1.);
                p.misses = 0;
            }
        });
        // Rapid foreshortening can hide an entire row of landmarks. After
        // several misses, seed the next search from the nearest surviving
        // *key-local* neighbours; do not let failed patches walk forever.
        let trusted: Vec<_> = next
            .iter()
            .filter(|v| v.weight > 0.48)
            .map(|v| (v.ref_xy, [v.xy[0] - v.ref_xy[0], v.xy[1] - v.ref_xy[1]]))
            .collect();
        for q in &mut next {
            if q.misses % 4 != 3 {
                continue;
            }
            let (mut sum, mut dx, mut dy) = (0., 0., 0.);
            for &(pos, d) in &trusted {
                let r = (pos[0] - q.ref_xy[0]).pow(2) + (pos[1] - q.ref_xy[1]).pow(2);
                if r < 85 * 85 {
                    let k = 1. / (1. + r as f32 / 950.).powi(2);
                    sum += k;
                    dx += k * d[0] as f32;
                    dy += k * d[1] as f32
                }
            }
            if sum > 0.12 {
                q.xy = [
                    q.ref_xy[0] + (dx / sum).round() as i32,
                    q.ref_xy[1] + (dy / sum).round() as i32,
                ]
            }
        }
        let cols = w.div_ceil(STRIDE) + 1;
        let rows = h.div_ceil(STRIDE) + 1;
        let mut cells = vec![Vote::default(); cols * rows];
        // Accumulate translation and its spread in local neighbourhoods.
        // Motion boundaries with contradictory evidence have low weight.
        let mut spread = vec![0f32; cells.len()];
        let mut local = vec![Vec::<[f32; 3]>::new(); cells.len()];
        for p in &next {
            if p.weight == 0. {
                continue;
            }
            let [u, v] = [p.xy[0] - l, p.xy[1] - t];
            let [dx, dy] = [(p.ref_xy[0] - u) as f32, (p.ref_xy[1] - v) as f32];
            let (x, y) = (u as usize / STRIDE, v as usize / STRIDE);
            for j in y.saturating_sub(6)..rows.min(y + 8) {
                for i in x.saturating_sub(6)..cols.min(x + 8) {
                    let d = (i as i32 * STRIDE as i32 - u).pow(2)
                        + (j as i32 * STRIDE as i32 - v).pow(2);
                    if d > 80 * 80 {
                        continue;
                    }
                    let k = j * cols + i;
                    let a = p.weight / (1. + d as f32 / 810.).powi(2);
                    local[k].push([a, dx, dy]);
                    let c = &mut cells[k];
                    c.confidence += a;
                    c.x += dx * a;
                    c.y += dy * a;
                    spread[k] += a * (dx * dx + dy * dy);
                }
            }
        }
        for ((v, s), votes) in cells.iter_mut().zip(spread).zip(local) {
            let a = v.confidence;
            if a == 0. {
                continue;
            }
            v.x /= a;
            v.y /= a;
            let variance = (s / a - v.x * v.x - v.y * v.y).max(0.);
            v.confidence = (a / 0.26).min(1.) / (1. + variance / 130.);
            if variance > 32. && a > 0.13 && votes.len() >= 3 {
                // Choose a coherent local cluster instead of averaging two
                // incompatible motions (e.g. a turning limb over a torso).
                let mut best = 0.;
                let mut chosen = (0., 0.);
                let mut votes = votes;
                votes.sort_unstable_by(|a, b| b[0].total_cmp(&a[0]));
                for &[_, x, y] in votes.iter().take(5) {
                    let (mut sum, mut u, mut t) = (0., 0., 0.);
                    for &[w, dx, dy] in &votes {
                        let k = w / (1. + ((dx - x).powi(2) + (dy - y).powi(2)) / 165.).powi(2);
                        sum += k;
                        u += k * dx;
                        t += k * dy;
                    }
                    if sum > best {
                        best = sum;
                        chosen = (u / sum, t / sum)
                    }
                }
                let confidence = (best / 0.25).min(1.) * (best / a * 1.58).min(1.);
                if confidence > v.confidence {
                    *v = Vote {
                        x: chosen.0,
                        y: chosen.1,
                        confidence,
                    }
                }
            }
        }
        Field {
            next,
            cells,
            cols,
            key: &self.key,
            w: self.w,
        }
    }
    pub(super) fn accept(&mut self, mut next: Vec<Patch>, [dx, dy]: [i32; 2]) {
        if [dx, dy] != [0, 0] {
            for p in &mut next {
                p.xy[0] += dx;
                p.xy[1] += dy;
            }
        }
        self.patches = next;
    }
}
impl Field<'_> {
    pub(super) fn support(&self, x: usize, y: usize) -> (f32, f32) {
        let i = x / STRIDE + y / STRIDE * self.cols;
        let (a, b) = (
            (x % STRIDE) as f32 / STRIDE as f32,
            (y % STRIDE) as f32 / STRIDE as f32,
        );
        let mut z = 0.;
        let (mut dx, mut dy) = (0., 0.);
        for (j, w) in [
            (i, (1. - a) * (1. - b)),
            (i + 1, a * (1. - b)),
            (i + self.cols, (1. - a) * b),
            (i + self.cols + 1, a * b),
        ] {
            let v = self.cells[j];
            let k = v.confidence * w;
            z += k;
            dx += k * v.x;
            dy += k * v.y;
        }
        if z < 0.06 {
            return (0., 0.);
        }
        let px = (x as f32 + dx / z).round() as i32;
        let py = (y as f32 + dy / z).round() as i32;
        if px < 0 || py < 0 || px as usize >= self.w || py as usize >= self.key.len() / self.w {
            return (-42., z);
        }
        (self.key[py as usize * self.w + px as usize] as f32 / 3., z)
    }
}
