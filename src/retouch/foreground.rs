//! Keep a crossing foreground in front of a flat title. The reference is
//! sparse stroke support, not a copy of the background or a font outline.
//! A change of colour alone cannot label a foreground: the connected region
//! must enter the title from outside and interrupt several expected strokes.
use super::{color, norm, sub};
use crate::{cue::Occlusion, linear::Film, model::*};
use image::RgbaImage;

fn visit(g: crate::inscription::Axes, u: f64, v: f64) -> (u32, u32) {
    let (x, y) = ((u * 2. - 1.) * g.a, (v * 2. - 1.) * g.b);
    (
        (g.x + g.c * x - g.s * y) as u32,
        (g.y + g.s * x + g.c * y) as u32,
    )
}

/// Reuse the observations already requested for fitting and the two
/// edges. Intermittent highlights rarely follow the same strokes in
/// multiple poses. Do not grow the mask from the edited font.
pub(crate) struct Support {
    nx: u32,
    ny: u32,
    bits: Vec<u8>,
    frames: Vec<i64>,
}
impl Support {
    // The mask is measured in the unedited ink box. Register it once
    // against the padded repair box, before any replacement is laid out.
    pub fn from_cores(c: &Clip, size: (u32, u32), mask: &image::GrayImage) -> Option<Self> {
        let width = c.rect[2] * size.0 as f64;
        let height = c.rect[3] * size.1 as f64;
        let nx = width.round().min(256.) as u32;
        let ny = height.round().min(48.) as u32;
        let cap = c.finish.as_ref()?.height_ratio as f64 * c.size;
        if nx < 24 || ny < 9 || c.width < 1. || cap < 1. {
            return None;
        }
        let mut bits = vec![0; (nx * ny) as usize];
        for (x, y, p) in mask.enumerate_pixels() {
            if p[0] == 0 {
                continue;
            }
            let dx = ((x as f64 + 0.5) / mask.width() as f64 - 0.5) * c.width + c.x;
            let dy = ((y as f64 + 0.5) / mask.height() as f64 - 0.5) * cap + c.y;
            let col = ((dx / width + 0.5) * nx as f64).floor() as i32;
            let row = ((dy / height + 0.5) * ny as f64).floor() as i32;
            if (0..nx as i32).contains(&col) && (0..ny as i32).contains(&row) {
                bits[row as usize * nx as usize + col as usize] = 1;
            }
        }
        Some(Self {
            nx,
            ny,
            bits,
            frames: vec![],
        })
    }

