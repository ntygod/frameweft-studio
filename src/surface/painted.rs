//! A two-colour painted sign may have sky or a coloured border on every
//! side. Estimate its two pigments inside the board, not from that surround.
use super::*;
mod exposure;
pub(super) use exposure::Exposure;
mod grain;
mod relief;
pub(super) use relief::Relief;

pub(super) struct Finish {
    pub paint: Vec<Color>,
    pub alpha: Vec<f32>,
    pub ink: Color,
    pub area: [f32; 4],
    pub estimates: Option<Vec<u8>>,
}

// The reference edge can drift a few pixels as a hand-painted surface
// moves. Check the current colour against both pigments before covering it.
pub(super) fn coverage(bg: Color, paper: Color, ink: Color) -> f32 {
    1. - smooth((separation(bg, paper, ink) - 12.) / 17.)
}

// A real knot can disagree with a smooth fill in both directions. Two
// registered views can override that estimate where both show a different
// colour from the painted frame and neither still contains the pigment.
pub(super) fn agree(a: Color, b: Color, ink: Color, raw: Color) -> Option<Color> {
    (length(d(a, b)) < 18.
        && [a, b]
            .into_iter()
            .all(|p| grain::distance(p, ink) > 35. && length(d(p, raw)) > 24.))
    .then(|| lerp(a, b, 0.5))
}

// The top and bottom trim sometimes share chroma samples with the last
// row of white type. A global two-pigment test alone must either darken
// the rail or leave a bright line. Estimate a third pigment separately
// on each side, only when enough of that side supports the same colour.
#[derive(Debug)]
pub(super) struct Board {
    stock: Color,
    stroke: Color,
    rim: [Option<Rim>; 2],
}

#[derive(Debug)]
struct Rim {
    chroma: Color,
    along: f32,
}

impl Board {
    pub(super) fn new(image: &RgbaImage, stock: Color, ink: Color) -> Self {
        let (w, h) = image.dimensions();
        let stroke = d(ink, stock);
        let rim = [(0, h / 2), (h / 2, h)].map(|(top, bottom)| {
            let mut samples = Vec::with_capacity(w as usize);
            for x in 0..w {
                let mut best = (0., stock);
                for y in top..bottom {
                    let color = rgb4(image[(x, y)].0.map(f32::from));
                    let delta = d(color, stock);
                    let along = dot(delta, stroke) / dot(stroke, stroke).max(1.);
                    let energy = norm(d(delta, mul(stroke, along)));
                    if energy > best.0 {
                        best = (energy, color);
                    }
                }
                samples.push(best.1);
            }
            let tone = median(&samples);
            let delta = d(tone, stock);
            let along = dot(delta, stroke) / dot(stroke, stroke).max(1.);
            let chroma = d(delta, mul(stroke, along));
            let support = samples
                .iter()
                .filter(|&&p| length(d(p, tone)) < 26.)
                .count();
            (length(chroma) > 15. && support * 2 > samples.len()).then_some(Rim { chroma, along })
        });
        Self { stock, stroke, rim }
    }

    // Decompose a sample into paper + a*(rim-paper) + b*(ink-paper).
    // At a mixed edge subtract just b. Require some support from the
    // tracked erase mask, even on what looks like a perfect colour match.
    pub(super) fn separate(
        &self,
        bg: Color,
        v: f32,
        source: f32,
        ink: &mut f32,
        paper: &mut Color,
    ) -> f32 {
        let delta = d(bg, self.stock);
        let along = dot(delta, self.stroke) / dot(self.stroke, self.stroke).max(1.);
        let chroma = d(delta, mul(self.stroke, along));
        let off = length(chroma);
        let mut interior = 1. - smooth((off - 11.) / 10.);
        let Some(rim) = &self.rim[usize::from(v >= 0.5)] else {
            *ink *= interior;
            return 1.;
        };
        if off < 5. {
            return 1.;
        }
        let a = dot(chroma, rim.chroma) / dot(rim.chroma, rim.chroma);
        let residual = length(d(chroma, mul(rim.chroma, a)));
        let confidence = smooth((9. - residual) / 5.) * smooth(a / 0.18);
        let trim = smooth((a - 0.14) / 0.34) * confidence;
        interior *= 1. - trim;
        let b = along - a * rim.along;
        let mixed = smooth((source - 0.01) / 0.25)
            * smooth((b - 0.22) / 0.23)
            * smooth((0.65 - a) / 0.25)
            * confidence;
        *ink *= interior;
        if mixed > 0. {
            let weight = (*ink).max(mixed);
            let clean = d(bg, mul(self.stroke, b.min(1. - a)));
            *paper = lerp(*paper, clean, mixed / weight);
            *ink = weight;
        }
        1. - trim
    }
}

