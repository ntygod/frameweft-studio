//! Inverse compositional alignment in a rectified chart. The data term is
//! reweighted per pixel, the evidence for accepting a pose per spatial cell.
//! Coordinates are pixel edges (centres at n+0.5), including every pyramid level.
use crate::{
    flow::Pyramid,
    plane::{Quad, valid},
};
use image::{GrayImage, RgbaImage};
mod edge;
pub(crate) use edge::{Boundary, Relay, tracking_size};
mod focus;
mod fringe;
pub(crate) use focus::FixedPrint;
mod pan;
pub(crate) use fringe::Fringe;
pub(crate) use pan::Contrast;

type V = [f32; 2];
pub const CORNERS: [V; 4] = [[-1., -1.], [1., -1.], [1., 1.], [-1., 1.]];
/// Size change of a chart against its reference in octaves, zero within
/// a factor of 1.41 either way.
fn octave(current: V, reference: V) -> i32 {
    let s = (current[0] / reference[0] * current[1] / reference[1]).sqrt();
    if !s.is_finite() || s <= 0. {
        return 0;
    }
    (s.log2().round() as i32).clamp(-2, 2)
}
#[derive(Clone, Copy, Debug)]
pub struct H(pub [[f32; 3]; 3]);
impl H {
    pub fn new([a, b, c, d]: Quad) -> Self {
        let s = |i: usize| a[i] - b[i] + c[i] - d[i];
        let (p, q, r, t) = (b[0] - c[0], d[0] - c[0], b[1] - c[1], d[1] - c[1]);
        let inv = 1. / (p * t - r * q);
        let (g, h) = ((s(0) * t - s(1) * q) * inv, (p * s(1) - r * s(0)) * inv);
        let row = |i: usize| {
            let x = b[i] * (1. + g) - a[i];
            let y = d[i] * (1. + h) - a[i];
            [x, y, 2. * a[i] + x + y]
        };
        H([row(0), row(1), [g, h, 2. + g + h]])
    }
    #[inline(always)]
    pub fn at(self, x: f32, y: f32) -> V {
        let [a, b, c] = self.0;
        let k = 1. / (c[0] * x + c[1] * y + c[2]);
        [
            (a[0] * x + a[1] * y + a[2]) * k,
            (b[0] * x + b[1] * y + b[2]) * k,
        ]
    }
    pub fn inverse(self) -> Self {
        let [a, b, c] = self.0;
        let cross = |u: [f32; 3], v: [f32; 3]| {
            [
                u[1] * v[2] - u[2] * v[1],
                u[2] * v[0] - u[0] * v[2],
                u[0] * v[1] - u[1] * v[0],
            ]
        };
        let (x, y, z) = (cross(b, c), cross(c, a), cross(a, b));
        Self(std::array::from_fn(|i| [x[i], y[i], z[i]]))
    }
    pub(crate) fn compose(self, h: H) -> Self {
        let [x, y, z] = h.0;
        let mut m = self
            .0
            .map(|[a, b, c]| std::array::from_fn(|i| a * x[i] + b * y[i] + c * z[i]));
        let s = 1. / m[2][2];
        for r in &mut m {
            for e in r {
                *e *= s
            }
        }
        Self(m)
    }
    pub fn quad(self) -> Quad {
        CORNERS.map(|[x, y]| self.at(x, y))
    }
    fn shrink(self, d: f32) -> Self {
        let mut m = self.0;
        for a in &mut m[..2] {
            for x in a {
                *x /= d
            }
        }
        Self(m)
    }
}
pub fn sized(q: Quad, w: f32, h: f32) -> Quad {
    q.map(|[x, y]| [x * w, y * h])
}
pub fn size(q: Quad) -> V {
    let len = |i: usize, j: usize| (q[i][0] - q[j][0]).hypot(q[i][1] - q[j][1]);
    [(len(0, 1) + len(3, 2)) * 0.5, (len(1, 2) + len(0, 3)) * 0.5]
}
pub fn ext([w, h]: V, margin: f32) -> V {
    let d = w.max(h) * margin;
    [1. + (d / w).min(0.95), 1. + (d / h).min(1.65)]
}
pub(crate) fn solve<const N: usize, const C: usize>(mut a: [[f32; C]; N]) -> Option<[f32; N]> {
    debug_assert_eq!(C, N + 1);
    // Positive definite damped normal equations.
    for i in 0..N {
        if a[i][i] < 0.001 {
            return None;
        }
        let inv = 1. / a[i][i];
        for j in i + 1..C {
            a[i][j] *= inv
        }
        for j in i + 1..N {
            // The pivot row above was normalized. Recover the original
            // multiplier of the symmetric entry for the Schur complement.
            let k = a[i][j] * a[i][i];
            for l in j..C {
                a[j][l] -= a[i][l] * k
            }
        }
    }
    let mut d = [0.; N];
    for i in (0..N).rev() {
        d[i] = a[i][N];
        for j in i + 1..N {
            d[i] -= d[j] * a[i][j]
        }
    }
    Some(d)
}
pub fn pyramid(im: &RgbaImage) -> Pyramid {
    Pyramid::new(monochrome(im))
}
pub(crate) fn monochrome(im: &RgbaImage) -> GrayImage {
    let (w, h) = im.dimensions();
    let mut gray = GrayImage::new(w, h);
    for (v, &[r, g, b, _]) in gray.as_mut().iter_mut().zip(im.as_raw().as_chunks::<4>().0) {
        *v = ((r as u16 * 77 + g as u16 * 150 + b as u16 * 29) >> 8) as u8;
    }
    gray
}
#[inline(always)]
fn sample(im: &GrayImage, [x, y]: V) -> Option<f32> {
    if x >= 0.5 && y >= 0.5 && x < im.width() as f32 - 0.5 && y < im.height() as f32 - 0.5 {
        Some(crate::flow::sample(im, x - 0.5, y - 0.5))
    } else {
        None
    }
}
struct Point {
    uv: V,
    lum: f32,
    j: [f32; 8],
    cell: usize,
}
const NX: usize = 12;
const NY: usize = 7;
struct Level {
    points: Vec<Point>,
    dims: V,
}
impl Level {
    fn new(im: &GrayImage, warp: H, [w, h]: V, [ex, ey]: V) -> Self {
        let (sx, sy) = (2. / w, 2. / h);
        let step = (w * h * ex * ey / 10600.).sqrt().max(1.);
        let (nx, ny) = ((w * ex / step) as usize, (h * ey / step) as usize);
        let mut points = Vec::with_capacity(nx * ny);
        let f = |x, y| sample(im, warp.at(x, y));
        for j in 0..ny {
            for i in 0..nx {
                let rx = (i as f32 + 0.5) / nx as f32;
                let ry = (j as f32 + 0.5) / ny as f32;
                let (x, y) = (ex * (2. * rx - 1.), ey * (2. * ry - 1.));
                let (Some(lum), Some(l), Some(r), Some(u), Some(b)) = (
                    f(x, y),
                    f(x - sx, y),
                    f(x + sx, y),
                    f(x, y - sy),
                    f(x, y + sy),
                ) else {
                    continue;
                };
                if (r - l).abs() + (b - u).abs() < 9. {
                    continue;
                }
                let (gx, gy) = ((r - l) * 0.5 / sx, (b - u) * 0.5 / sy);
                let z = -gx * x - gy * y;
                let cell = (ry * NY as f32) as usize * NX + (rx * NX as f32) as usize;
                points.push(Point {
                    uv: [x, y],
                    lum,
                    j: [gx, gy, gx * x, gy * x, gx * y, gy * y, z * x, z * y],
                    cell,
                })
            }
        }
        Self {
            points,
            dims: [w, h],
        }
    }
    fn step(&self, im: &GrayImage, h: H, div: f32, limit: f32) -> Option<(H, f32)> {
        let map = h.shrink(div);
        let mut phot = [0f32; 5];
        let mut pairs = Vec::with_capacity(self.points.len());
        for p in &self.points {
            let Some(v) = sample(im, map.at(p.uv[0], p.uv[1])) else {
                continue;
            };
            let a = p.lum;
            let w = 1. / (1. + ((v - a) / 64.).powi(2));
            phot[0] += w;
            phot[1] += w * a;
            phot[2] += w * v;
            phot[3] += w * a * a;
            phot[4] += w * a * v;
            pairs.push((p, v));
        }
        let [n, s, t, g, k] = phot;
        if n < 24. {
            return None;
        }
        let gain = ((k - s * t / n + 80. * n) / (g - s * s / n + 80. * n)).clamp(0.6, 1.5);
        let bias = ((t - gain * s) / n).clamp(-60., 60.);
        let mut m = [[0f32; 9]; 8];
        for (p, v) in pairs {
            let e = (v - bias) / gain - p.lum;
            let w = 1. / (1. + (e / limit).powi(2));
            let b = p.j;
            for i in 0..8 {
                let c = b[i] * w;
                for j in i..8 {
                    m[i][j] += c * b[j]
                }
                m[i][8] += c * e
            }
        }
        // Work in units of weighted RMS feature activity. Ridge factors
        // are dimensionless and independent of exposure and sample count.
        // Freeze the two weak projective directions on narrow lines. A
        // long side still fixes the stretch, shear and vanishing point that
        // grow along it: a sign turning away keeps its foreshortening.
        let [x, y] = self.dims.map(|d| d * div);
        let short = x.min(y);
        let weak = ((84. - short) / 32.).clamp(0., 1.);
        let along = |side: f32| if side >= 84. { 0. } else { weak };
        let (wx, wy) = (along(x), along(y));
        let scale: [f32; 8] = std::array::from_fn(|i| m[i][i].max(1.).sqrt().recip());
        for i in 0..8 {
            for j in i..8 {
                m[i][j] *= scale[i] * scale[j]
            }
            m[i][8] *= scale[i];
            m[i][i] += match i {
                0..=1 => 0.004 - weak * 0.003,
                2 | 3 => 0.012 + 0.392 * wx,
                4 | 5 => 0.012 + 0.392 * wy,
                6 => 0.045 + 0.5 * wx,
                _ => 0.045 + 0.5 * wy,
            };
            if short < 68. {
                let frozen = |j: usize| [wx, wy][j - 6] > 0.;
                for j in 6.max(i)..8 {
                    if frozen(j) {
                        m[i][j] = if i == j { 1. } else { 0. };
                    }
                }
                if i >= 6 && frozen(i) {
                    m[i][8] = 0.;
                }
            }
        }
        // One reverse block relaxation is conservative when most strong
        // gradients lie on just one arm of the chart. With diagonal
        // whitening, the exact coordinate step has unit-invariant scale.
        let mut step = [0.; 8];
        for i in (0..8).rev() {
            let mut e = m[i][8];
            for j in i + 1..8 {
                e -= m[i][j] * step[j]
            }
            step[i] = e / m[i][i];
        }
        let [a, b, c, d, e, f, g, k] = std::array::from_fn(|i| step[i] * scale[i]);
        let [w, u] = self.dims;
        let delta = ((a.abs() + c.abs() + e.abs() + g.abs() + k.abs()) * w)
            .max((b.abs() + d.abs() + f.abs() + g.abs() + k.abs()) * u)
            * 0.5;
        if !delta.is_finite() || delta > 42. {
            return None;
        }
        Some((
            h.compose(H([[1. + c, e, a], [d, 1. + f, b], [g, k, 1.]]).inverse()),
            delta,
        ))
    }
    fn score(&self, im: &GrayImage, h: H) -> (f32, u16) {
        // Local zero-mean agreement rejects a flat foreground even if its grey
        // level is exactly right. Cap each cell so one sharp corner cannot win.
        let mut tiles = [[0f32; 7]; NX * NY];
        for p in &self.points {
            let r = &mut tiles[p.cell];
            r[0] += 1.;
            let Some(v) = sample(im, h.at(p.uv[0], p.uv[1])) else {
                continue;
            };
            let a = p.lum;
            r[1] += 1.;
            r[2] += a;
            r[3] += v;
            r[4] += a * a;
            r[5] += a * v;
            r[6] += v * v;
        }
        // Cells outside the picture are not evidence against the pose: a
        // sign leaving the frame is scored on the part still in view.
        let (mut tally, mut total, mut ok) = (0., 0., 0);
        for [m, n, a, b, aa, ab, bb] in tiles {
            if m < 7. || n < m * 0.65 {
                continue;
            }
            let weight = m.min(45.);
            total += weight;
            let (u, v) = (aa - a * a / n, bb - b * b / n);
            if u < 49. * n || v < 16. * n {
                continue;
            }
            let corr = (ab - a * b / n) / (u * v).sqrt();
            if corr > 0.68 {
                ok += 1
            }
            tally += weight * ((corr - 0.38) / 0.57).clamp(0., 1.);
        }
        (tally / total.max(1.), ok)
    }
}
/// Small residual alignment of a rendered word against the coverage in a
/// rectified photograph. Reuse the robust inverse-compositional solver,
/// without the temporal prediction and wide relocation of a camera track.
pub(crate) fn fit_ink(face: GrayImage, image: &Pyramid, seed: H) -> Option<(H, f32)> {
    let (w, h) = (face.width() as f32, face.height() as f32);
    let flat = H::new([[0., 0.], [w, 0.], [w, h], [0., h]]);
    let reference = Pyramid::new(face);
    let mut fit = seed;
    for i in [1, 0] {
        let d = (1 << i) as f32;
        let level = Level::new(&reference.0[i], flat.shrink(d), [w / d, h / d], [1., 1.]);
        for _ in 0..9 {
            let Some((map, step)) = level.step(&image.0[i], fit, d, 120.) else {
                break;
            };
            fit = map;
            if step < 0.08 {
                break;
            }
        }
        if i == 0 {
            let (s, n) = level.score(&image.0[0], fit);
            if s > 0.48 && n >= 16 {
                return Some((fit, s));
            }
        }
    }
    None
}