    pub fn new(
        c: &Clip,
        t: i64,
        im: &RgbaImage,
        size: (u32, u32),
        origin: [u32; 2],
    ) -> Option<Self> {
        let g = c.word_pose(t).axes(size.0, size.1);
        let nx = (2. * g.a).round().min(256.) as u32;
        let ny = (2. * g.b).round().min(48.) as u32;
        if nx < 24 || ny < 9 {
            return None;
        }
        let mut out = Self {
            nx,
            ny,
            bits: vec![0; (nx * ny) as usize],
            frames: vec![],
        };
        out.observe(c, t, im, size, origin);
        Some(out)
    }
    pub fn observe(
        &mut self,
        c: &Clip,
        t: i64,
        im: &RgbaImage,
        (w, h): (u32, u32),
        origin: [u32; 2],
    ) {
        if self.frames.contains(&t) || !c.applies(t) {
            return;
        }
        let pose = c.word_pose(t);
        let mut g = pose.axes(w, h);
        g.x -= origin[0] as f64;
        g.y -= origin[1] as f64;
        let key = rgb(&c.ink_color).map(f32::from);
        let limit = (c.tolerance as f32 * 0.8).clamp(36., 86.).powi(2);
        let bounds = c
            .finish
            .as_ref()
            .filter(|f| f.ink_box && f.similarity > 0.7);
        let bit = 1 << self.frames.len();
        let (mut seen, mut overlap) = (0usize, 0usize);
        for y in 0..self.ny {
            let v = (y as f64 + 0.5) / self.ny as f64;
            for x in 0..self.nx {
                let u = (x as f64 + 0.5) / self.nx as f64;
                if let Some(f) = bounds {
                    let px = (2. * u - 1.) * g.a / pose.zoom - c.x;
                    let py = (2. * v - 1.) * g.b / pose.zoom - c.y;
                    if px.abs() > c.width * 0.5 + 2.
                        || py.abs() > c.size * f.height_ratio as f64 * 0.5 + 2.
                    {
                        continue;
                    }
                }
                let (a, b) = visit(g, u, v);
                if a < im.width() && b < im.height() && norm(sub(color(&im[(a, b)]), key)) <= limit
                {
                    let v = &mut self.bits[(y * self.nx + x) as usize];
                    overlap += usize::from(*v & 1);
                    seen += 1;
                    *v |= bit;
                }
            }
        }
        if bit != 1 && (seen < 48 || overlap * 2 < seen) {
            for v in &mut self.bits {
                *v &= !bit;
            }
        } else {
            self.frames.push(t)
        }
    }
    pub fn finish(self) -> Option<Matte> {
        let (w, h) = (self.nx, self.ny);
        let mut runs = vec![];
        let mut count = 0;
        let supported = |bits: u8| {
            if self.frames.len() == 3 {
                bits.count_ones() >= 2
            } else {
                bits & 1 != 0
            }
        };
        for y in 0..h {
            let mut start = None;
            for x in 0..=w {
                if x < w && supported(self.bits[(y * w + x) as usize]) {
                    start.get_or_insert(x);
                } else if let Some(a) = start.take() {
                    runs.push([y, a, x]);
                    count += x - a;
                }
            }
        }
        (count >= 48 && count * 2 <= w * h).then_some(Matte { w, h, runs })
    }
}

/// Restrict colour seeds to the measured strokes with a small tolerance
/// for resampling. The directional shadow and halo are expanded afterwards.
pub(super) struct Seeds {
    w: usize,
    h: usize,
    pixels: Vec<u8>,
}
impl Seeds {
    pub fn new(mask: &Matte, g: crate::inscription::Axes) -> Self {
        let (w, h) = (mask.w as usize, mask.h as usize);
        let (rx, ry) = (
            (w as f64 / g.a).ceil().clamp(1., 3.) as usize,
            (h as f64 / g.b).ceil().clamp(1., 3.) as usize,
        );
        let mut pixels = vec![0; w * h];
        for &[y, l, r] in &mask.runs {
            let cols = (l as usize).saturating_sub(rx)..(r as usize + rx).min(w);
            for b in (y as usize).saturating_sub(ry)..=(y as usize + ry).min(h - 1) {
                pixels[b * w + cols.start..b * w + cols.end].fill(1);
            }
        }
        Self { w, h, pixels }
    }
    pub fn has(&self, u: f64, v: f64) -> bool {
        let x = ((u * self.w as f64) as usize).min(self.w - 1);
        let y = ((v * self.h as f64) as usize).min(self.h - 1);
        self.pixels[x + y * self.w] != 0
    }
}

#[derive(Default)]
pub(crate) struct Guard {
    pub pixels: Vec<(u32, u32, f32)>,
    pub uncertain: bool,
}

impl Guard {
    pub fn capture(&self, im: &RgbaImage, film: Option<&Film>) -> Option<Occlusion> {
        (!self.pixels.is_empty())
            .then(|| Occlusion::preserve(im, film, self.pixels.iter().copied()))
    }
}

