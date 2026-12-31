//! Residual material registration on a moving projective chart.
//! Never integrate optical flow blindly: every measurement has to match
//! texture on a user reference, even after a run of hidden frames.
use crate::{
    bend::{Basis, Grid, Shape, System, V, add, dot, mix, mul, project, sub},
    homography::{H, Template, pyramid, size, sized},
    inbetween::Motion,
    plane::{Hit, Plane, Quad, valid},
};
use anyhow::{Context, Result};
use image::RgbaImage;
use rayon::prelude::*;
use std::{collections::BTreeMap, sync::Arc};

struct Domain {
    w: usize,
    h: usize,
    pad: usize,
}
impl Domain {
    fn new([w, h]: V) -> Self {
        let k = (580. / w.max(h)).min((164000. / (w * h)).sqrt()).min(1.2);
        Self {
            w: (w * k).max(32.) as usize,
            h: (h * k).max(32.) as usize,
            pad: 22,
        }
    }
    #[inline]
    fn pixel(&self, [x, y]: V) -> V {
        let off = self.pad as f32 - 0.5;
        [x * self.w as f32 + off, y * self.h as f32 + off]
    }
    #[inline]
    fn norm(&self, [x, y]: V) -> V {
        let off = self.pad as f32 - 0.5;
        [(x - off) / self.w as f32, (y - off) / self.h as f32]
    }
    #[inline]
    fn scale(&self, [x, y]: V) -> V {
        [x * self.w as f32, y * self.h as f32]
    }
    fn sample(&self, im: &RgbaImage, q: Quad) -> Image {
        self.raster(im, q, |p| p)
    }
    fn dewarped(&self, im: &RgbaImage, q: Quad, g: Grid, verts: &[V]) -> Image {
        self.raster(im, q, |p| g.basis(p).at(verts))
    }
    fn raster(&self, im: &RgbaImage, q: Quad, warp: impl Fn(V) -> V + Sync) -> Image {
        let h = H::new(sized(q, im.width() as f32, im.height() as f32));
        let (w, height) = (self.w + 2 * self.pad, self.h + 2 * self.pad);
        let mut rgb = RgbaImage::new(w as u32, height as u32);
        let mut y = vec![0f32; w * height];
        y.par_chunks_mut(w)
            .zip(rgb.as_mut().par_chunks_mut(w * 4))
            .enumerate()
            .with_min_len(24)
            .for_each(|(j, (row, pixels))| {
                for (i, lum) in row.iter_mut().enumerate() {
                    let [x, y] = project(h, warp(self.norm([i as f32, j as f32])));
                    let sample = crate::surface::read(im, x - 0.5, y - 0.5);
                    *lum = sample[0] * 0.299 + sample[1] * 0.587 + sample[2] * 0.114;
                    pixels[i * 4..i * 4 + 4].copy_from_slice(&sample.map(|x| (x + 0.5) as u8));
                }
            });
        Image {
            w,
            h: height,
            y,
            rgb,
        }
    }
}
struct Image {
    w: usize,
    h: usize,
    y: Vec<f32>,
    rgb: RgbaImage,
}
impl Image {
    #[inline]
    fn at(&self, [x, y]: V) -> f32 {
        let i = x as usize + y as usize * self.w;
        let (x, y) = (x - x.floor(), y - y.floor());
        let a = self.y[i] + x * (self.y[i + 1] - self.y[i]);
        let b = self.y[i + self.w] + x * (self.y[i + self.w + 1] - self.y[i + self.w]);
        a + y * (b - a)
    }
    fn inside(&self, [x, y]: V, r: f32) -> bool {
        x > r && y > r && x < self.w as f32 - r - 1. && y < self.h as f32 - r - 1.
    }
}

