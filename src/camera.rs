//! Background-only camera solve. Geometry is in normalized pixel-edge units.
//! All observations match one of a small set of anchored views, never the
//! object being removed. Cross-checks are in processing-resolution pixels.
use crate::{
    flow::{Patch, Pyramid},
    homography::{H, solve},
};
use image::{GrayImage, RgbaImage};
use rayon::prelude::*;
type P = [f32; 2];
pub const ID: H = H([[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]]);
pub fn gray(im: &RgbaImage, w: u32, h: u32) -> GrayImage {
    let mut img = GrayImage::new(w, h);
    let (sw, sh) = im.dimensions();
    let sx = sw as f32 / w as f32;
    let sy = sh as f32 / h as f32;
    let pix = im.as_raw();
    if (sw, sh) == (w, h) {
        for (a, b) in img.as_mut().iter_mut().zip(pix.chunks_exact(4)) {
            *a = ((b[0] as u32 * 77 + b[1] as u32 * 150 + b[2] as u32 * 29) >> 8) as u8;
        }
    } else {
        let xs: Vec<_> = (0..w)
            .map(|x| {
                [
                    ((x as f32 + 0.25) * sx) as usize,
                    ((x as f32 + 0.75) * sx) as usize,
                ]
            })
            .collect();
        img.as_mut()
            .par_chunks_mut(w as usize)
            .with_min_len(48)
            .enumerate()
            .for_each(|(y, row)| {
                let yy = [
                    ((y as f32 + 0.25) * sy) as usize * sw as usize,
                    ((y as f32 + 0.75) * sy) as usize * sw as usize,
                ];
                for (a, &xx) in row.iter_mut().zip(&xs) {
                    let mut sum = 0;
                    for b in yy {
                        for x in xx {
                            let p = &pix[(x + b) * 4..];
                            sum += p[0] as u32 * 77 + p[1] as u32 * 150 + p[2] as u32 * 29;
                        }
                    }
                    *a = (sum >> 10) as u8;
                }
            });
    }
    img
}
struct Point {
    pos: P,
    tpl: [Option<Patch>; 3],
}
pub struct View {
    features: Vec<Point>,
    dims: P,
    pub anchor: H,
}
impl View {
    pub fn new(p: &Pyramid, matte: &GrayImage, anchor: H) -> Self {
        let im = &p.0[0];
        let (w, h) = im.dimensions();
        let step = ((w * h) as f32 / 450.).sqrt().max(13.) as u32;
        let mut features = Vec::new();
        // Distribute well-conditioned corners over the field of view. Do not
        // let a high contrast moving edge dominate the geometric fit.
        for by in (9..h.saturating_sub(9)).step_by(step as usize) {
            for bx in (9..w.saturating_sub(9)).step_by(step as usize) {
                let (mut best, mut pos) = (20., [0.; 2]);
                for y in (by..(by + step).min(h - 9)).step_by(4) {
                    for x in (bx..(bx + step).min(w - 9)).step_by(4) {
                        if matte[(x, y)][0] != 0 {
                            continue;
                        }
                        let (mut a, mut b, mut d) = (0., 0., 0.);
                        for j in [y - 2, y, y + 2] {
                            for i in [x - 2, x, x + 2] {
                                let gx = im[(i + 1, j)][0] as f32 - im[(i - 1, j)][0] as f32;
                                let gy = im[(i, j + 1)][0] as f32 - im[(i, j - 1)][0] as f32;
                                a += gx * gx;
                                b += gx * gy;
                                d += gy * gy;
                            }
                        }
                        let q = (a * d - b * b) / (a + d + 1.);
                        if q > best {
                            best = q;
                            pos = [x as f32 + 0.5, y as f32 + 0.5];
                        }
                    }
                }
                if pos[0] == 0. {
                    continue;
                }
                let tpl = std::array::from_fn(|i| {
                    Patch::create(&p.0[i], pos.map(|v| v / (1 << i) as f32 - 0.5))
                });
                if tpl[0].is_some() {
                    features.push(Point { pos, tpl });
                }
            }
        }
        Self {
            features,
            dims: [w as f32, h as f32],
            anchor,
        }
    }
    pub fn register(
        &self,
        image: &Pyramid,
        matte: &GrayImage,
        prior: H,
        wide: bool,
    ) -> Option<(H, f32)> {
        let [w, h] = self.dims;
        let g = prior.compose(self.anchor.inverse());
        let pairs = self
            .features
            .par_iter()
            .with_min_len(28)
            .filter_map(|point| {
                let [x, y] = point.pos;
                let u = [x / w, y / h];
                let q = g.at(u[0], u[1]);
                let b = g.at(u[0] + 1. / w, u[1]);
                let z = [(b[0] - q[0]) * w, (b[1] - q[1]) * h];
                let expect = [q[0] * w, q[1] * h];
                let mut v = expect;
                let mut score = 0.;
                for i in (0..=(if wide { 2 } else { 1 })).rev() {
                    let Some(patch) = point.tpl[i].as_ref() else {
                        continue;
                    };
                    let div = (1 << i) as f32;
                    if let Some((a, c)) = patch.align(&image.0[i], v.map(|t| t / div - 0.5), z)
                        && c > 0.30
                    {
                        if i == 0 {
                            score = c
                        }
                        v = a.map(|r| (r + 0.5) * div);
                    }
                }
                if score < 0.61
                    || (v[0] - expect[0]).hypot(v[1] - expect[1]) > if wide { 46. } else { 18. }
                    || v[0] < 1.
                    || v[1] < 1.
                    || v[0] >= w
                    || v[1] >= h
                    || matte[(v[0] as u32, v[1] as u32)][0] != 0
                {
                    return None;
                }
                Some((u, [v[0] / w, v[1] / h], score))
            })
            .collect::<Vec<_>>();
        let (m, s) = fit(&pairs, self.dims, self.features.len())?;
        Some((m.compose(self.anchor), s))
    }
}
fn mid(mut x: Vec<f32>) -> f32 {
    let n = x.len() / 2;
    *x.select_nth_unstable_by(n, f32::total_cmp).1
}
fn fit(pairs: &[(P, P, f32)], size: P, count: usize) -> Option<(H, f32)> {
    if pairs.len() < 10 {
        return None;
    }
    let tr = |j: usize| mid(pairs.iter().map(|(u, v, _)| v[j] - u[j]).collect());
    let (mut m, mut ratio) = (ID, 0.);
    m.0[0][2] = tr(0);
    m.0[1][2] = tr(1);
    let [w, h] = size;
    let center = H([[2., 0., -1.], [0., 2., -1.], [0., 0., 1.]]);
    let err = |k: H, u: P, v: P| {
        let r = k.at(u[0], u[1]);
        ((r[0] - v[0]) * w).hypot((r[1] - v[1]) * h)
    };
    // Graduated robust fit of the residual from identity. A perspective DOF
    // must buy an actual reduction in reprojection error to overcome shrinkage.
    for radius in [12., 4., 1.7, 0.85, 0.6] {
        let mut a = [[0f32; 9]; 8];
        let mut total = 0.;
        for &(u, v, s) in pairs {
            let r = err(m, u, v) / radius;
            let k = s * s / (1. + r * r);
            total += k;
            if k < 0.012 {
                continue;
            }
            let [x, y] = u.map(|x| x * 2. - 1.);
            let [l, t] = v.map(|x| x * 2. - 1.);
            for row in [
                [x, y, 1., 0., 0., 0., -x * l, -y * l, l - x],
                [0., 0., 0., x, y, 1., -x * t, -y * t, t - y],
            ] {
                for i in 0..8 {
                    let d = k * row[i];
                    if d != 0. {
                        for j in i..9 {
                            a[i][j] += d * row[j]
                        }
                    }
                }
            }
        }
        if total < 5. {
            return None;
        }
        for (i, r) in a.iter_mut().enumerate() {
            r[i] += if i >= 6 {
                if total > 50. { 0.12 } else { 1.8 }
            } else {
                0.003
            };
        }
        let [a, b, c, d, e, f, g, h] = solve(a)?;
        m = center
            .inverse()
            .compose(H([[1. + a, b, c], [d, 1. + e, f], [g, h, 1.]]))
            .compose(center);
        ratio = total / count as f32;
    }
    let mut support = [false; 16];
    let mut ok = 0;
    for &(u, v, _) in pairs {
        if err(m, u, v) < 1.65 {
            support[(u[0] * 4.) as usize + 4 * (u[1] * 4.) as usize] = true;
            ok += 1;
        }
    }
    if ok < 10 || support.iter().filter(|&&v| v).count() < 4 || ratio < 0.032 {
        return None;
    }
    let t = m.0;
    let det = t[0][0] * t[1][1] - t[0][1] * t[1][0];
    if !(0.48..1.95).contains(&det) || t[2][0].abs() + t[2][1].abs() > 0.34 {
        return None;
    }
    Some((m, (ratio * 1.5 + 0.25).min(1.)))
}
pub fn forecast(last: H, before: H) -> H {
    let mut m = last;
    for j in 0..3 {
        for i in 0..3 {
            m.0[j][i] += 0.78 * (last.0[j][i] - before.0[j][i]);
        }
    }
    m
}
