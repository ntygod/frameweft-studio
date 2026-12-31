//! Inverse typography. Rectified source observations -> coverage -> fitted
//! native glyphs -> measured stroke, penumbra and optics. Only editable
//! parameters survive. No source image or font file is embedded in the text.
mod fragments;
mod horizon;
mod incline;
mod printed;
mod registration;
mod solid;
use crate::{
    homography::{CORNERS, H, size, sized},
    letters::{Finish, face},
    media::*,
    model::*,
    plane::Quad,
};
use anyhow::{Context, Result, ensure};
use image::{GrayImage, Luma, RgbaImage, imageops};
use rayon::prelude::*;
use serde_json::{Value, json};
type Color = [f32; 3];
fn dist(a: Color, b: Color) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}
fn luma(p: Color) -> f32 {
    p[0] * 0.299 + p[1] * 0.587 + p[2] * 0.114
}
fn hex(p: Color) -> String {
    format!(
        "#{:02x}{:02x}{:02x}",
        p[0].round() as u8,
        p[1].round() as u8,
        p[2].round() as u8
    )
}
fn median(data: &mut [f32]) -> f32 {
    if data.is_empty() {
        0.
    } else {
        *data
            .select_nth_unstable_by(data.len() / 2, f32::total_cmp)
            .1
    }
}
fn middle(v: &[Color]) -> Color {
    std::array::from_fn(|k| median(&mut v.iter().map(|p| p[k]).collect::<Vec<_>>()))
}
// A projected dark copy can outscore the face when the latter is close to
// the background luminance. Require a coherent displacement across several
// parts of the line. A bright patch somewhere in the box isn't enough.
pub(crate) fn projected_face(
    raw: &[Color],
    w: usize,
    h: usize,
    bg: Color,
    dark: Color,
    inside: impl Fn(usize) -> bool,
) -> Option<Color> {
    if w < 16 || h < 8 || luma(bg) - luma(dark) < 46. {
        return None;
    }
    let mut bins = [(0usize, [0f32; 3], 0u32); 512];
    let mut shadows = Vec::new();
    for (i, &c) in raw.iter().enumerate() {
        if !inside(i) {
            continue;
        }
        if dist(c, dark) < 48. {
            shadows.push(i);
        } else if luma(c) > luma(bg) + 18. && dist(c, bg) > 60. && dist(c, dark) > 125. {
            let [r, g, b] = c.map(|v| (v as usize / 32).min(7));
            let (n, sum, bits) = &mut bins[(r * 8 + g) * 8 + b];
            *n += 1;
            for k in 0..3 {
                sum[k] += c[k]
            }
            *bits |= 1 << (i % w * 16 / w);
        }
    }
    let (n, col, stripes) = bins
        .into_iter()
        .max_by_key(|(n, _, bits)| n * bits.count_ones() as usize)?;
    if n < 12 || stripes.count_ones() < 4 || shadows.len() < 12 || n * 5 < shadows.len() {
        return None;
    }
    let face = col.map(|v| v / n as f32);
    let support: Vec<_> = raw
        .iter()
        .enumerate()
        .map(|(i, &p)| inside(i) && dist(p, face) < 48.)
        .collect();
    let count = support.iter().filter(|&&v| v).count();
    if count * 4 < shadows.len() * 3 || count * 3 > raw.len() * 2 {
        return None;
    }
    let radius = (h as i32 / 5).clamp(2, 12);
    let stride = shadows.len().div_ceil(280);
    let total = shadows.len().div_ceil(stride);
    let mut best = 0;
    for dy in -radius..=0 {
        for dx in -radius..=radius {
            if dx == 0 && dy == 0 {
                continue;
            }
            let matched = shadows
                .iter()
                .step_by(stride)
                .filter(|&&i| {
                    let (x, y) = ((i % w) as i32 + dx, (i / w) as i32 + dy);
                    x >= 0 && x < w as i32 && y >= 0 && support[y as usize * w + x as usize]
                })
                .count();
            best = best.max(matched)
        }
    }
    (best * 100 > total * 47 && best * raw.len() > total * count * 2).then_some(face)
}
#[derive(Clone)]
struct Row {
    w: usize,
    h: usize,
    raw: Vec<Color>,
    ink: Color,
    alternative: Option<Color>,
    bg: Color,
    mask: GrayImage,
    bounds: [usize; 4],
    scale: f32,
    views: u32,
    tol: f32,
}
fn tile(frame: &RgbaImage, q: Quad, w: usize, h: usize) -> Vec<Color> {
    let map = H::new(sized(q, frame.width() as f32, frame.height() as f32));
    (0..w * h)
        .map(|i| {
            crate::ocr::rgb(
                frame,
                map.at(
                    ((i % w) * 2 + 1) as f32 / w as f32 - 1.,
                    ((i / w) * 2 + 1) as f32 / h as f32 - 1.,
                ),
            )
        })
        .collect()
}
impl Row {
    fn measure(views: Vec<Vec<Color>>, w: usize, h: usize, scale: f32) -> Result<Self> {
        // Estimate background on the perimeter, then search for the strongest
        // repeated core colour away from the edge. Count across cells to keep a
        // specular highlight or small passing object from controlling the result.
        let samples = views.len();
        let mut raw = views[0].clone();
        if samples >= 3 {
            for i in 0..raw.len() {
                for k in 0..3 {
                    let [a, b, c] = [raw[i][k], views[1][i][k], views[2][i][k]];
                    raw[i][k] = a.min(b).max(c.min(a.max(b)));
                }
            }
        }
        let outer = |i: usize| {
            i % w < w / 32 + 1
                || i % w >= w - w / 32 - 1
                || i / w < h / 14 + 1
                || i / w >= h - h / 14 - 1
        };
        let border = raw
            .iter()
            .enumerate()
            .filter_map(|(i, &v)| outer(i).then_some(v))
            .collect::<Vec<_>>();
        let bg = middle(&border);
        let mut hist = vec![(0u32, 0u32, [0f32; 3], 0u32); 4096];
        for (i, &p) in raw.iter().enumerate() {
            let key = |v: f32| (v as usize / 16).min(15);
            let a = &mut hist[key(p[0]) * 256 + key(p[1]) * 16 + key(p[2])];
            if outer(i) {
                a.1 += 1
            } else {
                a.0 += 1;
                a.3 |= 1 << ((i % w) * 24 / w);
                for k in 0..3 {
                    a.2[k] += p[k]
                }
            }
        }
        let mut best = (0., [0.; 3]);
        let mut bright = (0., [0.; 3]);
        let mut dark = (0., [0.; 3]);
        for (n, other, sum, bits) in hist {
            if n < 2 {
                continue;
            }
            let c = sum.map(|a| a / n as f32);
            let dif = dist(c, bg);
            let score = n as f32
                * (dif - 12.).clamp(0., 330.).powf(1.35)
                * (0.25 + bits.count_ones() as f32 / 24.)
                / (1. + (other as f32 * 7. / n as f32).powi(2));
            if score > bright.0 && luma(c) > luma(bg) + 45. {
                bright = (score, c)
            }
            if score > dark.0 && luma(c) < luma(bg) - 35. {
                dark = (score, c)
            }
            if score > best.0 {
                best = (score, c)
            }
        }
        if let Some(face) = projected_face(&raw, w, h, bg, best.1, |_| true) {
            best.1 = face;
        }
        if luma(best.1) < luma(bg) - 38. && bright.0 > best.0 * 0.18 && luma(bright.1) > 208. {
            // Bright letters surrounded by a darker keyline. The ring may
            // have more pixels than the letter itself on small subtitles.
            let mut n = 0;
            let mut adjacent = 0;
            for i in 2 * w..(h - 2) * w {
                if dist(raw[i], bright.1) > 34. {
                    continue;
                }
                n += 1;
                if [i - 2, i + 2, i - 2 * w, i + 2 * w]
                    .iter()
                    .any(|&j| dist(raw[j], best.1) < 52.)
                {
                    adjacent += 1
                }
            }
            if adjacent * 4 > n {
                best = bright
            }
        }
        ensure!(best.0 > 0., "字迹与背景太接近，请重新框选");
        // A soft projection can outweigh the actual ink on a mid-tone
        // background. Keep a second polarity and let the fit decide.
        let alt = if luma(best.1) > luma(bg) {
            dark
        } else {
            bright
        };
        let alternative = (alt.0 > best.0 * 0.055 && dist(alt.1, best.1) > 80.).then_some(alt.1);
        Self::segment(raw, w, h, bg, best.1, scale, samples as u32, alternative)
    }
    fn segment(
        raw: Vec<Color>,
        w: usize,
        h: usize,
        bg: Color,
        core: Color,
        scale: f32,
        samples: u32,
        alternative: Option<Color>,
    ) -> Result<Self> {
        let ink = middle(
            &raw.iter()
                .copied()
                .filter(|&p| dist(p, core) < 24.)
                .collect::<Vec<_>>(),
        );
        let range = dist(ink, bg);
        let tol = (range * 0.48).clamp(20., 114.);
        let mut mask = GrayImage::new(w as u32, h as u32);
        let mut cols = vec![0usize; w];
        let mut rows = vec![0usize; h];
        for (i, p) in raw.iter().copied().enumerate() {
            let f = ((tol * 1.32 - dist(p, ink)) / (tol * 0.63)).clamp(0., 1.);
            mask.as_mut()[i] = (f * 255.) as u8;
            if f > 0.45 {
                cols[i % w] += 1;
                rows[i / w] += 1
            }
        }
        fn span(v: &[usize], min: usize) -> (usize, usize) {
            let a = v.iter().position(|&x| x >= min).unwrap_or(0);
            let b = v.iter().rposition(|&x| x >= min).unwrap_or(v.len() - 1) + 1;
            (a, b)
        }
        let (x, r) = span(&cols, (h / 52).max(1));
        let (y, b) = span(&rows, (w / 480).max(1));
        ensure!(r > x + 2 && b > y + 3, "字形过小，请重新框选");
        Ok(Self {
            w,
            h,
            raw,
            bg,
            ink,
            mask,
            bounds: [x, y, r, b],
            scale,
            views: samples,
            alternative,
            tol,
        })
    }
    // A flower, highlight or subtitle shadow may share the ink colour near
    // one edge. Propose a second baseline from rows occupied across the line.
    // Only a better match of the actual transcription can accept this crop:
    // a valid accent or descender may also have little horizontal support.
    fn body(&self) -> Option<[usize; 4]> {
        let [l, t, r, b] = self.bounds;
        if r - l < 36 || b - t < 12 || r - l < (b - t) * 2 {
            return None;
        }
        let supported = |y: usize| {
            let row = &self.mask.as_raw()[y * self.w + l..y * self.w + r];
            let mut bins = 0u16;
            for (x, &m) in row.iter().enumerate() {
                if m >= 128 {
                    bins |= 1 << (12 * x / row.len());
                }
            }
            bins.count_ones() >= 4
        };
        let a = (t..b).find(|&y| supported(y))?;
        let z = (t..b).rfind(|&y| supported(y))? + 1;
        if (z - a) * 5 < (b - t) * 3 {
            return None;
        }
        let column = |x: usize| {
            (a..z)
                .filter(|&y| self.mask.as_raw()[y * self.w + x] >= 128)
                .count()
        };
        let strong = |&x: &usize| column(x) * 4 >= z - a;
        let mut x = (l..r).find(strong)?;
        let mut end = (l..r).rfind(strong)? + 1;
        while x > l && column(x - 1) >= 2 {
            x -= 1;
        }
        while end < r && column(end) >= 2 {
            end += 1;
        }
        ((end - x) * 5 >= (r - l) * 4 && (r - l) - (end - x) + (b - t) - (z - a) >= 2)
            .then_some([x, a, end, z])
    }