fn separation(bg: Color, paper: Color, ink: Color) -> f32 {
    let axis = d(ink, paper);
    let shift = d(bg, paper);
    let ratio = (dot(shift, axis) / dot(axis, axis).max(1.)).clamp(-0.22, 1.22);
    // The darker pigment also outlines the old lettering. Leaving it
    // untouched creates a negative image of the word on textured boards.
    length(d(shift, mul(axis, ratio)))
}

/// Look for enclosed strokes or a continuous strip bounded by two other
/// materials. A generic two-colour cluster is not evidence of a sign.
pub(super) fn detect(chart: &Chart, raw: &[Color], hint: Color, strip: bool) -> Option<Finish> {
    let Chart { w, h, pad } = *chart;
    let (width, height) = (w - 2 * pad, h - 2 * pad);
    if width < 2 * height || height < 24 {
        return None;
    }
    analyze(chart, raw, hint, true, strip).ok()
}

// Validate the extent of the strip before reducing the working mask
// to isolated letters. Classification must not depend on the fill.
fn strip(
    chart: &Chart,
    raw: &[Color],
    paper: Color,
    alpha: &[f32],
    [l, t, r, b]: [f32; 4],
) -> bool {
    let Chart { w, h, pad } = *chart;
    let (width, height) = (w - 2 * pad, h - 2 * pad);
    if r - l < 0.75 || b - t < 0.35 || t < 0.06 || b > 0.94 {
        return false;
    }
    let mut board = 0;
    let mut strokes = 0;
    for x in pad..w - pad {
        let at = |y| y * w + x;
        if alpha[at(h / 2)] < 0.8 || alpha[at(pad)] > 0.25 || alpha[at(h - pad - 1)] > 0.25 {
            continue;
        }
        board += 1;
        let mut bare = false;
        let mut marked = false;
        for y in pad + height / 3..pad + 2 * height / 3 {
            let i = at(y);
            let delta = length(d(raw[i], paper));
            bare |= delta < 30.;
            marked |= delta > 70.;
        }
        strokes += usize::from(bare && marked);
    }
    board * 4 >= width * 3 && strokes * 4 >= width
}

pub(super) fn solve(chart: &Chart, raw: &[Color], hint: Color) -> Result<Finish> {
    analyze(chart, raw, hint, false, true)
}

