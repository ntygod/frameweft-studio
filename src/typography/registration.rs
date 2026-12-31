//! Register a proof of the *original* text against its observed coverage.
//! Face selection compares normalized silhouettes. Here the renderer has
//! already applied integer glyph bearings, raster scaling and aperture fit.
use super::{Clip, Row, dist};
use crate::compose;

// Resolving a densely printed line against crisp, ideal glyphs favours
// touching bold faces. Match under a comparable footprint first.
pub(super) fn condensed(text: &str, row: &Row) -> bool {
    let [l, t, r, b] = row.bounds;
    let n = text.chars().filter(|c| c.is_alphanumeric()).count();
    n >= 4
        && r - l <= (b - t) * 4
        && (r - l) * 2 < (b - t) * n
        && (b - t) >= 12
        && row.mask.iter().filter(|&&p| p > 112).count() * 3 > (r - l) * (b - t)
}

// A perspective crop can be narrow while the print itself is widely
// spaced. Estimate the fraction of an advance that is unprinted before
// charging the usual cost for extra tracking.
pub(super) fn spaced_capitals(text: &str, row: &Row) -> Option<(f32, Vec<[f32; 2]>)> {
    let [l, t, r, b] = row.bounds;
    let n = text.len();
    if !(4..=28).contains(&n)
        || !text.bytes().all(|x| x.is_ascii_uppercase())
        || (r - l) < n * 12
        || b - t < 20
    {
        return None;
    }
    let pitch = (r - l) as f32 / n as f32;
    let mut gaps = vec![];
    let mut edges = vec![l as f32];
    let mut blanks = 0;
    for x in l..r {
        let ink = (t..b)
            .filter(|&y| row.mask.as_raw()[y * row.w + x] > 104)
            .count();
        if ink * 20 < b - t {
            blanks += 1;
        } else {
            if blanks as f32 > pitch * 0.08 && x > l + blanks {
                gaps.push(blanks as f32 / pitch);
                edges.push(x as f32 - blanks as f32 * 0.5);
            }
            blanks = 0;
        }
    }
    if gaps.len() != n - 1 {
        return None;
    }
    let i = gaps.len() / 2;
    let gap = *gaps.select_nth_unstable_by(i, f32::total_cmp).1;
    if gap <= 0.17 {
        return None;
    }
    edges.push(r as f32);
    let center = |x: f32| (x - row.w as f32 * 0.5) / row.scale;
    let cells = edges
        .windows(2)
        .map(|x| [center(x[0]), center(x[1])])
        .collect();
    Some((((gap - 0.065) / (1. - gap) * 0.68).clamp(0.08, 0.40), cells))
}

pub(super) fn align(c: &mut Clip, row: &Row) {
    if c.align != "center"
        || !compose::enabled(c)
        || c.finish.as_ref().is_none_or(|f| f.similarity < 0.72)
    {
        return;
    }
    Reference::new(row, false).fit(c);
}