    fn on_paper(&mut self) -> bool {
        let (w, h) = (self.w, self.h);
        let Some(ground) = crate::surface::Ground::estimate(&self.raw, w, h, 0) else {
            return false;
        };
        let rows = ground.letter_rows(&self.raw, w, h, 0);
        let mut bounds = [w, h, 0, 0];
        for (i, (&p, a)) in self.raw.iter().zip(self.mask.as_mut()).enumerate() {
            let (x, y) = (i % w, i / w);
            if !rows.contains(&y) {
                *a = 0;
                continue;
            }
            let strength =
                ground.coverage(p, (x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32);
            *a = (strength * 255.).round() as u8;
            if strength > 0.38 {
                bounds[0] = bounds[0].min(x);
                bounds[1] = bounds[1].min(y);
                bounds[2] = bounds[2].max(x + 1);
                bounds[3] = bounds[3].max(y + 1);
            }
        }
        self.bounds = bounds;
        self.bg = ground.at(0.5, 0.5);
        self.ink = ground.ink;
        self.tol = (dist(self.bg, self.ink) * 0.48).clamp(20., 114.);
        self.alternative = None;
        true
    }

    fn reference(&self) -> GrayImage {
        let [x, y, r, b] = self.bounds;
        imageops::crop_imm(
            &self.mask,
            x as u32,
            y as u32,
            (r - x) as u32,
            (b - y) as u32,
        )
        .to_image()
    }
}
// Typography compares hundreds of 2x glyph masks against the same small
// target. Separable tent resampling with a single scanline of luma avoids
// inflating each trial into a full RGBA32F intermediate. Weights and pixel
// centres match the final triangle comparison.
fn mask_sample(im: &GrayImage, w: u32, h: u32) -> GrayImage {
    let axis = |input: u32, n: u32| {
        let ratio = input as f32 / n as f32;
        let a = ratio.max(1.);
        let mut coeff = Vec::new();
        let spans = (0..n)
            .map(|i| {
                let center = (i as f32 + 0.5) * ratio;
                let begin = (center - a).floor().max(0.) as usize;
                let end = ((center + a).ceil() as usize).min(input as usize);
                let offset = coeff.len();
                let mut sum = 0.;
                for j in begin..end {
                    let v = (1. - ((j as f32 - (center - 0.5)) / a).abs()).max(0.);
                    coeff.push(v);
                    sum += v;
                }
                for v in &mut coeff[offset..] {
                    *v /= sum;
                }
                (begin, offset..coeff.len())
            })
            .collect::<Vec<_>>();
        (spans, coeff)
    };
    let ((xs, xw), (ys, yw)) = (axis(im.width(), w), axis(im.height(), h));
    let pitch = im.width() as usize;
    let mut line = vec![0f32; pitch];
    let mut result = GrayImage::new(w, h);
    for ((y, span), out) in ys
        .into_iter()
        .zip(result.as_mut().chunks_exact_mut(w as usize))
    {
        line.fill(0.);
        for (j, &k) in yw[span].iter().enumerate() {
            let base = (y + j) * pitch;
            let src = &im.as_raw()[base..base + pitch];
            for (v, &l) in line.iter_mut().zip(src) {
                *v += l as f32 * k;
            }
        }
        for ((x, span), v) in xs.iter().zip(out) {
            let mut p = 0f32;
            for (&weight, &a) in xw[span.clone()].iter().zip(&line[*x..]) {
                p += a * weight;
            }
            *v = (p + 0.5) as u8;
        }
    }
    result
}
fn score(im: &GrayImage, target: &GrayImage) -> f32 {
    // Equalise dimensions but penalise foreground area and contour mismatch.
    let (w, h) = target.dimensions();
    let pred = mask_sample(im, w, h);
    shape_score(&pred, target)
}
fn shape_score(pred: &GrayImage, target: &GrayImage) -> f32 {
    let w = target.width();
    let mut s = [0f32; 4];
    let (a, b) = (pred.as_raw(), target.as_raw());
    for i in 0..a.len() {
        let (x, y) = (a[i] as f32, b[i] as f32);
        s[0] += x * y * 2.;
        s[1] += x * x + y * y;
        if i >= w as usize && i % w as usize > 0 {
            for j in [i - 1, i - w as usize] {
                let (p, q) = (x - a[j] as f32, y - b[j] as f32);
                s[2] += p * q * 2.;
                s[3] += p * p + q * q;
            }
        }
    }
    0.82 * s[0] / s[1].max(1.) + 0.18 * s[2] / s[3].max(1.)
}
#[derive(Clone)]
struct Fit {
    value: f32,
    font: String,
    bold: bool,
    weight: Option<i32>,
    italic: bool,
    size: f32,
    tracking: f32,
    stretch: f32,
}
fn common_faces(text: &str) -> (bool, &'static [&'static str]) {
    let cjk = text.chars().any(|c| c >= '\u{2e80}' && c < '\u{fb00}');
    let families: &[&str] = if cjk {
        &[
            "Microsoft YaHei",
            "DengXian",
            "SimSun",
            "SimHei",
            "KaiTi",
            "Yu Gothic",
            "MS Gothic",
            "Microsoft JhengHei",
            "Noto Serif SC",
            "Noto Sans SC",
            "Source Han Serif SC",
            "Source Han Sans SC",
        ]
    } else {
        &[
            "Arial",
            "Segoe UI",
            "Calibri",
            "Verdana",
            "Georgia",
            "Cambria",
            "Corbel",
            "Palatino Linotype",
            "Times New Roman",
            "Arial Black",
            "Consolas",
            "Trebuchet MS",
            "Tahoma",
            "Bahnschrift",
            "Microsoft YaHei",
        ]
    };
    (cjk, families)
}
// Offer a narrower target only where the ink leaves a visible gutter.
// The line stays first. A gap in the image need not be a linguistic space.
pub(crate) fn word_at(frame: &RgbaImage, q: Quad, point: [f64; 2]) -> Option<(Quad, bool)> {
    let map = H::new(q);
    let [s, t] = map.inverse().at(point[0] as f32, point[1] as f32);
    if !(s.abs() <= 1. && t.abs() <= 1.) {
        return None;
    }
    let source = sized(q, frame.width() as f32, frame.height() as f32);
    let [rw, rh] = size(source);
    if rw < 2.4 * rh || rh < 12. {
        return None;
    }
    let scale = (840. / rw).min(1.);
    let (w, h) = ((rw * scale).round() as usize, (rh * scale).round() as usize);
    if h < 12 {
        return None;
    }
    let row = Row::measure(vec![tile(frame, q, w, h)], w, h, scale).ok()?;
    let [l, y, r, b] = row.bounds;
    let height = b - y;
    if height < h / 2 || dist(row.ink, row.bg) < 48. {
        return None;
    }
    let mut ink = vec![0usize; w];
    for scan in row.mask.as_raw().chunks_exact(w).skip(y).take(height) {
        for (n, &p) in ink.iter_mut().zip(scan) {
            *n += usize::from(p > 110);
        }
    }
    let x = (s + 1.) * 0.5 * w as f32;
    let mut interval = [0, w];
    let mut previous = l;
    let space = (height * 3 / 10).max(4);
    for i in l..r {
        if ink[i] < (height / 16).max(1) {
            continue;
        }
        if i - previous > space && previous - l >= height / 2 && r - i >= height / 2 {
            if x < previous as f32 + 1. {
                interval[1] = previous + 1 + (i - previous) / 3;
                break;
            }
            if x < i as f32 {
                return None;
            }
            interval[0] = i - (i - previous) / 3;
        }
        previous = i;
    }
    let [a, b] = interval;
    if interval == [0, w] || b - a < height || ink[a..b].iter().sum::<usize>() < height * height / 6
    {
        return None;
    }
    let word = CORNERS.map(|[x, y]| {
        let along = if x < 0. { a } else { b };
        map.at(2. * along as f32 / w as f32 - 1., y)
    });
    // Two long, parallel edges that bracket the ink suggest a plaque.
    // Keep the planar tracker optional for other frontal captions.
    let px = H::new(source);
    let rim = |side: f32| {
        let step = (4. / rh).clamp(0.06, 0.22);
        (0..=10).any(|k| {
            let v = 0.95 + k as f32 * 0.05;
            let mut count = [0, 0];
            for j in -8..=8 {
                let u = j as f32 / 9.;
                let sample = |at: f32| luma(crate::ocr::rgb(frame, px.at(u, at * side)));
                let delta = sample(v + step) - sample(v - step);
                if delta.abs() >= 26. {
                    count[usize::from(delta > 0.)] += 1;
                }
            }
            count.into_iter().max().unwrap() >= 15
        })
    };
    Some((word, rim(-1.) && rim(1.)))
}

/// Break ties between local readings by comparing their shaped silhouettes
/// with the ink and edges in the source. No full style search or write.
pub(crate) fn letter_evidence(frame: &RgbaImage, q: Quad) -> Option<impl Fn(&str) -> f32> {
    let [w, h] = size(sized(q, frame.width() as f32, frame.height() as f32));
    let k = (540. / w).min(96. / h).min(1.);
    let (w, h) = ((w * k).round() as usize, (h * k).round() as usize);
    if w < 22 || h < 14 {
        return None;
    }
    let mut row = Row::measure(vec![tile(frame, q, w, h)], w, h, k).ok()?;
    row.on_paper();
    let [l, t, r, b] = row.bounds;
    if r <= l + 8 || b <= t + 8 {
        return None;
    }
    let target = row.reference();
    Some(move |text: &str| {
        let (_, faces) = common_faces(text);
        faces[..5]
            .par_iter()
            .filter(|&&name| installed(name))
            .flat_map_iter(|&family| {
                [false, true].map(move |bold| Clip {
                    font: family.into(),
                    text: text.into(),
                    bold,
                    size: 64.,
                    ..Clip::default()
                })
            })
            .filter_map(|clip| crate::compose::proof(&clip, &Finish::default()).ok())
            .map(|mask| score(&mask, &target))
            .reduce(|| 0., f32::max)
    })
}

/// Ignore exposure and ink contrast, but keep the location of the
/// counter within the cell. Use the median across installed faces to
/// avoid picking an accidental match to a single family.
pub(crate) fn digit_evidence(cell: &GrayImage, digit: char) -> f32 {
    let (w, h) = cell.dimensions();
    let n = (w * h) as f32;
    let avg = cell.iter().map(|&v| v as f32).sum::<f32>() / n;
    let observed = cell.iter().map(|&v| v as f32 - avg).collect::<Vec<_>>();
    let power = observed.iter().map(|v| v * v).sum::<f32>();
    let compare = |glyph: &GrayImage| {
        let sample = mask_sample(glyph, w - 1, h);
        let mut pad = GrayImage::new(w + 2, h);
        imageops::replace(&mut pad, &sample, 1, 0);
        let mask = imageops::blur(&pad, (h as f32 * 0.042).clamp(0.8, 1.6));
        (0..=2)
            .map(|shift| {
                let (mut dot, mut sum, mut sq) = (0., 0., 0.);
                for (a, b) in observed
                    .chunks_exact(w as usize)
                    .zip(mask.as_raw().chunks_exact(w as usize + 2))
                {
                    for (&v, &g) in a.iter().zip(&b[shift..]) {
                        let k = g as f32;
                        dot += k * v;
                        sum += k;
                        sq += k * k;
                    }
                }
                dot / ((sq - sum * sum / n) * power).max(1.).sqrt()
            })
            .fold(0., f32::max)
    };
    let mut scores = [
        "Arial",
        "Segoe UI",
        "Calibri",
        "Verdana",
        "Arial Black",
        "Impact",
        "Bahnschrift",
    ]
    .par_iter()
    .filter(|&&f| installed(f))
    .filter_map(|&f| {
        let c = Clip {
            font: f.into(),
            text: digit.to_string(),
            bold: true,
            size: 64.,
            ..Default::default()
        };
        crate::compose::proof(&c, &Finish::default())
            .ok()
            .map(|mask| compare(&mask))
    })
    .collect::<Vec<_>>();
    median(&mut scores)
}