// The codec often rings at high-contrast borders and leaves pinholes.
// Only extend a flat component to straight edges when the same footprint
// persists across the entire padded strip. Curved silhouettes stay intact.
fn straight(area: &[usize], w: usize, h: usize) -> Option<[usize; 4]> {
    let extent = |counts: &[usize], depth: usize| {
        let pass = |n: &usize| *n * 4 >= 3 * depth;
        let lo = counts.iter().position(pass)?;
        let hi = counts.iter().rposition(pass)? + 1;
        ((hi - lo) >= 4
            && counts[lo..hi].iter().all(|&n| n * 4 >= depth * 3)
            && counts[lo..hi].iter().sum::<usize>() * 100 >= 97 * (hi - lo) * depth
            && area.len() * 100 <= 104 * (hi - lo) * depth)
            .then_some([lo, hi])
    };
    let mut cols = vec![0; w];
    let mut rows = vec![0; h];
    for &i in area {
        cols[i % w] += 1;
        rows[i / w] += 1;
    }
    if let Some([a, b]) = extent(&cols, h) {
        Some([a, 0, b, h])
    } else {
        extent(&rows, w).map(|[a, b]| [0, a, w, b])
    }
}

pub(crate) fn detect(im: &RgbaImage, c: &Clip, t: i64) -> Guard {
    let mut out = Guard::default();
    let Some(template) = c.ink_support.as_ref() else {
        return out;
    };
    if c.repair != "detail" || c.plane.is_some() || c.slot.is_some() {
        return out;
    }
    let (iw, ih) = im.dimensions();
    let g = c.word_pose(t).axes(iw, ih);
    let [l, u, w, h] = g.bounds(iw, ih, 8.);
    if w < 12 || h < 8 || (w as usize) * (h as usize) > 1_200_000 {
        out.uncertain = true;
        return out;
    }
    let ink = rgb(&c.ink_color).map(f32::from);
    let threshold = (c.tolerance as f32).clamp(42., 114.).powi(2);
    let radius = (g.b * 0.065).round().clamp(1., 4.) as u32;
    let mut missing = Vec::new();
    let mut n = 0;
    for &[j, a, b] in &template.runs {
        for i in a..b {
            let (x, y) = visit(
                g,
                (i as f64 + 0.5) / template.w as f64,
                (j as f64 + 0.5) / template.h as f64,
            );
            if x < l || y < u || x >= l + w || y >= u + h {
                continue;
            }
            n += 1;
            if norm(sub(color(&im[(x, y)]), ink)) <= threshold {
                continue;
            }
            let seen = (y.saturating_sub(radius)..=(y + radius).min(ih - 1)).any(|v| {
                (x.saturating_sub(radius)..=(x + radius).min(iw - 1))
                    .any(|a| norm(sub(color(&im[(a, v)]), ink)) <= threshold)
            });
            if !seen {
                missing.push(((y - u) * w + x - l) as usize);
            }
        }
    }
    if missing.len() < 12 || missing.len() * 25 < n {
        return out;
    }
    out.uncertain = true;
    // If the entire line has changed, there is no positive identity
    // evidence left. Report uncertainty rather than freezing its background.
    if missing.len() * 10 > n * 9 {
        return out;
    }
    let (w, h) = (w as usize, h as usize);
    let xy = |i: usize| (l + (i % w) as u32, u + (i / w) as u32);
    // Compression can create a bridge from a flat occluder into nearby
    // shadows. Estimate the colour spread on interrupted stroke samples
    // before flooding, not on the surrounding (unlabelled) background.
    let flat = {
        let mut colors = missing
            .iter()
            .map(|&i| color(&im[xy(i)]))
            .collect::<Vec<_>>();
        let mid = colors.len() / 2;
        let median = std::array::from_fn(|ch| {
            colors
                .select_nth_unstable_by(mid, |a, b| a[ch].total_cmp(&b[ch]))
                .1[ch]
        });
        let coherent = colors
            .iter()
            .filter(|&&v| norm(sub(v, median)) < 10. * 10.)
            .count();
        (coherent * 4 >= colors.len() * 3).then_some(median)
    };
    let mut state = vec![0u8; w * h];
    for &i in &missing {
        state[i] = 1;
    }
    let mut area = Vec::new();
    let mut explained = 0;
    for &seed in &missing {
        if state[seed] != 1 {
            continue;
        }
        let base = flat.unwrap_or_else(|| color(&im[xy(seed)]));
        let limit = if flat.is_some() { 18. * 18. } else { 54. * 54. };
        if norm(sub(color(&im[xy(seed)]), base)) > limit {
            continue;
        }
        area.clear();
        area.push(seed);
        state[seed] = 2;
        let mut touches = 1;
        let mut outside = 0;
        let mut cursor = 0;
        while cursor < area.len() {
            let i = area[cursor];
            cursor += 1;
            let (x, y) = xy(i);
            let center = color(&im[(x, y)]);
            if !g.contains(x as f64 + 0.5, y as f64 + 0.5) {
                outside += 1;
            }
            for j in [i.wrapping_sub(1), i + 1, i.wrapping_sub(w), i + w] {
                if j >= state.len() || state[j] >= 2 || (i % w).abs_diff(j % w) > 1 {
                    continue;
                }
                let next = color(&im[xy(j)]);
                if norm(sub(next, center)) < 26. * 26. && norm(sub(next, base)) < limit {
                    touches += usize::from(state[j] == 1);
                    area.push(j);
                    state[j] = 2;
                }
            }
        }
        if touches < 8
            || outside < 8
            || area.len() < 32
            || area.len() * 4 > w * h * 3
            || touches * w * h * 3 < area.len() * n
        {
            continue;
        }
        explained += touches;
        if let Some(base) = flat
            && let Some([mut a, mut b, mut r, mut d]) = straight(&area, w, h)
        {
            // Resizing and 4:2:0 can push a flat edge beyond the flood
            // threshold. Chroma subsampling retains the edge's luma. A
            // resampled edge has much less colour error along this whole
            // line than one pixel farther out. Cap the influence of white
            // glyphs so a single stroke cannot extend the strip.
            let luma = |v: [f32; 3]| v[0] * 0.299 + v[1] * 0.587 + v[2] * 0.114;
            let gray = luma(base);
            let chroma = sub(base, [gray; 3]);
            let vertical = d - b == h;
            let (length, depth) = if vertical { (w, h) } else { (h, w) };
            let belongs = |pos: usize, step: isize| {
                let next = pos.wrapping_add_signed(step);
                let mut matches = 0;
                let (mut inner, mut outer) = (0., 0.);
                for j in 0..depth {
                    let sample = |x| color(&im[xy(if vertical { j * w + x } else { x * w + j })]);
                    let v = sample(pos);
                    if norm(chroma) > 36. * 36. {
                        let delta = luma(v);
                        let c = sub(v, [delta; 3]);
                        let dot = c[0] * chroma[0] + c[1] * chroma[1] + c[2] * chroma[2];
                        matches +=
                            usize::from((delta - gray).abs() < 6. && dot > 0.20 * norm(chroma));
                    }
                    if next < length {
                        let error = |v| norm(sub(v, base)).min(72. * 72.);
                        inner += error(v);
                        outer += error(sample(next));
                    }
                }
                matches * 2 > depth || 4. * (inner + depth as f32 * 9.) < outer
            };
            let (lo, hi) = if vertical {
                (&mut a, &mut r)
            } else {
                (&mut b, &mut d)
            };
            if *lo > 0 && belongs(*lo - 1, -1) {
                *lo -= 1;
            }
            if *hi < length && belongs(*hi, 1) {
                *hi += 1;
            }
            for j in b..d {
                for i in a..r {
                    out.pixels.push((l + i as u32, u + j as u32, 1.));
                }
            }
            continue;
        }
        for &i in &area {
            let (x, y) = xy(i);
            out.pixels.push((x, y, 1.));
        }
    }
    out.uncertain = explained * 4 < missing.len() * 3;
    out
}