const D: usize = 7;
const N: usize = D * D;
struct Point {
    p: V,
    material: V,
    b: Basis,
    src: [f32; N],
    grad: [V; N],
    hess: [f32; 3],
    ss: f32,
    strength: f32,
}
fn patch(i: usize) -> V {
    [(i % D) as f32 - 3., (i / D) as f32 - 3.]
}
impl Point {
    fn make(im: &Image, p: V, material: V, g: Grid) -> Self {
        let mut src = [0.; N];
        let mut grad = [[0.; 2]; N];
        let mut sum = 0.;
        let mut mean = [0.; 2];
        for i in 0..N {
            let x = add(p, patch(i));
            src[i] = im.at(x);
            sum += src[i];
            grad[i] = [0, 1].map(|k| {
                let a = if k == 0 { [1., 0.] } else { [0., 1.] };
                (im.at(add(x, a)) - im.at(sub(x, a))) * 0.5
            });
            mean = add(mean, grad[i]);
        }
        let mut h = [0.; 3];
        let mut ss = 0.;
        for i in 0..N {
            src[i] -= sum / N as f32;
            ss += src[i] * src[i];
            grad[i] = sub(grad[i], mul(mean, 1. / N as f32));
            let [x, y] = grad[i];
            h[0] += x * x;
            h[1] += x * y;
            h[2] += y * y;
        }
        let r = (h[0] * h[2] - h[1] * h[1]) / (h[0] + h[2] + 1.);
        let strength = (ss / (ss + 840.)) * (0.14 + 0.86 * r / (r + 185.));
        Self {
            p,
            material,
            b: g.basis(material),
            src,
            grad,
            hess: h,
            ss,
            strength,
        }
    }
    // Inverse-compositional normalized patch refinement. The two Jacobian
    // vectors warp the whole support with the local crease, not just its centre.
    fn refine(&self, im: &Image, mut centre: V, [x, y]: [V; 2], steps: usize) -> (V, f32) {
        let [a, b, c] = self.hess;
        let reg = (a + c) * 0.024 + 4.;
        let det = (a + reg) * (c + reg) - b * b;
        let mut best = (centre, 0.);
        let extent = 3. * (x[0].abs() + y[0].abs()).max(x[1].abs() + y[1].abs()) + 1.;
        for step in 0..steps {
            if !im.inside(centre, extent) {
                break;
            }
            let (mut sum, mut ss, mut ab) = (0., 0., 0.);
            let mut obs = [0.; N];
            for j in 0..D {
                let mut q = add(centre, add(mul(x, -3.), mul(y, j as f32 - 3.)));
                for k in 0..D {
                    let i = j * D + k;
                    let v = im.at(q);
                    obs[i] = v;
                    sum += v;
                    ss += v * v;
                    ab += self.src[i] * v;
                    q = add(q, x);
                }
            }
            ss = (ss - sum * sum / N as f32).max(1.);
            let corr = ab / ((ss + 60.) * (self.ss + 60.)).sqrt();
            if corr > best.1 {
                best = (centre, corr)
            }
            if corr < 0.18 || step + 1 == steps || corr + 0.025 < best.1 {
                break;
            }
            let gain = (self.ss / ss).sqrt().clamp(0.5, 2.);
            let mut e = [0.; 2];
            for i in 0..N {
                e = add(
                    e,
                    mul(self.grad[i], self.src[i] - (obs[i] - sum / N as f32) * gain),
                )
            }
            let dx = ((c + reg) * e[0] - b * e[1]) / det;
            let dy = ((a + reg) * e[1] - b * e[0]) / det;
            if dx * dx + dy * dy < 0.0008 {
                break;
            }
            centre = add(
                centre,
                add(mul(x, dx.clamp(-1.45, 1.45)), mul(y, dy.clamp(-1.45, 1.45))),
            );
        }
        best
    }
}
fn points(d: &Domain, g: Grid, im: &Image) -> Vec<Point> {
    let mut out = vec![];
    // Distribute corners over the material; a dense logo must not dictate
    // the entire cloth. Retain weaker edges at narrow folds too.
    let step = (((d.w * d.h) as f32 / (g.len() * 6) as f32).sqrt().round() as usize).clamp(6, 15);
    for y in (1..d.h - 1).step_by(step) {
        for x in (1..d.w - 1).step_by(step) {
            let mut best = 0.;
            let mut p = [0.; 2];
            for j in (y..(y + step).min(d.h - 1)).step_by(3) {
                for i in (x..(x + step).min(d.w - 1)).step_by(3) {
                    let mut h = [0.; 3];
                    let centre = (j + d.pad) * im.w + i + d.pad;
                    for v in [-2, 0, 2] {
                        let m = centre.wrapping_add_signed(v * im.w as isize);
                        for k in [m - 2, m, m + 2] {
                            let u = im.y[k + 1] - im.y[k - 1];
                            let t = im.y[k + im.w] - im.y[k - im.w];
                            h[0] += u * u;
                            h[1] += u * t;
                            h[2] += t * t;
                        }
                    }
                    let tr = h[0] + h[2];
                    let value = (h[0] * h[2] - h[1] * h[1]) / (tr + 1.) + tr * 0.009;
                    if value > best {
                        best = value;
                        p = [(i + d.pad) as f32, (j + d.pad) as f32]
                    }
                }
            }
            if best > 8. {
                let feat = Point::make(im, p, d.norm(p), g);
                if feat.ss > 240. {
                    out.push(feat)
                }
            }
        }
    }
    out
}
struct Observation {
    value: V,
    weight: f32,
}
const UNIT: [V; 2] = [[1., 0.], [0., 1.]];
fn measure(
    pt: &Point,
    d: &Domain,
    cur: &Image,
    flow: Option<&Motion>,
    predicted: V,
    velocity: V,
) -> Observation {
    let [x, y] = pt.p;
    let f = flow.map(|f| f.motion(x, y, false)).unwrap_or_default();
    let flow_at = add(pt.p, [f.x, f.y]);
    let predicted = d.pixel(predicted);
    let (mut pos, mut corr) = pt.refine(cur, predicted, UNIT, 5);
    let delta = sub(pos, flow_at);
    if corr < 0.94 && dot(delta, delta) > 0.40 && f.confidence > 0.015 {
        let (a, c) = pt.refine(cur, flow_at, UNIT, 5);
        if c > corr + 0.018 {
            pos = a;
            corr = c
        }
    }
    if corr < 0.85 {
        let v = d.scale(velocity);
        let (a, c) = pt.refine(cur, sub(predicted, v), UNIT, 4);
        if c > corr {
            pos = a;
            corr = c
        }
    }
    let b = flow
        .map(|f| f.motion(pos[0], pos[1], true))
        .unwrap_or_default();
    let roundtrip = sub(add(pos, [b.x, b.y]), pt.p);
    let err = dot(roundtrip, roundtrip);
    let speed = sub(pos, predicted);
    let confidence = (0.22 + 0.78 / (1. + err / 7.)).max(0.78 / (1. + dot(speed, speed) / 12.));
    let w = pt.strength * confidence * ((corr - 0.54) * 2.5).clamp(0., 1.).powi(2);
    Observation {
        value: sub(d.norm(pos), pt.material),
        weight: w,
    }
}

