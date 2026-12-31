//! Repair in the decoded parent frame. The clean plate is optional, and
//! accepted independently on each frame using only pixels outside the hole.
use crate::{inscription::Axes, media::*, model::*};
use anyhow::{Result, ensure};
use image::{Rgba, RgbaImage};
use serde_json::{Value, json};
use std::sync::Arc;
mod contour;
pub(crate) mod texture;
pub(crate) mod reveal;
pub use reveal::summary as reveal_state;
pub(crate) mod plates;
use plates::{Inputs, Plan, Registered};
pub(crate) mod foreground;
#[path = "retouch/layers.rs"]
pub mod layers;
type Color = [f32; 3];
fn color(p: &Rgba<u8>) -> Color {
    [p[0] as f32, p[1] as f32, p[2] as f32]
}
fn add(a: Color, b: Color) -> Color {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn sub(a: Color, b: Color) -> Color {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn scale(a: Color, k: f32) -> Color {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn norm(a: Color) -> f32 {
    a[0] * a[0] + a[1] * a[1] + a[2] * a[2]
}
fn lum(a: Color) -> f32 {
    a[0] * 0.25 + a[1] * 0.625 + a[2] * 0.125
}
fn read(im: &RgbaImage, x: f32, y: f32) -> Color {
    bilinear(im.dimensions(), x, y, |pos| color(&im[pos]))
}
#[inline]
fn bilinear((w, h): (u32, u32), x: f32, y: f32, get: impl Fn((u32, u32)) -> Color) -> Color {
    let u = x.clamp(0., (w - 1) as f32);
    let v = y.clamp(0., (h - 1) as f32);
    let (i, j) = (u as u32, v as u32);
    let (ii, jj) = ((i + 1).min(w - 1), (j + 1).min(h - 1));
    let (a, b, d, e) = (get((i, j)), get((ii, j)), get((i, jj)), get((ii, jj)));
    let top = add(a, scale(sub(b, a), u.fract()));
    add(
        top,
        scale(sub(add(d, scale(sub(e, d), u.fract())), top), v.fract()),
    )
}
fn blend(p: &mut Rgba<u8>, v: Color, k: f32) {
    for i in 0..3 {
        p[i] = (p[i] as f32 * (1. - k) + v[i] * k).round() as u8
    }
}
#[derive(Clone, Copy)]
struct Align {
    dx: f32,
    dy: f32,
    bias: Color,
    mae: f32,
}
// A single translation fails when the background moves at several depths.
// Estimate a regularized displacement and colour residual on the visible
// perimeter of the holes. Do not use the word itself to align its clean plate.
const CELL: usize = 18;
#[derive(Clone, Copy, Default)]
struct Node {
    dx: f32,
    dy: f32,
    delta: Color,
    weight: f32,
}
struct Warp {
    grid: Vec<Node>,
    cols: usize,
}
impl Warp {
    fn sample(&self, x: usize, y: usize) -> Node {
        let i = x / CELL + y / CELL * self.cols;
        let (u, v) = (
            (x % CELL) as f32 / CELL as f32,
            (y % CELL) as f32 / CELL as f32,
        );
        let mut r = Node::default();
        for (j, w) in [
            (i, (1. - u) * (1. - v)),
            (i + 1, u * (1. - v)),
            (i + self.cols, (1. - u) * v),
            (i + self.cols + 1, u * v),
        ] {
            let n = self.grid[j];
            let w = w * (0.13 + n.weight);
            r.dx += w * n.dx;
            r.dy += w * n.dy;
            r.delta = add(r.delta, scale(n.delta, w));
            r.weight += w;
        }
        r.dx /= r.weight;
        r.dy /= r.weight;
        r.delta = scale(r.delta, 1. / r.weight);
        r
    }
}
// A batch can share an erase solve across translations, but two versions
// can disagree about the source strokes, including a corrected legacy fit.
#[derive(PartialEq)]
pub(crate) struct EraseInk {
    numerals: Option<(u64, String)>,
    colour: String,
    tolerance: f64,
    halo: f64,
    tail: Option<[f32; 3]>,
    opacity: f64,
    mark: bool,
    recover_face: bool,
    support: Option<Arc<Matte>>,
    reveal: Option<Arc<reveal::Exposure>>,
}

fn recover_face(c: &Clip) -> bool {
    c.finish
        .as_ref()
        .is_some_and(|f| f.samples > 0 && f.similarity < 0.72)
        && !c.original.is_empty()
}

impl EraseInk {
    pub fn at(c: &Clip, t: i64) -> Self {
        Self {
            numerals: crate::compose::digits::sheet(c).map(|line| (line.key(), c.text.clone())),
            colour: c.ink_color.clone(),
            tolerance: c.tolerance,
            halo: c.halo,
            tail: c.ink_tail,
            opacity: c.val("opacity", t) * c.fade(t),
            mark: c.slot.as_ref().is_some_and(|s| s.role == "mark"),
            recover_face: recover_face(c),
            support: c.ink_support.clone(),
            reveal: reveal::at(c, t).cloned(),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Control {
    Clear,
    Highlight,
    Excluded,
}

struct Hole {
    x: u32,
    y: u32,
    w: usize,
    h: usize,
    weight: Vec<f32>,
    data: Vec<Color>,
    pixels: Vec<usize>,
    ink: Color,
    threshold: f32,
    context: Vec<Control>,
    guided: bool,
}
impl Hole {
    fn new(im: &RgbaImage, g: Axes, c: &Clip, t: i64, zoom: f64) -> Option<Self> {
        let [x, y, w, h] = g.bounds(im.width(), im.height(), 24.);
        let n = w as usize * h as usize;
        if n > 4_500_000 {
            return None;
        }
        let mut d = vec![999f32; n];
        let mut data = Vec::with_capacity(n);
        let mut inside = Vec::new();
        let ink = rgb(&c.ink_color).map(f32::from);
        let threshold = (c.tolerance * c.tolerance) as f32;
        let chroma = |v: Color| sub(v, [lum(v); 3]);
        let rich = norm(chroma(ink)) > 820. && c.tolerance > 98. && c.ink_tail.is_some();
        let template = crate::template::ink_at(c, t);
        let numerals = crate::compose::digits::Stencil::new(c, g.x, g.y);
        let solid = template.is_some_and(|s| s.solid());
        let strokes = c
            .ink_support
            .as_deref()
            .map(|m| foreground::Seeds::new(m, g));
        let mut count = 0;
        // For a solid, axis-aligned stamp the membership test separates
        // into one interval per axis. Keep the original half-open UV test
        // at subpixel edges. No colour-dependent seeds or shadow pass here.
        if solid && g.s == 0. && c.ink_tail.is_none() {
            let covered = |k: u32, center: f64, radius: f64| {
                let d = (k as f64 + 0.5 - center) * g.c;
                d.abs() <= radius && (0.0..1.0).contains(&(0.5 + d / (2. * radius)))
            };
            let mut columns = (x..x + w).filter(|&i| covered(i, g.x, g.a));
            let first = columns.next()?;
            let last = columns.next_back().unwrap_or(first);
            let span = (first - x) as usize..(last - x + 1) as usize;
            for j in y..y + h {
                let start = data.len();
                if covered(j, g.y, g.b) {
                    d[start + span.start..start + span.end].fill(0.);
                    count += span.len();
                }
                let pos = (j as usize * im.width() as usize + x as usize) * 4;
                data.extend(
                    im.as_raw()[pos..pos + w as usize * 4]
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|q| [q[0] as f32, q[1] as f32, q[2] as f32]),
                );
            }
        } else {
            inside.reserve_exact(n);
            for j in y..y + h {
                for i in x..x + w {
                    let p = color(&im[(i, j)]);
                    let in_box = g.contains(i as f64 + 0.5, j as f64 + 0.5);
                    let covered = || {
                        template.map_or_else(
                            || {
                                norm(sub(p, ink)) <= threshold
                                    && (!rich || norm(chroma(sub(p, ink))) < 48. * 48.)
                                    && strokes.as_ref().is_none_or(|mask| {
                                        let (dx, dy) = (i as f64 + 0.5 - g.x, j as f64 + 0.5 - g.y);
                                        mask.has(
                                            0.5 + (dx * g.c + dy * g.s) / (2. * g.a),
                                            0.5 + (dy * g.c - dx * g.s) / (2. * g.b),
                                        )
                                    })
                            },
                            |mask| {
                                let (dx, dy) = (i as f64 + 0.5 - g.x, j as f64 + 0.5 - g.y);
                                mask.has(
                                    0.5 + (dx * g.c + dy * g.s) / (2. * g.a),
                                    0.5 + (dy * g.c - dx * g.s) / (2. * g.b),
                                )
                            },
                        )
                    };
                    if in_box && numerals.as_ref().map_or_else(covered, |s| s.at(i, j) >= 64) {
                        d[data.len()] = 0.;
                        count += 1;
                    }
                    inside.push(in_box);
                    data.push(p)
                }
            }
        }
        let (w, h) = (w as usize, h as usize);
        if count == 0 || !solid && count as f64 > g.a * g.b * 4. * 0.84 {
            return None;
        }
        // Older low-confidence fits can store the shadow as the only ink.
        // Extend erase seeds to its verified face, leaving authored type alone.
        if numerals.is_none()
            && recover_face(c)
            && c.ink_tail == Some([0.; 3])
            && c.halo > 0.
            && lum(ink) < 130.
        {
            let mut bg = [0.; 3];
            let mut n_bg = 0;
            for (i, &col) in data.iter().enumerate().step_by(5) {
                if !inside[i] {
                    bg = add(bg, col);
                    n_bg += 1
                }
            }
            if n_bg > 0
                && let Some(face) = crate::typography::projected_face(
                    &data,
                    w,
                    h,
                    scale(bg, 1. / n_bg as f32),
                    ink,
                    |i| inside[i],
                )
            {
                for (i, &col) in data.iter().enumerate() {
                    if inside[i] && norm(sub(col, face)) < 48. * 48. {
                        d[i] = 0.
                    }
                }
            }
        }
        // Two chamfer passes give a circular support for the stroke, its
        // outline and the compression fringe without touching letter gaps.
        for i in 0..n {
            if d[i] == 0. {
                continue;
            }
            if i >= w {
                d[i] = d[i].min(d[i - w] + 1.);
                if i % w != 0 {
                    d[i] = d[i].min(d[i - w - 1] + 1.414)
                }
                if i % w < w - 1 {
                    d[i] = d[i].min(d[i - w + 1] + 1.414)
                }
            }
            if i % w != 0 {
                d[i] = d[i].min(d[i - 1] + 1.)
            }
        }
        for i in (0..n).rev() {
            if d[i] == 0. {
                continue;
            }
            if i + w < n {
                d[i] = d[i].min(d[i + w] + 1.);
                if i % w != 0 {
                    d[i] = d[i].min(d[i + w - 1] + 1.414)
                }
                if i % w < w - 1 {
                    d[i] = d[i].min(d[i + w + 1] + 1.414)
                }
            }
            if i % w < w - 1 {
                d[i] = d[i].min(d[i + 1] + 1.)
            }
        }
        let mut pixels = Vec::with_capacity(if solid { n } else { count });
        let extent = (c.halo * zoom).min(if numerals.is_some() { 1.35 } else { 36. }) as f32;
        let guided = c.ink_support.is_some() && c.ink_tail.is_some() && c.slot.is_none();
        if let Some([sx, sy, sigma]) = c.ink_tail
            && extent > 0.
            && (sx != 0. || sy != 0.)
        {
            let dx = (zoom * (sx as f64 * g.c - sy as f64 * g.s)).clamp(-128., 128.) as i32;
            let dy = (zoom * (sx as f64 * g.s + sy as f64 * g.c)).clamp(-128., 128.) as i32;
            // A measured edge already includes the first pixel of falloff.
            // Do not expand the offset shadow by the same fringe twice.
            let extra = if guided {
                (sigma * 2.30 - 1.) * zoom as f32
            } else {
                sigma * zoom as f32 * 2.30
            }
            .clamp(0., 36.);
            let seed = d.clone();
            for i in 0..n {
                if !inside[i] {
                    continue;
                }
                let x = (i % w) as i32 - dx;
                let y = (i / w) as i32 - dy;
                if x >= 0 && y >= 0 && x < w as i32 && y < h as i32 {
                    d[i] = d[i].min(seed[y as usize * w + x as usize] - extra);
                }
            }
        }
        for (i, v) in d.iter_mut().enumerate() {
            *v = if solid || inside[i] {
                if c.ink_tail.is_some() && extent > 2. {
                    let (edge, width) = if guided { (0.90, 1.27) } else { (1.5, 2.65) };
                    let fade = ((extent + edge - *v) / width).clamp(0., 1.);
                    fade * fade * (3. - 2. * fade)
                } else {
                    (extent + 1. - *v).clamp(0., 1.)
                }
            } else {
                0.
            };
            if *v > 0. {
                pixels.push(i)
            }
        }
        // Nearby simultaneous subtitles often disappear together. Remove
        // conflicting rows from the *motion support*, never from the render.
        // Otherwise a second caption can dominate the registration of this one.
        let context = if c.ink_tail.is_some() {
            let mut outside = vec![999i32; n];
            for i in 0..n {
                if !inside[i] && norm(sub(data[i], ink)) < if rich { 44. * 44. } else { threshold }
                {
                    outside[i] = 0;
                }
                if i >= w {
                    outside[i] = outside[i].min(outside[i - w] + 1);
                }
                if i % w > 0 {
                    outside[i] = outside[i].min(outside[i - 1] + 1);
                }
            }
            for i in (0..n).rev() {
                if i + w < n {
                    outside[i] = outside[i].min(outside[i + w] + 1);
                }
                if i % w + 1 < w {
                    outside[i] = outside[i].min(outside[i + 1] + 1);
                }
            }
            outside
                .into_iter()
                .enumerate()
                .map(|(i, x)| {
                    if x > 13 {
                        Control::Clear
                    } else if guided && inside[i] && norm(sub(data[i], ink)) <= 16_000. {
                        // A bright detail inside the window can inform the seam
                        // without pulling the motion towards a nearby caption.
                        Control::Highlight
                    } else {
                        Control::Excluded
                    }
                })
                .collect()
        } else {
            Vec::new()
        };
        Some(Self {
            guided,
            context,
            x,
            y,
            w,
            h,
            data,
            weight: d,
            pixels,
            ink,
            threshold,
        })
    }
    fn protect(&mut self, pixels: &[(u32, u32, f32)]) {
        if !self.guided {
            return;
        }
        for &(x, y, _) in pixels {
            let u = x.wrapping_sub(self.x) as usize;
            let v = y.wrapping_sub(self.y) as usize;
            if u < self.w && v < self.h {
                self.context[v * self.w + u] = Control::Excluded;
            }
        }
    }
    fn xy(&self, i: usize) -> (u32, u32) {
        (self.x + (i % self.w) as u32, self.y + (i / self.w) as u32)
    }
    // A dense SDR fill is independent once reconstruction has finished.
    // Write rows directly. Sparse strokes, saved dabs and wide colour
    // still use their existing per-sample compositor.
    fn paint_rows(&self, im: &mut RgbaImage, fill: &[Color], opacity: f32) {
        use image::Pixel;
        use rayon::prelude::*;
        let pitch = im.width() as usize * 4;
        let left = self.x as usize * 4;
        let first = self.y as usize * pitch;
        im.as_mut()[first..first + self.h * pitch]
            .par_chunks_exact_mut(pitch)
            .zip(self.weight.par_chunks_exact(self.w))
            .zip(fill.par_chunks_exact(self.w))
            .with_min_len(8)
            .for_each(|((line, weight), colors)| {
                let dst = line[left..left + self.w * 4].as_chunks_mut::<4>().0;
                for ((pixel, &k), &v) in dst.iter_mut().zip(weight).zip(colors) {
                    if k > 0. {
                        blend(Rgba::from_slice_mut(pixel), v, k * opacity);
                    }
                }
            });
    }
    /// Very smooth backgrounds carry little texture to borrow. Predict a
    /// continuous colour plane only when unmasked observations independently
    /// validate the model. Trim isolated ringing in the second fit.
    fn plane(&self) -> Option<Vec<Color>> {
        let mut coeff = [[0f32; 3]; 3];
        let eval = |k: &[Color; 3], i: usize| {
            add(
                k[0],
                add(
                    scale(k[1], (i % self.w) as f32),
                    scale(k[2], (i / self.w) as f32),
                ),
            )
        };
        let step = (self.data.len() / 7500).max(1);
        for pass in 0..2 {
            let (mut n, mut sx, mut sy, mut sxx, mut syy, mut sxy) = (0f64, 0., 0., 0., 0., 0.);
            let mut rgb = [[0f64; 3]; 3];
            for i in (0..self.data.len()).step_by(step) {
                if self.weight[i] > 0.
                    || (pass > 0 && norm(sub(self.data[i], eval(&coeff, i))) > 72.)
                {
                    continue;
                }
                let (x, y) = ((i % self.w) as f64, (i / self.w) as f64);
                n += 1.;
                sx += x;
                sy += y;
                sxx += x * x;
                syy += y * y;
                sxy += x * y;
                for (j, &v) in self.data[i].iter().enumerate() {
                    rgb[0][j] += v as f64;
                    rgb[1][j] += v as f64 * x;
                    rgb[2][j] += v as f64 * y;
                }
            }
            if n < 48. {
                return None;
            }
            sxx -= sx * sx / n;
            syy -= sy * sy / n;
            sxy -= sx * sy / n;
            let det = sxx * syy - sxy * sxy;
            if det < 1. {
                return None;
            }
            for j in 0..3 {
                let x = rgb[1][j] - sx * rgb[0][j] / n;
                let y = rgb[2][j] - sy * rgb[0][j] / n;
                let a = (x * syy - y * sxy) / det;
                let b = (y * sxx - x * sxy) / det;
                coeff[0][j] = ((rgb[0][j] - a * sx - b * sy) / n) as f32;
                coeff[1][j] = a as f32;
                coeff[2][j] = b as f32;
            }
            let mut count = 0;
            let mut bad = 0;
            let mut sum = 0.;
            for i in (step / 2..self.data.len()).step_by(step) {
                if self.weight[i] > 0. {
                    continue;
                }
                let e = norm(sub(self.data[i], eval(&coeff, i)));
                count += 1;
                sum += e.min(150.);
                if e > 52. {
                    bad += 1
                }
            }
            if count < 30 || bad * 24 > count || sum > count as f32 * 12. {
                return None;
            }
        }
        let mut buf = self.data.clone();
        for &i in &self.pixels {
            buf[i] = eval(&coeff, i)
        }
        Some(buf)
    }
    // Normalised pull-push initialisation with a Dirichlet constraint
    // at every scale. Unlike long crossing rays, a single dark pixel at
    // the mask boundary cannot fan out across the interior of a title.
    fn harmonic(&self, solid: bool) -> Vec<Color> {
        fn extend(mut p: Vec<Color>, known: &[bool], w: usize, h: usize) -> Vec<Color> {
            if w.min(h) < 3 || known.iter().all(|a| *a) {
                let (mut val, mut n) = ([0.; 3], 0f32);
                for (i, &ok) in known.iter().enumerate() {
                    if ok {
                        val = add(val, p[i]);
                        n += 1.
                    }
                }
                for (i, &ok) in known.iter().enumerate() {
                    if !ok {
                        p[i] = scale(val, 1. / n.max(1f32))
                    }
                }
                return p;
            }
            let (u, v) = (w.div_ceil(2), h.div_ceil(2));
            let mut b = vec![[0.; 3]; u * v];
            let mut support = vec![0u8; u * v];
            for (y, row) in known.chunks_exact(w).enumerate() {
                for (x, &ok) in row.iter().enumerate() {
                    if ok {
                        let j = y / 2 * u + x / 2;
                        b[j] = add(b[j], p[y * w + x]);
                        support[j] += 1;
                    }
                }
            }
            for i in 0..b.len() {
                b[i] = scale(b[i], 1. / support[i].max(1) as f32);
            }
            let q = extend(b, &support.iter().map(|&c| c > 0).collect::<Vec<_>>(), u, v);
            // Consecutive unknowns share all row boundaries. Preserve the
            // Gauss-Seidel scan order, including the freshly updated left
            // neighbour; parallelising these iterations would change pixels.
            let mut runs = Vec::new();
            for (y, row) in known.chunks_exact(w).enumerate() {
                let mut x = 0;
                while x < w {
                    if row[x] {
                        x += 1;
                        continue;
                    }
                    let start = x;
                    while x < w && !row[x] {
                        p[y * w + x] = q[y / 2 * u + x / 2];
                        x += 1;
                    }
                    runs.push((y, start, x));
                }
            }
            for _ in 0..5 {
                for &(y, start, end) in &runs {
                    let row = y * w;
                    let top = y.saturating_sub(1) * w;
                    let bottom = (y + 1).min(h - 1) * w;
                    let mut left = p[row + start.saturating_sub(1)];
                    for x in start..end {
                        let right = p[row + (x + 1).min(w - 1)];
                        left = scale(add(add(left, right), add(p[top + x], p[bottom + x])), 0.25);
                        p[row + x] = left;
                    }
                }
            }
            p
        }
        let mut pixels = self.data.clone();
        let mut known = self.weight.iter().map(|&v| v == 0.).collect::<Vec<_>>();
        let trails = if solid {
            contour::bridge(self, &mut pixels, &mut known)
        } else {
            vec![]
        };
        let mut filled = extend(pixels, &known, self.w, self.h);
        contour::taper(self, &mut filled, &known, trails);
        filled
    }
    /// Opposing contour samples. Pairs that continue an edge or gradient
    /// across a stroke earn more weight than dissimilar sides.
    fn spatial(&self, inferred: bool, solid: bool) -> Vec<Color> {
        if let Some(mut flat) = self.plane() {
            if solid {
                let mut known = self.weight.iter().map(|&v| v == 0.).collect::<Vec<_>>();
                let trails = contour::bridge(self, &mut flat, &mut known);
                contour::taper(self, &mut flat, &known, trails);
            }
            return flat;
        }
        if inferred || solid {
            return self.harmonic(solid);
        }
        let mut buf = self.data.clone();
        let w = self.w as i32;
        let h = self.h as i32;
        for &i in &self.pixels {
            let (x, y) = (i as i32 % w, i as i32 / w);
            let ray = |dx: i32, dy: i32| -> Option<(Color, f32)> {
                let mut j = i as i32;
                for d in 1..=64 {
                    let (a, b) = (x + dx * d, y + dy * d);
                    if a < 0 || b < 0 || a >= w || b >= h {
                        return None;
                    }
                    j += dx + w * dy;
                    if self.weight[j as usize] == 0. {
                        return Some((
                            self.data[j as usize],
                            (d as f32) * ((dx * dx + dy * dy) as f32).sqrt(),
                        ));
                    }
                }
                None
            };
            let (mut sum, mut total) = ([0.; 3], 0.);
            for (dx, dy) in [
                (1, 0),
                (0, 1),
                (1, 1),
                (-1, 1),
                (2, 1),
                (1, 2),
                (-2, 1),
                (-1, 2),
            ] {
                let (v, wt) = match (ray(dx, dy), ray(-dx, -dy)) {
                    (Some((a, r)), Some((b, s))) => {
                        let w = 1. / ((24. + norm(sub(a, b)).sqrt()) * (r + s) * (r.min(s) + 1.));
                        (scale(add(scale(a, s), scale(b, r)), 1. / (r + s)), w)
                    }
                    (Some((a, d)), None) | (None, Some((a, d))) => (a, 1. / (180. * d * d)),
                    _ => continue,
                };
                sum = add(sum, scale(v, wt));
                total += wt
            }
            if total > 0. {
                buf[i] = scale(sum, 1. / total)
            }
        }
        // Damp isolated direction changes without blurring intact pixels.
        for _ in 0..3 {
            for &i in &self.pixels {
                if i < self.w
                    || i + self.w >= buf.len()
                    || i % self.w == 0
                    || i % self.w == self.w - 1
                {
                    continue;
                }
                let cross = add(
                    add(buf[i - 1], buf[i + 1]),
                    add(buf[i - self.w], buf[i + self.w]),
                );
                buf[i] = add(scale(buf[i], 0.36), scale(cross, 0.16));
            }
        }
        buf
    }
    fn refine(&self, plate: &RgbaImage, global: &Align) -> Option<Warp> {
        use rayon::prelude::*;
        let (width, height) = (plate.width() as i32, plate.height() as i32);
        let (cols, rows) = (self.w / CELL + 2, self.h / CELL + 2);
        let usable = |i: usize| {
            self.weight[i] <= 0.001
                && (self.context.is_empty() || self.context[i] == Control::Clear)
        };
        if cols * rows > 1100 {
            return None;
        }
        let solve = |idx: usize| {
            let (x, y) = ((idx % cols) * CELL, (idx / cols) * CELL);
            let mut samples = Vec::with_capacity(280);
            let mut min = 255f32;
            let mut max = 0f32;
            for b in (y.saturating_sub(40)..self.h.min(y + 41)).step_by(4) {
                for a in (x.saturating_sub(28)..self.w.min(x + 29)).step_by(3) {
                    let i = a + b * self.w;
                    if !usable(i) {
                        continue;
                    }
                    let d = (x.abs_diff(a).pow(2) + y.abs_diff(b).pow(2)) as f32;
                    let val = lum(self.data[i]);
                    min = min.min(val);
                    max = max.max(val);
                    let (u, v) = self.xy(i);
                    samples.push((u as i32, v as i32, val, self.data[i], 1. / (1. + d / 455.)));
                }
            }
            if samples.len() < 10 {
                return Node::default();
            }
            let cost = |dx: i32, dy: i32| {
                let (mut s, mut z) = (0., 0.);
                for &(u, v, y, _, k) in &samples {
                    let (a, b) = (u + dx, v + dy);
                    if a < 0 || b < 0 || a >= width || b >= height {
                        continue;
                    }
                    let e = (lum(color(&plate[(a as u32, b as u32)])) + lum(global.bias) - y).abs();
                    s += k * e.min(32.);
                    z += k
                }
                if z < 4. {
                    return 1e6;
                }
                let d = (global.dx - dx as f32).powi(2) + (global.dy - dy as f32).powi(2);
                s / z + 0.019 * d.min(121.)
            };
            let (mut a, mut b) = (global.dx.round() as i32, global.dy.round() as i32);
            let mut best = cost(a, b);
            if best > 1.75 && max - min > 8. {
                for step in [4, 2, 1] {
                    let (u, v) = (a, b);
                    for j in -2..=2 {
                        for i in -2..=2 {
                            let z = cost(u + step * i, v + step * j);
                            if z < best {
                                a = u + step * i;
                                b = v + step * j;
                                best = z
                            }
                        }
                    }
                }
            }
            let diff =
                |l: f32, r: f32| ((l - r) * 0.5 / (l + r - 2. * best).max(0.1)).clamp(-0.5, 0.5);
            let u = a as f32 + diff(cost(a - 1, b), cost(a + 1, b));
            let v = b as f32 + diff(cost(a, b - 1), cost(a, b + 1));
            let mut delta = [0.; 3];
            let mut weight = 0.;
            for &(x, y, _, p, k) in &samples {
                let e = sub(p, add(read(plate, x as f32 + u, y as f32 + v), global.bias));
                let t = k / (1. + norm(e) / 425.);
                delta = add(delta, scale(e, t));
                weight += t
            }
            let rel = 1. / (1. + (best / (8. + 0.054 * (max - min))).powi(3));
            let mix = rel.sqrt() * ((max - min - 4.) / 24.).clamp(0., 1.);
            Node {
                dx: (u - global.dx) * mix,
                dy: (v - global.dy) * mix,
                delta: scale(delta, rel / weight.max(0.1)),
                weight: rel,
            }
        };
        let mut grid: Vec<Node> = (0..cols * rows).into_par_iter().map(solve).collect();
        // Diffuse displacement through occluded cells rather than falling
        // back to the global estimate exactly where there is no texture.
        for _ in 0..3 {
            let old = grid.clone();
            for i in 0..grid.len() {
                let x = i % cols;
                let y = i / cols;
                let mut sum = Node::default();
                for j in [
                    i - x.min(1),
                    i + (cols - x - 1).min(1),
                    i - cols * y.min(1),
                    i + cols * (rows - y - 1).min(1),
                ] {
                    let n = old[j];
                    let k = n.weight;
                    sum.dx += k * n.dx;
                    sum.dy += k * n.dy;
                    sum.delta = add(sum.delta, scale(n.delta, k));
                    sum.weight += k;
                }
                if sum.weight > 0.15 {
                    let z = &mut grid[i];
                    let k = 0.84 * (1. - z.weight).powi(2) + 0.05;
                    z.dx += (sum.dx / sum.weight - z.dx) * k;
                    z.dy += (sum.dy / sum.weight - z.dy) * k;
                    z.delta = add(scale(z.delta, 1. - k), scale(sum.delta, k / sum.weight));
                    z.weight = z.weight.max(sum.weight * 0.175);
                }
            }
        }
        let mut score = 0.;
        for &i in self.pixels.iter().step_by(5) {
            let x = (i % self.w + CELL / 2) / CELL;
            let y = (i / self.w + CELL / 2) / CELL;
            score += grid[x + y * cols].weight
        }
        if score < (self.pixels.len().div_ceil(5) as f32) * 0.33 {
            return None;
        }
        Some(Warp { grid, cols })
    }
    fn align(&self, plate: &RgbaImage, local: bool) -> Result<Align, &'static str> {
        let mut pts = vec![];
        let stride = ((self.data.len() as f32 / 1500.).sqrt().ceil() as usize).max(1);
        let mut mean = 0.;
        let mut sq = 0.;
        for j in (0..self.h).step_by(stride) {
            for k in (0..self.w).step_by(stride) {
                let i = j * self.w + k;
                if self.weight[i] > 0.
                    || !self.context.is_empty() && self.context[i] != Control::Clear
                {
                    continue;
                }
                let (x, y) = self.xy(i);
                let v = lum(self.data[i]);
                mean += v;
                sq += v * v;
                pts.push((x as i32, y as i32, v, self.data[i]));
            }
        }
        let n = pts.len() as f32;
        if n < 56. || sq / n - (mean / n).powi(2) < 18. {
            return Err("纹理不足");
        }
        let (w, h) = (plate.width() as i32, plate.height() as i32);
        // In a low-contrast patch one adjacent, unrelated printed edge
        // can easily dominate squared error. Winsorise only the motion
        // objective at the local contrast. Still test true residuals for
        // acceptance and local warping below.
        let texture = (sq / n - (mean / n).powi(2)).max(0.);
        let cap = if self.context.is_empty() {
            50.
        } else {
            (texture.sqrt() * 0.94).clamp(10., 50.)
        };
        // Bounded robust search around the projected frame location.
        let cost = |x: i32, y: i32, step: usize| {
            let mut sum = 0.;
            let mut ss = 0.;
            let mut count = 0.;
            for &(a, b, l, _) in pts.iter().step_by(step) {
                let (i, j) = (x + a, y + b);
                if i >= 0 && i < w && j >= 0 && j < h {
                    let e = (lum(color(&plate[(i as u32, j as u32)])) - l).clamp(-cap, cap);
                    sum += e;
                    ss += e * e;
                    count += 1.;
                }
            }
            if count * (step as f32) < n * 0.8 {
                return 1e6;
            }
            ss / count - 0.78 * (sum / count).powi(2)
        };
        let mut x = 0;
        let mut y = 0;
        // Fine lines can decorrelate within two pixels. Score every
        // integer translation sparsely, then rescore the strongest peaks.
        let mut shortlist = [(f32::MAX, 0, 0); 8];
        let skip = (pts.len() / 105).max(1);
        let r = if cost(0, 0, 1) < 8. { 4 } else { 48 };
        for j in -r..=r {
            for i in -r..=r {
                let val = cost(i, j, skip);
                if val < shortlist[7].0 {
                    let at = shortlist.partition_point(|r| r.0 < val);
                    shortlist.copy_within(at..7, at + 1);
                    shortlist[at] = (val, i, j);
                }
            }
        }
        let mut best = cost(0, 0, 1);
        for (_, u, v) in shortlist {
            for j in v - 1..=v + 1 {
                for i in u - 1..=u + 1 {
                    let val = cost(i, j, 1);
                    if val < best {
                        best = val;
                        x = i;
                        y = j;
                    }
                }
            }
        }
        if self.pixels.iter().any(|&i| {
            let (u, v) = self.xy(i);
            !(1..w - 1).contains(&(u as i32 + x)) || !(1..h - 1).contains(&(v as i32 + y))
        }) {
            return Err("背景超出画面");
        }
        let base = cost(x, y, 1);
        let refine = |u: f32, v: f32| {
            if base < 14. {
                0.
            } else {
                ((u - v) * 0.5 / (u + v - 2. * base).max(0.01)).clamp(-0.5, 0.5)
            }
        };
        let dx = x as f32 + refine(cost(x - 1, y, 1), cost(x + 1, y, 1));
        let dy = y as f32 + refine(cost(x, y - 1, 1), cost(x, y + 1, 1));
        let mut err = vec![];
        let mut bias = [0.; 3];
        for &(u, v, _, p) in &pts {
            let (i, j) = (u as f32 + dx, v as f32 + dy);
            if i < 0. || i >= w as f32 || j < 0. || j >= h as f32 {
                continue;
            }
            let e = sub(p, read(plate, i, j));
            bias = add(bias, e);
            err.push(e)
        }
        if (err.len() as f32) < n * 0.8 {
            return Err("背景可见范围不足");
        }
        let mut bias = scale(bias, 1. / err.len() as f32);
        // Adjacent animated overlays and passing highlights bias mean
        // exposure even after geometric registration. Estimate the colour
        // of the common support, then validate against *all* residuals.
        if !self.context.is_empty() {
            for _ in 0..2 {
                let (mut sum, mut weight) = ([0.; 3], 0.);
                for &d in &err {
                    let s = 1. / (1. + norm(sub(d, bias)) / 300.);
                    sum = add(sum, scale(d, s));
                    weight += s;
                }
                if weight > err.len() as f32 * 0.42 {
                    bias = scale(sum, 1. / weight)
                } else {
                    break;
                }
            }
        }
        if bias.iter().any(|v| v.abs() > 19.) {
            return Err("背景色差过大");
        }
        let mut bad = 0;
        let mae = err
            .iter()
            .map(|&v| {
                let d = sub(v, bias);
                let e = (d[0].abs() + d[1].abs() + d[2].abs()) / 3.;
                if e > 20. {
                    bad += 1
                }
                e
            })
            .sum::<f32>()
            / err.len() as f32;
        let inferred = !self.context.is_empty();
        // Moderate texture with a strong reduction in alignment error can
        // still support a local warp. Keep discovery's stricter admission.
        let coherent =
            texture > 1150. && base < texture * 0.36 && mae < 27. && bad * 10 < err.len() * 6
                || local
                    && texture > 350.
                    && base < texture * 0.34
                    && mae < 19.
                    && bad * 20 < err.len() * 7;
        if std::env::var_os("FRAMEWEFT_PROFILE").is_some() {
            eprintln!(
                "repair n={n} xy={x},{y} mae={mae:.2} mse={base:.1} variance={texture:.1} outliers={bad} ink={}",
                self.pixels.len()
            );
        }
        if if inferred {
            !coherent
                && (mae > 9.
                    || bad * 4 > err.len()
                    || base > 320.
                    || mae > 2.8 && base > texture * 0.88)
        } else {
            mae > 6.5 || bad * 14 > err.len() || base > 140.
        } {
            return Err("背景不匹配");
        }
        // A white flower or a light wall is not necessarily a second
        // copy of the print. Count strict colour hits on the stroke itself
        // and compare their concentration with the unprinted surround.
        let key = if inferred {
            self.threshold.min(38. * 38.)
        } else {
            self.threshold
        };
        let mut matches = 0;
        let mut core = 0;
        let mut in_core = 0;
        for &i in &self.pixels {
            let ink = norm(sub(self.data[i], self.ink)) < key;
            if ink {
                core += 1
            }
            let (u, v) = self.xy(i);
            if norm(sub(
                add(read(plate, u as f32 + dx, v as f32 + dy), bias),
                self.ink,
            )) < key
            {
                if ink {
                    in_core += 1
                }
                matches += 1
            }
        }
        if if inferred {
            matches * 12 > self.pixels.len()
                && in_core * 4 > core
                && in_core * self.pixels.len() * 3 > matches * core * 4
                || matches * 2 > self.pixels.len()
        } else {
            matches * 25 > self.pixels.len()
        } {
            return Err("背景里仍有相似字迹");
        }
        Ok(Align { dx, dy, bias, mae })
    }
}
pub fn plate_score(
    img: &RgbaImage,
    c: &Clip,
    t: i64,
    plate: &RgbaImage,
    dims: (u32, u32),
    origin: [u32; 2],
) -> Option<(f32, bool)> {
    let pose = c.word_pose(t);
    let mut geom = pose.axes(dims.0, dims.1);
    geom.x -= origin[0] as f64;
    geom.y -= origin[1] as f64;
    let hole = Hole::new(img, geom, c, t, pose.zoom)?;
    let hit = hole.align(plate, false).ok()?;
    let score = hit.mae + hit.dx.hypot(hit.dy) * 0.025;
    let good = score < 4.25
        || !hole.context.is_empty() && hit.mae < 11. && hole.refine(plate, &hit).is_some();
    Some((score, good))
}
use crate::linear::{Film, Native, local};
/// Keep the clean reference off the playing cursor. Reusing it across
/// corrections must not require a second decode at monitor precision.
#[derive(Default)]
pub(crate) struct Reference {
    pub(crate) source: crate::linear::Sources,
    last: [Option<(std::sync::Weak<Native>, RgbaImage)>; 2],
}
impl Reference {
    pub(crate) fn restore(
        &mut self,
        p: &Project,
        parent: &Clip,
        c: &Clip,
        t: i64,
        im: &mut RgbaImage,
        dst: &mut Film,
        protected: &[(u32, u32, f32)],
        save: Option<&mut Samples>,
    ) -> Result<bool> {
        let plan = if c.repair == "detail" {
            Plan::new(parent, c, t)
        } else {
            Plan::default()
        };
        let mut fetch = |f: Option<i64>| f.map(|f| self.source.reference(p, parent, f)).transpose();
        let native = [fetch(plan.frames[0])?, fetch(plan.frames[1])?];
        for (slot, frame) in self.last.iter_mut().zip(&native) {
            let Some(frame) = frame else {
                continue;
            };
            let weak = Arc::downgrade(frame);
            if slot.as_ref().is_none_or(|(old, _)| !old.ptr_eq(&weak)) {
                *slot = Some((weak, crate::linear::proxy(frame.rgb())));
            }
        }
        let plate = Inputs {
            protected,
            plan,
            images: std::array::from_fn(|i| {
                native[i]
                    .as_ref()
                    .and(self.last[i].as_ref())
                    .map(|(_, v)| v)
            }),
        };
        let fine = Fine {
            plates: native
                .each_ref()
                .map(|o| o.as_ref().map(|a| dst.space.frame(a))),
            dst,
        };
        Ok(apply_inner(im, c, t, plate, false, Some(fine), save)["method"] != "skip")
    }
}
struct Fine<'a> {
    dst: &'a mut Film,
    plates: [Option<local::Frame<'a>>; 2],
}
pub fn apply(im: &mut RgbaImage, c: &Clip, t: i64, plate: Option<&RgbaImage>, mask: bool) -> Value {
    let guard = foreground::detect(im, c, t);
    let inputs = Inputs {
        protected: &guard.pixels,
        images: [plate, None],
        plan: Plan::default(),
    };
    apply_inner(im, c, t, inputs, mask, None, None)
}
pub(crate) fn spatial(im: &mut RgbaImage, c: &Clip, t: i64, film: Option<&mut Film>) {
    apply_inner(
        im,
        c,
        t,
        Inputs::default(),
        false,
        film.map(|dst| Fine {
            dst,
            plates: [None; 2],
        }),
        None,
    );
}
pub(crate) fn remember(
    im: &mut RgbaImage,
    c: &Clip,
    t: i64,
    plates: &plates::Images,
    protected: &[(u32, u32, f32)],
    save: Option<&mut Samples>,
) -> bool {
    apply_inner(im, c, t, plates.inputs(protected), false, None, save)["method"] != "skip"
}

/// The expensive solve is independent of which original letters the
/// current translation retains. Preserve unrounded colours and weights,
/// then apply each version's own kerning and coverage after registration.
#[derive(Default)]
pub(crate) struct Samples(Vec<Dab>);
struct Dab {
    x: u32,
    y: u32,
    value: Color,
    weight: f32,
}
impl Samples {
    pub(crate) fn bytes(&self) -> usize {
        self.0.capacity() * std::mem::size_of::<Dab>()
    }
    pub(crate) fn paint(&self, c: &Clip, t: i64, im: &mut RgbaImage, mut wide: Option<&mut Film>) {
        clipped(im, c, t, wide.is_some(), |im, gate| {
            for p in &self.0 {
                p.paint(im, wide.as_deref_mut(), gate)
            }
            Value::Null
        });
    }
}
type Gate<'a> = Option<&'a dyn Fn(u32, u32) -> f32>;
impl Dab {
    #[inline]
    fn paint(&self, im: &mut RgbaImage, wide: Option<&mut Film>, gate: Gate) {
        let Self {
            x,
            y,
            value: v,
            weight: k,
        } = *self;
        let px = &mut im[(x, y)];
        if let Some(dst) = wide {
            let k = k * gate.map_or(1., |g| g(x, y));
            if k <= 0. {
                return;
            }
            dst.tint(x, y, px, dst.space.light(v), k)
        } else {
            blend(px, v, k)
        }
    }
}
fn apply_inner(
    im: &mut RgbaImage,
    c: &Clip,
    t: i64,
    plate: Inputs<'_>,
    mask: bool,
    fine: Option<Fine>,
    save: Option<&mut Samples>,
) -> Value {
    clipped(im, c, t, fine.is_some(), |im, gate| {
        repair(im, c, t, plate, mask, fine, gate, save)
    })
}

// Share the exact stroke boundary between analysis, preview and output.
fn ink_gate(im: &RgbaImage, c: &Clip, t: i64) -> Option<impl Fn(u32, u32) -> f32 + use<>> {
    let mut parts = crate::compose::band(c)?;
    let hit = c.word_pose(t);
    let g = hit.axes(im.width(), im.height());
    let [_, _, w, h] = g.bounds(im.width(), im.height(), 24.);
    // The inferred font may miss the exact kerning on the source.
    // Seek a nearby low-ink valley, never the far edge of another glyph.
    if c.repair == "detail" && hit.zoom > 0. && w > 3 && h > 2 {
        let tone = rgb(&c.ink_color).map(f32::from);
        let limit = (c.tolerance as f32).clamp(28., 118.);
        let rad = (c.size * hit.zoom * 0.112).round().clamp(1., 7.) as i32;
        for pair in parts.intervals() {
            let distance = (pair[1] - pair[0]) * hit.zoom as f32;
            for edge in pair {
                let u0 = *edge * hit.zoom as f32;
                if u0.abs() > g.a as f32 {
                    continue;
                }
                let loss = |k: i32| {
                    let mut count = 0f32;
                    let u = u0 + k as f32;
                    for j in -(g.b as i32)..=(g.b as i32) {
                        let x = g.x as f32 + u * g.c as f32 - j as f32 * g.s as f32;
                        let y = g.y as f32 + j as f32 * g.c as f32 + u * g.s as f32;
                        let score = norm(sub(read(im, x - 0.5, y - 0.5), tone)).sqrt();
                        count += (1. - score / limit).max(0.);
                    }
                    count + 0.16 * (k * k) as f32
                };
                let r = rad.min((distance * 0.25) as i32);
                let first = loss(0);
                if first < 1. {
                    continue;
                }
                let mut best = (first, 0);
                for s in -r..=r {
                    let v = loss(s);
                    if v < best.0 {
                        best = (v, s)
                    }
                }
                if first - best.0 > 0.9 {
                    *edge += best.1 as f32 / hit.zoom as f32
                }
            }
        }
    }
    Some(move |u: u32, v: u32| {
        let along = ((u as f64 + 0.5 - g.x) * g.c + (v as f64 + 0.5 - g.y) * g.s) as f32;
        parts.cover(along, hit.zoom as f32)
    })
}

fn clipped(
    im: &mut RgbaImage,
    c: &Clip,
    t: i64,
    wide: bool,
    paint: impl FnOnce(&mut RgbaImage, Gate) -> Value,
) -> Value {
    let Some(gate) = ink_gate(im, c, t) else {
        return paint(im, None);
    };
    if wide {
        return paint(im, Some(&gate));
    }
    let g = c.word_pose(t).axes(im.width(), im.height());
    let [x, y, w, h] = g.bounds(im.width(), im.height(), 24.);
    let raw = image::imageops::crop_imm(&*im, x, y, w, h).to_image();
    let mut report = paint(im, None);
    let mut count = 0;
    for (i, j, px) in raw.enumerate_pixels() {
        let (u, v) = (x + i, y + j);
        if im[(u, v)] == *px {
            continue;
        }
        let k = gate(u, v);
        if k == 0. {
            im[(u, v)] = *px;
        } else {
            count += 1;
            if k < 1. {
                blend(&mut im[(u, v)], color(px), 1. - k)
            }
        }
    }
    report["pixels"] = json!(count);
    if matches!(report["method"].as_str(), Some("detail" | "reveal")) {
        report["estimatedPixels"] = json!(count);
    }
    report
}
/// Rectify only the outline of the patch. Keep spatial gradients in
/// native code values; all soft coverage is combined in scene light.
fn region(f: &mut Film, im: &mut RgbaImage, c: &Clip, t: i64, g: Axes, gate: Gate, opacity: f32) {
    let (iw, ih) = im.dimensions();
    let [x, y, w, h] = crate::vision::pixels(im, c.region(t));
    let flat = g.s.abs() < 1e-7 && g.c > 0.;
    let (w, h) = if flat {
        (w, h)
    } else {
        (
            (2. * g.a).round().max(1.) as u32,
            (2. * g.b).round().max(1.) as u32,
        )
    };
    let xy = |i: f32, j: f32| {
        if flat {
            return (x as f32 + i, y as f32 + j);
        }
        let (u, v) = (
            i as f64 + 0.5 - w as f64 / 2.,
            j as f64 + 0.5 - h as f64 / 2.,
        );
        (
            (g.x + u * g.c - v * g.s - 0.5) as f32,
            (g.y + u * g.s + v * g.c - 0.5) as f32,
        )
    };
    if c.repair == "ink"
        && crate::render::heal(
            im,
            c,
            t,
            Some(f),
            gate,
            (!flat).then_some(g),
            opacity as f64,
        )
    {
        return;
    }
    let read = |i: f32, j: f32| {
        let (u, v) = xy(i, j);
        bilinear((iw, ih), u, v, |(x, y)| f.code(x, y))
    };
    let tone =
        crate::linear::Space::new(crate::grade::Input::Srgb).light(rgb(&c.fill).map(f32::from));
    let surface = matches!(
        c.repair.as_str(),
        "surface" | "vertical" | "horizontal" | "ink"
    );
    let edge = |i: f32, j: f32, dx: f32, dy: f32| {
        if !surface {
            return [0.; 3];
        }
        let mut sum = [0.; 3];
        for n in -6i32..=6 {
            let q = read(i + dx * n as f32, j + dy * n as f32);
            sum = add(sum, scale(q, (7 - n.abs()) as f32 / 49.))
        }
        sum
    };
    let (right, bottom) = (w as f32, h as f32);
    let top: Vec<_> = (0..w)
        .map(|i| (edge(i as f32, -1., 1., 0.), edge(i as f32, bottom, 1., 0.)))
        .collect();
    let sides: Vec<_> = (0..h)
        .map(|j| (edge(-1., j as f32, 0., 1.), edge(right, j as f32, 0., 1.)))
        .collect();
    let corners = [
        edge(-1., -1., 1., 0.),
        edge(right, -1., 1., 0.),
        edge(-1., bottom, 1., 0.),
        edge(right, bottom, 1., 0.),
    ];
    let blur = if c.repair == "blur" {
        let a = image::Rgba32FImage::from_fn(w, h, |i, j| {
            let (u, v) = xy(i as f32, j as f32);
            let p = local::sample((iw, ih), u, v, |x, y| f.at(x, y));
            Rgba(local::rgba(scale(local::rgb(p), p[3]), p[3]))
        });
        Some(image::imageops::blur(&a, (h as f32 * 0.12).clamp(2., 20.)))
    } else {
        None
    };
    let [l, r, rw, rh] = if flat {
        [x, y, w, h]
    } else {
        g.bounds(iw, ih, 0.)
    };
    let mix = |a, b, t| add(a, scale(sub(b, a), t));
    for v in r..r + rh {
        for u in l..l + rw {
            let (i, j) = if flat {
                ((u - x) as f32, (v - y) as f32)
            } else {
                let (dx, dy) = (u as f64 + 0.5 - g.x, v as f64 + 0.5 - g.y);
                (
                    (dx * g.c + dy * g.s) as f32 + right * 0.5 - 0.5,
                    (dy * g.c - dx * g.s) as f32 + bottom * 0.5 - 0.5,
                )
            };
            if i < -0.5 || j < -0.5 || i >= right - 0.5 || j >= bottom - 0.5 {
                continue;
            }
            let k = opacity
                * gate.map_or(1., |q| q(u, v))
                * ((i + 1.).min(j + 1.).min(right - i).min(bottom - j) / 3.).min(1.);
            if k <= 0. {
                continue;
            }
            let light = if let Some(blur) = &blur {
                let pixel = blur[(i.round() as u32, j.round() as u32)];
                scale(local::rgb(pixel.0), 1. / pixel[3].max(1e-8))
            } else if !surface {
                tone
            } else {
                let fx = (i + 1.) / (right + 1.);
                let fy = (j + 1.) / (bottom + 1.);
                let (a, b) = top[i.round() as usize];
                let (l, r) = sides[j.round() as usize];
                let hor = mix(l, r, fx);
                let vert = mix(a, b, fy);
                let [tl, tr, bl, br] = corners;
                let coons = mix(mix(tl, tr, fx), mix(bl, br, fx), fy);
                f.space.light(match c.repair.as_str() {
                    "horizontal" => hor,
                    "vertical" => vert,
                    _ => sub(add(hor, vert), coons),
                })
            };
            f.tint(u, v, &mut im[(u, v)], light, k)
        }
    }
}
fn repair(
    im: &mut RgbaImage,
    c: &Clip,
    t: i64,
    plate: Inputs<'_>,
    mask: bool,
    mut fine: Option<Fine>,
    gate: Gate,
    mut save: Option<&mut Samples>,
) -> Value {
    let pose = c.word_pose(t);
    let g = pose.axes(im.width(), im.height());
    let opacity = if crate::template::ink_at(c, t).is_some()
        || c.slot.as_ref().is_some_and(|s| s.role == "mark")
    {
        1.
    } else {
        (c.val("opacity", t) * c.fade(t)) as f32
    };
    if c.repair != "detail" {
        if let Some(f) = fine {
            region(f.dst, im, c, t, g, gate, opacity);
            return json!({"method":c.repair});
        }
        if pose.tilt.abs() < 0.00001 {
            crate::render::repair(im, c, t)
        } else {
            // Rectify only the source area, run legacy repair in its own
            // coordinates and composite strictly inside the tilted support.
            let (w, h) = (
                (g.a * 2.).round().max(1.) as u32,
                (g.b * 2.).round().max(1.) as u32,
            );
            let mut tile = RgbaImage::from_fn(w + 16, h + 16, |x, y| {
                let u = x as f64 - 7.5 - w as f64 / 2.;
                let v = y as f64 - 7.5 - h as f64 / 2.;
                let p = read(
                    im,
                    (g.x + g.c * u - g.s * v - 0.5) as f32,
                    (g.y + g.c * v + g.s * u - 0.5) as f32,
                );
                Rgba([p[0] as u8, p[1] as u8, p[2] as u8, 255])
            });
            let mut d = c.clone();
            d.type_track = None;
            d.motion.clear();
            d.rect = [
                8. / (w + 16) as f64,
                8. / (h + 16) as f64,
                w as f64 / (w + 16) as f64,
                h as f64 / (h + 16) as f64,
            ];
            d.opacity = 1.;
            d.keys.remove("opacity");
            d.fade_in = 0;
            d.fade_out = 0;
            crate::render::repair(&mut tile, &d, t);
            let [x, y, a, b] = g.bounds(im.width(), im.height(), 0.);
            for j in y..y + b {
                for i in x..x + a {
                    if !g.contains(i as f64 + 0.5, j as f64 + 0.5) {
                        continue;
                    }
                    let u = i as f64 + 0.5 - g.x;
                    let v = j as f64 + 0.5 - g.y;
                    let p = read(
                        &tile,
                        (g.c * u + g.s * v + 7.5 + w as f64 / 2.) as f32,
                        (g.c * v - g.s * u + 7.5 + h as f64 / 2.) as f32,
                    );
                    blend(&mut im[(i, j)], p, opacity)
                }
            }
        }
        return json!({"method":c.repair});
    }
    let Some(mut hole) = Hole::new(im, g, c, t, pose.zoom) else {
        return json!({"method":"skip","pixels":0,"reason":"保留原画面，请检查原字色、容差或选区大小"});
    };
    hole.protect(plate.protected);
    let registered = Registered::fit(plate, &hole, c.ink_tail.is_some(), fine.as_ref());
    let reason = registered.as_ref().err().copied();
    let mut registered = registered.ok();
    let observation = reveal::active(c, t, &hole);
    let detail = || {
        let n = hole.pixels.len();
        if let Some(r) = observation {
            r.report(c, n)
        } else {
            json!({"method":"detail","pixels":n,"estimatedPixels":n,"reason":reason})
        }
    };
    let fill = if registered.is_none() && !mask {
        // Ink decisions, local flow and acceptance are unchanged. From
        // here on reconstruct from full-range samples, including sub-code
        // gradients in the border used by the spatial estimator.
        if let Some(f) = &fine {
            for i in 0..hole.data.len() {
                let pos = hole.xy(i);
                hole.data[i] = f.dst.code(pos.0, pos.1);
            }
        }
        let solid = c
            .slot
            .as_ref()
            .and_then(|s| s.stamp.as_ref())
            .is_some_and(|s| s.solid());
        let mut colors = hole.spatial(c.ink_tail.is_some(), solid);
        if let Some(fade) = crate::template::ink_at(c, t).and_then(|m| m.fade.as_ref()) {
            fade.restore(c, t, g, &hole, &mut colors);
        }
        if let Some(r) = observation {
            r.restore(&hole, &mut colors);
        }
        Some(colors)
    } else {
        None
    };
    if fine.is_none()
        && save.is_none()
        && gate.is_none()
        && hole.pixels.len() >= 16_384
        && hole.pixels.len() * 4 >= hole.data.len()
        && let Some(colors) = &fill
    {
        hole.paint_rows(im, colors, opacity);
        return detail();
    }
    if let Some(out) = &mut save {
        out.0.reserve_exact(hole.pixels.len());
    }
    for &i in &hole.pixels {
        let (x, y) = hole.xy(i);
        let v = if let Some(ref mut views) = registered {
            views.colour(&hole, i, mask)
        } else if mask {
            [255., 57., 100.]
        } else {
            fill.as_ref().unwrap()[i]
        };
        let k = hole.weight[i] * if mask { 0.82 } else { opacity };
        let dab = Dab {
            x,
            y,
            value: v,
            weight: k,
        };
        dab.paint(im, fine.as_mut().map(|s| &mut *s.dst), gate);
        if let Some(out) = &mut save {
            out.0.push(dab)
        }
    }
    if let Some(views) = registered {
        views.report(hole.pixels.len())
    } else {
        detail()
    }
}
pub(crate) fn source_frame(source: &Clip, c: &Clip, t: i64) -> Option<i64> {
    if let Some(t0) = c.clean_switch {
        return if source.local(t) < t0 {
            c.clean_frame
        } else {
            c.clean_other
        };
    }
    c.clean_frame
        .into_iter()
        .chain(c.clean_other)
        .min_by_key(|f| f.abs_diff(source.local(t)))
}
pub fn plate(
    media: &mut Media,
    p: &Project,
    source: &Clip,
    c: &Clip,
    t: i64,
) -> Result<Option<Arc<RgbaImage>>> {
    if let Some(f) = source_frame(source, c, t)
        && c.repair == "detail"
    {
        let asset = p.asset(&source.asset)?;
        let (w, h) = fit(p, asset);
        ensure!(f >= 0 && f < p.frames(asset), "背景帧超出原片，请重新选取");
        return Ok(Some(media.get(&c.id, asset, f, p.rate(), w, h)?));
    }
    Ok(None)
}

pub(crate) mod ink;
mod inspection;
mod result;
pub use result::inspect_result;
pub(crate) mod temporal;
pub use inspection::{audit, inspect, sample};