fn analyze(
    chart: &Chart,
    raw: &[Color],
    hint: Color,
    auto: bool,
    allow_strip: bool,
) -> Result<Finish> {
    let Chart { w, h, pad } = *chart;
    let (width, height) = (w - 2 * pad, h - 2 * pad);
    let mut middle: Vec<_> = raw
        .iter()
        .copied()
        .enumerate()
        .step_by(3)
        .filter_map(|(i, p)| {
            let [u, v] = chart.at(i % w, i / w);
            (u.abs() < 0.92 && v.abs() < 0.44).then_some(p)
        })
        .collect();
    middle.sort_unstable_by(|&a, &b| lum(a).total_cmp(&lum(b)));
    let tail = (middle.len() / 5).max(1);
    let mut paper = median(&middle[..tail]);
    let mut ink = median(&middle[middle.len() - tail..]);
    if length(d(hint, paper)) < length(d(hint, ink)) {
        std::mem::swap(&mut paper, &mut ink);
    }
    let axis = d(ink, paper);
    let contrast = length(axis);
    ensure!(
        contrast >= 40.,
        "两种漆色太接近，请缩紧四角或选择其他修复方法"
    );
    // The default hint is white. An isolated dark line on pale wood
    // should supply its own polarity before the first style fit.
    let close = pigment_radius(contrast);
    let strokes = grain::isolated(chart, raw, ink, close, auto);
    let inverse = auto && !strokes && grain::isolated(chart, raw, paper, close, true);
    if strokes || inverse {
        if inverse {
            std::mem::swap(&mut ink, &mut paper);
        }
        let mut alpha: Vec<_> = (0..raw.len()).map(|i| f32::from(chart.inside(i))).collect();
        let mut labels = vec![0u8; raw.len()];
        let paint = texture(
            chart,
            raw,
            [paper, ink],
            &mut alpha,
            Pigment::Strokes(&mut labels),
        );
        let mut map = vec![0u8; (width * height).div_ceil(4)];
        for (i, code) in labels.into_iter().enumerate() {
            if code != 0 {
                let index = (i / w - pad) * width + (i % w - pad);
                map[index / 4] |= code << (2 * (index % 4));
            }
        }
        return Ok(Finish {
            paint,
            alpha,
            ink,
            area: [0., 0., 1., 1.],
            estimates: Some(map),
        });
    }

    ensure!(allow_strip, "未发现与周围材质分开的漆字");
    // Each pixel should lie close to the line connecting the two pigments.
    // A green rail or a red trim has a large perpendicular component, even
    // when its luminance is identical to one of the letters.
    let mut mix = vec![0.; raw.len()];
    let mut support = vec![0.; raw.len()];
    let mut separate = vec![false; raw.len()];
    let tol = (contrast * 0.15).clamp(12., 26.);
    for (i, &p) in raw.iter().enumerate() {
        let offset = d(p, paper);
        let a = dot(offset, axis) / dot(axis, axis);
        let miss = length(d(offset, mul(axis, a)));
        separate[i] = miss > 0.78 * tol;
        mix[i] = a;
        support[i] = (1. - smooth((miss - tol * 0.58) / tol))
            * (1. - smooth(((a - 0.5).abs() - 0.58) / 0.17));
    }

    // Stay in the same connected band as the middle of the sign. Follow
    // its actual edges column by column, allowing isolated surface pitting.
    let mut alpha = vec![0.; raw.len()];
    let (mut tops, mut bottoms) = (Vec::new(), Vec::new());
    let (mut left, mut right) = (width, 0);
    let edges: Vec<_> = (pad..w - pad)
        .map(|x| {
            let edge = |step: isize| {
                let mut y = h / 2;
                let mut last = y;
                let mut gap = 0;
                while (pad..h - pad).contains(&y) {
                    // At delivery resolution a coloured rail can be just
                    // one or two rows high. Do not cross a coherent third
                    // pigment to reach a tree or sky of a similar shade.
                    let at = y * w + x;
                    if auto
                        && separate[at]
                        && separate[at - 2..=at + 2].iter().filter(|&&p| p).count() >= 3
                    {
                        break;
                    }
                    if support[at] > 0.45 {
                        last = y;
                        gap = 0;
                    } else {
                        gap += 1;
                        if gap > 2 {
                            break;
                        }
                    }
                    y = y.wrapping_add_signed(step);
                }
                last
            };
            [edge(-1), edge(1)]
        })
        .collect();
    // Skip a short break in a contour if the neighbouring columns agree.
    // Do not extend a row across a corner or a cut in the border.
    let radius = (height / 3).clamp(2, 72).min(width / 4);
    for k in 0..width {
        let x = k + pad;
        let nearby = &edges[k.saturating_sub(radius)..(k + radius + 1).min(width)];
        let middle = |j: usize| {
            let edge = quantile(nearby.iter().map(|e| e[j] as f32).collect(), 0.5) as usize;
            // Track rough edges where supported, suppress deep vertical
            // notches caused by shadows and highlights inside a letter.
            edges[k][j].clamp(edge.saturating_sub(2), edge + 2)
        };
        let top = middle(0);
        let bottom = middle(1);
        if (bottom - top + 1) * 3 < height {
            continue;
        }
        left = left.min(x - pad);
        right = right.max(x - pad + 1);
        tops.push((top - pad) as f32 / height as f32);
        bottoms.push((bottom + 1 - pad) as f32 / height as f32);
        for y in top..=bottom {
            let i = y * w + x;
            // The sign is repainted as a whole. Matching only the light
            // pieces leaves the old letters readable in the darker paint.
            let rim = (y - top).min(bottom - y);
            alpha[i] = if rim < 4 { support[i] } else { 1. };
        }
    }
    ensure!(
        tops.len() * 3 >= width,
        "没有连续双色漆面，请检查四角和原字颜色"
    );
    let area = [
        left as f32 / width as f32,
        quantile(tops, 0.82),
        right as f32 / width as f32,
        quantile(bottoms, 0.18),
    ];
    ensure!(
        !auto || strip(chart, raw, paper, &alpha, area),
        "没有持续的双色字带"
    );
    let paint = texture(
        chart,
        raw,
        [paper, ink],
        &mut alpha,
        Pigment::Band {
            mix: &mix,
            support: &support,
        },
    );
    Ok(Finish {
        paint,
        alpha,
        ink,
        area,
        estimates: None,
    })
}

