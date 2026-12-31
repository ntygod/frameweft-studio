//! Couple a thin brush path to a single piecewise-smooth source curve.
//! Coarse RGB blocks alone will otherwise chase different parts of the
//! background on opposite sides of a two-pixel line.
use crate::{brush::Mark, motion::Shape, vision::pixels};
use image::RgbaImage;
use std::collections::BTreeMap;
#[derive(Clone)]
pub(crate) struct Curve {
    pub vertical: bool,
    pub x: i32,
    pub y: Vec<f32>,
    pub sign: f32,
    pub fg: [u8; 3],
}
#[derive(Clone, Copy)]
pub(crate) struct Fringe {
    pub x: i32,
    pub y: i32,
    pub alpha: u8,
    pub fg: [u8; 3],
}
struct Field<'a> {
    im: &'a RgbaImage,
    vertical: bool,
}
impl Field<'_> {
    fn rgb(&self, x: i32, y: i32) -> [u8; 3] {
        let (u, v) = if self.vertical { (y, x) } else { (x, y) };
        let [r, g, b, _] = self.im[(
            u.clamp(0, self.im.width() as i32 - 1) as u32,
            v.clamp(0, self.im.height() as i32 - 1) as u32,
        )]
            .0;
        [r, g, b]
    }
    fn response(&self, x: i32, y: i32, sign: f32) -> f32 {
        let a = luma(self.rgb(x, y - 3));
        let b = luma(self.rgb(x, y + 3));
        ((luma(self.rgb(x, y)) - (a + b) * 0.5) * sign - 0.26 * (a - b).abs()).clamp(-16., 64.)
    }
}
fn luma([r, g, b]: [u8; 3]) -> f32 {
    (r as f32 + 2. * g as f32 + b as f32) * 0.25
}
impl Curve {
    // Require a line to be distinct from *both* sides on two baselines.
    // A dark groove within a textured surface often passes the immediate
    // contrast test but does not remain bracketed by the same background.
    pub fn isolated(&self, im: &RgbaImage) -> bool {
        let field = Field {
            im,
            vertical: self.vertical,
        };
        let mut match_count = 0;
        let mut strong = 0;
        let mut total = 0;
        let mut broad = 0;
        for (i, y) in self.y.iter().enumerate().step_by(2) {
            let (x, y) = (self.x + i as i32, y.round() as i32);
            let c = field.rgb(x, y).map(f32::from);
            let near = [-3, 3].map(|k| field.rgb(x, y + k).map(f32::from));
            let far = [-7, 7].map(|k| field.rgb(x, y + k).map(f32::from));
            let bg: [f32; 3] = std::array::from_fn(|k| (near[0][k] + near[1][k]) * 0.5);
            let rms = |p: [f32; 3], q: [f32; 3]| -> f32 {
                ((0..3).map(|k| (p[k] - q[k]).powi(2)).sum::<f32>() / 3.).sqrt()
            };
            let strength = rms(bg, c);
            let material = rms(bg, self.fg.map(f32::from));
            let spread = near.into_iter().chain(far).map(|v| rms(bg, v)).sum::<f32>() * 0.25;
            let clean = spread < 6. + 0.30 * strength;
            if clean && strength > 18. && material > 42. {
                match_count += 1
            }
            if clean && strength > 37. && material > 62. {
                strong += 1
            }
            if spread > 19. {
                broad += 1
            }
            total += 1;
        }
        match_count * 5 >= total * 2 && strong * 6 >= total && broad * 3 < total * 2
    }
    pub fn shifted(&self, dx: i32, dy: i32) -> Self {
        let mut curve = self.clone();
        let (a, b) = if curve.vertical { (dy, dx) } else { (dx, dy) };
        curve.x += a;
        for v in &mut curve.y {
            *v += b as f32
        }
        curve
    }
    // First align the whole shape with a translation and a small rotation.
    // Then find a minimum-cost non-rigid seam within a narrow corridor.
    pub fn seek(&self, im: &RgbaImage, motion: [f32; 2], reach: i32) -> Option<(Self, f32)> {
        let field = Field {
            im,
            vertical: self.vertical,
        };
        let n = self.y.len();
        let [mut ux, mut vy] = motion.map(|v| v.round() as i32);
        if self.vertical {
            std::mem::swap(&mut ux, &mut vy)
        }
        let mut best = -1e6;
        let mut found = (0, 0, 0);
        let step = (n / 28).max(1);
        let m = n.div_ceil(step) as f32;
        let base: Vec<_> = self.y.iter().map(|v| v.round() as i32).collect();
        for a in (-reach..=reach).step_by(2) {
            for b in (-reach..=reach).step_by(2) {
                for slope in -2..=2 {
                    let mut total = 0.;
                    for k in (0..n).step_by(step) {
                        let y = base[k]
                            + vy
                            + b
                            + ((2 * k as i32 - n as i32) * slope + 14).div_euclid(28);
                        total += field.response(self.x + k as i32 + ux + a, y, self.sign)
                    }
                    let val =
                        total / m - 0.15 * (a.abs() + b.abs()) as f32 - 0.65 * (slope as f32).abs();
                    if val > best {
                        best = val;
                        found = (a, b, slope)
                    }
                }
            }
        }
        if best < 3. {
            return None;
        }
        let (dx, dy, slope) = found;
        let x = self.x + ux + dx;
        const R: i32 = 7;
        const N: usize = 15;
        let mut prev = [0.; N];
        let mut path = vec![[0u8; N]; n];
        let mut center = Vec::with_capacity(n);
        for i in 0..n {
            let predicted =
                self.y[i] + (vy + dy) as f32 + (2. * i as f32 - n as f32) * slope as f32 / 28.;
            center.push(predicted);
            let mut next = [0.; N];
            for s in 0..N {
                let off = s as i32 - R;
                let mut top = f32::NEG_INFINITY;
                for k in s.saturating_sub(2)..=(s + 2).min(N - 1) {
                    let cost = prev[k] - 9. * (s as f32 - k as f32).powi(2);
                    if cost > top {
                        path[i][s] = k as u8;
                        top = cost
                    }
                }
                let r = field.response(x + i as i32, predicted.round() as i32 + off, self.sign);
                next[s] = top + r - 0.66 * (off * off) as f32;
            }
            prev = next;
        }
        let mut j = (0..N).max_by(|&a, &b| prev[a].total_cmp(&prev[b]))?;
        let mut count = 0;
        let mut energy = 0.;
        for i in (0..n).rev() {
            let k = center[i].round() as i32 + j as i32 - R;
            let eval = |y| field.response(x + i as i32, y, self.sign);
            let (a, b, c) = (eval(k - 1), eval(k), eval(k + 1));
            energy += b;
            count += usize::from(b > 10.);
            center[i] = k as f32 + ((c - a) * 0.5 / (2. * b - a - c).max(1.)).clamp(-0.45, 0.45);
            j = path[i][j] as usize;
        }
        let value = energy / n as f32;
        if count * 100 < n * 42 || value < 10. {
            return None;
        }
        let mut y = center.clone();
        for i in 1..n - 1 {
            y[i] = center[i] * 0.5 + 0.25 * (center[i - 1] + center[i + 1])
        }
        Some((
            Curve {
                x,
                y,
                ..self.clone()
            },
            value,
        ))
    }