fn match_face(text: &str, row: &Row, p: &Project, layer: &Clip) -> Result<Fit> {
    // Perspective compresses the whole line. Charging the full price for
    // this stretch makes a narrow sign select overlapping bold italics.
    let graded = layer.plane.as_ref().is_some_and(|v| v.atlas.graded_paper);
    let compact = graded && registration::condensed(text, row);
    let wide = if graded && !compact {
        registration::spaced_capitals(text, row).map(|v| v.0)
    } else {
        None
    };
    let (aspect_cost, spacing_cost) = if wide.is_some() {
        (0.012, 0.045)
    } else if compact {
        (0.006, 0.035)
    } else if graded {
        (0.012, 0.34)
    } else {
        (0.15, 0.052)
    };
    let img = row.reference();
    let (w, h) = (
        img.width() as f32 / row.scale,
        img.height() as f32 / row.scale,
    );
    let target = imageops::resize(
        &img,
        (w * (48. / h).min(1.)).round().clamp(3., 900.) as u32,
        h.min(48.).round().max(3.) as u32,
        imageops::FilterType::Triangle,
    );
    let similarity = |ink: &GrayImage| {
        if !compact && wide.is_none() {
            return score(ink, &target);
        }
        let (w, h) = target.dimensions();
        let blurred = imageops::blur(&mask_sample(ink, w, h), (h as f32 * 0.042).clamp(0.8, 1.6));
        shape_score(&blurred, &target)
    };
    // Repeated title/price slots. Confirm the actual new reading with a
    // fresh raster; a similar colour and height alone are not a match.
    let shape = |s: &str| {
        s.chars()
            .map(|c| if c.is_numeric() { '#' } else { c })
            .collect::<String>()
    };
    let key = shape(text);
    for prev in p
        .clips
        .iter()
        .rev()
        .filter(|v| v.parent == layer.parent && v.id != layer.id && v.finish.is_some())
        .take(36)
    {
        let fx = prev.finish.as_ref().unwrap();
        if fx.similarity < 0.73
            || prev.plane.is_some() != layer.plane.is_some()
            || (fx.height_ratio * prev.size as f32 - h).abs() > 2.1
            || dist(rgb(&prev.ink_color).map(f32::from), row.ink) > 32.
            || key != shape(&prev.original)
        {
            continue;
        }
        let mut label = prev.clone();
        label.text = text.to_owned();
        if let Ok(glyph) = if crate::compose::enabled(layer) {
            crate::compose::proof(&label, fx)
        } else {
            face(&label, fx).map(|a| a.0)
        } {
            let stretch = w / h * glyph.height() as f32 / glyph.width() as f32;
            let value = similarity(&glyph)
                - stretch.ln().abs() * aspect_cost
                - (fx.tracking.abs() / prev.size as f32) * spacing_cost;
            if value > 0.76f32.max(fx.similarity - 0.082) && (stretch - fx.stretch).abs() < 0.062 {
                return Ok(Fit {
                    font: prev.font.clone(),
                    bold: prev.bold,
                    weight: fx.weight,
                    italic: fx.italic,
                    size: prev.size as f32,
                    tracking: fx.tracking,
                    stretch,
                    value,
                });
            }
        }
    }
    let (cjk, families) = common_faces(text);
    let test_slant = !graded && !cjk && text.chars().filter(char::is_ascii_alphabetic).count() >= 2;
    let mut choices = families
        .iter()
        .filter(|&&f| installed(f))
        .flat_map(|&f| {
            [
                (f, false, false, None),
                (f, true, false, None),
                (f, false, true, None),
                (f, true, true, None),
            ]
        })
        .filter(|&(_, _, italic, _)| !italic || test_slant)
        .collect::<Vec<_>>();
    // Use a family and a numeric weight. A named variable-font instance
    // may exist in GDI yet silently select a fallback family in DirectWrite.
    if cjk {
        for &name in &[
            "Noto Serif SC",
            "Noto Sans SC",
            "Source Han Serif SC",
            "Source Han Sans SC",
        ] {
            if installed(name) {
                for weight in [200, 300, 500] {
                    choices.push((name, false, false, Some(weight)));
                }
            }
        }
    }
    let count = unicode_segmentation::UnicodeSegmentation::graphemes(text, true)
        .count()
        .saturating_sub(1)
        .max(1) as f32;
    let start = std::time::Instant::now();
    let measure = |&(font, bold, italic, weight): &(&str, bool, bool, Option<i32>),
                   native: bool| {
        let c = Clip {
            font: font.into(),
            text: text.into(),
            bold,
            finish: Some(Finish {
                italic,
                weight,
                ..Finish::default()
            }),
            size: 55.,
            ..Clip::default()
        };
        let spec = if native {
            None
        } else {
            crate::letters::Specimen::build(&c)
        };
        let (base, k) = if native {
            // The system collection may expose a different family name
            // from GDI. Shape that name with the final layout engine.
            (crate::compose::proof(&c, c.finish.as_ref()?).ok()?, 1.)
        } else if let Some(s) = &spec {
            (s.spaced(0.), s.k)
        } else {
            face(&c, c.finish.as_ref()?).ok()?
        };
        let px = (55. * k * h / base.height() as f32).round().clamp(4., 384.);
        let gap = ((w - base.width() as f32 * h / base.height() as f32) / count)
            .clamp(-0.12 * px, 0.65 * px);
        let mut best: Option<Fit> = None;
        let mut tried = vec![];
        let gaps = if let Some(space) = wide {
            let step = space * px;
            [0., 0.55 * step, 0.85 * step, 1.15 * step, 1.45 * step]
        } else if compact {
            [0., 0.05 * px, 0.1 * px, -0.03 * px, 0.025 * px]
        } else {
            [0., gap, gap - 0.025 * px, gap + 0.025 * px, gap * 0.5]
        };
        for space in gaps {
            let tracking = (space * 2.).round() * 0.5;
            let at = (tracking * 55. * k / px).round() / k;
            if tried.contains(&at) {
                continue;
            }
            tried.push(at);
            let spaced;
            let candidate = if tracking == 0. {
                &base
            } else if let Some(s) = &spec {
                spaced = s.spaced(at);
                &spaced
            } else if native && (space == gap || cjk || compact || wide.is_some()) {
                let mut style = c.finish.clone()?;
                style.tracking = tracking * 55. / px;
                spaced = crate::compose::proof(&c, &style).ok()?;
                &spaced
            } else {
                continue;
            };
            let stretch = (w / h) * (candidate.height() as f32 / candidate.width() as f32);
            let value = similarity(candidate)
                - stretch.ln().abs() * aspect_cost
                - (tracking.abs() / px) * spacing_cost;
            if best.as_ref().is_none_or(|z| value > z.value) {
                best = Some(Fit {
                    value,
                    font: font.into(),
                    bold,
                    weight,
                    italic,
                    size: px,
                    tracking,
                    stretch,
                })
            }
        }
        best
    };
    let native = crate::compose::enabled(layer);
    // CJK families are particularly expensive to reopen through GDI, and
    // their weight substitution can disagree with the final shaped runs.
    let use_layout = native && (graded || cjk);
    let mut results = choices
        .par_iter()
        .filter_map(|v| measure(v, use_layout))
        .collect::<Vec<_>>();
    let common = start.elapsed();
    if native && !results.iter().any(|f| f.value >= 0.94) {
        // Preserve numeric weights through the same shaping path as export.
        // GDI may silently substitute a regular face for a named instance.
        let choices = &choices;
        let variants: Vec<_> = families
            .iter()
            .flat_map(|&family| {
                crate::compose::other_weights(family)
                    .into_iter()
                    .filter(move |w| !choices.iter().any(|v| v.0 == family && v.3 == Some(*w)))
                    .map(move |w| (family, w >= 700, false, Some(w)))
            })
            .collect();
        results.extend(
            variants
                .par_iter()
                .filter_map(|v| measure(v, true))
                .collect::<Vec<_>>(),
        );
    }
    let weights = start.elapsed();
    if !results.iter().any(|fit| fit.value >= 0.82) && text.chars().count() >= 2 {
        let mut extra = crate::compose::matching_families(text, w / h, families);
        // A short price handwritten on card rarely has the advance
        // widths of a typeface. Let a few installed pen faces compete on
        // the original strokes when the ordinary matches are all weak.
        if graded
            && text.len() <= 6
            && text.bytes().all(|b| b.is_ascii_digit())
            && !results.iter().any(|f| f.value >= 0.70)
        {
            for name in ["Segoe Print", "Ink Free", "Comic Sans MS", "Segoe Script"] {
                if !extra.contains(&name) && installed(name) {
                    extra.push(name);
                }
            }
        }
        let trials = extra
            .iter()
            .flat_map(|&name| {
                [
                    (name, false, false, None),
                    (name, true, false, None),
                    (name, false, true, None),
                    (name, true, true, None),
                ]
            })
            .filter(|&(_, _, slant, _)| !slant || test_slant)
            .collect::<Vec<_>>();
        results.extend(
            trials
                .par_iter()
                .filter_map(|v| measure(v, native))
                .collect::<Vec<_>>(),
        );
    }
    results.sort_by(|a, b| b.value.total_cmp(&a.value));
    let mut result = results
        .first()
        .cloned()
        .context("本机未找到可用的候选字体")?;
    result.value = f32::NEG_INFINITY;
    // Refine the three leading families at their actual raster size.
    // Hinting can move both edges of a CJK glyph by a pixel.
    let radius = if cjk && native && !graded { 2 } else { 1 };
    let trials = results
        .iter()
        .take(3)
        .flat_map(|fit| {
            (-radius..=radius)
                .map(move |d| fit.size + d as f32)
                .filter(|v| *v >= 4.)
                .map(move |s| (fit, s))
        })
        .collect::<Vec<_>>();
    let coarse = start.elapsed();
    let exact = trials
        .into_par_iter()
        .map(|(fit, size)| -> Result<Fit> {
            let c = Clip {
                font: fit.font.clone(),
                text: text.into(),
                bold: fit.bold,
                size: size as f64,
                ..Clip::default()
            };
            let mut best = fit.clone();
            best.value = f32::NEG_INFINITY;
            let mut f = Finish {
                italic: fit.italic,
                weight: fit.weight,
                ..Finish::default()
            };
            let mut spacing = vec![0., fit.tracking, fit.tracking - 0.5, fit.tracking + 0.5];
            if count == 1. && text.chars().count() == 1 {
                spacing.truncate(1);
            }
            let mut index = 0;
            while index < spacing.len() {
                let tracking = spacing[index];
                index += 1;
                if spacing[..index - 1]
                    .iter()
                    .any(|v| (*v - tracking).abs() < 0.025)
                {
                    continue;
                }
                f.tracking = tracking;
                let ink = if native {
                    crate::compose::proof(&c, &f).or_else(|_| face(&c, &f).map(|r| r.0))?
                } else {
                    face(&c, &f)?.0
                };
                if native && index == 1 && count > 1. {
                    // Estimate spacing again using the native, kerned run at
                    // its final size. Whole-pixel rounding accumulates across
                    // the line, especially for tightly tracked subtitles.
                    let gap = ((w - ink.width() as f32) / count).clamp(-0.12 * size, 0.65 * size);
                    spacing.push(gap);
                }
                let stretch = (w / h) * ink.height() as f32 / ink.width() as f32;
                let value = similarity(&ink)
                    - stretch.ln().abs() * aspect_cost
                    - (tracking.abs() / size) * spacing_cost;
                if value > best.value {
                    best = Fit {
                        value,
                        size,
                        tracking,
                        stretch,
                        ..fit.clone()
                    };
                }
            }
            Ok(best)
        })
        .collect::<Result<Vec<_>>>()?;
    if std::env::var_os("FRAMEWEFT_PROFILE").is_some() {
        eprintln!(
            "Font search families/weights/fallback/fine (ms) {}/{}/{}/{}",
            common.as_millis(),
            (weights - common).as_millis(),
            (coarse - weights).as_millis(),
            (start.elapsed() - coarse).as_millis()
        );
    }
    for fit in exact {
        if fit.value > result.value {
            result = fit;
        }
    }
    Ok(result)
}
pub(crate) fn installed(name: &str) -> bool {
    use std::sync::{Mutex, OnceLock};
    use windows::{Win32::Graphics::Gdi::*, core::HSTRING};
    static FONTS: OnceLock<Mutex<std::collections::HashMap<String, bool>>> = OnceLock::new();
    let mut cache = FONTS.get_or_init(Default::default).lock().unwrap();
    if let Some(&v) = cache.get(name) {
        return v;
    }
    let mut buf = [0u16; 128];
    // SAFETY: temporary DC, selected font restored before handle release.
    unsafe {
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return false;
        }
        let font = CreateFontW(
            -24,
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            ANTIALIASED_QUALITY,
            0,
            &HSTRING::from(name),
        );
        let prev = SelectObject(dc, HGDIOBJ(font.0));
        let _ = GetTextFaceW(dc, Some(&mut buf));
        SelectObject(dc, prev);
        let _ = DeleteObject(HGDIOBJ(font.0));
        let _ = DeleteDC(dc);
    }
    let face =
        String::from_utf16_lossy(&buf[..buf.iter().position(|c| *c == 0).unwrap_or(buf.len())]);
    let valid = face.eq_ignore_ascii_case(name)
        || matches!(
            (name, face.as_str()),
            ("Microsoft YaHei", "微软雅黑")
                | ("DengXian", "等线")
                | ("SimSun", "宋体")
                | ("KaiTi", "楷体")
                | ("SimHei", "黑体")
                | ("Yu Gothic", "游ゴシック")
                | ("MS Gothic", "ＭＳ ゴシック")
                | ("Microsoft JhengHei", "微軟正黑體")
        );
    cache.insert(name.to_string(), valid);
    valid
}

// Estimate optical softness from the transition width and solve the
// *directional* dark residual outside the alphabet separately. A symmetric
// dark rim is not a second copy of the shadow.
// A horizon or a roof can darken the entire lower half of a word. For
// real drop shadows the displaced strokes also predict the contrast
// *within* small neighbourhoods. Remove each neighbourhood's mean before
// measuring that relation, so a large light-to-dark step cannot explain it.
fn shadow_detail(
    ext: &GrayImage,
    samples: &[(usize, f32)],
    height: f32,
    graded: bool,
    (dx, dy, opacity, blur): (i32, i32, f32, f32),
) -> bool {
    let shape = imageops::blur(ext, blur);
    let (w, h) = (shape.width() as usize, shape.height() as usize);
    let side = (height * 0.27).round().clamp(7., 36.) as usize;
    let cols = w.div_ceil(side);
    let mut blocks = vec![[0f32; 6]; cols * h.div_ceil(side)];
    for &(i, value) in samples {
        let (x, y) = (i % w, i / w);
        let a = shape
            .get_pixel_checked((x as i32 - dx) as u32, (y as i32 - dy) as u32)
            .map_or(0., |p| p[0] as f32 / 255.);
        let block = &mut blocks[y / side * cols + x / side];
        for (sum, v) in block
            .iter_mut()
            .zip([1., a, value, a * a, a * value, value * value])
        {
            *sum += v;
        }
    }
    let (mut power, mut cross, mut energy) = (0., 0., 0.);
    let (mut fall, mut area) = (0., 0.);
    for [n, a, v, aa, av, vv] in blocks {
        fall += av - 0.07 * a;
        area += aa;
        if n < 5. || aa - a * a / n < 0.01 * n {
            continue;
        }
        power += aa - a * a / n;
        cross += av - a * v / n;
        energy += vv - v * v / n;
    }
    // A bright digit on dark blue enamel also has a darker fringe than
    // its interior. A shadow must actually darken the underlying paper.
    let drop = (fall / area.max(0.01)).clamp(0., 1.);
    // A sloping board includes highlights and dark cast shadows at
    // the same height. For an appreciable displacement the local
    // regression must explain the dark side within the blocks, even
    // if it is faint compared with the light at the top of the board.
    let displaced = graded
        && drop > 0.02
        && dy > 0
        && (dx * dx + dy * dy) as f32 > (height * 0.12).powi(2)
        && cross * cross > 0.16 * power * energy
        && cross > 0.22 * power;
    (displaced || (2. * fall - area * drop) * drop > 0.0048 * samples.len() as f32)
        && power > 0.
        && cross > 0.35 * opacity * power
        && cross * cross > 0.08 * power * energy
}

