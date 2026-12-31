//! Local colour evidence and edge distances. Global distributions stay
//! anchored to the user's key, local examples move with the preceding
//! segmentation and are deliberately not accumulated across the shot.
use image::RgbaImage;
use rayon::prelude::*;
use std::ops::Range;
#[path = "partition.rs"]
mod partition;

type Tone = [i16; 3];
fn tone(c: &[u8]) -> Tone {
    let [r, g, b] = [c[0] as i16, c[1] as i16, c[2] as i16];
    let y = (r + 2 * g + b + 2) >> 2;
    [y, b - y, r - y]
}
fn bin([y, u, v]: Tone) -> usize {
    ((y as usize) >> 3)
        + 32 * (((u + 128).clamp(0, 255) as usize >> 3)
            + 32 * ((v + 128).clamp(0, 255) as usize >> 3))
}
fn delta(p: Tone, q: Tone) -> i32 {
    let [a, b, c] = [p[0] - q[0], p[1] - q[1], p[2] - q[2]];
    (a as i32).pow(2) + 3 * ((b as i32).pow(2) + (c as i32).pow(2))
}
#[derive(Clone)]
pub(super) struct Palette {
    fg: Vec<f32>,
    bg: Vec<f32>,
    ratio: Vec<f32>,
}
fn soften(mut v: Vec<f32>, n: f32) -> Vec<f32> {
    let mut a = vec![0.; v.len()];
    for stride in [1, 32, 1024] {
        for i in 0..v.len() {
            let t = (i / stride) % 32;
            let l = i - stride * (t > 0) as usize;
            let r = i + stride * (t < 31) as usize;
            a[i] = (v[l] + v[i] * 2. + v[r]) * 0.25;
        }
        std::mem::swap(&mut a, &mut v)
    }
    let scale = 1. / n.max(1.);
    for q in &mut v {
        *q = (*q * scale).sqrt()
    }
    v
}
impl Palette {
    pub fn fit(colors: &[Tone], class: &[u8]) -> Self {
        let mut fg = vec![0.; 32768];
        let mut bg = vec![0.; 32768];
        let (mut n, mut m) = (0., 0.);
        for (&c, &k) in colors.iter().zip(class) {
            if k >= 160 {
                let w = if k == 254 { 15. } else { 1. };
                fg[bin(c)] += w;
                n += w
            }
            if k <= 96 {
                let w = if k == 1 { 15. } else { 1. };
                bg[bin(c)] += w;
                m += w
            }
        }
        let (fg, bg) = rayon::join(|| soften(fg, n), || soften(bg, m));
        let ratio = fg
            .iter()
            .zip(&bg)
            .map(|(&a, &b)| (a - b) / (a + b + 0.0025))
            .collect();
        Self { fg, bg, ratio }
    }
    pub fn similarity(&self, other: &Self) -> f32 {
        self.fg
            .iter()
            .zip(&other.fg)
            .map(|(a, b)| a * b)
            .sum::<f32>()
            .min(1.)
    }
    pub fn at(&self, c: Tone) -> f32 {
        self.ratio[bin(c)]
    }
    pub fn absent(&self, c: Tone) -> f32 {
        let i = bin(c);
        (self.fg[i] + self.bg[i]) * 125.
    }
}
pub(super) fn colours(im: &RgbaImage) -> Vec<Tone> {
    im.as_raw().chunks_exact(4).map(tone).collect()
}
// Local exemplars in overlapping windows prevent a similarly coloured
// background elsewhere in the frame from voting against a thin limb.
#[derive(Clone, Default)]
struct Set {
    colors: [Tone; 6],
    count: [u16; 6],
    n: usize,
}
impl Set {
    fn add(&mut self, c: Tone) {
        let mut j = self.n;
        let mut best = i32::MAX;
        for i in 0..self.n {
            let a = delta(c, self.colors[i]);
            if a < best {
                best = a;
                j = i
            }
        }
        if best > 350 && self.n < 6 {
            self.colors[self.n] = c;
            self.count[self.n] = 1;
            self.n += 1
        } else {
            let n = self.count[j] as i32;
            if n < 50 {
                for k in 0..3 {
                    let d = c[k] as i32 - self.colors[j][k] as i32;
                    self.colors[j][k] += ((d + d.signum() * ((n + 1) / 2)) / (n + 1)) as i16;
                }
            }
            self.count[j] += 1;
        }
    }
    fn dist(&self, c: Tone) -> i32 {
        let mut d = 100000;
        for i in 0..self.n {
            d = d.min(delta(c, self.colors[i]))
        }
        d
    }
}
pub(super) struct Local {
    w: usize,
    cols: usize,
    rows: usize,
    sets: Vec<[Set; 2]>,
}
const CELL: usize = 18;
impl Local {
    pub fn fit(colors: &[Tone], class: &[u8], w: usize) -> Self {
        let cols = w.div_ceil(CELL);
        let rows = (colors.len() / w).div_ceil(CELL);
        let mut sets = vec![[Set::default(), Set::default()]; cols * rows];
        for (i, &k) in class.iter().enumerate().step_by(2) {
            if !(97..160).contains(&k) {
                sets[i / w / CELL * cols + i % w / CELL][(k > 128) as usize].add(colors[i])
            }
        }
        Self {
            w,
            cols,
            rows,
            sets,
        }
    }
    fn range(t: usize, max: usize) -> Range<usize> {
        t.saturating_sub(1)..(t + 2).min(max)
    }
    pub fn evidence(&self, i: usize, c: Tone) -> f32 {
        let x = i % self.w / CELL;
        let y = i / self.w / CELL;
        let (mut a, mut b) = (100000i32, 100000i32);
        for v in Self::range(y, self.rows) {
            for u in Self::range(x, self.cols) {
                let z = &self.sets[v * self.cols + u];
                let du = (i % self.w).abs_diff(u * CELL + CELL / 2);
                let dv = (i / self.w).abs_diff(v * CELL + CELL / 2);
                let penalty = ((du * du + dv * dv) * 2 / 5) as i32;
                a = a.min(z[1].dist(c) + penalty);
                b = b.min(z[0].dist(c) + penalty);
            }
        }
        a = a.min(3700);
        b = b.min(3700);
        ((b - a) as f32 / (a + b + 240) as f32) * (1. - (a.min(b) as f32 / 8000.).min(1.))
    }
}
// Distance to the opposite class on a chamfer grid. Opposite signs
// stay separated at a one-pixel neck.
pub(super) fn band(mask: &[u8], w: usize) -> Vec<u8> {
    let n = mask.len();
    let mut d = vec![255u8; n];
    for i in 0..n {
        let x = i % w;
        if x > 0 {
            join(&mut d, mask, i, i - 1, 3)
        }
        if i >= w {
            join(&mut d, mask, i, i - w, 3);
            if x > 0 {
                join(&mut d, mask, i, i - w - 1, 4)
            }
            if x + 1 < w {
                join(&mut d, mask, i, i - w + 1, 4)
            }
        }
    }
    for i in (0..n).rev() {
        let x = i % w;
        if x + 1 < w {
            join(&mut d, mask, i, i + 1, 3)
        }
        if i + w < n {
            join(&mut d, mask, i, i + w, 3);
            if x + 1 < w {
                join(&mut d, mask, i, i + w + 1, 4)
            }
            if x > 0 {
                join(&mut d, mask, i, i + w - 1, 4)
            }
        }
    }
    d
}
#[inline]
fn join(d: &mut [u8], mask: &[u8], i: usize, j: usize, k: u8) {
    d[i] = d[i].min(if (mask[i] ^ mask[j]) & 128 != 0 {
        k - 2
    } else {
        d[j].saturating_add(k)
    })
}
fn geodesic(colors: &[Tone], w: usize, score: &[f32], sign: f32) -> Vec<f32> {
    let mut d: Vec<_> = score
        .iter()
        .map(|q| {
            let v = *q * sign;
            if v > 12. {
                0.
            } else {
                (1.05 - v).max(0.) * 4. + 0.24
            }
        })
        .collect();
    let n = d.len();
    for pass in 0..4 {
        for a in 0..n {
            let i = if pass % 2 == 0 { a } else { n - 1 - a };
            if d[i] <= 0.10 {
                continue;
            }
            let offset = if pass % 2 == 0 { usize::MAX } else { 1 };
            let j = i.wrapping_add(offset);
            let k = i.wrapping_add(offset.wrapping_mul(w));
            for z in [j, k] {
                if z >= n || (z == j && i / w != z / w) || d[z] >= d[i] {
                    continue;
                }
                d[i] =
                    d[i].min(d[z] + 0.019 + 0.00062 * delta(colors[i], colors[z]).min(1800) as f32)
            }
        }
    }
    d
}
pub(super) fn prune(mask: &mut [u8], w: usize, weights: &[f32], protected: &[u8], click: bool) {
    let mut seen = vec![false; mask.len()];
    let mut regions = Vec::new();
    let mut largest = 0f32;
    for i in 0..mask.len() {
        if mask[i] < 128 || seen[i] {
            continue;
        }
        let mut pixels = vec![i];
        seen[i] = true;
        let mut head = 0;
        let mut sum = 0.;
        let mut marked = false;
        while head < pixels.len() {
            let j = pixels[head];
            head += 1;
            sum += weights[j].clamp(0., 2.);
            marked |= protected[j] == 1;
            for dy in [j.wrapping_sub(w), j, j + w] {
                for z in [dy.wrapping_sub(1), dy, dy.wrapping_add(1)] {
                    if z < mask.len() && !seen[z] && mask[z] >= 128 && (z % w).abs_diff(j % w) <= 1
                    {
                        seen[z] = true;
                        pixels.push(z)
                    }
                }
            }
        }
        largest = largest.max(sum);
        regions.push((pixels, sum, marked));
    }
    for (pixels, score, marked) in regions {
        if !marked && (score < largest * (if click { 0.38 } else { 0.027 }) || score < 5.) {
            for i in pixels {
                mask[i] = 0;
            }
        }
    }
}
// Minimum boundary crossing cost to a known background pixel. Locally
// smooth ramps may differ by many stops between a box centre and its
// border. There must still be an edge somewhere along every way out.
fn escape(colors: &[Tone], w: usize, seed: &[u8]) -> Vec<f32> {
    let n = seed.len();
    let mut d: Vec<f32> = seed
        .iter()
        .map(|s| if matches!(s, 0 | 2) { 0. } else { 4096. })
        .collect();
    for pass in 0..6 {
        let step = if pass % 2 == 0 { usize::MAX } else { 1 };
        for a in 0..n {
            let i = if pass % 2 == 0 { a } else { n - 1 - a };
            if d[i] == 0. || seed[i] == 1 {
                continue;
            }
            for e in [step, step.wrapping_mul(w)] {
                let j = i.wrapping_add(e);
                if j >= n || (e == step && i / w != j / w) || d[j] >= d[i] {
                    continue;
                }
                let k = i.wrapping_sub(e);
                let l = j.wrapping_add(e);
                let mut cost = delta(colors[i], colors[j]) as f32;
                if k < n && l < n && (e != step || k / w == l / w) {
                    cost = cost.max(0.34 * delta(colors[k], colors[l]) as f32)
                }
                d[i] = d[i].min(d[j].max(cost) + 0.035);
            }
        }
    }
    d
}
// Compare to a spatially corresponding set of samples from the key.
// This evidence never adapts to mistakes made during the walk.
pub(super) struct Identity {
    pub palette: Palette,
    local: Local,
    w: usize,
    h: usize,
}
impl Identity {
    pub fn new(pixels: &RgbaImage, mask: &[u8]) -> Self {
        let c = colours(pixels);
        let w = pixels.width() as usize;
        Self {
            palette: Palette::fit(&c, mask),
            local: Local::fit(&c, mask, w),
            w,
            h: mask.len() / w,
        }
    }
    pub fn vote(&self, x: f32, y: f32, c: Tone) -> f32 {
        let u = ((x * self.w as f32) as usize).min(self.w - 1);
        let v = ((y * self.h as f32) as usize).min(self.h - 1);
        self.local.evidence(v * self.w + u, c)
    }
}

