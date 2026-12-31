//! Pose and time-varying coverage from a cleanly visible reference.
//! No glyph renderer is used as a detector. Signed contrast pairs are
//! selected on the actual print, spread across the silhouette.
use super::*;
use image::RgbaImage;
type Color = [f32; 3];
fn dot(a: Color, b: Color) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn sub(a: Color, b: Color) -> Color {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn gap(a: Color, b: Color) -> f32 {
    let d = sub(a, b);
    dot(d, d).sqrt()
}
fn median(mut a: Vec<f32>) -> f32 {
    if a.is_empty() {
        return 0.;
    }
    let n = a.len() / 2;
    *a.select_nth_unstable_by(n, f32::total_cmp).1
}
pub(super) fn read(im: &RgbaImage, x: f32, y: f32) -> Color {
    let x = x.clamp(0., (im.width() - 1) as f32);
    let y = y.clamp(0., (im.height() - 1) as f32);
    let i = x as u32;
    let j = y as u32;
    let r = (i + 1).min(im.width() - 1);
    let b = (j + 1).min(im.height() - 1);
    let sx = x.fract();
    let sy = y.fract();
    let a = im[(i, j)].0;
    let u = im[(r, j)].0;
    let l = im[(i, b)].0;
    let v = im[(r, b)].0;
    std::array::from_fn(|k| {
        let m = a[k] as f32 * (1. - sx) + u[k] as f32 * sx;
        let n = l[k] as f32 * (1. - sx) + v[k] as f32 * sx;
        m + sy * (n - m)
    })
}
pub(super) struct Map {
    pub x: f32,
    pub y: f32,
    pub c: f32,
    pub s: f32,
}
impl Map {
    pub fn new(center: Pt, angle: f64, pose: Pose) -> Self {
        let (s, c) = angle.to_radians().sin_cos();
        let (a, b) = (angle + pose.angle).to_radians().sin_cos();
        Self {
            x: (center[0] + c * pose.x - s * pose.y) as f32 - 0.5,
            y: (center[1] + s * pose.x + c * pose.y) as f32 - 0.5,
            c: (pose.scale * b) as f32,
            s: (pose.scale * a) as f32,
        }
    }
    pub(super) fn at(&self, x: f32, y: f32) -> [f32; 2] {
        [
            self.x + x * self.c - y * self.s,
            self.y + x * self.s + y * self.c,
        ]
    }
    pub fn inv(&self, x: f32, y: f32) -> [f32; 2] {
        let z = 1. / (self.c * self.c + self.s * self.s);
        let (x, y) = (x - self.x, y - self.y);
        [(x * self.c + y * self.s) * z, (y * self.c - x * self.s) * z]
    }
}
#[derive(Serialize)]
struct Pair {
    a: [f32; 2],
    b: [f32; 2],
    d: Color,
    band: usize,
    row: usize,
}
struct Pattern {
    origin: Pt,
    angle: f64,
    w: usize,
    h: usize,
    im: Vec<Color>,
    plate: Vec<u8>,
    pairs: Vec<Pair>,
    radius: f64,
    shape: Option<Shape>,
}
pub(super) fn border(im: &[Color], w: usize, h: usize, x: usize, y: usize) -> Color {
    let edge = [im[x], im[(h - 1) * w + x], im[y * w], im[y * w + w - 1]];
    std::array::from_fn(|j| {
        let mut values = edge.map(|v| v[j]);
        values.sort_unstable_by(f32::total_cmp);
        (values[1] + values[2]) * 0.5
    })
}
impl Pattern {
    fn new(img: &RgbaImage, c: &Clip, graphic: bool) -> Result<Self> {
        let [x, y, r, b] = c.rect;
        let (iw, ih) = (img.width() as f64, img.height() as f64);
        let (w, h) = ((iw * r).round() as usize, (ih * b).round() as usize);
        ensure!(
            w >= 7 && h >= 6 && w <= 4096 && h <= 4096 && w * h <= 3000000,
            "请选择一行字或一个清晰图形，留少量底色"
        );
        let origin = [(x + r * 0.5) * iw, (y + b * 0.5) * ih];
        let angle = c.tilt;
        let map = Map::new(origin, angle, Pose::default());
        let center = |v: usize, n: usize| v as f32 + 0.5 - n as f32 * 0.5;
        let im: Vec<Color> = (0..w * h)
            .map(|i| {
                let [x, y] = map.at(center(i % w, w), center(i / w, h));
                read(img, x, y)
            })
            .collect();
        let bg: Vec<_> = (0..w * h)
            .map(|i| border(&im, w, h, i % w, i / w))
            .collect();
        // Find the densest interior colour that is rare on the outside.
        let mut bins = vec![(0f32, [0f32; 3], 0f32); 4096];
        for (i, v) in im.iter().enumerate() {
            let k = ((v[0] as usize >> 4) * 256 + (v[1] as usize >> 4) * 16 + (v[2] as usize >> 4))
                .min(4095);
            let d = gap(*v, bg[i]);
            let item = &mut bins[k];
            let rim = (i % w).min(w - 1 - i % w).min(i / w).min(h - 1 - i / w) <= 1;
            item.0 += if rim { -3. } else { (d / 90.).clamp(0., 1.) };
            for j in 0..3 {
                item.1[j] += v[j]
            }
            item.2 += 1.
        }
        let (_, sum, n) = bins.into_iter().max_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
        let mut ink = sum.map(|q| q / n.max(1.));
        if !graphic {
            let hinted = rgb(&c.ink_color).map(f32::from);
            if im.iter().filter(|&&v| gap(v, hinted) < 48.).count() * 35 > w * h {
                ink = hinted
            }
        }
        let mut matte = vec![0u8; w * h];
        let mut hard = vec![false; w * h];
        for i in 0..w * h {
            let v = sub(ink, bg[i]);
            let u = sub(im[i], bg[i]);
            let a = (dot(u, v) / dot(v, v).max(64.)).clamp(0., 1.);
            let diff = gap(u, v.map(|z| z * a));
            hard[i] = gap(im[i], ink) < 48. && gap(im[i], bg[i]) > 23.;
            if hard[i] {
                matte[i] = 255
            } else if diff < 42. && a > 0.13 {
                matte[i] = (255. * a) as u8
            }
        }
        // A second local pass admits antialiasing, dark outlines, highlights and
        // cast shadow only in contact with established ink. Never key on brightness.
        let mut dist = hard
            .iter()
            .map(|&v| if v { 0 } else { 255u16 })
            .collect::<Vec<_>>();
        for i in 0..w * h {
            if i % w > 0 {
                dist[i] = dist[i].min(dist[i - 1] + 1)
            }
            if i >= w {
                dist[i] = dist[i].min(dist[i - w] + 1)
            }
        }
        for i in (0..w * h).rev() {
            if i % w + 1 < w {
                dist[i] = dist[i].min(dist[i + 1] + 1)
            }
            if i + w < w * h {
                dist[i] = dist[i].min(dist[i + w] + 1)
            }
        }
        let reach = (h as u16 / 6).clamp(4, 16);
        let mut plate = vec![0; 4 * w * h];
        let mut size = 0;
        let mut bbox = [w, h, 0, 0];
        for i in 0..w * h {
            let mut a = matte[i];
            let d = gap(im[i], bg[i]);
            if dist[i] > 2 && a < 210 {
                a = 0
            }
            if !hard[i] && d > 42. && dist[i] < reach && a < 60 {
                let dark = dot(im[i], [0.25, 0.6, 0.15]) < dot(bg[i], [0.25, 0.6, 0.15]) - 29.;
                if dark || graphic && dist[i] < 4 {
                    a = ((d - 26.) * 3.).clamp(0., 255.) as u8
                }
            }
            if d < 15. && dist[i] > 0 {
                a = 0
            }
            if a > 140 {
                size += 1;
                bbox[0] = bbox[0].min(i % w);
                bbox[1] = bbox[1].min(i / w);
                bbox[2] = bbox[2].max(i % w + 1);
                bbox[3] = bbox[3].max(i / w + 1);
            }
            for j in 0..3 {
                plate[4 * i + j] = if hard[i] || a > 215 {
                    im[i][j]
                } else {
                    bg[i][j] + (im[i][j] - bg[i][j]) * (255. / a.max(100) as f32)
                }
                .round()
                .clamp(0., 255.) as u8
            }
            plate[4 * i + 3] = a;
        }
        ensure!(
            size >= 12,
            "没有稳定的笔画或图形，请选择轮廓完整的一帧并留少量背景"
        );
        let [l, t, r, b] = bbox;
        let (sx, sy) = (r - l, b - t);
        let aspect = sx as f64 / sy as f64;
        let shape = if graphic {
            let mut sh = Shape {
                fill: format!(
                    "#{:02x}{:02x}{:02x}",
                    ink[0] as u8, ink[1] as u8, ink[2] as u8
                ),
                width: sx as f64 / w as f64,
                height: sy as f64 / h as f64,
                ..Default::default()
            };
            let mut best = 0.91;
            for id in 0..=8 {
                let rad = (sx.min(sy) as f64 * 0.5) * (id as f64 / 7.);
                let mut good = 0;
                let mut either = 0;
                for y in 0..sy {
                    for x in 0..sx {
                        let (u, v) = (
                            (x as f64 + 0.5 - sx as f64 * 0.5).abs(),
                            (y as f64 + 0.5 - sy as f64 * 0.5).abs(),
                        );
                        let inside = if id == 8 {
                            (u / sx as f64).hypot(v / sy as f64) < 0.5
                        } else {
                            (u + rad - sx as f64 * 0.5)
                                .max(0.)
                                .hypot((v + rad - sy as f64 * 0.5).max(0.))
                                <= rad
                        };
                        let yes = hard[(t + y) * w + l + x];
                        good += usize::from(inside && yes);
                        either += usize::from(inside || yes)
                    }
                }
                let score = good as f64 / either.max(1) as f64;
                if score > best {
                    best = score;
                    sh.kind = if id == 8 {
                        "ellipse"
                    } else if aspect > 9. {
                        "line"
                    } else {
                        "rect"
                    }
                    .into();
                    sh.radius = rad
                }
            }
            Some(sh)
        } else {
            None
        };
        let mut picks = vec![Vec::new(); 32];
        let rad = (h.min(w) / 18).clamp(2, 6);
        for i in (0..w * h).step_by((w * h / 82000).max(1)) {
            let (x, y) = (i % w, i / w);
            if !hard[i] || x < rad || y < rad || x + rad >= w || y + rad >= h {
                continue;
            }
            let mut pick = (0., i);
            for j in [i + rad, i - rad, i + rad * w, i - rad * w] {
                let s = gap(im[i], im[j]);
                if s > pick.0 && matte[j] < 200 {
                    pick = (s, j)
                }
            }
            if pick.0 < 38. {
                continue;
            }
            let bin = x * 16 / w + y * 2 / h * 16;
            picks[bin].push((pick.0, i, pick.1))
        }
        let mut pairs = Vec::new();
        // Round robin: the first 64 pairs can also drive the wide search.
        for p in &mut picks {
            p.sort_by(|l, r| r.0.total_cmp(&l.0))
        }
        for k in 0..18 {
            for v in &picks {
                if k >= v.len() {
                    continue;
                }
                let j = k * v.len() / v.len().min(18);
                let (d, i, r) = v[j];
                let pt = |n: usize| [center(n % w, w), center(n / w, h)];
                pairs.push(Pair {
                    a: pt(i),
                    b: pt(r),
                    d: sub(im[i], im[r]).map(|v| v / (d * d)),
                    band: 16 * (i % w) / w,
                    row: 2 * (i / w) / h,
                })
            }
        }
        ensure!(
            pairs.len() >= 12,
            "选框里可跟随的轮廓太少，请包含字边及周围底色"
        );
        Ok(Self {
            origin,
            angle,
            w,
            h,
            im,
            plate,
            pairs,
            radius: (sx as f64).hypot(sy as f64) * 0.5,
            shape,
        })
    }
    fn signal(&self, img: &RgbaImage, m: &Map, p: &Pair) -> Option<f32> {
        let [x, y] = m.at(p.a[0], p.a[1]);
        let [u, v] = m.at(p.b[0], p.b[1]);
        if x.min(u) < 0.
            || y.min(v) < 0.
            || x.max(u) >= img.width() as f32 - 1.
            || y.max(v) >= img.height() as f32 - 1.
        {
            return None;
        }
        Some(dot(p.d, sub(read(img, x, y), read(img, u, v))).clamp(-1.2, 1.8))
    }
    fn score(&self, img: &RgbaImage, pose: Pose, cap: usize) -> f64 {
        let m = Map::new(self.origin, self.angle, pose);
        let mut sum = 0.;
        let mut n = 0;
        for p in self.pairs.iter().take(cap) {
            if let Some(g) = self.signal(img, &m, p) {
                // Robust, bounded response: a nearby higher contrast detail cannot
                // win by explaining a tiny subset of the reference.
                sum += g.min(1.05).max(-0.45);
                n += 1
            }
        }
        sum as f64 / (n.max(cap.min(self.pairs.len()) / 4).max(1) as f64)
    }
    // Contrast loss from motion blur is directional. Test short exposure
    // kernels in reference space, eliminating an independent transparency
    // scalar for each fit. Fades and white flashes alone must not vote.
    fn shutter(&self, img: &RgbaImage, last: Pose, now: Pose) -> Option<(f32, f32)> {
        let a = Map::new(self.origin, self.angle, now);
        let b = Map::new(self.origin, self.angle, last);
        let (w, h) = (self.w, self.h);
        let read = |x: f32, y: f32| {
            let x = (x + (w as f32 - 1.) * 0.5).clamp(0., w as f32 - 1.);
            let y = (y + (h as f32 - 1.) * 0.5).clamp(0., h as f32 - 1.);
            let (l, t) = (x as usize, y as usize);
            let (r, u) = ((l + 1).min(w - 1), (t + 1).min(h - 1));
            let (dx, dy) = (x.fract(), y.fract());
            std::array::from_fn(|i| {
                (self.im[t * w + l][i] * (1. - dx) + self.im[t * w + r][i] * dx) * (1. - dy)
                    + (self.im[u * w + l][i] * (1. - dx) + self.im[u * w + r][i] * dx) * dy
            })
        };
        let mut rows = vec![];
        for p in self.pairs.iter().step_by((self.pairs.len() / 90).max(1)) {
            let Some(obs) = self.signal(img, &a, p) else {
                continue;
            };
            if !(0.02..1.4).contains(&obs) {
                continue;
            }
            let [x, y] = b.at(p.a[0], p.a[1]);
            let [u, v] = a.inv(x, y);
            let (dx, dy) = (u - p.a[0], v - p.a[1]);
            if dx.hypot(dy) < 3. {
                continue;
            }
            let mut line = [1.; 5];
            for (level, z) in line.iter_mut().enumerate().skip(1) {
                let mut sum = 0.;
                for j in -3..=3 {
                    let g = j as f32 * level as f32 / 28.;
                    sum += dot(
                        p.d,
                        sub(
                            read(p.a[0] + dx * g, p.a[1] + dy * g),
                            read(p.b[0] + dx * g, p.b[1] + dy * g),
                        ),
                    );
                }
                *z = (sum / 7.).clamp(-0.2, 1.3)
            }
            rows.push((line, obs));
        }
        if rows.len() < 22 {
            return None;
        }
        let mut cost = [0.; 5];
        let mut gain = [1.; 5];
        for i in 0..5 {
            let (mut num, mut den) = (0., 0.);
            for (z, v) in &rows {
                num += z[i] * v;
                den += z[i] * z[i]
            }
            gain[i] = (num / den.max(0.01)).clamp(0., 1.06);
            for (z, v) in &rows {
                cost[i] += (z[i] * gain[i] - v).powi(2).min(0.10)
            }
        }
        let best = (0..5).min_by(|&a, &b| cost[a].total_cmp(&cost[b]))?;
        (best > 0 && cost[best] < cost[0] * 0.60 && cost[best] < rows.len() as f32 * 0.026)
            .then_some((best as f32 * 0.25, gain[best].min(1.)))
    }
    fn locate(&self, img: &RgbaImage, pred: Pose, last: Pose) -> (Pose, f64) {
        let mut best = pred;
        let mut score = self.score(img, pred, 90);
        for trial in [last, Pose::default()] {
            let q = self.score(img, trial, 90);
            if q > score {
                best = trial;
                score = q
            }
        }
        let dist = |q: Pose| {
            ((q.x - pred.x).hypot(q.y - pred.y)
                + self.radius
                    * ((q.scale - pred.scale).abs() + (q.angle - pred.angle).to_radians().abs()))
            .min(150.)
        };
        if score < 0.63 {
            let stride = (self.h as f64 / 24.).clamp(1.7, 4.);
            let rad = if score < 0.31 { 9 } else { 4 };
            for y in -rad..=rad {
                for x in -rad..=rad {
                    let trial = Pose {
                        x: pred.x + stride * x as f64,
                        y: pred.y + stride * y as f64,
                        ..pred
                    };
                    let s = self.score(img, trial, 76) - 0.0014 * dist(trial);
                    if s > score {
                        score = s;
                        best = trial
                    }
                }
            }
        }
        // A short sharp turn can decorrelate both sides of a wide line
        // while its centre barely moves. Re-test coupled rotation and scale
        // before falling back to coordinate refinement. Use a sparse first
        // pass and require support from the rest of the silhouette.
        if score < 0.59 {
            let mut top = vec![];
            let spacing = (self.h as f64 / 16.).clamp(2., 5.);
            let step = (5. / self.radius).clamp(0.035, 0.11);
            for i in -2..=2 {
                for j in -2..=2 {
                    if i == 0 && j == 0 {
                        continue;
                    }
                    let mut q = pred;
                    q.angle += i as f64 * step.to_degrees();
                    q.scale = (q.scale * (1. + j as f64 * step)).clamp(0.20, 4.);
                    for y in -1..=1 {
                        for x in -1..=1 {
                            q.x = pred.x + x as f64 * spacing;
                            q.y = pred.y + y as f64 * spacing;
                            let v = self.score(img, q, 60) - 0.0015 * dist(q);
                            if v > score {
                                top.push((v, q))
                            }
                        }
                    }
                }
            }
            top.sort_by(|a, b| b.0.total_cmp(&a.0));
            let mut old = self.score(img, best, 240) - 0.0015 * dist(best);
            for (_, q) in top.iter().take(5) {
                let v = self.score(img, *q, 240) - 0.0015 * dist(*q);
                if v > old + 0.022 {
                    best = *q;
                    old = v
                }
            }
        }
        // Alternate displacement and lever-arm normalised rotation/scale.
        for (i, step) in [3.6, 1.9, 0.94, 0.48, 0.23].into_iter().enumerate() {
            let cap = if i < 2 { 142 } else { 400 };
            let eval = |q| self.score(img, q, cap) - 0.0015 * dist(q);
            score = eval(best);
            for _ in 0..3 {
                let first = best;
                for axis in 0..4 {
                    let z = best;
                    for k in [-step, step] {
                        let mut s = z;
                        match axis {
                            0 => s.x += k,
                            1 => s.y += k,
                            2 => s.scale += k / self.radius,
                            _ => s.angle += (k / self.radius / s.scale).to_degrees(),
                        }
                        if !(0.20..=4.).contains(&s.scale) {
                            continue;
                        }
                        let r = eval(s);
                        if r > score + 0.00016 {
                            score = r;
                            best = s
                        }
                    }
                }
                if first == best {
                    break;
                }
            }
        }
        (best, self.score(img, best, 600))
    }
    fn coverage(&self, img: &RgbaImage, pose: Pose) -> (f64, f64, bool, Vec<u8>, f32) {
        let map = Map::new(self.origin, self.angle, pose);
        let mut bins = vec![Vec::new(); 32];
        let mut all = Vec::new();
        for p in &self.pairs {
            if let Some(g) = self.signal(img, &map, p) {
                bins[p.band + 16 * p.row].push(g);
                all.push(g)
            }
        }
        let mut bands = [0.; 16];
        let mut weights = [0.; 16];
        for i in 0..16 {
            let z = bins[i]
                .iter()
                .chain(&bins[i + 16])
                .copied()
                .collect::<Vec<_>>();
            weights[i] = z.len().min(15) as f32;
            bands[i] = median(z).clamp(0., 1.12)
        }
        let cost = |l: usize, r: usize| {
            let sum = weights[l..r].iter().sum::<f32>();
            if sum < 10. {
                return (1e6, 0.);
            }
            let a = (l..r).map(|i| weights[i] * bands[i]).sum::<f32>() / sum;
            let err = (0..16)
                .map(|i| {
                    let z = if i >= l && i < r { a } else { 0. };
                    weights[i] * (bands[i] - z).powi(2)
                })
                .sum::<f32>();
            (err, a)
        };
        let (full, avg) = cost(0, 16);
        let mut best = (full, 0, 16, avg);
        for j in 1..16 {
            for (l, r) in [(0, j), (j, 16)] {
                let (v, a) = cost(l, r);
                if v < best.0 && a > 0.24 {
                    best = (v, l, r, a)
                }
            }
        }
        let edge = best.0 < full * 0.44 && full - best.0 > 1.35 && best.3 > 0.34;
        let (l, r) = if edge { (best.1, best.2) } else { (0, 16) };
        let reverse = l > 0;
        let mut amount = if edge {
            best.3
        } else {
            0.63 * median(all) + 0.37 * avg
        };
        if amount > 0.953 {
            amount = 1.
        }
        let mut guard = vec![255u8; 32];
        let mut seen = 0f32;
        let mut agree = 0.;
        for (i, z) in bins.into_iter().enumerate() {
            if z.len() < 4 || i % 16 < l || i % 16 >= r {
                continue;
            }
            let v = median(z);
            seen += 1.;
            if v > amount * 0.4 {
                agree += 1.
            }
            if v < amount * 0.22 && amount > 0.3 {
                guard[i] = 0
            }
        }
        if !guard.contains(&0) {
            guard.clear()
        }
        (
            (amount as f64).clamp(0., 1.),
            (r - l) as f64 / 16.,
            reverse,
            guard,
            agree / seen.max(1f32),
        )
    }
}
// Opaque cores can be composited *after* a flash. Test their colours
// independently before applying the surround transform to the new ink.
fn core_response(pattern: &Pattern, img: &RgbaImage, pose: Pose, ill: [f32; 4]) -> (f32, f32) {
    let m = Map::new(pattern.origin, pattern.angle, pose);
    let mut err = Vec::new();
    let mut mapped = Vec::new();
    for p in pattern.pairs.iter().step_by(2) {
        let [x, y] = m.at(p.a[0], p.a[1]);
        if x < 0. || y < 0. || x >= img.width() as f32 || y >= img.height() as f32 {
            continue;
        }
        let i = (p.a[0] + pattern.w as f32 / 2.)
            .floor()
            .clamp(0., (pattern.w - 1) as f32) as usize;
        let j = (p.a[1] + pattern.h as f32 / 2.)
            .floor()
            .clamp(0., (pattern.h - 1) as f32) as usize;
        let base = pattern.im[j * pattern.w + i];
        let c = read(img, x, y);
        err.push(gap(c, base));
        mapped.push(gap(
            c,
            std::array::from_fn(|k| (base[k] * ill[0] + ill[k + 1]).clamp(0., 255.)),
        ));
    }
    (median(err), median(mapped))
}
// Estimate a common flash / exposure outside the selected element. Fit
// I' = g I + b on cell averages with robust weights, rejecting cuts and
// local motion. Keep this in source time, separate from authored opacity.
#[derive(Serialize, Deserialize)]
struct Surround {
    data: Vec<Color>,
    valid: Vec<bool>,
}
impl Surround {
    fn read(im: &RgbaImage, map: &Map, radius: f64) -> Self {
        let (w, h) = im.dimensions();
        let mut data = Vec::with_capacity(240);
        let mut valid = Vec::with_capacity(240);
        for iy in 0..12 {
            for ix in 0..20 {
                let x = (ix as f32 + 0.5) * w as f32 / 20.;
                let y = (iy as f32 + 0.5) * h as f32 / 12.;
                let mut c = [0.; 3];
                for i in [-1., 0., 1.] {
                    for j in [-1., 0., 1.] {
                        let a = read(im, x + i * w as f32 / 80., y + j * h as f32 / 48.);
                        for b in 0..3 {
                            c[b] += a[b] / 9.
                        }
                    }
                }
                data.push(c);
                valid.push(
                    (x - map.x).hypot(y - map.y)
                        > radius as f32 * map.c.hypot(map.s) + w as f32 / 24.,
                );
            }
        }
        Self { data, valid }
    }
    fn transition(&self, to: &Self) -> Option<[f32; 4]> {
        let mut points = Vec::with_capacity(self.data.len());
        for i in 0..self.data.len() {
            if self.valid[i] && to.valid[i] {
                points.push((self.data[i], to.data[i]));
            }
        }
        if points.len() < 48 {
            return None;
        }
        let mut g = 1.;
        let mut b: Color =
            std::array::from_fn(|k| median(points.iter().map(|(x, y)| y[k] - x[k]).collect()));
        if dot(b, b) < 14. * 14. * 3. {
            return None;
        }
        for _ in 0..4 {
            let mut sx = [0.; 3];
            let mut sy = [0.; 3];
            let (mut ww, mut xx, mut xy) = (0., 0., 0.);
            for &(x, y) in &points {
                let e: Color = std::array::from_fn(|k| x[k] * g + b[k] - y[k]);
                let w = 1. / (1. + dot(e, e) / 180.);
                ww += w;
                xx += dot(x, x) * w;
                xy += dot(x, y) * w;
                for j in 0..3 {
                    sx[j] += x[j] * w;
                    sy[j] += y[j] * w;
                }
            }
            let den = xx - dot(sx, sx) / ww;
            if den < ww * 65. {
                return None;
            }
            g = (xy - dot(sx, sy) / ww) / den;
            b = std::array::from_fn(|k| (sy[k] - sx[k] * g) / ww);
        }
        let err = median(
            points
                .iter()
                .map(|(x, y)| gap(std::array::from_fn(|k| x[k] * g + b[k]), *y))
                .collect(),
        );
        (err < 15. && (0.14..=6.).contains(&g)).then_some([g, b[0], b[1], b[2]])
    }
}
fn predict(prev: Pose, last: Pose) -> Pose {
    Pose {
        x: last.x + (last.x - prev.x) * 0.94,
        y: last.y + (last.y - prev.y) * 0.94,
        angle: last.angle + (last.angle - prev.angle) * 0.84,
        scale: (last.scale + (last.scale - prev.scale) * 0.84).clamp(0.22, 3.98),
        ..Default::default()
    }
}
pub(super) fn knots(trace: &[Observation], rad: f64) -> (Vec<Knot>, f64) {
    let n = trace.len();
    let mut points = trace
        .iter()
        .map(|a| Knot::at(a.f, a.pose))
        .collect::<Vec<_>>();
    // Suppress subpixel crawl in a pause. No averaging across accelerations,
    // cuts or turns. Unwrap angles before considering geometric error.
    for i in 1..n.saturating_sub(1) {
        let a = trace[i - 1].pose;
        let b = trace[i].pose;
        let c = trace[i + 1].pose;
        if trace[i + 1].f - trace[i - 1].f > 2 {
            continue;
        }
        let smooth = |x: f64, y: f64, z: f64, eps: f64| {
            let mid = (x + z) * 0.5;
            if (mid - y).abs() <= eps {
                mix(y, mid, 0.48)
            } else {
                y
            }
        };
        let v = &mut points[i].value;
        v.x = smooth(a.x, b.x, c.x, 0.64);
        v.y = smooth(a.y, b.y, c.y, 0.64);
        v.angle = smooth(a.angle, b.angle, c.angle, (0.62 / rad).to_degrees());
        v.scale = smooth(a.scale, b.scale, c.scale, 0.65 / rad);
        v.alpha = smooth(a.alpha, b.alpha, c.alpha, 0.035);
    }
    let mut keep = vec![false; n];
    keep[0] = true;
    keep[n - 1] = true;
    let mut s = 0;
    while s + 2 < n {
        let mut e = s + 1;
        while e < n
            && points[e].f == points[e - 1].f + 1
            && points[s].value.error(points[e].value, rad) < 1.03
        {
            e += 1
        }
        if e - s >= 4 {
            let refv = points[(s + e) / 2].value;
            for v in &mut points[s..e] {
                v.value = refv
            }
            keep[s] = true;
            keep[e - 1] = true;
            s = e;
        } else {
            s += 1
        }
    }
    for (i, a) in trace.iter().enumerate() {
        if a.pinned {
            keep[i] = true;
            points[i].value = a.pose
        }
    }
    for i in 1..n {
        if points[i].f > points[i - 1].f + 1 {
            keep[i] = true;
            keep[i - 1] = true;
            points[i - 1].mode = Mode::Hold
        }
    }
    // Re-evaluate against the actual playback spline, adding the largest
    // residual in every interval. A simple polyline fit misses elastic arrivals.
    let mut keys = vec![];
    for _ in 0..18 {
        keys = points
            .iter()
            .zip(&keep)
            .filter_map(|(k, &v)| v.then_some(k.clone()))
            .collect();
        let mut worst = (0.87, 0);
        let mut changed = false;
        for (i, k) in points.iter().enumerate() {
            if keep[i] {
                if worst.0 > 0.87 {
                    keep[worst.1] = true;
                    changed = true
                }
                worst = (0.87, 0);
                continue;
            }
            let err = k.value.error(sample(&keys, k.f as f64), rad);
            if err > worst.0 {
                worst = (err, i)
            }
        }
        if !changed {
            break;
        }
    }
    let mut errors = trace
        .iter()
        .map(|x| x.pose.error(sample(&keys, x.f as f64), rad))
        .collect::<Vec<_>>();
    errors.sort_by(f64::total_cmp);
    let err = errors[n * 95 / 100];
    (keys, err)
}
// A checkpoint has no RGB, timeline or instance ids. The lookbehind
// carries the exact predictor, scene light and last confident template
// across blocks. Distance zero is the selected original exposure.
#[derive(Serialize, Deserialize)]
struct Continuation {
    prev: Pose,
    last: Pose,
    anchor: Pose,
    exit_pose: Pose,
    last_seen: i64,
    gap: i64,
    last_update: i64,
    adaptive: Vec<Color>,
    surround: Surround,
    flash_anchor: Option<(Surround, i64)>,
    plate: Option<i64>,
}
#[derive(Serialize, Deserialize)]
struct Piece {
    tail: Continuation,
    observations: Vec<Observation>,
    blurs: Vec<f32>,
    fast: usize,
    direction: i32,
}
impl Pattern {
    // Update only supported edge directions, at fixed canonical points.
    // The original template still decides visibility, scale and opacity.
    fn refresh(&self, img: &RgbaImage, pose: Pose, last: &mut Vec<Color>) {
        let m = Map::new(self.origin, self.angle, pose);
        last.clear();
        for p in self.pairs.iter().take(240) {
            let [x, y] = m.at(p.a[0], p.a[1]);
            let [u, v] = m.at(p.b[0], p.b[1]);
            let a = sub(read(img, x, y), read(img, u, v));
            let v = dot(a, a);
            let support = dot(p.d, a);
            let d = if (0.52..1.65).contains(&support) && v > 100. {
                std::array::from_fn(|j| p.d[j] * 0.35 + 0.65 * a[j] / v)
            } else {
                p.d
            };
            last.push(d);
        }
    }
    fn reanchor(
        &self,
        im: &RgbaImage,
        center: Pose,
        candidate: Pose,
        prior: &[Color],
        wide: bool,
    ) -> Pose {
        let eval = |q: Pose| {
            let m = Map::new(self.origin, self.angle, q);
            let mut sum = 0.;
            let mut count = 0;
            for (j, a) in self.pairs.iter().take(128).enumerate() {
                let pair = Pair {
                    d: prior.get(j).copied().unwrap_or(a.d),
                    ..*a
                };
                if let Some(g) = self.signal(im, &m, &pair) {
                    sum += g.clamp(-0.45, 1.05);
                    count += 1
                }
            }
            sum as f64 / count.max(self.pairs.len().min(128) / 2).max(1) as f64
        };
        let mut best = candidate;
        let mut value = eval(candidate);
        for p in [center, Pose::default()] {
            let r = if wide { 5 } else { 1 };
            let step = (self.h as f64 / 11.).clamp(2., 9.);
            for j in -r..=r {
                for k in -r..=r {
                    let q = Pose {
                        x: p.x + step * j as f64,
                        y: p.y + step * k as f64,
                        ..p
                    };
                    let s = eval(q);
                    if s > value + 0.02 {
                        value = s;
                        best = q;
                    }
                }
            }
        }
        best
    }
}
impl Surround {
    fn different(&self, to: &Self) -> bool {
        let mut different = 0;
        let mut common = 0;
        for i in 0..self.data.len() {
            if self.valid[i] && to.valid[i] {
                common += 1;
                different += usize::from(gap(self.data[i], to.data[i]) > 50.);
            }
        }
        common > 45 && different * 5 > common * 3
    }
}
fn recover_layer(
    p: &Project,
    parent: &Clip,
    c: &mut Clip,
    t: i64,
    lo: i64,
    hi: i64,
    lettering: bool,
    media: &mut Media,
    mut cb: impl FnMut(f64, &str) -> Result<()>,
) -> Result<()> {
    let graphic = c.slot.as_ref().is_some_and(|s| s.role == "mark");
    ensure!(
        c.kind == "patch"
            && c.plane.is_none()
            && !c.slot.as_ref().is_some_and(|s| s.window() && !graphic),
        "请选普通改字层或图形槽。透视和画中画保留原追踪"
    );
    ensure!(
        c.active(t) && parent.active(t) && lo <= t && hi > t,
        "请选择区间内稳定、完整的一帧"
    );
    cb(0.02, "分离笔画与边缘")?;
    let frame = media.source(p, parent, t)?;
    let mut base = c.clone();
    let hint = c.word_pose(t);
    base.tilt = hint.tilt;
    base.rect = hint.rect;
    let pattern = Pattern::new(&frame, &base, graphic)?;
    let f = c.local(t);
    let mut track = vec![Observation {
        f,
        pose: Pose::default(),
        quality: 1.,
        lighting: None,
        pinned: false,
        protected: vec![],
    }];
    let mut plates = [None; 2];
    let mut direction = 0i32;
    let mut blurs = vec![];
    let mut fast = 0;
    let total = hi - lo;
    let mut count = 0;
    let mut reused = 0i64;
    let asset = p.asset(&parent.asset)?;
    let (w, h) = frame.dimensions();
    let refresh = (p.rate().frames(1) / 2).max(4);
    let period = (p.rate().frames(1) / 6).max(2);
    let fingerprint = if total > p.rate().frames(4) {
        cb(0.04, "核对原片与已完成区间")?;
        let signature = crate::memo::visual(p, parent, || cb(0.04, "核对原片与已完成区间"))?;
        Some(crate::review::object_hash(&(
            "trace-continuous-2",
            signature,
            parent.local(t),
            w,
            h,
            base.rect,
            base.tilt,
            graphic,
            &pattern.pairs,
        ))?)
    } else {
        None
    };
    for sign in [-1i64, 1] {
        let zero = Pose::default();
        let mut state = Continuation {
            prev: zero,
            last: zero,
            anchor: zero,
            exit_pose: zero,
            gap: 0,
            last_seen: 0,
            last_update: 0,
            adaptive: vec![],
            plate: None,
            flash_anchor: None,
            surround: Surround::read(
                &frame,
                &Map::new(pattern.origin, pattern.angle, zero),
                pattern.radius,
            ),
        };
        let end = if sign < 0 { t - lo + 1 } else { hi - t };
        let mut begin = 1;
        while begin < end {
            // Shorter checkpoint stride near uncertainty. Retain exact state,
            // then ask the solver for one spline over all accepted samples.
            let size = p
                .rate()
                .frames(
                    if state.gap != 0 || state.last.error(state.prev, pattern.radius) > 6. {
                        2
                    } else {
                        5
                    },
                )
                .clamp(24, 240);
            let stop = (begin + size).min(end);
            let key = fingerprint
                .as_ref()
                .map(|sum| crate::review::object_hash(&(sum, sign, begin, stop, &state)))
                .transpose()?;
            let cached = key
                .as_deref()
                .and_then(crate::memo::get)
                .and_then(|v| serde_json::from_slice::<Piece>(&v).ok());
            let piece = if let Some(saved) = cached {
                count += stop - begin;
                reused += stop - begin;
                cb(
                    0.06 + 0.90 * count as f64 / total as f64,
                    &format!("复用原片证据 · {count} / {total} 帧"),
                )?;
                saved
            } else {
                let Continuation {
                    mut prev,
                    mut last,
                    mut anchor,
                    mut exit_pose,
                    mut last_seen,
                    mut gap,
                    mut last_update,
                    mut adaptive,
                    mut surround,
                    mut flash_anchor,
                    mut plate,
                } = state;
                let mut observations = Vec::with_capacity((stop - begin) as usize);
                let mut fast = 0usize;
                let mut direction = 0i32;
                let mut blurs = vec![];
                for distance in begin..stop {
                    let n = t + sign * distance;
                    count += 1;
                    cb(
                        0.06 + 0.90 * count as f64 / total as f64,
                        &format!(
                            "原片第 {} 帧 · {count} / {total} · 复用 {reused}",
                            parent.local(n)
                        ),
                    )?;
                    let img = media.measured(asset, parent.local(n), p.rate(), w, h, sign < 0)?;
                    let lost = gap;
                    let pred = predict(prev, last);
                    let weak = pattern.score(&img, pred, 90) < 0.43;
                    let wide = gap >= 5 && gap % period == 0;
                    let seed = if weak && (wide || gap < 5) {
                        pattern.reanchor(&img, anchor, pred, &adaptive, wide)
                    } else {
                        pred
                    };
                    // While invisible, test every exposure at the last reliable
                    // location and at home. Don't optimize the background.
                    if gap >= 5 && weak && !wide && pattern.score(&img, zero, 100) < 0.25 {
                        gap += 1;
                        continue;
                    }
                    let (mut pose, score) = if !weak
                        && gap == 0
                        && pred.error(last, pattern.radius) < 0.16
                        && distance % refresh != 0
                        && pattern.score(&img, last, 220) > 0.96
                    {
                        (last, pattern.score(&img, last, 360))
                    } else {
                        pattern.locate(&img, seed, last)
                    };
                    pose.angle += ((last.angle - pose.angle) / 360.).round() * 360.;
                    let (mut alpha, mut show, reverse, mut protect, quality) =
                        pattern.coverage(&img, pose);
                    let now = Surround::read(
                        &img,
                        &Map::new(pattern.origin, pattern.angle, pose),
                        pattern.radius,
                    );
                    let cut = surround.different(&now) && surround.transition(&now).is_none();
                    if cut {
                        adaptive.clear();
                        flash_anchor = None;
                    }
                    let mut lighting = None;
                    // Never integrate exposure ratios. Check against the last
                    // unaffected backdrop so a cut cannot tint every later frame.
                    if flash_anchor.as_ref().is_some_and(|(base, time)| {
                        (distance - time).abs() > p.rate().frames(1)
                            || base.transition(&now).is_none()
                    }) {
                        flash_anchor = None;
                    }
                    if flash_anchor.is_none() && surround.transition(&now).is_some() {
                        // Do not start a second flash at the return edge.
                        if (0.4..0.94).contains(&alpha) && quality > 0.69 {
                            flash_anchor = Some((surround, distance))
                        }
                    }
                    if let Some(ill) = flash_anchor.as_ref().and_then(|(a, _)| a.transition(&now)) {
                        let (raw, mapped) = core_response(&pattern, &img, pose, ill);
                        if mapped + 5. < raw && mapped < 34. {
                            lighting = Some(ill);
                            alpha = (alpha / ill[0] as f64).clamp(0., 1.);
                        } else if raw < 18. && quality > 0.82 && alpha > 0.54 {
                            alpha = 1.
                        }
                        if alpha > 0.935 {
                            alpha = 1.
                        }
                    }
                    surround = now;
                    if gap == 0
                        && alpha > 0.43
                        && show > 0.98
                        && quality > 0.73
                        && lighting.is_none()
                        && pose.error(last, pattern.radius) > 3.
                    {
                        fast += 1;
                        if let Some((fraction, a)) = pattern.shutter(&img, last, pose) {
                            blurs.push(fraction);
                            alpha = alpha.max(a as f64)
                        }
                    }
                    if score < 0.048
                        || alpha < 0.062
                        || quality < 0.36
                        || gap > 0 && (score < 0.23 || alpha < 0.3)
                        || gap > 0
                            && pose.error(pred, pattern.radius) > (pattern.radius * 0.42).max(25.)
                            && (score < 0.56 || quality < 0.77)
                        || gap >= 5 && (score < 0.42 || quality < 0.70 || show < 0.52)
                        || gap > 0 && cut && (score < 0.66 || quality < 0.8)
                        || (gap == 0 && distance == 1 && show < 0.75 && alpha < 0.16)
                    {
                        gap += 1;
                        if gap == 1 {
                            exit_pose = pred
                        }
                        if gap == 2 {
                            plate = Some(parent.local(n))
                        }
                        prev = last;
                        last = if gap < 5 { pred } else { anchor };
                        continue;
                    }
                    if show < 1. {
                        direction += if reverse { -1 } else { 1 }
                    }
                    let confidence = (quality * 0.57
                        + 0.43 * (score as f32 / alpha.max(0.15) as f32).min(1.))
                    .clamp(0., 1.);
                    // Near transparency the four-parameter optimum is biased by the plate.
                    // Preserve the velocity estimate instead of following noise.
                    if alpha < 0.46 || show < 0.65 {
                        let weight = ((alpha * show - 0.05) / 0.41).clamp(0.04, 1.);
                        pose.scale = mix(pred.scale, pose.scale, weight * weight);
                        pose.angle = mix(pred.angle, pose.angle, weight * weight);
                        pose.x = mix(pred.x, pose.x, weight);
                        pose.y = mix(pred.y, pose.y, weight);
                        if alpha < 0.27 {
                            protect.clear()
                        }
                    }
                    if !protect.is_empty() && protect.iter().filter(|&&v| v == 0).count() > 14 {
                        protect.clear();
                        alpha = 0.;
                        show = 0.
                    }
                    if gap > 0 {
                        plate = None
                    }
                    gap = 0;
                    last_seen = distance;
                    prev = if lost > 1 { pose } else { last };
                    if confidence > 0.80
                        && alpha > 0.74
                        && show > 0.98
                        && protect.is_empty()
                        && lighting.is_none()
                    {
                        anchor = pose;
                        if distance - last_update >= refresh || lost > 0 {
                            pattern.refresh(&img, pose, &mut adaptive);
                            last_update = distance;
                        }
                    }
                    last = pose;
                    pose.alpha = alpha;
                    pose.show = show;
                    observations.push(Observation {
                        f: distance,
                        pose,
                        quality: if lost > 2 {
                            confidence.min(0.66)
                        } else {
                            confidence
                        },
                        lighting,
                        pinned: false,
                        protected: protect,
                    });
                }

                let piece = Piece {
                    tail: Continuation {
                        prev,
                        last,
                        anchor,
                        exit_pose,
                        last_seen,
                        gap,
                        last_update,
                        adaptive,
                        surround,
                        flash_anchor,
                        plate,
                    },
                    observations,
                    fast,
                    direction,
                    blurs,
                };
                if let Some(k) = key
                    && let Ok(bytes) = serde_json::to_vec(&piece)
                {
                    crate::memo::put(&k, &bytes)
                }
                piece
            };
            state = piece.tail;
            blurs.extend(piece.blurs);
            fast += piece.fast;
            direction += piece.direction;
            track.extend(piece.observations.into_iter().map(|mut e| {
                e.f = f + sign * e.f;
                e
            }));
            begin = stop;
            std::thread::yield_now();
        }
        plates[usize::from(sign > 0)] = state.plate;
        if state.last_seen + 1 < end {
            let mut value = state.exit_pose;
            value.alpha = 0.;
            if track.last().is_some_and(|v| v.pose.show < 0.8) {
                value.show = 0.
            }
            track.push(Observation {
                f: f + sign * (state.last_seen + 1),
                pose: value,
                quality: 0.,
                lighting: None,
                pinned: false,
                protected: vec![],
            })
        }
    }
    track.sort_by_key(|k| k.f);
    track.dedup_by_key(|k| k.f);
    ensure!(
        track.iter().filter(|a| a.pose.alpha > 0.).count() >= 2,
        "没有可靠运动证据。请选完整清晰的一帧并给文字留一点边距"
    );
    // Isolated edge losses are occlusion evidence, not a wipe.
    let src: Vec<_> = track.iter().map(|a| a.pose.show).collect();
    for (i, k) in track.iter_mut().enumerate() {
        if k.pose.show >= 1. {
            continue;
        }
        let adjacent = [i.wrapping_sub(1), i + 1]
            .into_iter()
            .any(|j| src.get(j).is_some_and(|a| *a < 1.));
        if !adjacent {
            let col = if direction < 0 {
                (16. - 16. * k.pose.show) as usize..16
            } else {
                0..(16. * k.pose.show) as usize
            };
            k.protected = (0..32)
                .map(|i| if col.contains(&(i % 16)) { 255 } else { 0 })
                .collect();
            k.pose.show = 1.
        }
    }
    let shutter = if blurs.len() >= 3 && blurs.len() * 3 >= fast {
        median(blurs) as f64
    } else {
        0.
    };
    // A wipe advances continuously, whereas keyed glyphs dwell at several
    // intermediate stops. Avoid deciding from a single partial occlusion.
    let mut stops = vec![];
    if !graphic && direction > 0 {
        for a in track.windows(3) {
            let v = a[0].pose.show;
            if v > 0.
                && v < 1.
                && a[2].f - a[0].f == 2
                && a.iter().all(|e| e.pose.show == v && e.quality > 0.64)
                && !stops.contains(&v)
            {
                stops.push(v)
            }
        }
    }
    let stepped = stops.len() >= 2;
    let (keys, error) = knots(&track, pattern.radius);
    let mut source = Source {
        base: f,
        w: pattern.w as u32,
        h: pattern.h as u32,
        image: Arc::new(Matte::new(pattern.plate)),
        track,
        reverse: direction < 0,
        stepped,
        shutter,
        plate: plates,
        error,
    };
    stamp::refine(
        &mut source,
        &pattern.im,
        p,
        parent,
        c,
        media,
        t,
        pattern.origin,
        pattern.angle,
    )?;
    if lettering && graphic && pattern.shape.as_ref().is_none_or(|s| s.kind == "source") {
        stamp::separate_print(&mut source, &pattern.im);
    }
    if c.type_track.is_some() || !c.motion.is_empty() {
        c.rect = base.rect;
        c.tilt = base.tilt;
    }
    c.type_track = None;
    c.motion.clear();
    c.pins.clear();
    c.coverage.clear();
    if c.slot.is_some() {
        c.keys.remove("opacity");
        if base.cue.is_none() && graphic {
            c.fade_in = 0;
            c.fade_out = 0
        }
    }
    c.cue = Some(Arc::new(Cue {
        keys,
        shutter,
        reveal: if stepped {
            Reveal::Letters
        } else if direction < 0 {
            Reveal::Reverse
        } else {
            Reveal::Wipe
        },
        source: Some(Arc::new(source)),
        shape: pattern.shape,
        ..Default::default()
    }));
    let style = crate::template::text_style(c);
    if let Some(s) = &mut c.slot {
        if s.role == "text" {
            s.raw_style = style
        }
        s.stamp = None;
        s.transfer = None;
    }
    cb(1., "已生成可编辑路径")?;
    Ok(())
}
pub fn recover(
    p: &mut Project,
    id: &str,
    t: i64,
    op: &Change,
    media: &mut Media,
    mut cb: impl FnMut(f64, &str) -> Result<()>,
) -> Result<String> {
    let src = p.clip(id)?.clone();
    let fresh = src.kind == "video";
    let original = op.original.as_deref().unwrap_or_default().trim();
    let parent = if fresh { &src } else { p.clip(&src.parent)? };
    let lo = op
        .start
        .unwrap_or_else(|| {
            if fresh {
                (t - p.rate().frames(4)).max(src.start)
            } else {
                src.start
            }
        })
        .max(src.start);
    let hi = op
        .end
        .unwrap_or_else(|| {
            if fresh {
                (t + p.rate().frames(4)).min(src.end())
            } else {
                src.end()
            }
        })
        .min(src.end());
    ensure!(
        lo <= t && t < hi && lo >= parent.start && hi <= parent.end(),
        "请选择包含参考帧的完整进出场区间"
    );
    let mut c = if fresh {
        let rect = op.rect.context("请在原片上框选一行字或图形")?;
        ensure!(valid_rect(rect), "请在画面内框选");
        let param = op.param.as_deref().unwrap_or("");
        if !original.is_empty() {
            let mut draft = p.layer_view(id);
            let key = crate::typography::materialize(
                &mut draft,
                &json!({"id":id,"t":t,"rect":rect,"text":op.text.as_deref().unwrap_or(original),"original":original,"start":lo,"end":hi,"param":param,"autoPlate":false,"manual":true}),
                media,
                |v| cb(v * 0.18, "拟合原字与阴影"),
            )?;
            let mut c = draft.clip(&key)?.clone();
            c.track = p.free_track((src.track + 1).max(2), lo, hi);
            c.slot = Some(Box::new(crate::template::Slot {
                role: "text".into(),
                ..Default::default()
            }));
            c
        } else {
            Clip {
                kind: "patch".into(),
                start: lo,
                len: hi - lo,
                track: p.free_track(src.track + 1, lo, hi),
                parent: id.into(),
                rect,
                param: param.into(),
                slot: Some(Box::new(crate::template::Slot {
                    role: "mark".into(),
                    fit: "inside".into(),
                    ..Default::default()
                })),
                ..Default::default()
            }
        }
    } else {
        src.clone()
    };
    // Trace in the consecutive original exposures, including the frames a
    // speed-up skips. Slowdowns, freezes and reverse playback must never
    // count interpolated frames as independent evidence or reverse a wipe.
    let progress = |s: f64, m: &str| cb(s * 0.81 + 0.19, m);
    if parent.warp.is_some() {
        c.inherit_clock(parent);
        let raw = crate::evidence::Window::new(parent, lo, hi)?.film;
        let (l, r) = (raw.start, raw.end());
        ensure!(r - l > 1, "所选范围只有一帧原图，请包含定格前后的运动");

        let mut local = c.clone();
        local.warp = None;
        local.binding = None;
        local.start = l;
        local.len = r - l;
        local.offset = l + (c.position(t) - parent.position(t)).round() as i64;
        recover_layer(
            p,
            &raw,
            &mut local,
            parent.local(t),
            l,
            r,
            op.lettering,
            media,
            progress,
        )?;
        local.start = c.start;
        local.len = c.len;
        local.offset = c.offset;
        local.warp = c.warp;
        c = local;
    } else {
        recover_layer(p, parent, &mut c, t, lo, hi, op.lettering, media, progress)?;
    }
    if fresh {
        let capture = c.cue.as_ref().unwrap().source.as_ref().unwrap();
        let l = capture.track.first().unwrap().f;
        let r = capture.track.last().unwrap().f + 1;
        let (first, end) = c.interval(l as f64 - 0.5, r as f64 - 0.5);
        ensure!(first < end, "速度曲线跳过了检测到的动效，请调整片段速度");
        if c.warp.as_ref().is_some_and(|w| w.turning()) {
            c.binding = Some(crate::retime::Binding {
                video: parent.id.clone(),
                first: l as f64 - 0.5,
                last: r as f64 - 0.5,
                bias: 0.,
                cuts: None,
            });
        }
        c.offset = c.raw(first);
        c.start = first;
        c.len = end - first;
        let old = p.tracks;
        let key = p.push(c);
        if let Err(e) = p.check_clip(p.clip(&key)?) {
            p.clips.pop();
            p.tracks = old;
            return Err(e);
        }
        Ok(key)
    } else {
        p.check_clip(&c)?;
        *p.clips.iter_mut().find(|v| v.id == id).unwrap() = c;
        Ok(id.into())
    }
}