fn finish(row: &Row, fit: &Fit, c: &mut Clip) {
    let Row {
        w,
        h,
        ref raw,
        ink,
        bg,
        scale,
        ..
    } = *row;
    let [l, t, r, b] = row.bounds;
    let (iw, ih) = ((r - l) as f32, (b - t) as f32);
    let mask = &row.mask;
    let mut fx = Finish {
        ink_box: true,
        italic: fit.italic,
        weight: fit.weight,
        tracking: fit.tracking,
        stretch: if c.plane.as_ref().is_some_and(|p| p.atlas.graded_paper) {
            fit.stretch.clamp(0.25, 2.1)
        } else if fit.value < 0.60 {
            fit.stretch.clamp(0.78, 1.22)
        } else {
            fit.stretch.clamp(0.36, 2.1)
        },
        height_ratio: (ih / scale / fit.size).clamp(0., 1.9),
        samples: row.views,
        similarity: fit.value.clamp(0., 1.),
        ..Finish::default()
    };
    c.size = fit.size as f64;
    c.width = (iw / scale).max(2.) as f64;
    c.bold = fit.bold;
    c.font = fit.font.clone();
    c.color = hex(ink);
    c.ink_color = c.color.clone();
    c.tolerance = row.tol as f64;
    let mut d = vec![1000f32; w * h];
    for (i, &v) in mask.as_raw().iter().enumerate() {
        if v >= 128 {
            d[i] = 0.
        }
    }
    for i in 0..d.len() {
        if i >= w {
            d[i] = d[i].min(d[i - w] + 1.);
            if i % w > 0 {
                d[i] = d[i].min(d[i - w - 1] + 1.41)
            }
            if i % w + 1 < w {
                d[i] = d[i].min(d[i - w + 1] + 1.41)
            }
        }
        if i % w > 0 {
            d[i] = d[i].min(d[i - 1] + 1.)
        }
    }
    for i in (0..d.len()).rev() {
        if i + w < d.len() {
            d[i] = d[i].min(d[i + w] + 1.);
            if i % w > 0 {
                d[i] = d[i].min(d[i + w - 1] + 1.41)
            }
            if i % w + 1 < w {
                d[i] = d[i].min(d[i + w + 1] + 1.41)
            }
        }
        if i % w + 1 < w {
            d[i] = d[i].min(d[i + 1] + 1.)
        }
    }
    let light = luma(ink) > luma(bg);
    let radius = (ih * 0.105).round().clamp(3., 17.) as usize;
    let mut edges = vec![vec![]; radius + 2];
    let mut gradients = vec![];
    for (i, &z) in d.iter().enumerate() {
        // A line as wide as the search radius still needs an exterior
        // sample to distinguish its last pixel from the background.
        if z < edges.len() as f32 {
            edges[z.floor() as usize].push(raw[i])
        }
        if z == 0. && i > w && i + 1 + w < d.len() {
            for j in [i - 1, i + 1, i - w, i + w] {
                if d[j] > 0. {
                    gradients.push((luma(raw[i]) - luma(raw[j])).abs())
                }
            }
        }
    }
    let base = luma(bg).max(15.);
    let mut stroke = 0;
    let mut shade = [0.; 3];
    if light {
        for (j, v) in edges.iter().enumerate().take(radius + 1).skip(1) {
            if v.len() < 6 {
                break;
            }
            let mut lumas = v.iter().map(|&p| luma(p)).collect::<Vec<_>>();
            let high = *lumas
                .select_nth_unstable_by(v.len() * 3 / 4, f32::total_cmp)
                .1;
            if high > base * 0.47 && j > 1 {
                break;
            }
            let mut c = v.clone();
            c.sort_by(|&a, &b| luma(a).total_cmp(&luma(b)));
            let col = middle(&c[..(v.len() * 2 / 3).max(1)]);
            if luma(col) < base * 0.69
                && (high < base * 0.77 || j == 1 && luma(middle(v)) < base * 0.49)
            {
                stroke = j;
                if j == 1 || shade == [0.; 3] || luma(col) < luma(shade) {
                    shade = col
                }
            }
        }
    }
    // On a dark live background a dark outline can be only a few
    // levels darker. Look for a coherent colour ring and a return to
    // background chroma instead of testing a fixed luminance ratio.
    if c.plane.is_none() && ih >= 17. {
        if let Some((width, tone)) = solid::keyline(&edges, ink) {
            stroke = width;
            shade = tone;
        }
    } else if light && stroke == 0 && ih >= 17. && edges.len() > 4 && edges[2].len() > 24 {
        let ring = middle(&edges[2]);
        let outer = middle(&edges[radius]);
        let chroma = |a: Color| a.map(|v| v - luma(a));
        let separation = dist(chroma(outer), chroma(ring));
        if luma(ink) - luma(ring) > 110.
            && luma(ring) < 62.
            && (luma(outer) - luma(ring) > 7. || separation > 6. && luma(outer) + 5. > luma(ring))
            && edges[2].iter().filter(|&&v| dist(v, ring) < 48.).count() * 2 > edges[2].len()
        {
            stroke = 2;
            shade = ring;
        }
    }
    let correction = if stroke >= 2 && ih > 58. { 0.47 } else { 0. };
    let width = ((stroke as f32 - correction) / scale)
        .round()
        .clamp(0., 32.);
    c.outline = width as i64;
    fx.stroke_color = hex(shade);
    let contrast = if stroke > 0 {
        luma(ink) - luma(shade)
    } else {
        (luma(ink) - base).abs()
    };
    if !gradients.is_empty() {
        let a = gradients.len() * 7 / 10;
        let slope = *gradients.select_nth_unstable_by(a, f32::total_cmp).1;
        let noise = if contrast < crate::reading::ink::faded::FAINT_RANGE
            && c.plane.as_ref().is_some_and(|a| a.atlas.graded_paper)
        {
            (0.10 * contrast).clamp(2., 8.)
        } else {
            8.
        };
        let sigma = contrast * 0.4 / slope.max(noise);
        fx.softness = ((sigma * sigma - 0.45).max(0.))
            .sqrt()
            .min(ih * 0.05)
            .min(4.)
            / scale;
        fx.softness = fx.softness.min(9.);
    }
    c.shadow = false;
    if light && base > 18. {
        let max = (ih * 0.16).clamp(3., 22.) as i32;
        // With raised lettering on a shaded sign the dark side is
        // measured against the nearby substrate. A single mean makes a
        // bright edge of the plate vote against the same cast shadow.
        let ramp = c
            .plane
            .as_ref()
            .filter(|p| p.atlas.graded_paper)
            .and_then(|_| crate::surface::Ground::estimate(raw, w, h, 0));
        let shadow: Vec<_> = d
            .iter()
            .enumerate()
            .filter(|(_, z)| **z > stroke as f32 + 0.5 && **z <= (max as usize + stroke + 1) as f32)
            .map(|(i, _)| {
                let local = ramp.as_ref().map_or(base, |paper| {
                    luma(paper.at(
                        ((i % w) as f32 + 0.5) / w as f32,
                        ((i / w) as f32 + 0.5) / h as f32,
                    ))
                    .max(15.)
                });
                (i, ((local - luma(raw[i])) / local).clamp(-0.28, 1.))
            })
            .collect();
        // Measure the *shape* of a shadow, allowing for the local black
        // level. Dark scenery alone otherwise makes a large displaced copy
        // of the lettering seem like a good fit.
        let step = (shadow.len() / 1600).max(1);
        let samples = shadow.len().div_ceil(step).max(1) as f32;
        let mean = shadow.iter().step_by(step).map(|p| p.1).sum::<f32>() / samples;
        let variance = shadow
            .iter()
            .step_by(step)
            .map(|p| (p.1 - mean).powi(2))
            .sum::<f32>()
            / samples;
        let ext = GrayImage::from_fn(w as u32, h as u32, |x, y| {
            Luma([if d[y as usize * w + x as usize] <= stroke as f32 + 0.25 {
                255
            } else {
                0
            }])
        });
        let mut best = (0f32, 0, 0, 0f32, 0f32);
        let mut passes = vec![
            0.65f32,
            (ih * 0.032).clamp(1.4, 7.),
            (ih * 0.064).clamp(2.2, 10.),
        ];
        passes.dedup_by(|a, b| (*a - *b).abs() < 0.5);
        for blur in passes {
            let soft = imageops::blur(&ext, blur);
            let score = |dx: i32, dy: i32| {
                let (mut cross, mut sum, mut square) = (0., 0., 0.);
                for &(i, s) in shadow.iter().step_by(step) {
                    let u = (i % w) as i32 - dx;
                    let j = (i / w) as i32 - dy;
                    if u < 0 || j < 0 || u >= w as i32 || j >= h as i32 {
                        continue;
                    }
                    let alpha = soft.as_raw()[j as usize * w + u as usize] as f32 / 255.;
                    cross += (s - mean) * alpha;
                    sum += alpha;
                    square += alpha * alpha;
                }
                let power = square - sum * sum / samples;
                let a = (cross / power.max(0.01)).clamp(0., 1.);
                ((2. * cross - power * a) * a / samples, dx, dy, a, blur)
            };
            let stride = (max / 6).max(1);
            for dx in (-max..=max).step_by(stride as usize) {
                for dy in (-max..=max).step_by(stride as usize) {
                    let cur = score(dx, dy);
                    if cur.0 > best.0 {
                        best = cur
                    }
                }
            }
            let (_, u, v, _, _) = best;
            for dx in u - stride..=u + stride {
                for dy in v - stride..=v + stride {
                    let cur = score(dx, dy);
                    if cur.0 > best.0 {
                        best = cur
                    }
                }
            }
        }
        let (reduction, x, y, alpha, blur) = best;
        if reduction > 0.0048_f32.max(variance * 0.15)
            && alpha > 0.17
            && !(c.plane.is_none() && x == 0 && y == 0 && blur <= stroke as f32)
            && (x.abs() + y.abs() >= 3 || ih < 29. || blur > 0.9 && reduction > 0.009)
            && shadow_detail(&ext, &shadow, ih, ramp.is_some(), (x, y, alpha, blur))
        {
            c.shadow = true;
            fx.shadow_x = x as f32 / scale;
            fx.shadow_y = y as f32 / scale;
            fx.shadow_opacity = alpha;
            fx.shadow_blur = blur / scale;
        }
    }
    // Model the displaced silhouette separately. A large symmetric dilation
    // loses the background between characters and still clips a soft shadow.
    c.ink_tail = Some(if c.shadow {
        [fx.shadow_x, fx.shadow_y, fx.shadow_blur].map(|v| v.clamp(-96., 96.))
    } else {
        [0.; 3]
    });
    c.halo = (width
        + if c.shadow {
            2.55
        } else {
            (ih / scale * 0.081).clamp(3., 6.)
        }
        + fx.softness * 1.35)
        .min(16.) as f64;
    c.finish = Some(fx)
}

// A ruled label needs a different fit from an unframed line. Look
// for a coherent, double-sided ridge on *each* side, with matching
// polarity, before treating anything as a frame. Coordinates are in
// an orthogonal tangent chart so small CTC corner errors do not
// produce severe shear in a distant marking.
pub(crate) fn ruled(im: &RgbaImage, q: Quad) -> Option<Quad> {
    let (iw, ih) = im.dimensions();
    let v = sized(q, iw as f32, ih as f32);
    let [w, h] = size(v);
    if !(15.0..=164.).contains(&h) || !(0.85..=5.2).contains(&(w / h)) {
        return None;
    }
    let [cx, cy] = [0, 1].map(|i| v.iter().map(|a| a[i]).sum::<f32>() / 4.);
    let dx = v[1][0] - v[0][0] + v[2][0] - v[3][0];
    let dy = v[1][1] - v[0][1] + v[2][1] - v[3][1];
    let (s, c) = dy.atan2(dx).sin_cos();
    let at = |x: f32, y: f32| [cx + x * c - y * s, cy + y * c + x * s];
    let r = (h.min(w) * 0.085).clamp(1.7, 6.);
    let probe = |axis: usize, sign: f32, polarity: f32| {
        let (extent, span) = if axis == 0 { (w, h) } else { (h, w) };
        let mut best = (0., 0., 0.);
        for k in -16..=16 {
            let lean = k as f32 * 0.027 * (h / span).min(1.);
            let mut base = extent * 0.29;
            while base <= extent * 0.64 {
                let mut score = 0.;
                let mut seen = 0;
                let mut outside = 0;
                for n in -9..=9 {
                    let z = span * 0.031 * n as f32;
                    let sample = |off: f32| {
                        let t = (base + off) * sign + lean * z;
                        let pos = if axis == 0 { at(t, z) } else { at(z, t) };
                        luma(crate::ocr::rgb(im, pos))
                    };
                    let a = sample(0.);
                    let inner = (sample(-r) - a) * polarity;
                    let outer = (sample(r) - a) * polarity;
                    seen += i32::from(inner > 12.);
                    outside += i32::from(outer > 5.);
                    score += inner.clamp(-28., 58.) + 0.5 * outer.clamp(-40., 38.);
                }
                score = score / 19. - 17. * (base / extent - 0.45).abs();
                if seen >= 13 && outside >= 10 && score > best.0 {
                    best = (score, sign * base, lean)
                }
                base += 0.5;
            }
        }
        best
    };
    let mut best = None;
    let mut peak = 0.;
    for polarity in [1., -1.] {
        let mut edges = [(0., 0., 0.); 4];
        for i in 0..4 {
            edges[i] = probe(i / 2, if i % 2 == 0 { -1. } else { 1. }, polarity);
            if edges[i].0 < 12. {
                break;
            }
        }
        if edges.iter().any(|a| a.0 < 12.) {
            continue;
        }
        let score = edges.iter().map(|a| a.0).sum::<f32>() / 4.;
        if score < 23. || score <= peak {
            continue;
        }
        let [l, r, t, b] = edges;
        if (l.2 - r.2).abs() > 0.21
            || (t.2 - b.2).abs() > 0.17
            || (r.1 + l.1).abs() > w * 0.30
            || (b.1 + t.1).abs() > h * 0.30
        {
            continue;
        }
        let x = (l.2 + r.2) * 0.5;
        let y = (t.2 + b.2) * 0.5;
        let vertex = |u: f32, v: f32| {
            let a = (u + x * v) / (1. - x * y);
            let [i, j] = at(a, v + y * a);
            [i / iw as f32, j / ih as f32]
        };
        let p = [
            vertex(l.1, t.1),
            vertex(r.1, t.1),
            vertex(r.1, b.1),
            vertex(l.1, b.1),
        ];
        if crate::plane::valid(p) {
            best = Some(p);
            peak = score;
        }
    }
    best
}