// Colour variation along a ramp is often as large as the difference
// across a semitransparent edge. A side-to-side comparison makes
// chromatic drift distinguishable from a change of material.
fn surrounding(colors: &[Tone], w: usize, seeds: &[u8]) -> Vec<f32> {
    let h = colors.len() / w;
    let mut banks = vec![Set::default(); h.div_ceil(CELL) + w.div_ceil(CELL)];
    let split = h.div_ceil(CELL);
    for (j, row) in seeds.chunks_exact(w).enumerate() {
        for (i, s) in row.iter().enumerate() {
            if matches!(s, 0 | 2) {
                let c = colors[j * w + i];
                banks[j / CELL].add(c);
                banks[split + i / CELL].add(c)
            }
        }
    }
    let mut out = vec![0.; colors.len()];
    out.par_iter_mut()
        .enumerate()
        .with_min_len(4096)
        .for_each(|(i, v)| {
            if seeds[i] != 3 {
                return;
            }
            let c = colors[i];
            let mut best = 100000;
            for (p, len, base) in [(i / w, split, 0), (i % w, banks.len() - split, split)] {
                for q in Local::range(p / CELL, len) {
                    let s = &banks[base + q];
                    let d = p.abs_diff(q * CELL + CELL / 2) as i32;
                    let ds = s.dist(c) + d * d / 2;
                    best = best.min(ds)
                }
            }
            *v = ((best as f32 - 460.) / (best as f32 + 420.)).clamp(-1., 1.)
        });
    out
}
// Was the previous foreground continuous behind this isolated new
// pocket? Keep actual holes and negative brush marks. Remove the very
// common dropout on highlights that have the same colour as the backdrop.
pub(super) fn pockets(
    mask: &mut [u8],
    old: &[u8],
    guard: &[u8],
    proof: &[f32],
    w: usize,
    limit: usize,
    key: &super::patches::Field<'_>,
    flow: &crate::inbetween::Motion,
) {
    let n = mask.len();
    let mut visited = vec![0usize; n];
    for i in 0..n {
        if mask[i] != 0
            || visited[i] != 0
            || (old[i] < 128 && (i <= w || mask[i - 1] == 0 || mask[i - w] == 0))
        {
            continue;
        }
        let mut v = vec![i];
        let mut head = 0;
        visited[i] = i + 1;
        let (mut overlap, mut common) = (0, 0.);
        let mut keep = false;
        while head < v.len() && v.len() <= limit && !keep {
            let j = v[head];
            head += 1;
            if guard[j] == 0 || j < w || j + w >= n || j % w == 0 || j % w == w - 1 {
                keep = true;
                break;
            }
            if old[j] >= 128 {
                overlap += 1;
                common += proof[j]
            }
            for a in [j + 1, j - 1, j + w, j - w] {
                if mask[a] != 0 {
                    continue;
                }
                if visited[a] == 0 {
                    visited[a] = i + 1;
                    v.push(a)
                } else if visited[a] != i + 1 {
                    keep = true
                }
            }
        }
        if keep || v.len() > limit {
            continue;
        }
        // A highlight can drop out during fast foreshortening and remain
        // absent from the immediate prior. Require both a solid reference
        // there and motion compatible with the surrounding foreground.
        let mut fill = overlap * 3 >= v.len() * 2 && common > 0.12 * v.len() as f32;
        if !fill {
            let mut supported = 0;
            let mut matches = 0;
            let mut total = 0;
            for &j in v.iter().step_by(2) {
                let (x, y) = (j % w, j / w);
                let (depth, conf) = key.support(x, y);
                total += 1;
                if depth < 4. || conf < 0.32 {
                    continue;
                }
                supported += 1;
                let at = flow.motion(x as f32, y as f32, true);
                let mut agree = 0;
                let mut count = 0;
                for [dx, dy] in [[1, 0], [0, 1], [-1, 0], [0, -1]] {
                    for d in [4i32, 8, 13, 21] {
                        let (u, k) = ((x as i32 + dx * d) as usize, (y as i32 + dy * d) as usize);
                        if u >= w || k >= n / w || mask[k * w + u] == 0 {
                            continue;
                        }
                        let q = flow.motion(u as f32, k as f32, true);
                        if (at.x - q.x).hypot(at.y - q.y) < 1.45 && at.confidence > 0.24 {
                            agree += 1
                        }
                        count += 1;
                        break;
                    }
                }
                if count >= 3 && agree * 3 >= count * 2 {
                    matches += 1
                }
            }
            fill = supported * 5 >= total * 4 && matches * 3 >= total * 2;
        }
        if fill {
            for a in v {
                mask[a] = 255
            }
        }
    }
}
pub(super) fn initial(
    im: &RgbaImage,
    seed: &[u8],
    prior: &[f32],
    relative: &[f32],
    click: bool,
) -> Vec<u8> {
    let w = im.width() as usize;
    let colors = colours(im);
    let init: Vec<_> = seed
        .iter()
        .map(|v| match v {
            0 => 1,
            1 => 254,
            2 => 0,
            _ => 255,
        })
        .collect();
    let key = Palette::fit(&colors, &init);
    let (near, barrier) = rayon::join(
        || surrounding(&colors, w, seed),
        || escape(&colors, w, seed),
    );
    let relief = |i: usize| ((barrier[i] - 94.) / (barrier[i] + 70.)).clamp(-1., 0.65);
    let mut score: Vec<_> = seed
        .iter()
        .enumerate()
        .map(|(i, &v)| match v {
            0 | 2 => -32.,
            1 => 32.,
            _ => {
                key.at(colors[i]) * 1.08
                    + 0.46 * prior[i]
                    + 0.98 * relief(i)
                    + 0.86 * near[i]
                    + 1.56 * relative[i]
                    - 0.25
            }
        })
        .collect();
    let (a, b) = rayon::join(
        || geodesic(&colors, w, &score, 1.),
        || geodesic(&colors, w, &score, -1.),
    );
    for i in 0..score.len() {
        if seed[i] == 3 {
            score[i] += (b[i] - a[i]).clamp(-2., 2.) * 0.72
        }
    }
    let mut mask = partition::solve(w, &score, im.as_raw());
    for it in 0..2 {
        let dist = band(&mask, w);
        let class: Vec<_> = mask
            .iter()
            .enumerate()
            .map(|(i, &q)| match seed[i] {
                0 => 1,
                1 => 254,
                _ if dist[i] < 4 => 128,
                _ => q,
            })
            .collect();
        let palette = Palette::fit(&colors, &class);
        let local = Local::fit(&colors, &class, w);
        score
            .par_iter_mut()
            .enumerate()
            .with_min_len(3072)
            .for_each(|(i, z)| {
                if seed[i] != 3 {
                    return;
                }
                let p = colors[i];
                let l = local.evidence(i, p);
                let curve = (mask[i] as f32 / 127.5 - 1.) * (dist[i] as f32 / 18.).min(1.);
                *z = 1.15 * l
                    + 0.72 * near[i]
                    + if near[i] < 0. && prior[i] < 0.3 {
                        0.35 * relative[i]
                    } else {
                        1.21 * relative[i]
                    }
                    + 0.72 * palette.at(p)
                    + 0.65 * key.at(p)
                    + 0.47 * prior[i]
                    + 0.28 * relief(i)
                    + curve * 0.45
                    - 0.08;
                if it == 1 && dist[i] > 26 && curve * *z > 0. {
                    *z = curve * 20.
                }
            });
        mask = partition::solve(w, &score, im.as_raw());
    }
    prune(&mut mask, w, &score, seed, click);
    mask
}
pub(super) fn refine(im: &RgbaImage, score: &[f32]) -> Vec<u8> {
    partition::solve(im.width() as usize, score, im.as_raw())
}