struct Sheet {
    points: Vec<Point>,
    reference: Image,
}
impl Sheet {
    fn new(d: &Domain, g: Grid, im: &RgbaImage, q: Quad) -> Self {
        let reference = d.sample(im, q);
        Self {
            points: points(d, g, &reference),
            reference,
        }
    }
    fn solve(
        &self,
        d: &Domain,
        g: Grid,
        cur: &Image,
        prior: &[V],
        speed: &[V],
        weak: bool,
    ) -> (Vec<V>, Vec<f32>, f32, u16) {
        let flow = weak.then(|| Motion::new(&self.reference.rgb, &cur.rgb));
        let forecast = prior
            .iter()
            .zip(speed)
            .map(|(&a, &v)| add(a, v))
            .collect::<Vec<_>>();
        let mut obs = self
            .points
            .par_iter()
            .with_min_len(40)
            .map(|pt| {
                measure(
                    pt,
                    d,
                    cur,
                    flow.as_ref(),
                    pt.b.at(&forecast),
                    pt.b.at(speed),
                )
            })
            .collect::<Vec<_>>();
        let mut shift = forecast
            .iter()
            .enumerate()
            .map(|(i, &p)| sub(p, g.vertex(i)))
            .collect::<Vec<_>>();
        let mut solved = prior.to_vec();
        let mut reg = vec![0.; g.len()];
        let mut mass = vec![0.; g.len()];
        let mut accepted = 0u16;
        let mut total = 0.;
        for pass in 0..4 {
            if pass >= 2 {
                // Linearize a second time in the newly deformed domain.
                obs.par_iter_mut()
                    .zip(&self.points)
                    .with_min_len(48)
                    .for_each(|(m, pt)| {
                        let a = pt.b.at(&solved);
                        let jac = UNIT.map(|v| {
                            let project = |sign: f32| {
                                g.basis(d.norm(add(pt.p, mul(v, 2. * sign)))).at(&solved)
                            };
                            mul(d.scale(sub(project(1.), project(-1.))), 0.25)
                        });
                        let (v, ncc) = pt.refine(cur, d.pixel(a), jac, 5);
                        let conf = ((ncc - 0.64) / 0.31).clamp(0., 1.);
                        if conf > 0. || m.weight < 0.1 {
                            let delta = sub(v, d.pixel(a));
                            m.value = sub(d.norm(v), pt.material);
                            m.weight = pt.strength
                                * conf
                                * conf
                                * (0.53 + 0.47 / (1. + dot(delta, delta) / 3.2))
                        } else {
                            m.weight *= 0.17
                        }
                    })
            }
            let mut sys = System::new(
                g,
                if pass == 0 { 0.098 } else { 0.036 },
                if pass == 0 { 0.24 } else { 0.076 },
            );
            let scale = [12., 5.5, 3.6, 2.2][pass];
            mass.fill(0.);
            reg.fill(0.);
            accepted = 0;
            total = 0.;
            for i in 0..g.len() {
                let p = g.vertex(i);
                let v = mix(
                    sub(prior[i], p),
                    sub(forecast[i], p),
                    if weak { 0.25 } else { 0.68 },
                );
                sys.vertex(i, v, if weak { 0.037 } else { 0.055 });
                sys.vertex(i, [0.; 2], if weak { 0.002 } else { 0.008 });
            }
            for (pt, m) in self.points.iter().zip(&obs) {
                let diff = d.scale(sub(pt.b.at(&shift), m.value));
                let e = dot(diff, diff) / (scale * scale);
                let wt = m.weight / (1. + e);
                sys.add(pt.b, m.value, wt);
                if wt > 0.055 {
                    accepted += 1
                }
                total += wt;
                for (i, k) in pt.b.0.into_iter().zip(pt.b.1) {
                    reg[i] += wt * k;
                    mass[i] += pt.strength * k
                }
            }
            sys.solve(&mut shift, if pass == 0 { 24 } else { 16 });
            for i in 0..g.len() {
                solved[i] = add(g.vertex(i), shift[i])
            }
            g.limit(prior, &mut solved);
            for i in 0..g.len() {
                shift[i] = sub(solved[i], g.vertex(i))
            }
        }
        let den: f32 = mass.iter().sum();
        let coverage = total / den.max(3.);
        // Low support both where texture is absent and where material became hidden.
        let confidence = reg
            .iter()
            .zip(&mass)
            .map(|(&a, &b)| (a / (b + 0.17) * 1.36).clamp(0., 1.))
            .collect::<Vec<_>>();
        (solved, confidence, coverage, accepted)
    }
}
// Estimate the low-frequency part of the recovered warp when the global
// chart is unavailable. Fit a plane to the node offsets; never extrapolate
// the motion of an isolated, possibly occluded corner.
fn carry(g: Grid, points: &[V], q: Quad) -> Quad {
    let mut avg = [0.; 2];
    let mut slope = [[0.; 2]; 2];
    let mut den = [0.; 2];
    for (i, &v) in points.iter().enumerate() {
        let p = g.vertex(i);
        let z = sub(v, p);
        avg = add(avg, z);
        for k in 0..2 {
            let x = p[k] - 0.5;
            slope[k] = add(slope[k], mul(z, x));
            den[k] += x * x
        }
    }
    let h = H::new(q);
    let candidate = [[0., 0.], [1., 0.], [1., 1.], [0., 1.]].map(|p| {
        let mut v = add(p, mul(avg, 1. / g.len() as f32));
        for k in 0..2 {
            v = add(v, mul(slope[k], (p[k] - 0.5) / den[k]))
        }
        project(h, v)
    });
    if valid(candidate) { candidate } else { q }
}
fn change_chart(g: Grid, src: Quad, dst: Quad, v: &mut [V]) {
    let h = H::new(src);
    let inv = H::new(dst).inverse();
    for p in &mut *v {
        *p = crate::bend::uv(inv, project(h, *p))
    }
    if !g.valid(v) {
        v.copy_from_slice(&g.flat())
    }
}