pub(crate) fn image_quad(c: &Clip, t: i64, w: u32, h: u32) -> Result<Quad> {
    if let Some(a) = &c.plane {
        return Ok(a.at(c.local(t)).context("请在文字可见的画面匹配排版")?.q);
    }
    let g = c.word_pose(t).axes(w, h);
    // Rectify upright screen text at exact source pixel centres. A
    // fractional OCR rectangle otherwise adds an artificial low pass
    // and biases the estimated border, softness and one-pixel baseline.
    if g.s.abs() < 1e-7 && g.c > 0. {
        let x = (g.x - g.a).round();
        let y = (g.y - g.b).round();
        let a = (g.x + g.a).round();
        let b = (g.y + g.b).round();
        return Ok([[x, y], [a, y], [a, b], [x, b]]
            .map(|[x, y]| [(x / w as f64) as f32, (y / h as f64) as f32]));
    }
    Ok(CORNERS.map(|[x, y]| {
        let (u, v) = (x as f64 * g.a, y as f64 * g.b);
        [
            ((g.x + g.c * u - g.s * v) / w as f64) as f32,
            ((g.y + g.s * u + g.c * v) / h as f64) as f32,
        ]
    }))
}
// A batch of editorial decisions often samples the same GOP dozens of
// times (style, before and after each line). Decode chronologically and
// keep only the local crops. No media or pixels are persisted in the index.
#[derive(Default)]
pub struct Strip {
    origin: [u32; 2],
    frames: std::collections::BTreeMap<i64, std::sync::Arc<RgbaImage>>,
}
impl Strip {
    fn source(
        &self,
        p: &Project,
        c: &Clip,
        t: i64,
        media: &mut Media,
    ) -> Result<std::sync::Arc<RgbaImage>> {
        if self.frames.is_empty() {
            return media.source(p, c, t);
        }
        Ok(self.frames.get(&t).context("缺少字形取样")?.clone())
    }
    fn map(&self, q: Quad, dims: (u32, u32), frame: &RgbaImage) -> Quad {
        if self.frames.is_empty() {
            return q;
        }
        q.map(|[x, y]| {
            [
                (x * dims.0 as f32 - self.origin[0] as f32) / frame.width() as f32,
                (y * dims.1 as f32 - self.origin[1] as f32) / frame.height() as f32,
            ]
        })
    }
}
pub fn prepare(
    p: &Project,
    actions: &[Value],
    mut update: impl FnMut(f64) -> Result<()>,
) -> Result<Vec<Strip>> {
    let mut out: Vec<_> = actions.iter().map(|_| Strip::default()).collect();
    if actions.len() < 2
        || actions
            .iter()
            .any(|a| a["op"] != "set" && a["op"] != "patch")
    {
        return Ok(out);
    }
    let mut patches = actions.iter().filter(|v| v["op"] == "patch");
    let Some(first) = patches.next() else {
        return Ok(out);
    };
    if first["id"] == "$last" || patches.any(|a| a["id"] != first["id"]) {
        return Ok(out);
    }
    let c = p.clip(&text(first, "id")?)?;
    let asset = p.asset(&c.asset)?;
    let (w, h) = fit(p, asset);
    let mut schedule = std::collections::BTreeMap::new();
    let mut budget = 112usize << 20;
    for (i, v) in actions.iter().enumerate() {
        if v["op"] != "patch"
            || v["fitStyle"] != true
            || v["projected"] == true
            || v["manual"] == true
        {
            continue;
        }
        let (start, end) = (
            num(v, "start", c.start).max(c.start),
            num(v, "end", c.end()).min(c.end()),
        );
        if start >= end {
            continue;
        }
        let t = num(v, "t", start).clamp(start, end - 1);
        let r = serde_json::from_value::<[f64; 4]>(v["rect"].clone())?;
        if !valid_rect(r) {
            continue;
        }
        let [x, y, a, b] = pixels_dims(r, w, h);
        let pad = if v["moving"] == true {
            let mut path: Vec<(i64, Quad)> =
                serde_json::from_value(v.get("path").cloned().unwrap_or_else(|| json!([])))?;
            if path.is_empty() {
                continue;
            }
            path.sort_by_key(|e| e.0);
            let reference = position(&path, num(v, "t", t));
            let edges = v["neighbors"].as_array().is_some_and(|a| !a.is_empty());
            let mut margin = if edges { 82 } else { 4 };
            let limits = [start, end - 1];
            for n in (t - 2..=t + 2).chain(limits.into_iter().filter(|_| edges)) {
                for (a, b) in reference.iter().zip(position(&path, n)) {
                    for (i, dim) in [w, h].iter().enumerate() {
                        margin = margin.max(
                            (if edges { 82 } else { 4 })
                                + ((a[i] - b[i]).abs().min(1.) * *dim as f32).ceil() as u32,
                        );
                    }
                }
            }
            margin
        } else if v["neighbors"].as_array().is_some_and(|a| !a.is_empty()) {
            82 + ((b as f64 * 0.2).ceil() as u32)
        } else {
            3
        };
        let pad = pad.max((b / 4).clamp(3, 12) + 1);
        let (u, s) = (x.saturating_sub(pad), y.saturating_sub(pad));
        let (aw, ah) = ((x + a + pad).min(w) - u, (y + b + pad).min(h) - s);
        let mut frames = (t - 2..=t + 2)
            .filter(|n| (start..end).contains(n))
            .collect::<Vec<_>>();
        if let Some(v) = v["neighbors"].as_array() {
            for n in v.iter().filter_map(|v| v.as_i64()).take(2) {
                if c.active(n) && (n == start - 1 || n == end) {
                    frames.extend([n, n.clamp(start, end - 1)])
                }
            }
        }
        if v["neighbors"].as_array().is_some_and(|a| a.len() == 2)
            && end - start <= p.rate().frames(1)
        {
            let mid = start + (end - start) / 2;
            frames.extend((mid - 2).max(start)..(mid + 3).min(end));
        }
        frames.sort_unstable();
        frames.dedup();
        let size = 4 * aw as usize * ah as usize * frames.len();
        if budget < size || aw == 0 || ah == 0 {
            continue;
        }
        budget -= size;
        out[i].origin = [u, s];
        for n in frames {
            schedule
                .entry(n)
                .or_insert_with(Vec::new)
                .push((i, u, s, aw, ah));
        }
    }
    let total = schedule.len();
    let mut media = Media::linear();
    for (n, (f, areas)) in schedule.into_iter().enumerate() {
        update(n as f64 / total as f64)?;
        let frame = media.source(p, c, f)?;
        for (i, x, y, w, h) in areas {
            let crop = imageops::crop_imm(&*frame, x, y, w, h).to_image();
            out[i].frames.insert(f, std::sync::Arc::new(crop));
        }
    }
    Ok(out)
}
fn pixels_dims([x, y, a, b]: [f64; 4], w: u32, h: u32) -> [u32; 4] {
    [
        (x * w as f64) as u32,
        (y * h as f64) as u32,
        (a * w as f64).ceil() as u32,
        (b * h as f64).ceil() as u32,
    ]
}

fn estimate(
    p: &Project,
    c: &mut Clip,
    t: i64,
    original: &str,
    adjust: bool,
    auto_tilt: bool,
    media: &mut Media,
    strip: &Strip,
) -> Result<Option<GrayImage>> {
    let src = p.clip(&c.parent)?;
    ensure!(
        c.kind == "patch" && src.active(t) && c.applies(t),
        "请在改字范围内选一帧清晰原字"
    );
    let frame = strip.source(p, src, t, media)?;
    let (iw, ih) = fit(p, p.asset(&src.asset)?);
    let q = image_quad(c, t, iw, ih)?;
    let mut offset = if c.plane.is_none() && c.word_pose(t).tilt == 0. {
        let xy = c.word_pose(t).center(iw, ih);
        let a = rect_center(q);
        [a[0] * iw as f64 - xy[0], a[1] * ih as f64 - xy[1]]
    } else {
        [0., 0.]
    };
    let [sw, sh] = size(sized(q, iw as f32, ih as f32));
    let scale = (1360. / sw).min(280. / sh).min(1.);
    let (w, h) = ((sw * scale).round() as usize, (sh * scale).round() as usize);
    ensure!(w >= 4 && h >= 5, "原字太小");
    let q = strip.map(q, (iw, ih), &frame);
    let mut views = vec![tile(&frame, q, w, h)];
    // On faint lettering a change in illumination can exceed the entire
    // stroke signal. A temporal RGB median would erase the reference ink.
    let graded = c.plane.as_ref().is_some_and(|v| v.atlas.graded_paper);
    let faint =
        graded && crate::surface::Ground::estimate(&views[0], w, h, 0).is_some_and(|g| g.faint());
    for n in [t - 2, t + 2, t - 1, t + 1] {
        if faint || views.len() >= 3 {
            break;
        }
        if !c.active(n) || !c.applies(n) || !src.active(n) {
            continue;
        }
        let rect = image_quad(c, n, iw, ih)?;
        let cur = strip.source(p, src, n, media)?;
        let a = tile(&cur, strip.map(rect, (iw, ih), &cur), w, h);
        let err = a
            .iter()
            .zip(&views[0])
            .map(|(&x, &y)| (luma(x) - luma(y)).abs().min(100.))
            .sum::<f32>()
            / (w * h) as f32;
        if err < 21. {
            views.push(a)
        }
    }
    if let Some(a) = c.plane.as_ref().filter(|a| a.atlas.paint_area.is_some()) {
        a.atlas.isolate_paint(&mut views, w, h)?;
    }
    let framed = c.plane.as_ref().is_some_and(|a| a.method == "panel");
    let (views, sw, sh) = if framed && h > 12 {
        let r = (h.min(w) as f32 * 0.093).round().max(1.) as usize;
        let views = views
            .into_iter()
            .map(|tile| {
                tile.chunks_exact(w)
                    .skip(r)
                    .take(h - 2 * r)
                    .flat_map(|a| a[r..w - r].iter().copied())
                    .collect()
            })
            .collect();
        (views, w - r * 2, h - r * 2)
    } else {
        (views, w, h)
    };
    let timer = std::time::Instant::now();
    let mut row = Row::measure(views, sw, sh, scale)?;
    if graded {
        row.on_paper();
    }
    let mut text = original.trim().to_owned();
    if text.is_empty() {
        // Logos and individual digits need some background on both sides
        // of the line. Compare alternate margins in one CTC batch.
        let map = H::new(q);
        let mut lines = [0f32, 0.08, -0.08, 0.17].map(|pad| crate::ocr::Line {
            quad: CORNERS.map(|[a, b]| {
                map.at(
                    a * (1. + pad * (sh as f32 / sw as f32).min(1.)),
                    b * (1. + pad),
                )
            }),
            ..Default::default()
        });
        crate::ocr::acquire()?
            .as_mut()
            .unwrap()
            .recognize(&frame, &mut lines)?;
        let merit = |l: &crate::ocr::Line| {
            let count = l.text.chars().filter(|c| c.is_alphanumeric()).count();
            l.confidence
                + 0.047 * (lines.iter().filter(|z| z.text == l.text).count() as f32)
                + 0.052 * count.min(3) as f32
                - if count == 0 { 0.75 } else { 0. }
        };
        text = lines
            .iter()
            .max_by(|a, b| merit(a).total_cmp(&merit(b)))
            .unwrap()
            .text
            .clone();
    }
    ensure!(
        !text.is_empty() && text.chars().count() <= 120,
        "请提供一行原文，最长 120 个字符"
    );
    let measured = timer.elapsed();
    let mut fit = match_face(&text, &row, p, c)?;
    if fit.value < 0.80
        && let Some(crop) = row.body()
    {
        let original = std::mem::replace(&mut row.bounds, crop);
        if let Ok(candidate) = match_face(&text, &row, p, c)
            && candidate.value > fit.value + 0.038
        {
            fit = candidate;
        } else {
            row.bounds = original;
        }
    }
    if fit.value < 0.78
        && c.plane.is_none()
        && let Some((trial, candidate)) = row.solid(&text, p, c, fit.value)
    {
        fit = candidate;
        row = trial;
    }
    // Vision services often collapse wide word gaps into one space. Score
    // the wide alternative without changing the stored transcription.
    if fit.value < 0.70
        && text.contains(' ')
        && !text.contains("  ")
        && text.matches(' ').count() <= 4
        && let Ok(alt) = match_face(&text.replace(' ', "  "), &row, p, c)
        && alt.value > fit.value + 0.032
    {
        fit = alt;
    }
    if fit.value < 0.78
        && let Some(core) = row.alternative
        && let Ok(alt) = Row::segment(
            row.raw.clone(),
            sw,
            sh,
            row.bg,
            core,
            scale,
            row.views,
            None,
        )
        && let Ok(candidate) = match_face(&text, &alt, p, c)
        && candidate.value > fit.value + 0.064
    {
        fit = candidate;
        row = alt;
    }
    let mut aligned = false;
    if fit.value < 0.68
        && c.plane.is_none()
        && !original.trim().is_empty()
        && let Some((trial, candidate)) = row.fragments(&text)
        && candidate.value > fit.value + 0.025
    {
        row = trial;
        fit = candidate;
        aligned = true;
    }
    // A detector sometimes fits the caps so tightly the top/bottom
    // edges are almost all ink. Sample an exterior annulus, keeping the
    // edit rectangle unchanged. Do not trust this hypothesis unless it
    // explains the actual rendered glyphs better than the tight crop.
    if fit.value < 0.78 && !framed && !aligned {
        let pad = (sh / 4).clamp(3, 12);
        let (uw, uh) = (sw + 2 * pad, sh + 2 * pad);
        let (fw, fh) = frame.dimensions();
        let map = H::new(sized(q, fw as f32, fh as f32));
        let outer = CORNERS.map(|[x, y]| {
            let a = map.at(x * uw as f32 / sw as f32, y * uh as f32 / sh as f32);
            [a[0] / fw as f32, a[1] / fh as f32]
        });
        if outer.iter().flatten().all(|v| (0.0..=1.0).contains(v))
            && let Ok(alt) = Row::measure(vec![tile(&frame, outer, uw, uh)], uw, uh, scale)
        {
            let check = |probe: &Row| -> Option<Fit> {
                if dist(probe.ink, row.ink) < 22. || probe.bounds[3] - probe.bounds[1] > sh + pad {
                    return None;
                }
                match_face(&text, probe, p, c).ok()
            };
            let other = alt.alternative.and_then(|core| {
                Row::segment(alt.raw.clone(), uw, uh, alt.bg, core, scale, 1, None).ok()
            });
            let best = [Some(alt), other]
                .into_iter()
                .flatten()
                .filter_map(|m| check(&m).map(|candidate| (candidate, m)))
                .max_by(|a, b| a.0.value.total_cmp(&b.0.value));
            if let Some((candidate, m)) = best
                && candidate.value > fit.value + 0.07
            {
                row = m;
                fit = candidate;
            }
        }
    }
    if auto_tilt
        && c.plane.is_none()
        && fit.value < 0.73
        && row.w == sw
        && row.h == sh
        && let Some(baseline) = incline::Baseline::measure(&row)
        && let Some(level) = baseline.sample(&row, q, &frame)
        && let Ok(candidate) = match_face(&text, &level, p, c)
        && candidate.value > 0.54f32.max(fit.value + 0.09)
    {
        baseline.apply(c, &mut offset);
        row = level;
        fit = candidate;
        aligned = false;
    }
    let fitted = timer.elapsed();
    finish(&row, &fit, c);
    if std::env::var_os("FRAMEWEFT_PROFILE").is_some() {
        eprintln!(
            "Letter measure/match/finish (ms) {}/{}/{}",
            measured.as_millis(),
            (fitted - measured).as_millis(),
            (timer.elapsed() - fitted).as_millis()
        );
    }
    if framed {
        c.width = c.width.min(sw as f64 / scale as f64 * 0.95);
        if let Some(ref mut fx) = c.finish {
            fx.softness = fx.softness.max((1. - fit.value).clamp(0., 0.9));
        }
    }
    c.original = text;
    if adjust {
        let [l, u, r, b] = row.bounds;
        let (dx, dy) = (
            (l + r) as f32 * 0.5 - row.w as f32 * 0.5,
            (u + b) as f32 * 0.5 - row.h as f32 * 0.5,
        );
        c.x = (dx / scale) as f64 + offset[0];
        c.y = (dy / scale) as f64 + offset[1];
        if framed && c.scale == 1. && c.angle == 0. && c.keys.is_empty() {
            let cells = registration::panel_cells(&c.original, &row);
            if !cells.is_empty()
                && let Some(f) = &mut c.finish
            {
                f.registration = Some([c.x, c.y, c.scale]);
                f.print_cells = cells;
            }
        } else if !framed
            && c.plane.is_some()
            && c.scale == 1.
            && c.angle == 0.
            && c.keys.is_empty()
        {
            // On an uneven sign the detected quad includes both rails.
            // Centre the new line in the actual strip, not in the crop or
            // on a highlight. Manual placement after creation remains free.
            if let Some([l, t, r, b]) = c.plane.as_ref().and_then(|a| a.auto_paint_area()) {
                let [w, h] = c.plane.as_ref().unwrap().design_size(iw, ih)?;
                c.x = f64::from((l + r - 1.) * w * 0.5);
                c.y = f64::from((t + b - 1.) * h * 0.5);
            } else if !printed::refine(c, &row) {
                registration::align(c, &row);
            }
            if let Some(f) = &mut c.finish {
                f.registration = Some([c.x, c.y, c.scale]);
                f.print_cells = if c.plane.as_ref().is_some_and(|v| v.atlas.graded_paper)
                    && let Some((_, cells)) = registration::spaced_capitals(&c.original, &row)
                {
                    cells
                } else {
                    registration::print_cells(&c.original, &row)
                };
            }
        }
    }
    Ok(aligned.then(|| row.stroke_cores()))
}
// New observations and an explicit style match on an older project use
// the same source sampling. Loading or scrubbing a saved edit never refits it.
fn sample_digits(
    p: &Project,
    c: &mut Clip,
    t: i64,
    media: &mut Media,
    strip: &Strip,
) -> Result<()> {
    if !crate::template::observed_text(c) {
        return Ok(());
    }
    let mut digits = c.original.bytes().filter(u8::is_ascii_digit);
    let sample = if digits.nth(1).is_some() && crate::retouch::ink::supported(c) {
        let src = p.clip(&c.parent)?;
        let frame = strip.source(p, src, t, media)?;
        let dims = fit(p, p.asset(&src.asset)?);
        crate::compose::digits::capture(c, t, &frame, strip.origin, dims)
    } else {
        None
    };
    c.slot.as_mut().unwrap().digits = sample;
    Ok(())
}