// Estimate the board's illumination using only the exposed substrate.
// At each scale a dark stroke on a sunlit plank and the same stroke in
// shadow must have different backgrounds. The last component is support.
struct LocalMean {
    stride: usize,
    sums: Vec<[f64; 4]>,
}

impl LocalMean {
    fn new(chart: &Chart, raw: &[Color], weight: impl Fn(usize) -> f32) -> Self {
        let stride = chart.w + 1;
        let mut sums = vec![[0.; 4]; stride * (chart.h + 1)];
        for (y, row) in raw.chunks_exact(chart.w).enumerate() {
            let mut sum = [0.; 4];
            for (x, &[r, g, b]) in row.iter().enumerate() {
                let i = (y + 1) * stride + x + 1;
                let k = weight(y * chart.w + x) as f64;
                for (j, v) in [r, g, b, 1.].into_iter().enumerate() {
                    sum[j] += k * v as f64;
                    sums[i][j] = sums[i - stride][j] + sum[j];
                }
            }
        }
        Self { stride, sums }
    }

    fn local(&self, x: usize, y: usize, r: usize, prior: Color, support: f32) -> Color {
        let (l, t) = (x.saturating_sub(r), y.saturating_sub(r));
        let (r, b) = (
            (x + r + 1).min(self.stride - 1),
            (y + r + 1).min(self.sums.len() / self.stride - 1),
        );
        let line = |y: usize, k: usize| {
            self.sums[y * self.stride + r][k] - self.sums[y * self.stride + l][k]
        };
        let sum = |k| (line(b, k) - line(t, k)) as f32;
        let n = sum(3);
        std::array::from_fn(|k| (sum(k) + prior[k] * support) / (n + support))
    }
}

// Approximate the intensity of a thin coat as a + t * wood. Compare
// the original sample and the interpolated surface at identical points.
// Comparing a bright side of the board with a shadowed side would bias t.
fn through_paint(raw: &[Color], surface: &[Color], coated: &[f32]) -> Option<(f32, f32)> {
    let (mut n, mut x, mut y, mut xx, mut xy, mut yy) = (0., 0., 0., 0., 0., 0.);
    for (i, &v) in coated.iter().enumerate() {
        if v == 0. {
            continue;
        }
        let u = lum(surface[i]) as f64;
        let v = lum(raw[i]) as f64;
        n += 1.;
        x += u;
        y += v;
        xx += u * u;
        xy += u * v;
        yy += v * v;
    }
    if n < 60. {
        return None;
    }
    xx -= x * x / n;
    xy -= x * y / n;
    yy -= y * y / n;
    if xx <= n || xy <= 0. || xy * xy <= 0.30 * xx * yy {
        return None;
    }
    let slope = xy / xx;
    if !(0.065..0.8).contains(&slope) {
        return None;
    }
    // Interpolation underestimates fine contrast. Use a little of the
    // observed contrast ratio, and limit amplification of compression noise.
    let gain = (0.80 * slope + 0.20 * (yy / xx).sqrt())
        .recip()
        .clamp(1., 11.);
    Some((gain as f32, ((x - gain * y) / n) as f32))
}

fn pigment_radius(contrast: f32) -> f32 {
    (contrast * 0.19).clamp(10., 26.)
}

/// Rings beyond the fixed stroke footprint that may still carry ink.
const FRINGE: usize = 4;
/// Grain strength above which exposed material is bridged along the grain.
const GRAIN: f32 = 0.32;