// Sparse transport does not change the identity of the object. Validate
// measurements in both images and fit a smooth *increment* on the last
// observed surface. Absolute registration to the reference follows below.
struct Prediction {
    q: Quad,
    start: Vec<V>,
    support: f32,
}
fn advance(
    sheet: &Sheet,
    g: Grid,
    prev: &crate::flow::Pyramid,
    next: &crate::flow::Pyramid,
    q: Quad,
    pose: &[V],
    velocity: &[V],
    confidence: &[f32],
) -> Option<Prediction> {
    use crate::flow::Patch;
    let (w, h) = next.0[0].dimensions();
    let src = H::new(sized(q, w as f32, h as f32));
    let hop = (sheet.points.len() / 230).max(1);
    let matches = sheet
        .points
        .par_iter()
        .step_by(hop)
        .filter_map(|pt| {
            let a = pt.b.at(pose);
            let evidence =
                pt.b.0
                    .iter()
                    .zip(pt.b.1)
                    .map(|(&i, k)| confidence[i] * k)
                    .sum::<f32>();
            if evidence < 0.065 || pt.strength < 0.12 {
                return None;
            }
            let x = project(src, a);
            let v = pt.b.at(velocity);
            let seed = add(x, v);
            let mut y = seed;
            let mut weight = 0.;
            for l in (0..=2).rev() {
                let scale = (1usize << l) as f32;
                let origin = sub(mul(x, 1. / scale), [0.5; 2]);
                let target = sub(mul(y, 1. / scale), [0.5; 2]);
                let Some(p) = Patch::create(&prev.0[l], origin) else {
                    continue;
                };
                let Some((r, corr)) = p.align(&next.0[l], target, [1., 0.]) else {
                    continue;
                };
                if corr < 0.69 {
                    continue;
                }
                let dy = sub(r, target);
                if dot(dy, dy) > 96. {
                    continue;
                }
                y = mul(add(r, [0.5; 2]), scale);
                if l == 0 {
                    let back = Patch::create(&next.0[l], r)?;
                    let (b, c) = back.align(&prev.0[l], origin, [1., 0.])?;
                    let e = sub(origin, b);
                    weight = pt.strength
                        * (0.35 + 0.65 * evidence)
                        * ((c.min(corr) - 0.68) * 3.5).clamp(0., 1.)
                        / (1. + dot(e, e) * 2.6);
                }
            }
            if weight <= 0.045 {
                return None;
            }
            Some((pt.b, sub(y, seed), weight))
        })
        .collect::<Vec<_>>();
    if matches.len() < 7 {
        return None;
    }
    let mut update = vec![[0.; 2]; g.len()];
    let mut support = 0.;
    for scale in [14., 4., 2.2] {
        let mut sys = System::new(g, 0.25, 0.32);
        support = 0.;
        for i in 0..g.len() {
            sys.vertex(i, [0.; 2], 0.026)
        }
        for &(b, offset, weight) in &matches {
            let err = sub(b.at(&update), offset);
            let strength = weight / (1. + dot(err, err) / (scale * scale));
            sys.add(b, offset, strength);
            support += strength;
        }
        sys.solve(&mut update, 20);
    }
    let inv = src.inverse();
    let mut start = pose
        .iter()
        .enumerate()
        .map(|(i, &a)| crate::bend::uv(inv, add(project(src, a), add(velocity[i], update[i]))))
        .collect::<Vec<_>>();
    g.limit(pose, &mut start);
    let estimate = carry(g, &start, q);
    change_chart(g, q, estimate, &mut start);
    Some(Prediction {
        q: estimate,
        start,
        support: support / (sheet.points.len().div_ceil(hop) as f32),
    })
}
fn motion_delta(q: Quad, prev: &[V], next: Quad, solved: &[V], dims: (u32, u32)) -> Vec<V> {
    let (w, h) = (dims.0 as f32, dims.1 as f32);
    let (a, b) = (H::new(sized(q, w, h)), H::new(sized(next, w, h)));
    prev.iter()
        .zip(solved)
        .map(|(&p, &r)| sub(project(b, r), project(a, p)))
        .collect()
}