pub fn style(p: &mut Project, v: &Value) -> Result<String> {
    let id = text(v, "id")?;
    let mut c = p.clip(&id)?.clone();
    let t = num(
        v,
        "t",
        c.plane.as_ref().map_or(c.start, |a| c.timeline(a.base)),
    );
    let old = v["original"].as_str().unwrap_or(&c.original).to_owned();
    let mut media = Media::default();
    let strip = Strip::default();
    estimate(
        p,
        &mut c,
        t,
        &old,
        v["align"] != false,
        false,
        &mut media,
        &strip,
    )?;
    sample_digits(p, &mut c, t, &mut media, &strip)?;
    *p.clips.iter_mut().find(|a| a.id == id).unwrap() = c;
    Ok(id)
}

// Map OCR evidence into ordinary, undoable project operations. Rectified
// motion gets a full verification solve only for selected perspective rows.
pub fn typed(v: &Value) -> bool {
    v["keepOriginal"] == true
        || v["fitStyle"] == true
        || v["fitStyle"] == false && (v["moving"] == true || v["projected"] == true)
}

pub(crate) const PATCH_ARGS: &str =
    "id t start end rect quad original text param fitStyle projected repair method keepOriginal";

fn reference_quad(v: &Value) -> Result<Quad> {
    let q = if let Some(q) = v.get("quad") {
        serde_json::from_value(q.clone())?
    } else {
        let r = serde_json::from_value(v["rect"].clone())?;
        ensure!(valid_rect(r), "请提供原片中的单行字框");
        crate::plane::corners(r)
    };
    ensure!(
        crate::plane::valid(q),
        "请按左上、右上、右下、左下提供原片四角"
    );
    Ok(q)
}

// Proposals must identify the transcription and one explicit visit. Never
// fall back to OCR, an implicit whole-clip duration or a caller-supplied track.
pub(crate) fn review_patch(p: &Project, v: &Value) -> Result<()> {
    let c = p.clip(&text(v, "id")?)?;
    let (l, t, r) = (num(v, "start", -1), num(v, "t", -1), num(v, "end", -1));
    ensure!(
        matches!(c.kind.as_str(), "video" | "image")
            && !c.hidden
            && c.start <= l
            && l <= t
            && t < r
            && r <= c.end(),
        "请在可见原片内指定 start、t、end"
    );
    let original = text(v, "original")?;
    ensure!(
        v["fitStyle"] == true
            && !original.trim().is_empty()
            && !original.contains(['\n', '\r', '\0'])
            && original.chars().count() <= 120,
        "改字提案需要 fitStyle=true 和 1–120 字的单行原文"
    );
    ensure!(text(v, "text")?.chars().count() <= 2048, "替换文字过长");
    let r = serde_json::from_value(v["rect"].clone())?;
    ensure!(valid_rect(r), "请提供原片中的单行字框");
    if v["projected"] == true {
        let q = reference_quad(v)?;
        ensure!(
            q.iter().flatten().all(|v| (0.0..=1.0).contains(v)),
            "请使用原片内的归一化坐标"
        );
    } else {
        ensure!(
            v.get("quad").is_none() && v.get("method").is_none(),
            "四角与平面修复需要 projected=true"
        );
    }
    Ok(())
}

pub fn materialize(
    p: &mut Project,
    v: &Value,
    media: &mut Media,
    progress: impl FnMut(f64) -> Result<()>,
) -> Result<String> {
    materialize_prepared(p, v, media, &Strip::default(), progress)
}
/// A fitted layer is a disposable source-space observation. Its ID, track,
/// translated copy and field binding are assigned anew in the destination.
#[derive(PartialEq)]
struct FitKey {
    source: crate::dependency::Input,
    command: Value,
    witnesses: Vec<Value>,
}
impl FitKey {
    fn for_row(p: &Project, v: &Value) -> Option<Self> {
        if v["op"] != "patch" || v["fitStyle"] != true {
            return None;
        }
        let id = v["id"].as_str()?;
        let source = crate::dependency::Input::of(p, id).ok()?;
        let mut command = v.clone();
        for k in [
            "text",
            "param",
            "checked",
            "targetId",
            "currentText",
            "existing",
            "needsReview",
            "evidence",
        ] {
            command.as_object_mut()?.remove(k);
        }
        let witnesses = style_witnesses(p, id, v["original"].as_str().unwrap_or_default());
        Some(Self {
            source,
            command,
            witnesses,
        })
    }
}
pub(crate) fn style_witnesses(p: &Project, id: &str, original: &str) -> Vec<Value> {
    let shape = |s: &str| {
        s.chars()
            .map(|x| if x.is_numeric() { '#' } else { x })
            .collect::<String>()
    };
    let target = shape(original);
    // Same evidence and order as the repeated-lettering matcher, including
    // manual font corrections. Changes to unrelated titles are immaterial.
    p.clips
        .iter()
        .rev()
        .filter(|c| c.parent == id && c.finish.is_some())
        .take(36)
        .filter(|c| shape(&c.original) == target)
        .map(|c| {
            serde_json::json!([
                c.original,
                c.font,
                c.bold,
                c.size,
                c.ink_color,
                c.plane.is_some(),
                c.finish
            ])
        })
        .collect()
}
struct FitEntry {
    key: FitKey,
    layer: Clip,
    bytes: usize,
}
static FITS: std::sync::Mutex<std::collections::VecDeque<FitEntry>> =
    std::sync::Mutex::new(std::collections::VecDeque::new());
pub(crate) fn clear_cache() {
    FITS.lock().unwrap().clear()
}
fn fitted(key: &FitKey) -> Option<Clip> {
    let mut fits = FITS.lock().unwrap();
    let i = fits.iter().position(|f| f.key == *key)?;
    let fit = fits.remove(i)?;
    let layer = fit.layer.clone();
    fits.push_front(fit);
    Some(layer)
}
fn remember(key: FitKey, c: &Clip) {
    let bytes = c.plane.as_ref().map_or(0, |a| a.bytes())
        + c.type_track.as_ref().map_or(0, |a| {
            a.capacity() * std::mem::size_of::<crate::inscription::WordPose>()
        })
        + key.command.to_string().len() * 6
        + key.witnesses.len() * 2048
        + 8192;
    if bytes > 24 << 20 {
        return;
    }
    let mut cache = FITS.lock().unwrap();
    cache.retain(|v| v.key != key);
    cache.push_front(FitEntry {
        key,
        layer: c.clone(),
        bytes,
    });
    while cache.len() > 36 || cache.iter().map(|v| v.bytes).sum::<usize>() > 48 << 20 {
        cache.pop_back();
    }
}
fn weak_line(c: &Clip) -> bool {
    c.type_track.is_none()
        && c.slot.is_none()
        && c.plane.is_none()
        && c.finish.as_ref().is_some_and(|f| f.similarity < 0.68)
}

/// A tightly tracked Latin display face is a poor measure of the gap
/// between full-width characters. Spend a little of a short translation's
/// spare width. Store ordinary tracking once, never during playback.
pub(crate) fn board_spacing(c: &Clip, text: &str) -> Option<f32> {
    let [_, top, _, bottom] = c.plane.as_ref()?.auto_paint_area()?;
    let finish = c.finish.as_ref()?;
    if c.original.chars().any(crate::captiming::cjk)
        || !c.original.chars().any(|ch| ch.is_ascii_alphabetic())
        || !text.chars().all(crate::captiming::cjk)
    {
        return None;
    }
    let count = text.chars().count();
    let size = c.size as f32;
    if count < 2 || (count as f32 * size * finish.stretch) > c.width as f32 * 0.86 {
        return None;
    }
    let height = size * (bottom - top);
    let gap = (0.055 + 1.65 / height.max(1.)).min(0.16);
    Some((size * gap).min(256.))
}