// A matched font can reproduce the line width while displacing individual
// digits or full-width characters. Measure the gutters before changing ink.
pub(super) fn print_cells(text: &str, row: &Row) -> Vec<[f32; 2]> {
    let [l, t, r, b] = row.bounds;
    let n = text.chars().count();
    let wide = text.chars().all(crate::captiming::cjk);
    if !(2..=120).contains(&n)
        || r - l < n * 6
        || !wide && !text.bytes().all(|v| v.is_ascii_digit())
    {
        return Vec::new();
    }
    let ink: Vec<f32> = (l..r)
        .map(|x| {
            (t..b)
                .map(|y| (row.mask.as_raw()[y * row.w + x] as f32 / 255.).powi(2))
                .sum::<f32>()
                / (b - t) as f32
        })
        .collect();
    let pitch = ink.len() as f32 / n as f32;
    let offset = |x: usize| ((x + l) as f32 - row.w as f32 * 0.5) / row.scale;
    let mut edges = vec![0];
    for i in 1..n {
        let center = i as f32 * pitch;
        let radius = pitch / 3.;
        let range = (center - radius).ceil() as usize..=(center + radius) as usize;
        let gap = |x: usize| (ink[x - 1] + ink[x]) * 0.5;
        let cost = |x: usize| gap(x) + ((x as f32 - center) / pitch).powi(2);
        let x = range.min_by(|&a, &b| cost(a).total_cmp(&cost(b))).unwrap();
        // Dense strokes inside ideographs can also form a local minimum.
        // Register only genuine gaps near the expected full-width advance.
        if wide && (gap(x) > 0.12 || (x as f32 - center).abs() > pitch * 0.22) {
            return Vec::new();
        }
        // Codec blur can fill a narrow gutter. Keep a local minimum only
        // when both adjacent strokes have at least twice its ink density.
        // A solid run still falls back to the font metrics.
        if gap(x) > 0.38 {
            let reach = radius.ceil() as usize;
            let peak = |v: &[f32]| v.iter().copied().fold(0., f32::max);
            if 2. * gap(x) > peak(&ink[x - reach..x]).min(peak(&ink[x..x + reach])) {
                return Vec::new();
            }
        }
        edges.push(x);
    }
    edges.push(ink.len());
    edges
        .windows(2)
        .enumerate()
        .map(|(i, e)| {
            let (mut left, mut right) = (e[0], e[1]);
            // The optical fringe of a neighbour can extend a pixel into
            // the gutter. Leave weak boundary columns on the original film.
            // A tabular '1' already has large clear side bearings. Keep
            // its advance for rounder substitutions in a narrow cell.
            let narrow =
                !wide && text.as_bytes()[i] == b'1' && ((right - left) as f32) < pitch * 0.86;
            if right - left >= 6 && !narrow {
                if left > 0 && ink[left] < 0.16 {
                    left += 1;
                    if wide && ink[left] < 0.05 {
                        left += 1;
                    }
                }
                if right < ink.len() && ink[right - 1] < 0.16 {
                    right -= 1;
                    if wide && ink[right - 1] < 0.05 {
                        right -= 1;
                    }
                }
            }
            let inset = if narrow { 0.5 / row.scale } else { 0. };
            [offset(left) + inset, offset(right) - inset]
        })
        .collect()
}

// The crop of a framed number already excludes the four rules. It can
// contain different sizes on a common baseline. A change of pitch half
// way through the inscription defeats a search near equal subdivisions.
// Find all gutters jointly, with a mild width preference and a low cost
// for narrow ones. An unsupported partition leaves the original fit alone.
pub(super) fn panel_cells(text: &str, row: &Row) -> Vec<[f32; 2]> {
    let (w, h, n) = (row.w, row.h, text.len());
    if n < 2 || w < n * 6 || h < 8 || !text.bytes().all(|v| v.is_ascii_digit()) {
        return Vec::new();
    }
    let delta = std::array::from_fn::<_, 3, _>(|k| row.ink[k] - row.bg[k]);
    let energy = delta.iter().map(|v| v * v).sum::<f32>();
    if energy < 20. * 20. {
        return Vec::new();
    }
    let mut ink = vec![0.; w];
    for (i, p) in row.raw.iter().enumerate() {
        let signal = (0..3).map(|k| delta[k] * (p[k] - row.bg[k])).sum::<f32>();
        ink[i % w] += (signal / energy).clamp(0., 1.).powi(2) / h as f32;
    }
    let mut gaps = vec![0.; w + 1];
    for x in 1..w {
        gaps[x] = 0.5 * (ink[x - 1] + ink[x]);
    }
    let span = |c| if c == b'1' { 0.62 } else { 1. };
    let pitch = w as f32 / text.bytes().map(span).sum::<f32>();
    let mut cost = vec![f32::INFINITY; w + 1];
    cost[0] = 0.;
    let mut paths = Vec::with_capacity(n);
    for (i, ch) in text.bytes().enumerate() {
        let mut next = vec![f32::INFINITY; w + 1];
        let mut prev = vec![0; w + 1];
        let min = if ch == b'1' { 3 } else { 4 };
        let max = (pitch * 1.75).ceil() as usize;
        for end in min..=w - 3 * (n - i - 1) {
            if gaps[end] > 0.30 || i + 1 == n && end < w {
                continue;
            }
            for start in end.saturating_sub(max)..=end - min {
                let dx = (end - start) as f32 / pitch - span(ch);
                let trial = cost[start] + gaps[end] + 0.18 * dx * dx;
                if trial < next[end] {
                    next[end] = trial;
                    prev[end] = start;
                }
            }
        }
        paths.push(prev);
        cost = next;
    }
    if !cost[w].is_finite() {
        return Vec::new();
    }
    let mut result = Vec::with_capacity(n);
    let mut end = w;
    for prev in paths.into_iter().rev() {
        let start = prev[end];
        let peak = ink[start..end].iter().copied().fold(0., f32::max);
        if peak < 0.12 || peak < 1.65 * gaps[start].max(gaps[end]) {
            return Vec::new();
        }
        result.push([start, end].map(|x| (x as f32 - w as f32 * 0.5) / row.scale));
        end = start;
    }
    result.reverse();
    result
}