// A folded patch can reappear at a different width, shear and position.
// Reacquire from spatially balanced band-pass samples of the last user
// reference, not the last (possibly occluded) frame. The winning affine
// seed must still pass the independent material-space patch solve.
struct Locator {
    points: Vec<(V, f32)>,
    rel: Quad,
    dims: V,
    ncc: f32,
}
fn band(im: &image::GrayImage) -> Vec<f32> {
    let (w, h) = (im.width() as usize, im.height() as usize);
    let y = im.as_raw();
    (0..w * h)
        .into_par_iter()
        .with_min_len(8192)
        .map(|i| {
            if i < w * 2 || i + w * 2 >= y.len() || i % w < 2 || i % w + 2 >= w {
                return 0.;
            }
            let x = y[i] as f32;
            let avg =
                (y[i - 2] as f32 + y[i + 2] as f32 + y[i + w * 2] as f32 + y[i - w * 2] as f32)
                    * 0.25;
            let detail = x - avg;
            detail / (detail * detail + 220.).sqrt()
        })
        .collect()
}
impl Locator {
    fn new(im: &image::GrayImage, q: Quad) -> Self {
        let dims = [im.width() as f32, im.height() as f32];
        let q = sized(q, dims[0], dims[1]);
        let h = H::new(q);
        let centre = h.at(0., 0.);
        let mut points = vec![];
        let field = band(im);
        let mut ncc = 0.;
        let [w, l] = size(q);
        let dx = (w as usize / 17).max(1);
        let dy = (l as usize / 15).max(1);
        let inv = h.inverse();
        let top = q.iter().map(|p| p[1] as usize).min().unwrap().max(2);
        let left = q.iter().map(|p| p[0] as usize).min().unwrap().max(2);
        let right = q
            .iter()
            .map(|p| p[0] as usize)
            .max()
            .unwrap()
            .min(im.width() as usize - 2);
        let bottom = q
            .iter()
            .map(|p| p[1] as usize)
            .max()
            .unwrap()
            .min(im.height() as usize - 2);
        for y in (top..bottom).step_by(dy) {
            for x in (left..right).step_by(dx) {
                let u = inv.at(x as f32 + 0.5, y as f32 + 0.5);
                if u[0].abs() > 1. || u[1].abs() > 1. {
                    continue;
                }
                let value = field[y * im.width() as usize + x];
                ncc += value * value;
                points.push((sub([x as f32 + 0.5, y as f32 + 0.5], centre), value));
            }
        }
        Self {
            points,
            rel: q.map(|p| sub(p, centre)),
            dims,
            ncc,
        }
    }
    fn seek(&self, im: &image::GrayImage, previous: Quad) -> Option<(Quad, f32)> {
        if self.ncc < 8. || self.points.len() < 50 {
            return None;
        }
        let [w, h] = self.dims;
        let width = w as usize;
        let field = band(im);
        let [cw, ch] = size(self.rel);
        let step = (cw.min(ch) / 31.).floor().max(1.) as usize;
        let radius = (cw.max(ch) * 0.7).round().clamp(9., 64.) as i32;
        let centre = H::new(sized(previous, w, h)).at(0., 0.);
        let score = |xy: V, transform: [V; 2], precise: bool| {
            let mut dot = 0.;
            let mut energy = 0.;
            let a = sub(xy, [0.5; 2]);
            for &(p, v) in &self.points {
                let [x, y] = add(a, add(mul(transform[0], p[0]), mul(transform[1], p[1])));
                if !(x >= 0. && x < w - 1. && y >= 0. && y < h - 1.) {
                    continue;
                }
                let i = x as usize + y as usize * width;
                let b = if precise {
                    let (tx, ty) = (x - x.floor(), y - y.floor());
                    let k = field[i] + tx * (field[i + 1] - field[i]);
                    let l = field[i + width] + tx * (field[i + width + 1] - field[i + width]);
                    k + ty * (l - k)
                } else {
                    field[i]
                };
                dot += b * v;
                energy += b * b
            }
            dot / ((energy + 0.5) * self.ncc).sqrt()
        };
        let initial = [0.58, 0.78, 1., 1.24, 1.54]
            .into_iter()
            .flat_map(|x| {
                [0.82, 1., 1.22].into_iter().flat_map(move |y| {
                    [-0.28f32, 0., 0.28].into_iter().map(move |a| {
                        let (s, c) = a.sin_cos();
                        [[x * c, x * s], [-y * s, y * c]]
                    })
                })
            })
            .collect::<Vec<_>>();
        let (mut best, mut pos, mut mat) = initial
            .into_par_iter()
            .map(|mat| {
                let mut best = 0.;
                let mut point = centre;
                let offsets = self
                    .points
                    .iter()
                    .map(|&(p, v)| {
                        let [x, y] = add(mul(mat[0], p[0]), mul(mat[1], p[1]));
                        ([x.round() as i32, y.round() as i32], v)
                    })
                    .collect::<Vec<_>>();
                for y in (-radius..=radius).step_by(step) {
                    for x in (-radius..=radius).step_by(step) {
                        let (cx, cy) = (centre[0] as i32 + x, centre[1] as i32 + y);
                        let (mut product, mut energy) = (0., 0.);
                        for &([dx, dy], v) in &offsets {
                            let (u, t) = ((cx + dx) as usize, (cy + dy) as usize);
                            if u >= width || t >= h as usize {
                                continue;
                            }
                            let b = field[t * width + u];
                            product += v * b;
                            energy += b * b;
                        }
                        let s = product / ((energy + 0.5) * self.ncc).sqrt()
                            - 0.038 * ((x * x + y * y) as f32) / (radius * radius) as f32;
                        if s > best {
                            best = s;
                            point = [cx as f32 + 0.5, cy as f32 + 0.5]
                        }
                    }
                }
                (best, point, mat)
            })
            .max_by(|a, b| a.0.total_cmp(&b.0))?;
        if best < 0.28 {
            return None;
        }
        best = score(pos, mat, true);
        for iter in 0..5 {
            let step = 2f32.powi(-iter);
            for _ in 0..3 {
                for dim in 0..6 {
                    let (x, m) = (pos, mat);
                    for sign in [-1., 1.] {
                        let (mut v, mut k) = (x, m);
                        if dim < 2 {
                            v[dim] += step * sign
                        } else {
                            k[dim / 2 - 1][dim % 2] += sign * 0.12 * step
                        }
                        let s = score(v, k, true);
                        if s > best {
                            best = s;
                            pos = v;
                            mat = k
                        }
                    }
                }
            }
        }
        let q = self.rel.map(|p| {
            let [x, y] = add(pos, add(mul(mat[0], p[0]), mul(mat[1], p[1])));
            [x / w, y / h]
        });
        let area = mat[0][0] * mat[1][1] - mat[0][1] * mat[1][0];
        (best > 0.49 && valid(q) && (0.38..2.8).contains(&area)).then_some((q, best))
    }
}

// Extend each track a short distance past the midpoint. Never cross a
// human key. Only the overlap is evaluated twice, including partial solves.
fn overlap(a: i64, b: i64) -> (i64, i64) {
    let mid = (a + b).div_euclid(2) + 1;
    let wing = ((b - a + 1) / 3).min(4);
    ((mid - wing).max(a + 1), (mid + wing).min(b))
}