// A low-confidence transcription can position the replacement close to
// the edge. Measure its actual ink, including shadows. Save a normal scale
// on the new layer so a later manual edit retains full control.
fn fit_replacement(p: &Project, c: &mut Clip, v: &Value) -> Result<()> {
    if let Some(spacing) = board_spacing(c, &c.text)
        && let Some(f) = &mut c.finish
    {
        f.tracking = f.tracking.max(spacing);
    }
    if !weak_line(c)
        || c.text.is_empty()
        || v["manual"] == true
        || !c.motion.is_empty()
        || c.tilt != 0.
        || c.angle != 0.
        || !c.keys.is_empty()
        || c.scale != 1.
    {
        return Ok(());
    }
    let (w, h) = fit(p, p.asset(&p.clip(&c.parent)?.asset)?);
    let room = [c.rect[2] * w as f64 * 0.5, c.rect[3] * h as f64 * 0.5];
    let label = crate::letters::raster(c)?;
    let align = match c.align.as_str() {
        "left" => -0.5,
        "right" => 0.5,
        _ => 0.,
    };
    let image = &label.bitmap;
    let origin = [
        image.width() as f64 * 0.5 - align * (c.width - label.advance),
        image.height() as f64 * 0.5,
    ];
    let mut lo = [image.width(), image.height()];
    let mut hi = [0u32; 2];
    for (x, y, _) in image.enumerate_pixels().filter(|(_, _, p)| p[3] != 0) {
        for (k, u) in [x, y].into_iter().enumerate() {
            lo[k] = lo[k].min(u);
            hi[k] = hi[k].max(u + 1);
        }
    }
    if hi[0] == 0 {
        return Ok(());
    }
    for k in 0..2 {
        let span = (hi[k] - lo[k]) as f64 + 1.;
        c.scale = c.scale.min(((2. * room[k] - 1.) / span).max(0.01));
    }
    for (k, offset) in [&mut c.x, &mut c.y].into_iter().enumerate() {
        let first = 0.5 - room[k] - c.scale * (lo[k] as f64 - 0.5 - origin[k]);
        let last = room[k] - 0.5 - c.scale * (hi[k] as f64 + 0.5 - origin[k]);
        *offset = offset.clamp(first, last.max(first));
    }
    Ok(())
}

pub fn materialize_prepared(
    p: &mut Project,
    v: &Value,
    media: &mut Media,
    strip: &Strip,
    mut progress: impl FnMut(f64) -> Result<()>,
) -> Result<String> {
    let timer = std::time::Instant::now();
    let id = text(v, "id")?;
    let keep = v["keepOriginal"] == true;
    if keep {
        let original = text(v, "original")?;
        ensure!(
            v["fitStyle"] == true
                && !original.trim().is_empty()
                && original.trim() == text(v, "text")?,
            "保留原片建层需要匹配字形，并将目标文字设为原文"
        );
    }
    let reuse = FitKey::for_row(p, v);
    if let Some(key) = &reuse
        && let Some(mut layer) = fitted(key)
    {
        progress(1.)?;
        layer.id = uid();
        layer.text = v["text"].as_str().unwrap_or("").to_owned();
        layer.param = v["param"].as_str().unwrap_or("").to_owned();
        layer.track = p.free_track((p.clip(&id)?.track + 1).max(2), layer.start, layer.end());
        fit_replacement(p, &mut layer, v)?;
        return Ok(p.push(layer));
    }
    let src = p.clip(&id)?.clone();
    let start = num(v, "start", src.start).max(src.start);
    let end = num(v, "end", src.end()).min(src.end());
    ensure!(start < end, "文字区间为空");
    let t = num(v, "t", start).clamp(start, end - 1);
    let mut cmd = v.clone();
    cmd["t"] = t.into();
    let projected = v["projected"] == true;
    let mut path: Vec<(i64, Quad)> =
        serde_json::from_value(v.get("path").cloned().unwrap_or_else(|| json!([])))?;
    path.sort_by_key(|a| a.0);
    ensure!(
        path.iter()
            .all(|&(n, q)| n >= 0 && n < src.end() && crate::plane::valid(q)),
        "文字位置无效"
    );
    let quad = |f: i64| position(&path, f);
    let key = if projected {
        let pin: Quad = if t != num(v, "t", t) && !path.is_empty() {
            quad(t)
        } else {
            reference_quad(v)?
        };
        let anchor = media.source(p, &src, t)?;
        let observed: Vec<crate::plane::Hit> = if v["manual"] != true && v["verified"].is_array() {
            serde_json::from_value::<Vec<crate::plane::Hit>>(v["verified"].clone())?
                .into_iter()
                .filter(|h| (start..end).contains(&h.f))
                .collect()
        } else {
            vec![]
        };
        let locked = observed.len() == (end - start) as usize
            && observed
                .iter()
                .enumerate()
                .all(|(i, h)| h.f == start + i as i64 && crate::plane::valid(h.q))
            && observed[(t - start) as usize].q == pin;
        let fallback = v["manual"] == true || locked;
        let slanted = !fallback
            && v.get("readId").is_none()
            && crate::reading::ink::oblique::angled(pin, anchor.dimensions())
            && crate::pick::tilted_at(&anchor, crate::plane::rect(pin)).is_some();
        if slanted {
            cmd["margin"] = json!(crate::reading::ink::oblique::MARGIN);
        }
        let fallback = fallback || slanted;
        let framed = if fallback { None } else { ruled(&anchor, pin) };
        let upright = if fallback || framed.is_some() || v.get("readId").is_some() {
            None
        } else {
            crate::surface::upright(&anchor, pin)
        };
        let q = if let Some(inner) = framed {
            if v.get("method").is_none() {
                cmd["method"] = "panel".into();
            }
            cmd["margin"] = json!(0.76);
            inner
        } else if slanted && v["fitStyle"] != false {
            horizon::tune(&anchor, pin, v["original"].as_str().unwrap_or_default()).unwrap_or(pin)
        } else if fallback {
            pin
        } else if let Some(line) = upright {
            line
        } else {
            let fit = crate::surface::fit_letters(&anchor, pin).unwrap_or(pin);
            if v.get("readId").is_some() {
                // Cap-height regression discards descenders and the foot
                // of punctuation. Preserve the line detector's ink envelope.
                let [_, h] = size(sized(pin, anchor.width() as f32, anchor.height() as f32));
                let [w, _] = size(sized(pin, anchor.width() as f32, anchor.height() as f32));
                let map = H::new(pin);
                let inv = map.inverse();
                let mut bounds = [-1f32, -1., 1., 1.];
                for [x, y] in fit {
                    let [s, v] = inv.at(x, y);
                    bounds[0] = bounds[0].min(s);
                    bounds[1] = bounds[1].min(v);
                    bounds[2] = bounds[2].max(s);
                    bounds[3] = bounds[3].max(v);
                }
                if v["moving"] == true || bounds[3] - bounds[1] > 3.35 {
                    fit
                } else {
                    let dx = ((h * 0.17 + 1.5) / w).clamp(0.015, 0.4);
                    let q = CORNERS.map(|[x, y]| {
                        map.at(
                            if x < 0. {
                                bounds[0].min(-1. - dx)
                            } else {
                                bounds[2].max(1. + dx)
                            },
                            if y < 0. {
                                bounds[1].min(-1.30)
                            } else {
                                bounds[3].max(1.36)
                            },
                        )
                        .map(|z| z.clamp(0., 1.))
                    });
                    if crate::plane::valid(q) { q } else { fit }
                }
            } else {
                fit
            }
        };
        cmd.as_object_mut().unwrap().remove("rect");
        cmd["op"] = "plane".into();
        cmd["quad"] = json!(q);
        if cmd.get("halo").is_none() {
            let (iw, ih) = anchor.dimensions();
            let [w, h] = size(sized(q, iw as f32, ih as f32));
            cmd["halo"] = if upright.is_some() {
                json!((w.min(h) * 0.024).clamp(1.6, 7.))
            } else {
                json!((w.min(h) * 0.097).clamp(3., 26.))
            };
        }
        let key = crate::plane::edit_with_media(p, &cmd, media)?;
        if locked {
            let mut c = p.clip(&key)?.clone();
            let mut plane = c.plane.as_deref().unwrap().clone();
            plane.frames = observed
                .into_iter()
                .map(|mut h| {
                    h.key = h.f == t;
                    h.f = c.local(h.f);
                    h
                })
                .collect();
            plane.frames.sort_by_key(|h| (h.f, !h.key));
            plane.frames.dedup_by_key(|h| h.f);
            plane.check(p, &c)?;
            // Supplied poses skip follow_with_media. They still define the
            // two ends where a clean view of the material may be available.
            if plane.method == "auto" && plane.atlas.estimates.is_some() {
                crate::surface::bake_with_media(p, &src, &c, &mut plane, true, media)?;
            }
            c.plane = Some(std::sync::Arc::new(plane));
            *p.clips.iter_mut().find(|z| z.id == key).unwrap() = c;
        } else if end > start + 1 {
            use crate::plane::Features;
            let features = if slanted {
                Features::DetectSlant
            } else {
                Features::Printed
            };
            crate::plane::follow_with_media(p, &key, t, false, features, media, |s| {
                progress(s * 0.84)
            })?;
        }
        key
    } else if v["fitStyle"] == false {
        crate::vision::extract(p, &cmd)?
    } else {
        let r = serde_json::from_value::<[f64; 4]>(v["rect"].clone())?;
        ensure!(
            valid_rect(r) && matches!(src.kind.as_str(), "video" | "image"),
            "请选中一行文字"
        );
        let mut patch = p.title(
            "patch",
            v["text"].as_str().unwrap_or(""),
            start,
            end - start,
        );
        patch.parent = id;
        patch.track = p.free_track((src.track + 1).max(2), start, end);
        patch.rect = r;
        patch.repair = v["repair"].as_str().unwrap_or("detail").into();
        patch.param = v["param"].as_str().unwrap_or("").into();
        patch.shadow = false;
        p.push(patch)
    };
    let mut c = p.clip(&key)?.clone();
    if !projected && v["moving"] == true && !path.is_empty() {
        let (w, h) = fit(p, p.asset(&src.asset)?);
        let axis = |q: Quad| {
            let [a, b, d, e] = sized(q, w as f32, h as f32);
            [
                (b[0] - a[0] + d[0] - e[0]) as f64,
                (b[1] - a[1] + d[1] - e[1]) as f64,
            ]
        };
        let reference = quad(num(v, "t", t));
        let q = rect_center(reference);
        let [u, v0] = axis(reference);
        let extent = u.hypot(v0);
        let confidence = v["motionScore"]
            .as_f64()
            .or_else(|| v["confidence"].as_f64())
            .unwrap_or(0.8)
            .clamp(0., 1.) as f32;
        crate::evidence::track_budget(end - start, size_of::<crate::inscription::WordPose>())?;
        let mut list: Vec<_> = (start..end)
            .map(|f| {
                let query = quad(f);
                let pos = rect_center(query);
                // Compare baselines in fitted pixels. The normalised input
                // axes have different units on non-square footage.
                let [x, y] = axis(query);
                let zoom = if extent > 1. {
                    (x.hypot(y) / extent).clamp(0.02, 40.)
                } else {
                    1.
                };
                let tilt = (u * y - v0 * x).atan2(u * x + v0 * y).to_degrees();
                let mut r = c.rect;
                for i in 0..2 {
                    let old = r[i + 2];
                    r[i + 2] = (old * zoom).min(1.);
                    r[i] = (r[i] + pos[i] - q[i] + (old - r[i + 2]) * 0.5).clamp(0., 1. - r[i + 2]);
                }
                crate::inscription::WordPose {
                    f: c.local(f),
                    rect: r,
                    tilt: c.tilt + tilt,
                    zoom,
                    score: confidence,
                    support: 0,
                    key: f == t,
                }
            })
            .collect();
        list.sort_by_key(|h| (h.f, !h.key));
        list.dedup_by_key(|h| h.f);
        c.type_track = Some(std::sync::Arc::new(list));
    }
    progress(0.87)?;
    let prepare = timer.elapsed();
    if v["fitStyle"] == false {
        c.original = v["original"].as_str().unwrap_or("").to_owned();
        animate_indexed(&mut c, v, projected, media, p)?;
        *p.clips.iter_mut().find(|a| a.id == key).unwrap() = c;
        progress(1.)?;
        return Ok(key);
    }
    let cores = estimate(
        p,
        &mut c,
        t,
        v["original"].as_str().unwrap_or(""),
        true,
        v["manual"] != true,
        media,
        strip,
    )?;
    let typography = timer.elapsed();
    if let Some(a) = v["align"].as_str()
        && matches!(a, "left" | "right" | "center")
    {
        c.align = a.into();
    }
    if !projected && v["manual"] != true {
        // Make the *actual* repair boundary visible/editable in the canvas.
        // Only follow the directional mask into the padding, never erase a box.
        let (w, h) = fit(p, p.asset(&src.asset)?);
        let [x, y, s] = c.ink_tail.unwrap_or_default();
        let mut axes = [0.; 2];
        // A weak static fit can mistake bare sky for the entire line. Keep
        // the user's repair box until there is evidence to extend it.
        if let Some(f) = &c.finish
            && !weak_line(&c)
        {
            let edge = c.halo + s as f64 * 2.35 + 1.;
            let extents = [
                c.width * 0.5 + c.x.abs() + x.abs() as f64,
                c.size * f.height_ratio as f64 * 0.5 + c.y.abs() + y.abs() as f64,
            ];
            for i in 0..2 {
                let dim = [w, h][i] as f64;
                let extra = (extents[i] + edge - c.rect[i + 2] * dim * 0.5).clamp(
                    0.,
                    (c.rect[3]
                        * h as f64
                        * if s > 0. && c.rect[3] * (h as f64) < 50. {
                            0.38
                        } else {
                            0.20
                        })
                    .max(3.),
                );
                axes[i] = extra / dim;
            }
        }
        let pad = |r: &mut [f64; 4]| {
            for k in 0..2 {
                let a = axes[k].min(r[k]).min(1. - r[k] - r[k + 2]).max(0.);
                r[k] -= a;
                r[k + 2] += a * 2.;
            }
        };
        pad(&mut c.rect);
        if let Some(ref mut hits) = c.type_track {
            for hit in std::sync::Arc::make_mut(hits) {
                pad(&mut hit.rect)
            }
        }
        let mut ink = if c.repair == "detail"
            && c.len > 1
            && (c.type_track.is_some() || v["neighbors"].is_array())
            && c.slot.is_none()
        {
            if c.shadow
                && c.finish
                    .as_ref()
                    .is_some_and(|f| f.ink_box && f.similarity >= 0.76 && f.samples >= 2)
            {
                // The displaced shadow already has its own directional support.
                c.halo = (c.halo - 1.25).max(2.55);
            }
            let sample = strip.source(p, &src, t, media)?;
            crate::retouch::foreground::Support::new(&c, t, &sample, (w, h), strip.origin)
        } else {
            None
        };
        if c.repair == "detail" && v["autoPlate"] != false {
            if let Some(frames) = v["neighbors"].as_array() {
                for other in frames.iter().filter_map(|n| n.as_i64()).take(2) {
                    if !(other == c.start - 1 || other == c.end()) || !src.active(other) {
                        continue;
                    }
                    // Check each edge locally. The end of a subtitle can be
                    // many seconds of camera motion from its sharpest read.
                    let sample = c.handle(other);
                    let frame = strip.source(p, &src, sample, media)?;
                    if let Some(mask) = ink.as_mut() {
                        mask.observe(&c, sample, &frame, (w, h), strip.origin);
                    }
                    if let Ok(bg) = strip.source(p, &src, other, media)
                        && let Some((_, true)) = crate::retouch::plate_score(
                            &frame,
                            &c,
                            sample,
                            &bg,
                            (w, h),
                            strip.origin,
                        )
                    {
                        if c.clean_frame.is_none() {
                            c.clean_frame = Some(src.local(other))
                        } else {
                            c.clean_other = Some(src.local(other))
                        }
                    }
                }
            }
        }
        let mut support = ink.and_then(|v| v.finish());
        if support.is_none()
            && let Some(cores) = cores
            && c.repair == "detail"
            && c.type_track.is_none()
            && c.slot.is_none()
            && c.motion.is_empty()
            && c.tilt == 0.
            && !keep
            && !v["anim"].is_array()
            && v["role"] != "text"
        {
            support = crate::retouch::foreground::Support::from_cores(&c, (w, h), &cores)
                .and_then(|m| m.finish());
            if support.is_some() && c.outline == 0 && !c.shadow {
                c.halo = c.halo.min(2.1);
            }
        }
        c.ink_support = support.map(std::sync::Arc::new);
        // Short overlays over moving objects: the closest clean frame
        // need not have the closest viewpoint. Choose one splice jointly
        // across the centre so the selected donor cannot flicker back and
        // forth. Store the source-frame splice, not another bitmap.
        if c.len >= 4
            && c.len <= p.rate().frames(1)
            && c.clean_frame == Some(src.local(c.start - 1))
            && c.clean_other == Some(src.local(c.end()))
        {
            let a = strip.source(p, &src, c.start - 1, media)?;
            let b = strip.source(p, &src, c.end(), media)?;
            let mid = c.start + c.len / 2;
            let l = (mid - 2).max(c.start + 1);
            let stop = (mid + 3).min(c.end() - 1);
            let mut costs = vec![];
            for f in l..stop {
                let current = strip.source(p, &src, f, media)?;
                let eval = |bg: &RgbaImage| {
                    crate::retouch::plate_score(&current, &c, f, bg, (w, h), strip.origin)
                        .map(|(e, _)| e)
                        .unwrap_or(32.)
                };
                costs.push((eval(&a), eval(&b)));
            }
            let cost = |t: i64| {
                costs
                    .iter()
                    .enumerate()
                    .map(|(i, &(a, b))| if l + (i as i64) < t { a } else { b })
                    .sum::<f32>()
                    + t.abs_diff(mid) as f32 * 1.25
            };
            let switch = (l..=stop)
                .min_by(|a, b| cost(*a).total_cmp(&cost(*b)))
                .unwrap_or(mid);
            if cost(switch) + 1.0 < cost(mid) {
                c.clean_switch = Some(src.local(switch));
            }
        }
    }
    animate_indexed(&mut c, v, projected, media, p)?;
    if keep {
        crate::template::keep_text(&mut c)?;
        sample_digits(p, &mut c, t, media, strip)?;
    }
    if let Some(key) = reuse {
        key.source.check(p)?;
        remember(key, &c)
    }
    fit_replacement(p, &mut c, v)?;
    *p.clips.iter_mut().find(|a| a.id == key).unwrap() = c;
    if std::env::var_os("FRAMEWEFT_PROFILE").is_some() {
        eprintln!(
            "Typography prepare/fit/plate (ms) {}/{}/{}",
            prepare.as_millis(),
            (typography - prepare).as_millis(),
            (timer.elapsed() - typography).as_millis()
        );
    }
    progress(1.)?;
    Ok(key)
}
fn animate_indexed(
    c: &mut Clip,
    v: &Value,
    projected: bool,
    media: &mut Media,
    p: &Project,
) -> Result<()> {
    if v["anim"].as_array().is_some_and(|a| !a.is_empty())
        && v["role"] != "text"
        && !projected
        && v["manual"] != true
        && v["moving"] != true
    {
        c.slot = Some(Box::new(crate::template::Slot {
            label: c.original.clone(),
            ..Default::default()
        }));
        crate::template::publish_text(c, v, media, p)?;
    }
    Ok(())
}
fn position(path: &[(i64, Quad)], f: i64) -> Quad {
    let n = path.partition_point(|v| v.0 < f);
    if n == 0 {
        return path[0].1;
    }
    if n == path.len() {
        return path[n - 1].1;
    }
    let ((a, l), (b, r)) = (path[n - 1], path[n]);
    let x = (f - a) as f32 / (b - a).max(1) as f32;
    std::array::from_fn(|i| std::array::from_fn(|k| l[i][k] + (r[i][k] - l[i][k]) * x))
}
fn rect_center(q: Quad) -> [f64; 2] {
    let [x, y, w, h] = crate::plane::rect(q);
    [x + w * 0.5, y + h * 0.5]
}