    pub fn fringe(&self, im: &RgbaImage, dst: &mut Vec<Fringe>) {
        let field = Field {
            im,
            vertical: self.vertical,
        };
        for (i, &v) in self.y.iter().enumerate() {
            let x = self.x + i as i32;
            let j = v.round() as i32;
            let a = field.rgb(x, j - 3);
            let b = field.rgb(x, j + 3);
            let col =
                |k: usize, d: i32| a[k] as f32 + (b[k] as f32 - a[k] as f32) * (3 + d) as f32 / 6.;
            let contrast = field.response(x, j, self.sign);
            if contrast < 1. {
                continue;
            }
            for d in -2..=2 {
                let c = field.rgb(x, j + d);
                let mut dot = 0.;
                let mut den = 0.;
                for (k, f) in self.fg.iter().enumerate() {
                    let fg = *f as f32 - col(k, d);
                    dot += (c[k] as f32 - col(k, d)) * fg;
                    den += fg * fg;
                }
                let alpha = (dot / den.max(1500.)).clamp(0., 1.);
                let error = (0..3)
                    .map(|k| {
                        (c[k] as f32 - col(k, d) * (1. - alpha) - self.fg[k] as f32 * alpha).powi(2)
                    })
                    .sum::<f32>();
                if alpha < 0.047 || error > 1800. {
                    continue;
                }
                let (x, y) = if self.vertical {
                    (j + d, x)
                } else {
                    (x, j + d)
                };
                dst.push(Fringe {
                    x,
                    y,
                    alpha: (255. * alpha).round() as u8,
                    fg: self.fg,
                })
            }
        }
    }
}