// Blend two consistent registrations *in source space*. Residual UVs
// computed under different projective charts cannot be averaged directly.
// If the solves disagree by a large amount, keep one actual observation.
fn reconcile(
    g: Grid,
    left: (&Hit, &Shape),
    right: (&Hit, &Shape),
    span: (i64, i64),
) -> (Hit, Shape) {
    let ((a, x), (b, y)) = (left, right);
    let phase = (a.f - span.0 + 1) as f32 / (span.1 - span.0 + 1) as f32;
    let phase = phase * phase * (3. - 2. * phase);
    let ratio = |p: f32, l: f32, r: f32| p * r / ((1. - p) * l + p * r).max(1e-6);
    let t = ratio(phase, 0.12 + a.score, 0.12 + b.score);
    let fallback = || {
        if t < 0.5 {
            (*a, x.clone())
        } else {
            (*b, y.clone())
        }
    };
    let q = std::array::from_fn(|i| mix(a.q[i], b.q[i], t));
    if !valid(q) {
        return fallback();
    }
    let (h, k, inv) = (H::new(a.q), H::new(b.q), H::new(q).inverse());
    let mut v = x.decode(g);
    let mut weights = vec![0.; g.len()];
    let mut e = 0.;
    for (i, (u, p)) in v.iter_mut().zip(y.decode(g)).enumerate() {
        let (l, r) = (x.d[i][2] as f32 / 255., y.d[i][2] as f32 / 255.);
        let blend = ratio(t, 0.36 + l, 0.36 + r);
        let (src, dst) = (project(h, *u), project(k, p));
        let diff = sub(crate::bend::uv(inv, src), crate::bend::uv(inv, dst));
        let err = dot(diff, diff);
        e += err;
        *u = crate::bend::uv(inv, mix(src, dst, blend));
        weights[i] = (l + (r - l) * blend) / (1. + err * 120.);
    }
    if e > g.len() as f32 * 0.016 || !g.valid(&v) {
        return fallback();
    }
    let hit = Hit {
        focus_match: false,
        f: a.f,
        q,
        key: false,
        score: a.score + t * (b.score - a.score),
        support: ((1. - t) * a.support as f32 + t * b.support as f32).round() as u16,
    };
    (hit, Shape::pack(hit.f, g, &v, &weights))
}

// A user-set quadrilateral fixes the four extreme vertices. Register
// interior texture against the master chart, compensating smoothly for
// its residual corner drift without moving the explicit control points.
fn hold_corners(g: Grid, data: &mut [V]) {
    let corners = [0, g.cols, g.len() - 1 - g.cols, g.len() - 1];
    let mut sys = System::new(g, 0.35, 0.75);
    for i in 0..g.len() {
        sys.vertex(i, [0.; 2], 0.12)
    }
    for i in corners {
        sys.vertex(i, sub(g.vertex(i), data[i]), 300.)
    }
    let mut offsets = vec![[0.; 2]; g.len()];
    sys.solve(&mut offsets, 40);
    for (p, x) in data.iter_mut().zip(offsets) {
        *p = add(*p, x)
    }
    for i in corners {
        data[i] = g.vertex(i)
    }
    g.limit(&g.flat(), data);
}

// Wide-baseline patch search is reserved for uncertain re-entries. Work
// in the two rectified images, not at the scale of the decoded video.
// A larger support than the local flow patches disambiguates repeated folds.
fn search(from: &Image, to: &Image, p: [i32; 2], stride: i32, r: i32) -> Option<([i32; 2], f32)> {
    let [x, y] = p;
    let width = from.w as i32;
    let valid = |x: i32, y: i32| {
        x >= stride * 4
            && y >= stride * 4
            && x + stride * 4 < width
            && y + stride * 4 < from.h as i32
    };
    if !valid(x, y) {
        return None;
    }
    let offsets: [i32; 81] =
        std::array::from_fn(|i| ((i as i32 / 9 - 4) * width + (i as i32 % 9 - 4)) * stride);
    let mut sample = offsets.map(|o| from.y[(y * width + x + o) as usize]);
    let mean = sample.iter().sum::<f32>() / 81.;
    for v in &mut sample {
        *v -= mean
    }
    let power = sample.iter().map(|a| a * a).sum::<f32>();
    if power < 81. * 21. {
        return None;
    }
    let mut best = (0., p, 0.);
    let step = (r / 8).max(2);
    for (span, jump) in [(r, step), (step, 1)] {
        let centre = best.1;
        for y1 in (centre[1] - span..=centre[1] + span).step_by(jump as usize) {
            for x1 in (centre[0] - span..=centre[0] + span).step_by(jump as usize) {
                if !valid(x1, y1) {
                    continue;
                }
                let mut dots = [0.; 3];
                let i = y1 * width + x1;
                for k in 0..81 {
                    let v = to.y[(i + offsets[k]) as usize];
                    dots[0] += v;
                    dots[1] += v * v;
                    dots[2] += v * sample[k];
                }
                let ncc =
                    dots[2] / (power * (dots[1] - dots[0] * dots[0] / 81. + 64.).max(64.)).sqrt();
                let penalty = ((x1 - x).pow(2) + (y1 - y).pow(2)) as f32 / (r * r) as f32;
                let score = ncc - 0.119 * penalty;
                if score > best.0 {
                    best = (score, [x1, y1], ncc)
                }
            }
        }
    }
    (best.2 > 0.68).then_some((best.1, best.2))
}