pub(super) struct Reference<'a> {
    row: &'a Row,
    points: Vec<(f32, f32, f32)>,
    power: f32,
    cols: usize,
    print: bool,
}

impl<'a> Reference<'a> {
    pub(super) fn new(row: &'a Row, print: bool) -> Self {
        let contrast = dist(row.ink, row.bg).max(1.);
        let [l, t, r, b] = row.bounds;
        let step = (((r - l) * (b - t)) as f32 / 17000.).sqrt().ceil().max(1.) as usize;
        let cols = ((r + 3).min(row.w) - l.saturating_sub(3)).div_ceil(step);
        let mut points =
            Vec::with_capacity(cols * ((b + 3).min(row.h) - t.saturating_sub(3)).div_ceil(step));
        let mut power = 0.;
        for y in (t.saturating_sub(3)..(b + 3).min(row.h)).step_by(step) {
            for x in (l.saturating_sub(3)..(r + 3).min(row.w)).step_by(step) {
                let c = row.raw[y * row.w + x];
                let a = if print {
                    let mut s = 0.;
                    for (k, value) in c.into_iter().enumerate() {
                        s += (value - row.bg[k]) * (row.ink[k] - row.bg[k]);
                    }
                    (s / (contrast * contrast)).clamp(0., 1.1)
                } else {
                    let a = 1. - dist(c, row.ink) / contrast;
                    ((a - 0.12) * 1.22).clamp(0., 1.)
                };
                power += a * a;
                points.push((
                    x as f32 + 0.5 - row.w as f32 * 0.5,
                    y as f32 + 0.5 - row.h as f32 * 0.5,
                    a,
                ));
            }
        }

        Self {
            row,
            points,
            power,
            cols,
            print,
        }
    }