// Keep the outermost rows and columns of the quad exposed. The plate is
// only drawn inside the quad, so its edge must be filled from the real
// board there, not from samples a whole letter away.
fn interior(chart: &Chart, i: usize) -> bool {
    let Chart { w, h, pad } = *chart;
    let (x, y) = (i % w, i / w);
    x >= pad + 2 && y >= pad + 2 && x + pad + 2 < w && y + pad + 2 < h
}

// Chessboard distance to the nearest sample, capped. Matches the square
// window that decides the fixed stroke footprint.
fn chebyshev(chart: &Chart, seeds: &[bool], cap: u8) -> Vec<u8> {
    let Chart { w, h, .. } = *chart;
    let mut dist: Vec<u8> = seeds.iter().map(|&s| if s { 0 } else { cap }).collect();
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let mut best = dist[i];
            if x > 0 {
                best = best.min(dist[i - 1].saturating_add(1));
            }
            if y > 0 {
                best = best.min(dist[i - w].saturating_add(1));
                if x > 0 {
                    best = best.min(dist[i - w - 1].saturating_add(1));
                }
                if x + 1 < w {
                    best = best.min(dist[i - w + 1].saturating_add(1));
                }
            }
            dist[i] = best;
        }
    }
    for y in (0..h).rev() {
        for x in (0..w).rev() {
            let i = y * w + x;
            let mut best = dist[i];
            if x + 1 < w {
                best = best.min(dist[i + 1].saturating_add(1));
            }
            if y + 1 < h {
                best = best.min(dist[i + w].saturating_add(1));
                if x + 1 < w {
                    best = best.min(dist[i + w + 1].saturating_add(1));
                }
                if x > 0 {
                    best = best.min(dist[i + w - 1].saturating_add(1));
                }
            }
            dist[i] = best;
        }
    }
    dist
}

// Lens blur and halation can carry light type several pixels onto a dark
// board, or dark type onto a pale one. With a fixed footprint that fringe
// becomes the boundary of the fill, and the plate repeats a lighter copy of
// every letter. Grow one ring at a time while the next exposed ring still
// lies toward the ink compared with the two rings beyond it. Averaging whole
// rings keeps wood grain and compression noise from moving the boundary.
fn bleed(
    chart: &Chart,
    raw: &[Color],
    [paper, ink]: [Color; 2],
    pigment: &[bool],
    radius: usize,
) -> (Vec<u8>, usize) {
    let axis = d(ink, paper);
    let contrast = length(axis);
    let limit = radius + FRINGE.min((chart.h - 2 * chart.pad) / 10);
    // Every ring up to limit + 3 is exact. The cap collects the rest.
    let cap = limit + 4;
    let distance = chebyshev(chart, pigment, cap as u8);
    if contrast < 1. || limit <= radius {
        return (distance, radius);
    }
    let mut sums = vec![(0f64, 0usize); cap];
    for (i, &k) in distance.iter().enumerate() {
        let k = usize::from(k);
        if k > radius && k < cap && interior(chart, i) {
            sums[k].0 += f64::from(dot(d(raw[i], paper), axis) / contrast);
            sums[k].1 += 1;
        }
    }
    let level = |k: usize| (sums[k].1 >= 40).then(|| (sums[k].0 / sums[k].1 as f64) as f32);
    let threshold = (0.015 * contrast).max(2.5);
    let mut reach = radius;
    while reach < limit {
        let next = reach + 1;
        let (Some(near), Some(a), Some(b)) = (level(next), level(next + 2), level(next + 3)) else {
            break;
        };
        if near - 0.5 * (a + b) < threshold {
            break;
        }
        reach = next;
    }
    (distance, reach)
}

enum Pigment<'a> {
    Strokes(&'a mut [u8]),
    Band { mix: &'a [f32], support: &'a [f32] },
}