// Look back one frame after the texture reappears. Keep only matches
// which return to their origin in the inverse search. Do not bridge a
// missing frame, alter a key, or propagate this refinement into a cut.
fn revisit(
    d: &Domain,
    g: Grid,
    observed: &RgbaImage,
    src: Quad,
    old: &mut Shape,
    registered: &Image,
    evidence: &[f32],
    coarse: bool,
) {
    let prior = old.decode(g);
    let observed = d.dewarped(observed, src, g, &prior);
    let (nx, ny) = ((g.cols * 2).clamp(7, 24), (g.rows * 2).clamp(7, 24));
    let stride = ((d.w / nx).min(d.h / ny) as i32 / 4).clamp(2, 5);
    let (stride, radius) = if coarse {
        (
            (stride + 1).min(5),
            (d.w.min(d.h) as i32 * 2 / 7).clamp(13, 42),
        )
    } else {
        (stride, (d.w.min(d.h) as i32 / 9).clamp(6, 18))
    };
    let matches = (0..nx * ny)
        .into_par_iter()
        .filter_map(|i| {
            let material = [
                (i % nx) as f32 / nx as f32 + 0.5 / nx as f32,
                (i / nx) as f32 / ny as f32 + 0.5 / ny as f32,
            ];
            let basis = g.basis(material);
            let trust = basis
                .0
                .into_iter()
                .zip(basis.1)
                .map(|(i, k)| evidence[i] * k)
                .sum::<f32>();
            if trust < 0.06 {
                return None;
            }
            let p = d.pixel(material).map(|x| x.round() as i32);
            let (q, v) = search(registered, &observed, p, stride, radius)?;
            let (back, b) = search(&observed, registered, q, stride, radius)?;
            let dist = (back[0] - p[0]).pow(2) + (back[1] - p[1]).pow(2);
            if dist > 25 {
                return None;
            }
            let weight = (0.26 + 0.74 * trust) * ((v.min(b) - 0.66) / 0.31).clamp(0., 1.)
                / (1. + dist as f32 * 0.15);
            let offset = sub(d.norm(q.map(|z| z as f32)), d.norm(p.map(|z| z as f32)));
            Some((basis, offset, weight))
        })
        .collect::<Vec<_>>();
    if matches.len() < 7 {
        return;
    }
    let mut shift = vec![[0.; 2]; g.len()];
    let mut support = vec![0.; g.len()];
    let first = old.d.iter().map(|v| v[2] as f32 / 255.).collect::<Vec<_>>();
    for scale in [40., 21., 12., 7.] {
        let mut sys = System::new(g, 0.065, 0.092);
        support.fill(0.);
        for i in 0..g.len() {
            sys.vertex(i, [0.; 2], 0.007 + first[i].powi(2) * 0.36)
        }
        for &(b, v, weight) in &matches {
            let err = d.scale(sub(b.at(&shift), v));
            let w = weight / (1. + dot(err, err) / (scale * scale));
            sys.add(b, v, w);
            for (i, k) in b.0.into_iter().zip(b.1) {
                support[i] += w * k
            }
        }
        sys.solve(&mut shift, 24);
    }
    let mut v = prior.clone();
    let mut confidence = vec![0.; g.len()];
    for i in 0..g.len() {
        v[i] = g.basis(add(g.vertex(i), shift[i])).at(&prior);

        confidence[i] = first[i].max((support[i] * 0.9).min(evidence[i]));
    }
    g.limit(&prior, &mut v);
    *old = Shape::pack(old.f, g, &v, &confidence)
}