// Recovery costs more than a normal registration. Warp the reference *once*
// into each predicted patch's orientation before searching the translation
// lattice. This tolerates lost velocity, anisotropic foreshortening and gain.
fn relocate(
    reference: &GrayImage,
    original: H,
    current: &GrayImage,
    guess: Quad,
    level: &Level,
    radius: i32,
) -> Option<Quad> {
    let map = H::new(guess).shrink(4.);
    let back = original.compose(map.inverse());
    let mut bucket = [(0f32, [0.; 2]); NX * NY];
    for p in &level.points {
        let power = (p.j[0] / level.dims[0])
            .abs()
            .min((p.j[1] / level.dims[1]).abs());
        if power > bucket[p.cell].0 {
            bucket[p.cell] = (power, p.uv)
        }
    }
    let mut pairs = Vec::new();
    for (k, uv) in bucket {
        if k < 1.4 {
            continue;
        }
        let [px, py] = map.at(uv[0], uv[1]);
        let mut r = [0f32; 49];
        let (mut sum, mut ok) = (0., true);
        for (j, v) in r.iter_mut().enumerate() {
            let pos = back.at(px + (j % 7) as f32 - 3., py + (j / 7) as f32 - 3.);
            if let Some(s) = sample(reference, pos) {
                *v = s;
                sum += s
            } else {
                ok = false;
                break;
            }
        }
        if !ok {
            continue;
        }
        let mut energy = 0.;
        for v in &mut r {
            *v -= sum / 49.;
            energy += *v * *v
        }
        if energy < 49. * 90. {
            continue;
        }
        let data = current.as_raw();
        let w = current.width() as usize;
        let mut best = 0.70;
        let mut dest = [0.; 2];
        for y in (py as i32 - radius).max(3)..=(py as i32 + radius).min(current.height() as i32 - 4)
        {
            for x in (px as i32 - radius).max(3)..=(px as i32 + radius).min(w as i32 - 4) {
                let (mut sum, mut sq, mut dot) = (0i32, 0i32, 0.);
                for row in 0..7 {
                    let i = (y as usize + row - 3) * w + x as usize - 3;
                    for (v, b) in data[i..i + 7].iter().zip(&r[row * 7..row * 7 + 7]) {
                        let a = *v as i32;
                        sum += a;
                        sq += a * a;
                        dot += a as f32 * b;
                    }
                }
                let den = (sq * 49 - sum * sum) as f32;
                if den < 49. * 49. * 40. || dot <= 0. {
                    continue;
                }
                let d = (x as f32 + 0.5 - px).powi(2) + (y as f32 + 0.5 - py).powi(2);
                let score =
                    dot * (49. / (energy * den)).sqrt() - 0.045 * d / (radius * radius) as f32;
                if score > best {
                    best = score;
                    dest = [(x as f32 + 0.5) * 4., (y as f32 + 0.5) * 4.]
                }
            }
        }
        if best > 0.70 {
            pairs.push(([px * 4., py * 4.], dest, best))
        }
    }
    // Robust affine change to the last projective estimate. Only a seed:
    // final acceptance is always checked against the original chart.
    if pairs.len() < 5 {
        return None;
    }
    let mut state = 3u32;
    let mut draw = || {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        pairs[(state >> 8) as usize % pairs.len()]
    };
    let mut best = 2.6;
    let mut pose = None;
    for _ in 0..460 {
        let (a, u, _) = draw();
        let (b, v, _) = draw();
        let (c, w, _) = draw();
        let (p, q, r, s) = (b[0] - a[0], b[1] - a[1], c[0] - a[0], c[1] - a[1]);
        let det = p * s - q * r;
        if det.abs() < 95. {
            continue;
        }
        let row = |i: usize| {
            let x = ((v[i] - u[i]) * s - (w[i] - u[i]) * q) / det;
            let y = ((w[i] - u[i]) * p - (v[i] - u[i]) * r) / det;
            [x, y, u[i] - x * a[0] - y * a[1]]
        };
        let ([[xx, xy, _], [yx, yy, _]], h) = ([row(0), row(1)], H([row(0), row(1), [0., 0., 1.]]));
        if (xx - 1.).abs() > 0.62
            || (yy - 1.).abs() > 0.62
            || xy.abs() > 0.6
            || yx.abs() > 0.6
            || xx * yy - xy * yx < 0.33
        {
            continue;
        }
        let mut score = 0.;
        for &([x, y], [u, v], w) in &pairs {
            let [l, t] = h.at(x, y);
            score += w * (1. - ((l - u).powi(2) + (t - v).powi(2)) / 74.).max(0.);
        }
        if score > best {
            best = score;
            pose = Some(guess.map(|[x, y]| h.at(x, y)))
        }
    }
    pose
}
pub struct Template {
    reference: GrayImage,
    interior: Vec<(V, f32)>,
    reference_map: H,
    scales: [Level; 3],
    dims: V,
    prior: Quad,
    velocity: Quad,
    missing: i32,
}
fn adv(q: Quad, v: Quad, dt: f32) -> Quad {
    std::array::from_fn(|i| std::array::from_fn(|j| q[i][j] + v[i][j] * dt))
}
impl Template {
    pub(crate) fn seed(&mut self, quad: Quad) {
        self.prior = sized(quad, self.dims[0], self.dims[1]);
        self.missing = 0;
        self.velocity = [[0.; 2]; 4];
    }
    pub fn new(src: &Pyramid, q: Quad, margin: f32) -> Self {
        let dims = [src.0[0].width() as f32, src.0[0].height() as f32];
        let q = sized(q, dims[0], dims[1]);
        let span = size(q);
        let scales = std::array::from_fn(|i| {
            let d = (1 << i) as f32;
            Level::new(
                &src.0[i],
                H::new(q).shrink(d),
                span.map(|x| x / d),
                ext(span, margin),
            )
        });
        let mut interior = vec![];
        if span.iter().any(|&d| d < 72.) {
            let h = H::new(q);
            let [x, y] = h.at(0., 0.);
            for j in 0..11 {
                for i in 0..19 {
                    let [u, v] = h.at((i - 9) as f32 * 0.11, (j - 5) as f32 * 0.19);
                    if let Some(l) = sample(&src.0[1], [u * 0.5, v * 0.5]) {
                        interior.push(([u - x, v - y], l));
                    }
                }
            }
        }
        Self {
            interior,
            scales,
            reference: src.0[2].clone(),
            reference_map: H::new(q).shrink(4.),
            dims,
            prior: q,
            velocity: [[0.; 2]; 4],
            missing: 0,
        }
    }
    /// A chart cut from an already tracked frame that continues this
    /// track's motion. `gap` frames separate it from the next observation.
    pub(crate) fn relay(&self, src: &Pyramid, q: Quad, margin: f32, gap: i64) -> Self {
        let mut next = Template::new(src, q, margin);
        next.velocity = self.velocity;
        next.missing = (gap - 1).max(0) as i32;
        next
    }
    /// The chart now differs from its reference by more than a factor of
    /// 1.41 in size, where the reference's fine detail no longer applies.
    pub(crate) fn departed(&self, q: Quad) -> bool {
        octave(
            size(sized(q, self.dims[0], self.dims[1])),
            self.scales[0].dims,
        ) != 0
    }
    pub fn surround(&mut self) {
        for level in &mut self.scales {
            level
                .points
                .retain(|p| p.uv[0].abs() > 1.04 || p.uv[1].abs() > 1.08);
        }
    }
    fn refine(&self, pyr: &Pyramid, q: Quad, depth: usize) -> Option<(Quad, f32, u16)> {
        let mut h = H::new(q);
        let small = self.scales[0].dims.iter().any(|&d| d < 70.);
        let depth = if small && self.velocity != [[0.; 2]; 4] && self.missing == 0 {
            0
        } else {
            depth
        };
        for i in (0..=depth).rev() {
            let l = &self.scales[i];
            if l.points.len() < 40 {
                continue;
            }
            for n in 0..if i == depth { 12 } else { 7 } {
                let (next, delta) = l.step(
                    &pyr.0[i],
                    h,
                    (1 << i) as f32,
                    if n < 2 && i == depth { 56. } else { 24. },
                )?;
                h = next;
                if delta < 0.075 {
                    break;
                }
            }
        }
        let hit = h.quad();
        if small && self.missing == 0 {
            let before = size(self.prior);
            let after = size(hit);
            if (0..2).any(|i| !(0.85..1.17).contains(&(after[i] / before[i]))) {
                return None;
            }
        }
        if !valid(sized(hit, 1. / self.dims[0], 1. / self.dims[1])) {
            return None;
        }
        let (s, n) = self.scales[0].score(&pyr.0[0], h);
        Some((hit, s, n))
    }
    // Small, fast signs have too few independent features for a four-point
    // consensus. Search translation first with the whole chart's NCC.
    fn translation(&self, pyr: &Pyramid, q: Quad) -> Option<Quad> {
        self.search(pyr, q, [31, 21], 0.44)
    }
    fn search(&self, pyr: &Pyramid, q: Quad, radius: [i32; 2], mut best: f32) -> Option<Quad> {
        let im = &pyr.0[1];
        let h = H::new(q).shrink(2.);
        let p = &self.scales[1].points;
        let samples = p
            .iter()
            .step_by((p.len() / 240).max(1))
            .map(|v| (h.at(v.uv[0], v.uv[1]), v.lum))
            .collect::<Vec<_>>();
        let stride = im.width() as usize;
        let data = im.as_raw();
        let mut shift = None;
        for dy in -radius[1]..=radius[1] {
            for dx in -radius[0]..=radius[0] {
                let mut s = [0f32; 6];
                for &([x, y], a) in &samples {
                    let (i, j) = (x as i32 + dx, y as i32 + dy);
                    if !(0..im.width() as i32).contains(&i) || !(0..im.height() as i32).contains(&j)
                    {
                        continue;
                    }
                    let b = data[j as usize * stride + i as usize] as f32;
                    s[0] += 1.;
                    s[1] += a;
                    s[2] += b;
                    s[3] += a * a;
                    s[4] += a * b;
                    s[5] += b * b;
                }
                let [n, a, b, aa, ab, bb] = s;
                if n < samples.len() as f32 * 0.65 || bb - b * b / n < 16. * n {
                    continue;
                }
                let z = (ab - a * b / n) / ((aa - a * a / n) * (bb - b * b / n)).sqrt();
                if z > best {
                    best = z;
                    shift = Some(q.map(|[x, y]| [x + 2. * dx as f32, y + 2. * dy as f32]))
                }
            }
        }
        shift
    }
    // In a *bounded* gap, cross-check a bidirectional estimate. No blind
    // interpolation: the partly revealed edge must agree with the anchor.
    pub fn check(&self, pyr: &Pyramid, q: Quad) -> Option<(f32, u16)> {
        self.check_cells(pyr, q, 2)
    }
    /// The same agreement test with a minimum number of agreeing cells.
    pub(crate) fn check_cells(&self, pyr: &Pyramid, q: Quad, cells: u16) -> Option<(f32, u16)> {
        if !valid(q) {
            return None;
        }
        let h = H::new(sized(q, self.dims[0], self.dims[1]));
        let (a, n) = self.scales[0].score(&pyr.0[0], h);
        let (b, m) = self.scales[1].score(&pyr.0[1], h.shrink(2.));
        (a > 0.047 && b > 0.05 && n >= cells && m >= cells).then_some((a, n))
    }
    // When fine strokes collapse to only a few pixels the vanishing line
    // and both affine axes are not independently observable. Project the
    // *original* anchor with its aspect intact and optimise a small, band-
    // limited similarity warp in the chart interior. Never refresh the
    // exemplar from a blurred or possibly occluded observation.
    fn distant(&self, im: &GrayImage, guess: Quad) -> Option<Quad> {
        let anchor = self.reference_map.shrink(0.25);
        let src = anchor.quad();
        let [x, y] = anchor.at(0., 0.);
        let [u, v] = H::new(guess).at(0., 0.);
        let mut power = 0.;
        let (mut re, mut imag) = (0., 0.);
        for i in 0..4 {
            let (a, b, c, d) = (
                src[i][0] - x,
                src[i][1] - y,
                guess[i][0] - u,
                guess[i][1] - v,
            );
            re += a * c + b * d;
            imag += a * d - b * c;
            power += a * a + b * b;
        }
        let initial = re.hypot(imag) / power;
        let theta = imag.atan2(re);
        let samples = &self.interior;
        if samples.len() < 60 {
            return None;
        }
        let evaluate = |u: f32, v: f32, s: f32, angle: f32| {
            let (sin, cos) = angle.sin_cos();
            let (r, t) = (s * cos, s * sin);
            let mut a = [0f32; 5];
            for &([x, y], l) in samples {
                let Some(b) = sample(im, [u + x * r - y * t, v + x * t + y * r]) else {
                    return 0.;
                };
                a[0] += l;
                a[1] += b;
                a[2] += l * l;
                a[3] += l * b;
                a[4] += b * b;
            }
            let [l, b, ll, lb, bb] = a;
            let n = samples.len() as f32;
            let contrast = bb - b * b / n;
            if contrast < 10. * n {
                return 0.;
            }
            (lb - l * b / n) / ((ll - l * l / n) * contrast).max(1.).sqrt()
        };
        let mut peak = 0.;
        let mut best = (u, v, initial, theta);
        for (step, z, angle, range) in [
            (2., 0.10, 0., 4),
            (0.75, 0.044, 0.038, 2),
            (0.25, 0.02, 0.016, 1),
        ] {
            let (u, v, scale, theta) = best;
            for i in -range..=range {
                for j in -range..=range {
                    for k in -2..=2 {
                        let n = if angle == 0. { 0 } else { 1 };
                        for h in -n..=n {
                            let (a, b, s, t) = (
                                u + i as f32 * step,
                                v + j as f32 * step,
                                scale * (1. + k as f32 * z),
                                theta + h as f32 * angle,
                            );
                            let value = evaluate(a, b, s, t);
                            if value > peak {
                                peak = value;
                                best = (a, b, s, t)
                            }
                        }
                    }
                }
            }
        }
        let (u, v, s, angle) = best;
        if peak < 0.45 || (s / initial - 1.).abs() > 0.26 {
            return None;
        }
        let (sin, cos) = angle.sin_cos();
        Some(src.map(|[a, b]| {
            [
                u + ((a - x) * cos - (b - y) * sin) * s,
                v + ((a - x) * sin + (b - y) * cos) * s,
            ]
        }))
    }
    pub fn track(&mut self, pyr: &Pyramid) -> Option<(Quad, f32, u16)> {
        let dt = (self.missing + 1).min(20) as f32;
        let mut pred = adv(self.prior, self.velocity, dt);
        // Keep the perspective of the manual chart for very small marks.
        if self.scales[0].dims.iter().any(|&d| d < 70.) {
            let mut rel = self
                .reference_map
                .inverse()
                .compose(H::new(pred).shrink(4.));
            // A long side keeps the vanishing point it has shown so far.
            let keep = |k: usize| self.scales[0].dims[k] >= 84.;
            rel.0[2] = [
                if keep(0) { rel.0[2][0] } else { 0. },
                if keep(1) { rel.0[2][1] } else { 0. },
                1.,
            ];
            pred = self.reference_map.compose(rel).shrink(0.25).quad();
        }
        let mut hit = self.refine(
            pyr,
            pred,
            if self.missing > 0 || self.velocity == [[0.; 2]; 4] {
                2
            } else {
                1
            },
        );
        let small = size(pred).iter().copied().fold(f32::MAX, f32::min) < 72.;
        if small
            && hit.is_none_or(|(_, s, _)| s < 0.55)
            && self.missing % 3 == 0
            && let Some(q) = self.translation(pyr, pred)
        {
            let b = self.refine(pyr, q, 1);
            if b.map_or(0., |v| v.1) > hit.map_or(0., |v| v.1) {
                hit = b
            }
        }
        if hit.is_none_or(|(_, s, _)| s < 0.32) {
            let b = self.refine(pyr, self.prior, 2);
            if b.map_or(0., |v| v.1) > hit.map_or(0., |v| v.1) {
                hit = b
            }
        }
        if hit.is_none_or(|(_, s, _)| s < 0.32) && (self.missing < 30 || self.missing % 4 == 0) {
            let seed = if self.missing > 6 { self.prior } else { pred };
            if let Some(q) = relocate(
                &self.reference,
                self.reference_map,
                &pyr.0[2],
                seed,
                &self.scales[2],
                if self.missing > 2 { 27 } else { 17 },
            ) {
                let x = self.refine(pyr, q, 2);
                if x.map_or(0., |v| v.1) > hit.map_or(0., |v| v.1) {
                    hit = x
                }
            }
        }
        let (q, score, _) = hit.unwrap_or((pred, 0., 0));
        // A frontal strip behind a passer-by has too little evidence
        // on its hidden end for perspective. A similarity fit may recover
        // that shape. Keep perspective on receding lines and scale changes.
        let [gx, gy, gw] = self.reference_map.0[2];
        let frontal =
            (gx.abs() + gy.abs()) < 0.035 * gw.abs() && octave(size(q), self.scales[0].dims) == 0;
        if (frontal || self.scales[0].dims.iter().all(|&d| d < 84.))
            && self.scales[0].dims.iter().any(|&d| d < 72.)
            && self.missing < 6
            && score < 0.62
            && let Some(pose) = self.distant(&pyr.0[0], q)
        {
            let (s, n) = self.scales[0].score(&pyr.0[0], H::new(pose));
            if s >= 0.235 && s > score * 0.60 && n >= 5 {
                hit = Some((pose, s, n))
            }
        }
        let Some((q, s, n)) = hit.filter(|(_, s, n)| *s >= 0.235 && *n >= 5) else {
            self.missing += 1;
            return None;
        };
        for i in 0..4 {
            for j in 0..2 {
                let v = (q[i][j] - self.prior[i][j]) / dt;
                self.velocity[i][j] = v * 0.77 + self.velocity[i][j] * 0.23;
            }
        }
        self.prior = q;
        self.missing = 0;
        Some((sized(q, 1. / self.dims[0], 1. / self.dims[1]), s, n))
    }
}

#[cfg(test)]
mod normal_equation_tests {
    #[test]
    fn correlated_camera_parameters() {
        let mut normal = [[0.; 9]; 8];
        let truth = [-0.25, 3., 2., 1., 5., 0., 0.05, -3.25];
        for i in 0..8 {
            for j in 0..8 {
                let a = if i == j {
                    21. + i as f32
                } else {
                    2. + (i + j) as f32 * 0.3
                };
                normal[i][j] = a;
                normal[i][8] += a * truth[j];
            }
        }
        for (x, y) in super::solve(normal).unwrap().into_iter().zip(truth) {
            assert!((x - y).abs() < 0.00001)
        }
    }
}