// The recognizer collapses physical whitespace around mixed scripts. Match
// whitespace to a measured valley between ink runs. Keep CTC punctuation.
pub(crate) fn spacing(im: &RgbaImage, line: &mut crate::ocr::Line) {
    if line.text.len() < 3 || line.confidence < 0.75 {
        return;
    }
    refine_spacing(im, line, false)
}
// A remote transcription has no CTC character scores. Keep the service's
// words and punctuation unchanged. Only remeasure its existing word gaps.
pub(crate) fn visual_spacing(im: &RgbaImage, quad: Quad, s: &str) -> String {
    if !s.contains(' ') {
        return s.into();
    }
    let mut line = crate::ocr::Line {
        text: s.into(),
        scores: vec![0.; s.chars().count()],
        quad,
        ..Default::default()
    };
    refine_spacing(im, &mut line, true);
    if line.text.split_whitespace().eq(s.split_whitespace()) {
        line.text
    } else {
        s.into()
    }
}
fn refine_spacing(im: &RgbaImage, line: &mut crate::ocr::Line, visual: bool) {
    let [sw, sh] = size(sized(line.quad, im.width() as f32, im.height() as f32));
    // One low-resolution detector row can introduce several pixels of
    // apparent keystone into an otherwise level small caption. Verify the
    // valleys in native pixel space if the centre axis is nearly horizontal.
    // Preserve the detector's original quad for inspection and plane fitting.
    let mut sample = line.quad;
    let q = sized(sample, im.width() as f32, im.height() as f32);
    let axis = (q[0][1] + q[3][1] - q[1][1] - q[2][1]).abs() * 0.5;
    if sw > 2.3 * sh && sh < 65. && axis < 0.16 * sh {
        let [x, y, a, b] = crate::plane::rect(sample);
        let (w, h) = (im.width() as f64, im.height() as f64);
        let [u, v, r, s] = [
            (x * w).round() / w,
            (y * h).round() / h,
            ((x + a) * w).round() / w,
            ((y + b) * h).round() / h,
        ]
        .map(|n| n as f32);
        sample = [[u, v], [r, v], [r, s], [u, s]];
    }
    let [sw, sh] = size(sized(sample, im.width() as f32, im.height() as f32));
    let k = (920. / sw).min(84. / sh).min(1.);
    let (w, h) = ((sw * k).round() as usize, (sh * k).round() as usize);
    if w < 25 || h < 12 {
        return;
    }
    let Ok(row) = Row::measure(vec![tile(im, sample, w, h)], w, h, k) else {
        return;
    };
    let [l, t, r, b] = row.bounds;
    let mut spans = vec![];
    let mut low = None;
    for i in l..r {
        let n = (t..b)
            .filter(|j| row.mask.as_raw()[j * w + i] > 126)
            .count();
        if n == 0 {
            low.get_or_insert(i);
        } else if let Some(x) = low.take() {
            spans.push((
                ((x + i) as f32 * 0.5 - l as f32) / (r - l) as f32,
                (i - x) as f32 / (b - t) as f32,
            ));
        }
    }
    let mut chars = vec![];
    let mut gap = 0;
    for (ch, &score) in line.text.chars().zip(&line.scores) {
        if ch.is_whitespace() {
            gap += 1;
            continue;
        }
        chars.push((ch, gap, score));
        gap = 0;
    }
    if chars.len() < 2 || spans.is_empty() {
        return;
    }
    let width = |c: char| -> f32 {
        if c > '\u{2fff}' {
            1.
        } else if "ailI.':,! j".contains(c) {
            0.31
        } else if "MmWw".contains(c) {
            0.87
        } else if c.is_ascii_uppercase() {
            0.68
        } else {
            0.55
        }
    };
    let total = chars
        .iter()
        .map(|&(ch, n, _)| width(ch) + 0.29 * n as f32)
        .sum::<f32>();
    let mut pos = 0.;
    let mut out = String::new();
    let mut conf = vec![];
    let mut gaps = vec![0usize; chars.len()];
    let mut measures = vec![0f32; chars.len()];
    // A wide white valley can overlap two estimates on mixed-script
    // lines. Never invent a second gap from an already occupied valley.
    let mut reserved = Vec::new();
    for (i, &(c, n, _)) in chars.iter().enumerate() {
        gaps[i] = n;
        if i > 0 {
            let middle = (pos + 0.145 * n as f32) / total;
            let left = chars[i - 1].0;
            let max_err = 0.37 / total + 0.034;
            let v = spans
                .iter()
                .filter(|(x, _)| (x - middle).abs() < max_err && (n > 0 || !reserved.contains(x)))
                .map(|&(x, d)| d * (1. - 0.27 * ((x - middle) / max_err).abs()))
                .fold(0., f32::max);
            measures[i] = v;
            if n > 0 {
                for &(x, d) in &spans {
                    if (x - middle).abs() < max_err && d > 0.32 {
                        reserved.push(x)
                    }
                }
            }
            let mixed = left.is_alphanumeric()
                && c.is_alphanumeric()
                && (left.is_ascii() != c.is_ascii() || left.is_numeric() != c.is_numeric());
            if n == 0
                && mixed
                && v > 0.26
                && (!line.text.is_ascii()
                    || (left.is_ascii_alphabetic() != c.is_ascii_alphabetic() && v > 0.36))
            {
                gaps[i] = 1
            }
        }
        pos += width(c) + 0.29 * n as f32;
    }
    // Typical Latin spaces are a fraction of an em. Only repeat a space
    // when the plate provides strong evidence of a larger gap in that style.
    let small = measures
        .iter()
        .copied()
        .filter(|v| *v > 0.34)
        .fold(2f32, f32::min);
    for (i, &(c, _, s)) in chars.iter().enumerate() {
        let a = measures[i];
        // Symmetric spaces around an embedded Latin token on a CJK
        // line are often two half-width advances in the same font.
        // Do not double just the leading one on a wide monospace face.
        let balanced = visual
            && i > 0
            && chars[i - 1].0 > '\u{2fff}'
            && c.is_ascii()
            && (i + 1..chars.len())
                .find(|&j| chars[j].1 > 0)
                .is_some_and(|j| {
                    chars[j].0 > '\u{2fff}'
                        && measures[j] > 0.38
                        && (a - measures[j]).abs() < 0.27 * a.max(measures[j])
                });
        if gaps[i] == 1
            && !balanced
            && ((a > 0.89
                && a > 1.31 * small
                && (c.is_ascii_punctuation() || i > 0 && chars[i - 1].0.is_ascii_punctuation()))
                || (a > 0.49
                    && i > 0
                    && chars[i - 1].0 > '\u{2fff}'
                    && (c.is_numeric()
                        || "¥￥$£€".contains(c)
                        || c.is_ascii_uppercase() && a > 0.50))
                || (a > 0.82
                    && i > 0
                    && c.is_ascii_digit()
                    && chars[i - 1].0.is_ascii_alphabetic()
                    && a > small * 1.42))
        {
            gaps[i] = 2
        }
        for _ in 0..gaps[i] {
            out.push(' ');
            conf.push(line.confidence)
        }
        out.push(c);
        conf.push(s);
    }
    line.text = out;
    line.scores = conf;
}