fn texture(
    chart: &Chart,
    raw: &[Color],
    [paper, ink]: [Color; 2],
    alpha: &mut [f32],
    pigment: Pigment<'_>,
) -> Vec<Color> {
    let Chart { w, h, pad } = *chart;
    let mut output = raw.to_vec();
    let nearby = |i: usize, radius: usize, pred: &dyn Fn(usize) -> bool| {
        let (x, y) = (i % w, i / w);
        (y.saturating_sub(radius)..=(y + radius).min(h - 1)).any(|row| {
            (x.saturating_sub(radius)..=(x + radius).min(w - 1)).any(|u| pred(row * w + u))
        })
    };
    let mut bare = vec![0.; raw.len()];
    let mut coated = vec![0.; raw.len()];
    // Isolated strokes leave the exposed material in place. Only a dense
    // outlined sign needs the second pigment and the full strip repainted.
    let (sparse, mut estimates) = match pigment {
        Pigment::Strokes(labels) => (true, Some(labels)),
        Pigment::Band { mix, support } => {
            let mut inside = 0;
            let mut marked = 0;
            for (i, &a) in alpha.iter().enumerate() {
                if a > 0.5 {
                    inside += 1;
                    marked += usize::from(mix[i] > 0.55);
                }
            }
            let sparse = marked * 2 < inside;
            if !sparse {
                for (i, &a) in alpha.iter().enumerate() {
                    if a <= 0.45 {
                        continue;
                    }
                    if a > 0.5 && mix[i] <= 0.25 && !nearby(i, 2, &|j| mix[j] > 0.53) {
                        bare[i] = support[i] * (1. - smooth((mix[i] - 0.12) / 0.2));
                    }
                    if mix[i] > 0.48 && !nearby(i, 2, &|j| mix[j] < 0.30) {
                        coated[i] = support[i];
                    }
                }
            }
            (sparse, None)
        }
    };
    if sparse {
        let close = pigment_radius(length(d(paper, ink)));
        let radius = if estimates.is_some() { 2 } else { 3 };
        let pigment: Vec<_> = raw
            .iter()
            .enumerate()
            .map(|(i, &p)| {
                let distance = if estimates.is_some() {
                    grain::distance(p, ink)
                } else {
                    length(d(p, ink))
                };
                alpha[i] > 0. && distance < close
            })
            .collect();
        for i in 0..raw.len() {
            if !chart.inside(i) {
                continue;
            }
            if alpha[i] == 0. || !nearby(i, radius, &|j| pigment[j]) {
                alpha[i] = 0.;
                bare[i] = 1.;
                continue;
            }
            alpha[i] = 1.;
            if pigment[i] && !nearby(i, 1, &|j| !pigment[j]) {
                coated[i] = 1.;
            }
        }
        // Only isolated strokes start from the whole quad. A band keeps its
        // measured extent, so its trim is never taken for fringe. Visible
        // grain is bridged from the first exposed pixel along it; moving that
        // pixel outward costs more detail than the fringe it would remove.
        if estimates.is_some() && grain::Grain::read(chart, raw, &bare).strength <= GRAIN {
            let (distance, reach) = bleed(chart, raw, [paper, ink], &pigment, radius);
            for (i, &k) in distance.iter().enumerate() {
                let k = usize::from(k);
                if k > radius && k <= reach && interior(chart, i) {
                    alpha[i] = 1.;
                    bare[i] = 0.;
                }
            }
        }
    }
    let radius = ((h - 2 * pad) / 6).clamp(5, 32);
    let field = LocalMean::new(chart, raw, |i| bare[i]);
    for (i, &a) in alpha.iter().enumerate() {
        if a <= 0. {
            continue;
        }
        let (x, y) = (i % w, i / w);
        let coarse = field.local(x, y, 3 * radius, paper, 120.);
        let mid = field.local(x, y, radius, coarse, 48.);
        output[i] = if sparse {
            field.local(x, y, radius / 2, mid, 22.)
        } else {
            lerp(paper, coarse, 0.36)
        };
    }

    let mut valid = vec![0.; raw.len()];
    let mut diffuse = 0.;
    if let Some(labels) = estimates.as_deref_mut() {
        drop(field);
        let dye = grain::Dye::fit(chart, raw, &coated, &bare);
        let direction = grain::Grain::read(chart, raw, &bare);
        let weight = smooth((direction.strength - GRAIN) / 0.34);
        diffuse = 1. - smooth((direction.strength - 0.24) / 0.25);
        for (i, &a) in alpha.iter().enumerate() {
            if a <= 0. {
                continue;
            }
            labels[i] = 1;
            if weight > 0.
                && let Some(line) = direction.bridge(i, chart, raw, &bare)
            {
                valid[i] = weight;
                output[i] = lerp(output[i], line, weight);
                labels[i] = 2;
            }
            if let Some(dye) = &dye
                && coated[i] > 0.
            {
                output[i] = dye.restore(raw[i], output[i]);
                valid[i] = valid[i].max(dye.trust);
                labels[i] = 3;
            }
        }
    } else {
        let spread = |weights: &[f32]| {
            let values: Vec<_> = raw
                .iter()
                .zip(weights)
                .filter(|(_, a)| **a > 0.75)
                .map(|(&v, _)| lum(v))
                .collect();
            quantile(values.clone(), 0.82) - quantile(values, 0.18)
        };
        let signal = spread(&coated);
        let gain = (spread(&bare) / signal.max(3.)).clamp(0.4, 8.) * if sparse { 1. } else { 1.18 };
        let transmission = sparse
            .then(|| through_paint(raw, &output, &coated))
            .flatten();
        let light = LocalMean::new(chart, raw, |i| coated[i]);
        let under = smooth((signal - 0.5) / 3.);
        let mut detail = vec![0.; raw.len()];
        for (i, &a) in alpha.iter().enumerate() {
            if a <= 0. {
                continue;
            }
            let (x, y) = (i % w, i / w);
            let radius = if sparse { radius } else { radius / 2 };
            if coated[i] > 0. {
                detail[i] = if let Some((k, off)) = transmission {
                    k * lum(raw[i]) + off - lum(output[i])
                } else {
                    let mean = light.local(x, y, radius, ink, 6.);
                    lum(d(raw[i], mean)) * gain
                };
                valid[i] = if sparse {
                    valid[i].max(coated[i] * under)
                } else {
                    coated[i]
                };
            } else if !sparse && bare[i] > 0.1 {
                let mean = field.local(x, y, radius, paper, 8.);
                detail[i] = lum(d(raw[i], mean));
                valid[i] = bare[i];
            }
            let shift = detail[i].clamp(-36., 36.);
            if sparse {
                output[i] = add(output[i], mul(output[i], shift / lum(output[i]).max(32.)));
            } else {
                output[i] = add(output[i], [shift; 3]);
            }
        }
        if !sparse && w >= 6 && h >= 6 {
            fringe(chart, alpha, &detail, &mut valid, &mut output);
        }
    }
    if sparse {
        // Fully reconstructed cores shorten the span to bridge at the fringe.
        let missing: Vec<_> = alpha
            .iter()
            .zip(&valid)
            .map(|(&a, &v)| if v > 0.8 { 0. } else { a })
            .collect();
        let pixels: Vec<_> = (0..raw.len()).filter(|&i| missing[i] > 0.).collect();
        let lines = crate::retouch::texture::guide(w, h, &output, &missing, &pixels);
        for (i, line) in pixels.into_iter().zip(lines) {
            if let Some((color, confidence)) = line {
                let mix = confidence * (1. - 0.94 * valid[i]) * (1. - diffuse);
                output[i] = lerp(output[i], color, mix);
                valid[i] = valid[i].max(mix);
                if mix > 0.
                    && let Some(labels) = estimates.as_deref_mut()
                    && labels[i] == 1
                {
                    labels[i] = 2;
                }
            }
        }
    }
    let preset = output.clone();
    for pass in 0..14 {
        for k in 0..raw.len() {
            let i = if pass % 2 == 0 { k } else { raw.len() - 1 - k };
            if alpha[i] <= 0. || i < w || i + w >= raw.len() || i % w == 0 || i % w + 1 == w {
                continue;
            }
            let data = if sparse { 5. } else { 14. };
            let mut acc = mul(preset[i], valid[i] * data);
            let mut n = valid[i] * data;
            for j in [i - 1, i + 1, i - w, i + w] {
                if alpha[j] > 0. || sparse {
                    acc = add(acc, output[j]);
                    n += 1.;
                }
            }
            if n > 0. {
                let mean = mul(acc, 1. / n);
                // Faster relaxation on a smooth surface with no reliable
                // grain. Keep the existing update on dense painted signs.
                output[i] = if diffuse > 0. {
                    lerp(output[i], mean, 1. + 0.65 * diffuse)
                } else {
                    mean
                };
            }
        }
    }
    output
}