    pub(super) fn fit(&self, c: &mut Clip) -> f32 {
        let (row, points, print, power) = (self.row, &self.points, self.print, self.power);
        let [l, t, r, b] = row.bounds;
        if power < 32. {
            return 0.;
        }
        let mut proof = c.clone();
        proof.text.clone_from(&c.original);
        proof.shadow = false;
        proof.outline = 0;
        // Trial pages must not evict the visible layers from the compositor.
        let Ok(page) = compose::specimen(&proof) else {
            return 0.;
        };
        if page.rows != 1 {
            return 0.;
        }
        let dims = [row.w as f32 / row.scale, row.h as f32 / row.scale];
        let factor = page.aperture(&proof, dims).factor;
        let (width, height) = page.bitmap.dimensions();
        if factor < (if print { 0.925 } else { 0.97 }) || height < 8 || width < 8 {
            return 0.;
        }
        // Measure bearings on the same glyph grid as the plane renderer. Fitted
        // lines may have fractional advances even when the aperture is integral.
        let high = proof
            .plane
            .as_ref()
            .filter(|p| p.optics != crate::plane::Optics::Legacy)
            .and_then(|_| compose::plane_ink(&proof, &page, false));
        let image = high.as_ref().unwrap_or(&page.bitmap);
        let (w, h) = image.dimensions();
        let sx = w as f32 / width as f32;
        let sy = h as f32 / height as f32;
        let alpha: Vec<f32> = image.pixels().map(|v| v[3] as f32 / 255.).collect();
        let (w, h) = (w as usize, h as usize);
        let evaluate = |[x, y, s]: [f32; 3], proof: &mut [f32]| {
            let k = 1. / (factor * s * row.scale);
            let (kx, ky) = (sx * k, sy * k);
            let left = (w - 1) as f32 * 0.5 - x * kx;
            let top = (h - 1) as f32 * 0.5 - y * ky;
            let mut sum = 0.;
            for (idx, &(i, j, a)) in points.iter().enumerate() {
                let (u, v) = (i * kx + left, j * ky + top);
                if u < 0. || v < 0. || u >= (w - 1) as f32 || v >= (h - 1) as f32 {
                    continue;
                }
                let pos = v as usize * w + u as usize;
                let (tx, ty) = (u - u as usize as f32, v - v as usize as f32);
                let row = |n| alpha[n] + (alpha[n + 1] - alpha[n]) * tx;
                let b = row(pos) * (1. - ty) + row(pos + w) * ty;
                if !proof.is_empty() {
                    proof[idx] = b;
                }
                sum += b * (2. * a - b);
            }
            sum
        };
        // Three free parameters keep the original glyph aspect, weight and
        // kerning. Search in subpixels at the native measurement resolution.
        let mut pose = [c.x as f32 * row.scale, c.y as f32 * row.scale, 1.];
        let reference = pose;
        let score = |pose| evaluate(pose, &mut []);
        let initial = score(pose);
        let mut best = initial;
        let radius = (r - l).max(b - t) as f32 * 0.5;
        let wide = (print || best < power * 0.65) && r - l > (b - t) * 3;
        // A one-pixel difference between proof height and ink bearings can
        // move the ends of a long painted line by several source pixels. Seed
        // the subpixel fit with its measured width on the *final* glyph grid.
        if wide {
            let mut range = [w, 0];
            for (i, &v) in alpha.iter().enumerate() {
                if v >= 0.32 {
                    range[0] = range[0].min(i % w);
                    range[1] = range[1].max(i % w + 1);
                }
            }
            let printed = range[1].saturating_sub(range[0]) as f32 / sx * factor * row.scale;
            if printed > 0. {
                let fit = ((r - l) as f32 / printed).clamp(0.947, 1.053);
                let dx = (0.075 * (b - t) as f32).clamp(1.1, 2.3);
                for s in [1., fit, 0.5 * (fit + 1.)] {
                    for i in [-2., -1., 0., 1., 2.] {
                        let trial = [reference[0] + dx * i, reference[1], s];
                        let candidate = score(trial);
                        if candidate > best {
                            best = candidate;
                            pose = trial;
                        }
                    }
                }
            }
        }
        for unit in [0.8, 0.28, 0.1] {
            for axis in [2, 0, 1] {
                let origin = pose;
                for n in [-2., -1., 1., 2.] {
                    let mut q = origin;
                    q[axis] += unit * n / if axis == 2 { radius } else { 1. };
                    let limit = match axis {
                        0 if wide => 4.8,
                        2 => 0.055,
                        _ => 2.2,
                    };
                    if (q[axis] - reference[axis]).abs() > limit {
                        continue;
                    }
                    let candidate = score(q);
                    if candidate > best {
                        best = candidate;
                        pose = q;
                    }
                }
            }
        }
        if best > 0.55 * power && best - initial > 0.004 * power {
            c.x = (pose[0] / row.scale) as f64;
            c.y = (pose[1] / row.scale) as f64;
            c.scale = pose[2] as f64;
            if print {
                c.scale *= (factor / page.aperture(c, dims).factor) as f64;
                if !(0.9..=1.1).contains(&c.scale) {
                    return 0.;
                }
            }
        }
        // Position and confidence refer to the unwarped proof. Only the rank
        // tolerates small, local differences in the advances of printed glyphs.
        let similarity = (best / power).clamp(0., 1.);
        if !print || similarity < 0.60 {
            return similarity;
        }
        let mut raster = vec![0.; points.len()];
        evaluate(pose, &mut raster);
        if let Some(f) = &mut c.finish {
            f.similarity = similarity;
        }
        let cost = super::printed::distance(points, &raster, self.cols);
        0.3 * similarity + 0.7 * (1. - cost / power)
    }
}