struct Strand {
    seed: Curve,
    active: Curve,
    area: [f32; 4],
    t: i64,
    speed: [f32; 2],
    failed: bool,
}
pub(crate) struct Guides {
    key: u32,
    t: i64,
    strands: Vec<Strand>,
}
impl Guides {
    pub fn new(s: &Shape, src: &RgbaImage) -> Self {
        let mut guides = Self {
            key: s.id,
            t: s.f,
            strands: Vec::new(),
        };
        if s.paint.is_empty() {
            return guides;
        }
        let [x0, y0, cw, ch] = pixels(src, s.rect);
        let (w, h) = (s.matte.w as usize, s.matte.h as usize);
        let mut mark = vec![false; w * h];
        for &[y, l, r, k] in &s.paint {
            mark[y as usize * w + l as usize..y as usize * w + r as usize].fill(k != 0);
        }
        let mut stack = Vec::new();
        for i in 0..mark.len() {
            if !mark[i] || guides.strands.len() >= 10 {
                continue;
            }
            mark[i] = false;
            stack.push(i);
            let mut pts = Vec::new();
            let mut rect = [w, h, 0, 0];
            while let Some(k) = stack.pop() {
                let (x, y) = (k % w, k / w);
                pts.push((x, y));
                rect = [
                    rect[0].min(x),
                    rect[1].min(y),
                    rect[2].max(x),
                    rect[3].max(y),
                ];
                for j in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                    for u in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                        if std::mem::take(&mut mark[j * w + u]) {
                            stack.push(j * w + u)
                        }
                    }
                }
            }
            let [l, u, r, b] = rect;
            let height = b - u;
            let width = r - l;
            let n = height.max(width) + 1;
            if !(28..=520).contains(&n) || pts.len() > 7 * n {
                continue;
            }
            let vertical = height > width;
            let mut ys = vec![Vec::new(); n];
            for (x, y) in pts {
                if vertical {
                    ys[y - u].push(x)
                } else {
                    ys[x - l].push(y)
                }
            }
            if ys.iter().filter(|a| a.len() > 7).count() > n / 8 {
                continue;
            }
            let x = x0 + ((l as f32 + 0.5) * cw as f32 / w as f32) as u32;
            let y = y0 + ((u as f32 + 0.5) * ch as f32 / h as f32) as u32;
            let (x, scale, cross, origin) = if vertical {
                (y, ch as f32 / h as f32, cw as f32 / w as f32, x0)
            } else {
                (x, cw as f32 / w as f32, ch as f32 / h as f32, y0)
            };
            let centers: Vec<f32> = ys
                .iter()
                .map(|runs| {
                    origin as f32
                        + (runs.iter().sum::<usize>() as f32 / runs.len() as f32 + 0.5) * cross
                        - 0.5
                })
                .collect();
            let y: Vec<_> = (0..(n as f32 * scale).round() as usize)
                .map(|i| {
                    let k = (i as f32 / scale).min((n - 1) as f32);
                    centers[k as usize] * (1. - k.fract())
                        + centers[(k.ceil() as usize).min(n - 1)] * k.fract()
                })
                .collect();
            if y.len() < 22 || y.len() > 1200 {
                continue;
            }
            let field = Field { im: src, vertical };
            let x = x as i32;
            let mut best = None;
            for sign in [-1., 1.] {
                let mut samples: Vec<_> = y
                    .iter()
                    .enumerate()
                    .map(|(i, v)| {
                        let a = x + i as i32;
                        let b = v.round() as i32;
                        (field.response(a, b, sign), field.rgb(a, b))
                    })
                    .collect();
                samples.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
                if samples[samples.len() / 3].0 < 10. {
                    continue;
                }
                let fg = samples[..samples.len() / 4]
                    .iter()
                    .max_by(|a, b| (sign * luma(a.1)).total_cmp(&(sign * luma(b.1))))
                    .unwrap()
                    .1;
                let initial = Curve {
                    vertical,
                    x,
                    y: y.clone(),
                    sign,
                    fg,
                };
                if let Some((seed, quality)) = initial.seek(src, [0.; 2], 2)
                    && quality > 13.
                {
                    best = Some(seed)
                }
            }
            if let Some(seed) = best {
                let area = [
                    l as f32 / w as f32,
                    u as f32 / h as f32,
                    (r + 1) as f32 / w as f32,
                    (b + 1) as f32 / h as f32,
                ];
                let area = std::array::from_fn(|i| {
                    s.rect[i % 2] as f32 + area[i] * s.rect[2 + i % 2] as f32
                });
                guides.strands.push(Strand {
                    active: seed.clone(),
                    seed,
                    area,
                    t: s.f,
                    speed: [0.; 2],
                    failed: false,
                })
            }
        }
        guides
    }

    fn adjust(&mut self, t: i64, src: &RgbaImage, marks: &mut Vec<Mark>, output: &mut Vec<Fringe>) {
        if t == self.t {
            return;
        }
        for s in &mut self.strands {
            let mut delta = [0., 0.];
            let mut count = 0;
            marks.retain(|m| {
                let [l, u, r, b] = s.area;
                let [x, y] = m.origin;
                if m.key == self.key
                    && m.keep
                    && x >= l - 0.00001
                    && x <= r + 0.00001
                    && y >= u - 0.00001
                    && y <= b + 0.00001
                {
                    delta[0] += (0.5 * (m.bounds[0] + m.bounds[2]) - x) * src.width() as f32;
                    delta[1] += (0.5 * (m.bounds[1] + m.bounds[3]) - y) * src.height() as f32;
                    count += 1;
                    return false;
                }
                true
            });
            if self.t.abs_diff(t) == 1 {
                s.t = self.t;
                s.active = s.seed.clone();
                s.speed = [0.; 2];
                s.failed = false;
            }
            if s.failed || s.t.abs_diff(t) != 1 || self.t.abs_diff(t) > 48 {
                continue;
            }
            let motion = if count > 0 && s.t == self.t {
                delta.map(|v| v / count as f32)
            } else {
                s.speed
            };
            if let Some((next, _)) = s.active.seek(src, motion, 18) {
                let a = (next.x - s.active.x) as f32;
                let b = next
                    .y
                    .iter()
                    .zip(&s.active.y)
                    .map(|(a, b)| a - b)
                    .sum::<f32>()
                    / next.y.len() as f32;
                let shift = if next.vertical { [b, a] } else { [a, b] };
                s.speed = std::array::from_fn(|k| 0.65 * shift[k] + 0.35 * s.speed[k]);
                s.active = next;
                s.t = t;
                s.active.fringe(src, output);
            } else {
                s.failed = true
            }
        }
    }
}
pub(crate) fn correct(
    guides: &mut BTreeMap<u32, Guides>,
    source: &RgbaImage,
    t: i64,
    key: u32,
    anchor: Option<&Shape>,
    marks: &mut Vec<Mark>,
) -> Vec<Fringe> {
    let mut output = Vec::new();
    if let Some(a) = anchor {
        guides.insert(key, Guides::new(a, source));
        // Walks are scheduled in key order. Only the latest pair of
        // constraints can still contribute to future frames.
        if guides.len() > 2
            && let Some((&id, _)) = guides.iter().min_by_key(|(_, g)| g.t)
        {
            guides.remove(&id);
        }
    } else {
        for (&id, g) in guides.iter_mut() {
            if id == key || marks.iter().any(|m| m.key == id) {
                g.adjust(t, source, marks, &mut output);
            }
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_curve_follows_a_bending_thread_and_rejects_a_flat_field() {
        let mut im = RgbaImage::from_pixel(132, 105, image::Rgba([207, 202, 198, 255]));
        let line = Curve {
            vertical: false,
            x: 20,
            y: vec![50.; 80],
            sign: -1.,
            fg: [24, 17, 11],
        };
        assert!(line.seek(&im, [0.; 2], 10).is_none());
        for i in 0..80 {
            let y = (55. + (i as f32 * 0.06).sin() * 2.).round() as u32;
            im[(20 + i, y)] = image::Rgba([24, 17, 11, 255])
        }
        let (corrected, _) = line.seek(&im, [0.; 2], 12).unwrap();
        let points: usize = corrected
            .y
            .iter()
            .enumerate()
            .filter(|(i, y)| {
                let u = corrected.x + *i as i32;
                u >= 0 && u < 132 && im[(u as u32, y.round() as u32)][0] < 80
            })
            .count();
        assert!(points >= 70, "{points}");
    }
}