pub(crate) fn follow(
    plane: &mut Plane,
    keys: &[Hit],
    lo: i64,
    hi: i64,
    get: &mut impl FnMut(i64) -> Result<Arc<RgbaImage>>,
    progress: &mut impl FnMut(f64) -> Result<()>,
) -> Result<()> {
    let mesh = plane.mesh.as_ref().context("没有曲面")?;
    let g = mesh.grid;
    let mut shapes: BTreeMap<_, _> = mesh
        .frames
        .iter()
        .filter(|s| s.f < lo || s.f >= hi)
        .map(|s| (s.f, s.clone()))
        .collect();
    let mut hits: BTreeMap<_, _> = plane
        .frames
        .iter()
        .filter(|x| x.key || x.f < lo || x.f >= hi)
        .map(|h| (h.f, *h))
        .collect();
    let trace = std::env::var_os("FRAMEWEFT_SURFACE_TIMING").is_some();
    let mut costs = [0u128; 5];
    let total = (hi - lo - keys.len() as i64
        + keys
            .windows(2)
            .map(|pair| {
                let (l, r) = overlap(pair[0].f, pair[1].f);
                r - l
            })
            .sum::<i64>())
    .max(1);
    let mut done = 0;
    let base = plane.at(plane.base).context("需要原始表面")?;
    let im = get(base.f)?;
    let d = Domain::new(size(sized(base.q, im.width() as f32, im.height() as f32)));
    let reference = Sheet::new(&d, g, &im, base.q);
    for (index, key) in keys.iter().enumerate() {
        let im = if key.f == base.f {
            im.clone()
        } else {
            get(key.f)?
        };
        let pyramid_key = pyramid(&im);
        let locator = Locator::new(&pyramid_key.0[2], key.q);
        let mut key_pose = g.flat();
        let mut conf = vec![1.; g.len()];
        if key.f != base.f {
            let cur = d.sample(&im, key.q);
            let (data, weights, score, _) =
                reference.solve(&d, g, &cur, &key_pose, &vec![[0.; 2]; g.len()], true);
            if score > 0.14 {
                key_pose = data;
                hold_corners(g, &mut key_pose);
                conf = weights
            }
        }
        shapes.insert(key.f, Shape::pack(key.f, g, &key_pose, &conf));
        let left = if index > 0 {
            overlap(keys[index - 1].f, key.f).0
        } else {
            lo
        };
        let right = if index + 1 < keys.len() {
            overlap(key.f, keys[index + 1].f).1
        } else {
            hi
        };

        let local;
        let sheet = if key.f == plane.base {
            &reference
        } else {
            // When the appearance changes between manual anchors, sample
            // the new reference back into material coordinates first.
            let registered = d.dewarped(&im, key.q, g, &key_pose);
            local = Sheet {
                points: points(&d, g, &registered),
                reference: registered,
            };
            &local
        };
        for (step, n) in [(1, right - key.f - 1), (-1, key.f - left)] {
            if n <= 0 {
                continue;
            }
            let mut template = Template::new(&pyramid_key, key.q, plane.margin);
            let mut prev = key_pose.clone();
            let mut velocity = vec![[0.; 2]; g.len()];
            let still = velocity.clone();
            let mut strength = conf.clone();
            let mut prior = key.q;
            let mut missing = 0;
            let mut last = None;
            let mut weak = None::<(Arc<RgbaImage>, f32)>;
            for i in 1..=n {
                let f = key.f + i * step;
                done += 1;
                progress(done as f64 / total as f64 * 0.992)?;
                let clock = std::time::Instant::now();
                let im = get(f)?;
                costs[0] += clock.elapsed().as_micros();
                let clock = std::time::Instant::now();
                let current = pyramid(&im);
                costs[1] += clock.elapsed().as_micros();
                let clock = std::time::Instant::now();
                let predict = if missing == 0 {
                    advance(
                        sheet,
                        g,
                        last.as_ref().unwrap_or(&pyramid_key),
                        &current,
                        prior,
                        &prev,
                        &velocity,
                        &strength,
                    )
                } else {
                    None
                };
                let mut q = predict
                    .as_ref()
                    .map_or_else(|| carry(g, &prev, prior), |x| x.q);
                let mut start = predict
                    .as_ref()
                    .map_or_else(|| prev.clone(), |x| x.start.clone());
                let trust = predict.as_ref().map_or(0., |x| x.support);
                let mut rigid = 0.;
                if missing == 0 {
                    template.seed(prior)
                }
                if trust < 0.042 {
                    if let Some((chart, s, _)) = template.track(&current) {
                        if s > 0.31 {
                            q = chart;
                            start = prev.clone();
                            rigid = s;
                        }
                    }
                }
                costs[2] += clock.elapsed().as_micros();
                let clock = std::time::Instant::now();
                let cur = d.sample(&im, q);
                let mut result = sheet.solve(
                    &d,
                    g,
                    &cur,
                    &start,
                    &still,
                    trust < 0.13
                        || i % 8 == 0
                        || strength.iter().filter(|&&v| v < 0.28).count() * 10 > g.len(),
                );
                costs[3] += clock.elapsed().as_micros();
                let clock = std::time::Instant::now();
                if result.2 < 0.32 && trust >= 0.042 {
                    template.seed(prior);
                    if let Some((chart, score, _)) = template.track(&current) {
                        let candidate = d.sample(&im, chart);
                        let fresh = sheet.solve(&d, g, &candidate, &prev, &still, true);
                        if fresh.2 > result.2 + 0.035 {
                            result = fresh;
                            q = chart;
                            start = prev.clone();
                            rigid = score;
                        }
                    }
                }
                if result.2 < 0.40
                    && (missing < 4 || i % 3 == 0)
                    && let Some((chart, score)) = locator.seek(&current.0[2], prior)
                {
                    let candidate = d.sample(&im, chart);
                    let fresh = sheet.solve(&d, g, &candidate, &g.flat(), &still, true);
                    if fresh.2 > result.2 + 0.018 && fresh.2 > 0.17 {
                        result = fresh;
                        q = chart;
                        start = g.flat();
                        rigid = score * 0.72;
                    }
                }
                costs[4] += clock.elapsed().as_micros();
                let (mut data, weights, support, count) = result;
                let spread = weights.iter().filter(|&&x| x > 0.10).count();
                let confident = count >= 6
                    && spread * 12 >= g.len()
                    && support > if missing > 0 { 0.21 } else { 0.115 };
                if !confident && rigid < 0.39 {
                    velocity.fill([0.; 2]);
                    missing += 1;
                    weak = None;
                    continue;
                }
                let quality =
                    (support * 1.03 + rigid * 0.12 + trust.min(0.3) * 0.18).clamp(0.10, 1.);
                if !confident {
                    data = start.clone()
                } else if trust >= 0.055 {
                    for (j, p) in data.iter_mut().enumerate() {
                        let delta = d.scale(sub(*p, start[j]));
                        let k = 0.23 / (1. + dot(delta, delta) * 0.8);
                        *p = mix(*p, start[j], k);
                    }
                }
                g.limit(&start, &mut data);
                if let Some((old, score)) = weak.take()
                    && quality > score + 0.065
                    && confident
                    && let Some(shape) = shapes.get_mut(&(f - step))
                {
                    let reg = d.dewarped(&im, q, g, &data);
                    for coarse in [true, false] {
                        revisit(&d, g, &old, prior, shape, &reg, &weights, coarse)
                    }
                }
                let delta = motion_delta(prior, &prev, q, &data, im.dimensions());
                for j in 0..g.len() {
                    velocity[j] = if missing == 0 {
                        mul(mix(velocity[j], delta[j], 0.83), 0.87)
                    } else {
                        [0.; 2]
                    };
                }
                let hit = Hit {
                    focus_match: false,
                    f,
                    q,
                    key: false,
                    score: quality,
                    support: count,
                };
                if quality < 0.57 && !hits.contains_key(&f) {
                    weak = Some((im.clone(), quality))
                }
                let shape = Shape::pack(f, g, &data, &weights);
                let (hit, shape) = if let (Some(l), Some(s)) = (hits.get(&f), shapes.get(&f))
                    && index > 0
                {
                    reconcile(g, (l, s), (&hit, &shape), overlap(keys[index - 1].f, key.f))
                } else {
                    (hit, shape)
                };
                hits.insert(f, hit);
                shapes.insert(f, shape);
                strength = weights;
                prev = data;
                prior = q;
                missing = 0;
                last = Some(current);
            }
        }
    }
    if trace {
        eprintln!(
            "surface us, {done} frames: read, pyramid, transport, mesh, recovery {:?}",
            costs
        );
    }
    // A manual surface correction is a point on the actual source frame.
    // Preserve that pixel across a change of tracking chart. Art pins are UV.
    for pin in &mut plane.mesh.as_mut().unwrap().pins {
        if !pin.art
            && pin.f >= lo
            && pin.f < hi
            && let Ok(i) = plane.frames.binary_search_by_key(&pin.f, |h| h.f)
            && let Some(h) = hits.get(&pin.f)
        {
            let src = project(H::new(plane.frames[i].q), pin.goal);
            let p = crate::bend::uv(H::new(h.q).inverse(), src);
            if p.iter().all(|v| (-1.0..=2.).contains(v)) {
                pin.goal = p
            }
        }
    }
    plane.frames = hits.into_values().collect();
    plane.mesh.as_mut().unwrap().frames = Arc::new(shapes.into_values().collect());
    Ok(())
}