// Continue the texture through the antialiased fringe. Choose one nearby
// patch per block by agreement on the already exposed grain. Only the
// high-frequency luminance is borrowed, never a colour from the trim.
fn fringe(chart: &Chart, alpha: &[f32], detail: &[f32], valid: &mut [f32], output: &mut [Color]) {
    let Chart { w, h, .. } = *chart;
    let mut block = Vec::with_capacity(49);
    for y in (0..h).step_by(6) {
        for x in (0..w).step_by(6) {
            block.clear();
            for v in y..(y + 6).min(h) {
                for u in x..(x + 6).min(w) {
                    let i = v * w + u;
                    if alpha[i] > 0. {
                        block.push(i);
                    }
                }
            }
            if block.iter().all(|&i| valid[i] >= 0.6) {
                continue;
            }
            let mut best = f32::MAX;
            let mut donor = None;
            for dx in [-12isize, 12, -21, 21, -31, 31, -43, 43] {
                for dy in [0isize, -6, 6] {
                    if x.wrapping_add_signed(dx) > w - 6 || y.wrapping_add_signed(dy) > h - 6 {
                        continue;
                    }
                    let offset = dy * w as isize + dx;
                    let mut sum = 0.;
                    for &i in &block {
                        let j = i.wrapping_add_signed(offset);
                        if valid[j] < 0.75 || alpha[j] < 0.8 {
                            sum += 21.;
                        } else if valid[i] > 0.75 {
                            sum += (detail[i] - detail[j]).abs().min(40.);
                        }
                    }
                    let cost =
                        sum / block.len() as f32 + 0.055 * dx.abs() as f32 + 0.2 * dy.abs() as f32;
                    if cost < best {
                        best = cost;
                        donor = Some(offset);
                    }
                }
            }
            if let Some(offset) = donor {
                for &i in &block {
                    let j = i.wrapping_add_signed(offset);
                    if valid[i] < 0.6 && valid[j] > 0.75 && alpha[j] > 0.8 {
                        output[i] = add(output[i], [(detail[j] - detail[i]).clamp(-36., 36.); 3]);
                        valid[i] = 0.52;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAPER: Color = [20., 50., 90.];
    const INK: Color = [200., 210., 230.];

    // Two light strokes on a dark board. Each ring beyond the stroke keeps
    // `glow` of the ink, halving about every 1.4 pixels.
    fn board(glow: f32) -> (Chart, Vec<Color>, Vec<bool>) {
        let chart = Chart {
            w: 132,
            h: 52,
            pad: 6,
        };
        let mut pigment = vec![false; chart.w * chart.h];
        for y in 14..38 {
            for x in (30..33).chain(80..83) {
                pigment[y * chart.w + x] = true;
            }
        }
        let distance = chebyshev(&chart, &pigment, 40);
        let raw = distance
            .iter()
            .map(|&k| {
                let k = f32::from(k);
                lerp(
                    PAPER,
                    INK,
                    if k == 0. { 1. } else { glow * (-k / 2.).exp() },
                )
            })
            .collect();
        (chart, raw, pigment)
    }

    #[test]
    fn chebyshev_matches_the_square_window() {
        let (chart, _, pigment) = board(0.);
        let distance = chebyshev(&chart, &pigment, 40);
        assert_eq!(distance[20 * chart.w + 31], 0);
        assert_eq!(distance[20 * chart.w + 35], 3);
        assert_eq!(distance[10 * chart.w + 27], 4);
    }

    #[test]
    fn sharp_strokes_keep_the_fixed_footprint() {
        let (chart, raw, pigment) = board(0.);
        assert_eq!(bleed(&chart, &raw, [PAPER, INK], &pigment, 2).1, 2);
    }

    #[test]
    fn halation_moves_the_boundary_past_the_glow() {
        let (chart, raw, pigment) = board(0.3);
        let reach = bleed(&chart, &raw, [PAPER, INK], &pigment, 2).1;
        assert!((4..=2 + FRINGE).contains(&reach), "reach {reach}");
        // A faint glow below the threshold does not move it.
        let (chart, raw, pigment) = board(0.02);
        assert_eq!(bleed(&chart, &raw, [PAPER, INK], &pigment, 2).1, 2);
    }
}
