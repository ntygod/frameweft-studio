//! Find the spine and the glyph envelope separately. A slanted baseline
//! does not imply that the stems are normal to it (perspective, italics).
use super::{Particle, components};
use crate::plane::{self, Quad};
use image::RgbaImage;

// Keep neighbouring crests, windows and other moving text out of the
// registration patch. Both the strip and the native solve use this margin.
pub(crate) const MARGIN: f32 = 0.18;

pub(crate) fn angled([a, b, c, d]: Quad, size: (u32, u32)) -> bool {
    let px = |p: [f32; 2]| [p[0] * size.0 as f32, p[1] * size.1 as f32];
    let [a, b, c, d] = [a, b, c, d].map(px);
    let l = (d[1] - a[1]).hypot(d[0] - a[0]);
    let r = (c[1] - b[1]).hypot(c[0] - b[0]);
    (a[1] - b[1]).abs() > 0.045 * (a[0] - b[0]).abs() || (l - r).abs() > (l + r) * 0.023
}

struct Row {
    level: u8,
    light: bool,
    letters: Vec<Particle>,
    slope: f32,
    bottom: f32,
    height: f32,
    score: f32,
}

// A badge can stand on the baseline. A narrow word followed by a
// detached larger component should not inherit the badge's far edge.
fn word(row: &[Particle]) -> &[Particle] {
    let n = row.len();
    if n < 5 {
        return row;
    }
    let mut steps = row
        .windows(2)
        .map(|p| p[1].x() - p[0].x())
        .collect::<Vec<_>>();
    let pitch = *steps.select_nth_unstable_by((n - 2) / 2, f32::total_cmp).1;
    let height = row.iter().map(|c| c.h()).sum::<i32>() as f32 / n as f32;
    let detached = |a: Particle, b: Particle, gap: i32| {
        (a.x() - b.x()).abs() > 1.8 * pitch
            && gap as f32 > height * 0.10
            && (a.h() as f32 > height * 1.14
                || a.w() as f32 > pitch * 1.8
                || gap as f32 > height * 0.45)
            || (gap > 0 && a.h() as f32 > height * 1.37 && a.w() as f32 > height * 0.44)
    };
    let first = detached(row[0], row[1], row[1].l - row[0].r) as usize;
    let last = detached(row[n - 1], row[n - 2], row[n - 1].l - row[n - 2].r) as usize;
    &row[first..n - last]
}

// A space in fixed-pitch type spans a whole cell. Across a gap wider
// than normal require another aligned pair, not just a nearby badge.
fn spaced_pair(row: &[Particle], next: Particle, near: &[Particle], h: f32, slope: f32) -> bool {
    let [.., a, b] = row else { return false };
    let pitch = b.x() - a.x();
    (0.35 * h..1.2 * h).contains(&pitch)
        && (next.x() - b.x() - 2. * pitch).abs() < 0.34 * pitch
        && near.iter().any(|other| {
            (other.x() - next.x() - pitch).abs() < pitch * 0.27
                && (0.64..1.42).contains(&(other.h() as f32 / next.h() as f32))
                && other.peak.abs_diff(next.peak) <= 32
                && ((other.b - next.b) as f32 - slope * (other.x() - next.x())).abs() < h * 0.12
        })
}

fn candidate(cc: &[Particle], point: [f32; 2], level: u8, light: bool, best: &mut Option<Row>) {
    let [px, py] = point;
    for &seed in cc {
        let h = seed.h() as f32;
        if h < 11.
            || seed.w() as f32 > h * 1.45
            || (seed.x() - px).abs() > 1.35 * h
            || (seed.y() - py).abs() > h
        {
            continue;
        }
        let from = cc.partition_point(|g| g.x() < seed.x() - h * 13.);
        let to = cc.partition_point(|g| g.x() < seed.x() + h * 13.);
        let near = &cc[from..to];
        let mut slopes: Vec<f32> = vec![];
        for &other in near {
            let dx = other.x() - seed.x();
            if dx.abs() < 1.1 * h || !(0.62..1.55).contains(&(other.h() as f32 / h)) {
                continue;
            }
            let slope = (other.b - seed.b) as f32 / dx;
            if slope.abs() < 0.96 && slopes.iter().all(|&s| (s - slope).abs() > 0.025) {
                slopes.push(slope)
            }
        }
        for mut slope in slopes {
            let mut bottom = seed.b as f32 - seed.x() * slope;
            let mut good = vec![];
            for iter in 0..2 {
                good.clear();
                let mut a = [0f32; 5];
                for &g in near {
                    if g.w() as f32 > 1.45 * g.h() as f32
                        || !(0.55..=1.56).contains(&(g.h() as f32 / h))
                        || g.peak.abs_diff(seed.peak) > 61
                    {
                        continue;
                    }
                    let err = (slope * g.x() + bottom - g.b as f32).abs() / h;
                    if err > 0.14 {
                        continue;
                    }
                    if good
                        .last()
                        .is_some_and(|l: &Particle| g.l - l.r > (h * 0.68) as i32)
                        && !spaced_pair(&good, g, near, h, slope)
                    {
                        if g.l as f32 > px {
                            break;
                        }
                        good.clear();
                        a = [0.; 5];
                    }
                    good.push(g);
                    let x = g.x() - px;
                    let y = g.b as f32 - py;
                    let w = 1. - err * 5.;
                    a[0] += w;
                    a[1] += w * x;
                    a[2] += w * y;
                    a[3] += w * x * x;
                    a[4] += w * x * y;
                }
                if good.len() < 4 || iter == 1 {
                    break;
                }
                let [n, sx, sy, xx, xy] = a;
                slope = (xy * n - sx * sy) / (xx * n - sx * sx).max(1.);
                bottom = (sy - slope * sx) / n + py - slope * px;
            }
            if good.len() < 4 || slope.abs() > 0.96 {
                continue;
            }
            // On a steep line the near cap can be much larger than
            // the far x-height. Only expand a baseline supported by
            // several independent characters and the pointer itself.
            let steep = slope.abs() > 0.54;
            if steep && good.len() < 5 {
                continue;
            }
            let good = if steep { &good[..] } else { word(&good) };
            let left = good[0].l as f32;
            let right = good.last().unwrap().r as f32;
            let length = right - left;
            let height = good.iter().map(|g| g.h() as f32).sum::<f32>() / good.len() as f32;
            if length < 1.65 * height
                || (slope.abs() < 0.065 && (good.len() < 6 || height < 18.))
                || !(left - height * 1.6..right + height * 1.6).contains(&px)
                || !(-0.14..1.22).contains(&((bottom + px * slope - py) / height))
            {
                continue;
            }
            let mut error = 0.;
            let mut detail = 0.;
            for g in good {
                error += (g.b as f32 - g.x() * slope - bottom).abs() / height;
                detail += (g.edge as f32 / g.runs as f32).min(52.);
            }
            let n = good.len() as f32;
            if error / n > 0.058
                || detail / n < 21.
                || good
                    .iter()
                    .filter(|g| g.area * 10 < g.h() * g.w() * 8)
                    .count()
                    < 3
            {
                continue;
            }
            let coverage = good.iter().map(|g| g.area as f32).sum::<f32>().sqrt();
            let score = (n - 5. * error).sqrt() * coverage * (0.5 + detail / n / 82.);
            if best.as_ref().is_some_and(|b| b.score >= score) {
                continue;
            }
            // A descender need not vote for the baseline. Grow back over
            // adjacent characters and punctuation on the same colour run.
            let mut left = left;
            let mut right = right;
            let peak = good.iter().map(|c| c.peak as f32).sum::<f32>() / n;
            // Match a space already seen inside the word, for example
            // the second space in a number between two ideographs.
            let gap = good
                .windows(2)
                .map(|p| (p[1].l - p[0].r) as f32)
                .fold(0.17 * height, f32::max)
                .min(0.44 * height);
            let adjacent = |c: &Particle| {
                let base = c.x() * slope + bottom;
                (c.peak as f32 - peak).abs() < 38.
                    && c.t as f32 >= base - height * if steep { 1.92 } else { 1.46 }
                    && c.b as f32 <= base + height * 0.51
                    && (0.29..if steep { 1.9 } else { 1.45 }).contains(&(c.h() as f32 / height))
            };
            for g in near.iter().rev().filter(|g| adjacent(g)) {
                if g.r as f32 >= left - gap {
                    left = left.min(g.l as f32)
                }
            }
            for g in near.iter().filter(|g| adjacent(g)) {
                if g.l as f32 <= right + gap {
                    right = right.max(g.r as f32)
                }
            }
            if !(left - 0.1 * height..right + 0.1 * height).contains(&px) {
                continue;
            }
            let mut letters = vec![];
            for g in near {
                let base = g.x() * slope + bottom;
                if g.x() >= left - 0.08 * height
                    && g.x() <= right + 0.08 * height
                    && g.t as f32 >= base - height * if steep { 1.95 } else { 1.53 }
                    && g.b as f32 <= base + height * 0.47
                    && g.area as f32 > height * height * 0.006
                {
                    letters.push(*g);
                }
            }
            if letters.len() >= 4 {
                *best = Some(Row {
                    level,
                    light,
                    letters,
                    slope,
                    bottom,
                    height,
                    score,
                });
            }
        }
    }
}

// In perspective the projected height of equal-sized letters varies
// linearly along the baseline. Use long pairs with compatible heights
// so a dot, descender or change of case cannot set the vanishing point.
fn taper(spans: &[(f32, f32)], width: f32) -> f32 {
    let mut slopes = vec![];
    for (i, &(x, h)) in spans.iter().enumerate() {
        for &(u, v) in &spans[i + 1..] {
            if u - x < width * 0.31 {
                continue;
            }
            let slope = (v - h) * 2. / (v + h) * width / (u - x);
            if slope.abs() < 0.31 {
                slopes.push(slope);
            }
        }
    }
    if slopes.len() < 4 {
        return 0.;
    }
    let i = slopes.len() / 2;
    let estimate = *slopes.select_nth_unstable_by(i, f32::total_cmp).1;
    if slopes
        .iter()
        .filter(|v| (**v - estimate).abs() < 0.075)
        .count()
        * 2
        < slopes.len()
    {
        return 0.;
    }
    estimate
}

impl Row {
    // Fit the two tangents to the ink itself. An axis-aligned
    // component's lower right corner is usually empty on a steep sign.
    // Its error grows with the width of the letter, shifting both the
    // baseline and the vanishing point on a line with mixed case.
    fn oblique_bounds(
        &self,
        groups: &[&[[f32; 2]]],
        origin: [usize; 2],
        dims: [usize; 2],
    ) -> Option<Quad> {
        let mut bins = vec![0f32; dims[0] + 2 * dims[1] + 3];
        let mut peak = 0.;
        let mut z = 0.;
        // A wide diagonal must not outvote every narrow upright. Measure
        // the concentration per letter before pooling the directions.
        for (step, n) in [(0.04, 15), (0.008, 5)] {
            let prior = z;
            for k in -n..=n {
                let angle = prior + k as f32 * step;
                let mut power = 0.;
                for g in groups {
                    bins.fill(0.);
                    for &[x, y] in *g {
                        let u = x - angle * y + dims[1] as f32;
                        let i = u as usize;
                        bins[i] += 1. - u.fract();
                        bins[i + 1] += u.fract();
                    }
                    power += bins
                        .windows(2)
                        .map(|p| (p[0] + p[1]).powi(2))
                        .sum::<f32>()
                        .sqrt()
                        / g.len() as f32;
                }
                if power > peak {
                    peak = power;
                    z = angle;
                }
            }
        }
        let ink: Vec<_> = groups
            .iter()
            .flat_map(|g| g.iter())
            .map(|&[x, y]| (x - z * y, y))
            .collect();
        let (l, r) = ink
            .iter()
            .fold((f32::MAX, f32::MIN), |(l, r), &(u, _)| (l.min(u), r.max(u)));
        let mid = 0.5 * (l + r);
        let tangent = |sign: f32| {
            let mut buffer = Vec::with_capacity(ink.len());
            let mut best = (f32::MAX, 0.);
            for j in -28..=28 {
                let slope = self.slope + j as f32 * 0.012;
                if 1. - z * slope < 0.46 {
                    continue;
                }
                let k = slope / (1. - z * slope);
                buffer.clear();
                buffer.extend(ink.iter().map(|&(u, y)| sign * (y - k * (u - mid))));
                // A speck of compression noise can't set an entire edge.
                let cut = ink.len() - 1 - ink.len() / 240;
                let value = *buffer.select_nth_unstable_by(cut, f32::total_cmp).1;
                if value < best.0 {
                    best = (value, k);
                }
            }
            best
        };
        let (top, a) = tangent(-1.);
        let (bottom, b) = tangent(1.);
        let height = top + bottom;
        if !(0.55..1.45).contains(&(height / self.height))
            || ((b - a) * (r - l)).abs() > 0.58 * height
        {
            return None;
        }
        let pad = 1.7 + 0.071 * height;
        let at = |u: f32, y: f32| {
            [
                (origin[0] as f32 + u + z * y) / dims[0] as f32,
                (origin[1] as f32 + y) / dims[1] as f32,
            ]
        };
        let (l, r) = (l - pad, r + pad);
        let q = [
            at(l, -top + a * (l - mid) - pad),
            at(r, -top + a * (r - mid) - pad),
            at(r, bottom + b * (r - mid) + pad),
            at(l, bottom + b * (l - mid) + pad),
        ];
        (plane::valid(q) && q.iter().flatten().all(|v| (0.0..=1.).contains(v))).then_some(q)
    }

    fn envelope(
        &self,
        gray: &[u8],
        stride: usize,
        origin: [usize; 2],
        dims: [usize; 2],
    ) -> Option<Quad> {
        let mut ink = vec![];
        let mut grad = vec![];
        let mut spans = vec![];
        let mut ranges = vec![];
        for g in &self.letters {
            let first = ink.len();
            let mut top = f32::MAX;
            let mut bottom = f32::MIN;
            for y in g.t as usize..g.b as usize {
                for x in g.l as usize..g.r as usize {
                    let i = y * stride + x;
                    let l = if self.light { gray[i] } else { 255 - gray[i] };
                    if l < self.level {
                        continue;
                    }
                    let x = x as f32 + 0.5;
                    let y = y as f32 + 0.5;
                    ink.push([x, y]);
                    let h = y - self.slope * x;
                    top = top.min(h);
                    bottom = bottom.max(h);
                    let gx = gray[i + 1] as f32 - gray[i - 1] as f32;
                    let gy = gray[i + stride] as f32 - gray[i - stride] as f32;
                    if gx.abs() > 14. && gy.abs() < 0.65 * gx.abs() {
                        grad.push(-gy / gx);
                    }
                }
            }
            if ink.len() - first >= 30 && g.h() as f32 > self.height * 0.43 {
                ranges.push(first..ink.len());
            }
            if bottom - top > self.height * 0.52 && (bottom - self.bottom).abs() < self.height * 0.2
            {
                spans.push((g.x(), bottom - top + 1.));
            }
        }
        if grad.len() < 32 || ink.len() < 72 {
            return None;
        }
        if self.slope.abs() > 0.34 && (4..=20).contains(&ranges.len()) && ink.len() < 50_000 {
            // Use the stroke cores for registration. Faint halos and
            // disconnected specks can enlarge a component's box.
            let strong: Vec<Vec<_>> = ranges
                .into_iter()
                .map(|r| {
                    ink[r]
                        .iter()
                        .copied()
                        .filter(|&[x, y]| {
                            let v = gray[y as usize * stride + x as usize];
                            (if self.light { v } else { 255 - v }) >= self.level.saturating_add(7)
                        })
                        .collect()
                })
                .collect();
            let groups: Vec<_> = strong
                .iter()
                .filter(|v| v.len() >= 16)
                .map(Vec::as_slice)
                .collect();
            if groups.len() >= 4
                && let Some(q) = self.oblique_bounds(&groups, origin, dims)
            {
                return Some(q);
            }
        }
        let n = grad.len() / 2;
        let mut z = *grad.select_nth_unstable_by(n, f32::total_cmp).1;
        // A blurred stem breaks into scale-dependent stair steps. Its
        // projected ink still concentrates along the original direction.
        let rows = gray.len() / stride;
        let mut bins = vec![0f32; stride + rows * 2 + 3];
        let step = (ink.len() / 6000).max(1);
        let mut peak = 0.;
        for delta in [0.04, 0.008] {
            let prior = z;
            for j in -6..=6 {
                let k = prior + j as f32 * delta;
                if k.abs() > 0.7 {
                    continue;
                }
                bins.fill(0.);
                for &[x, y] in ink.iter().step_by(step) {
                    let s = x - k * y + rows as f32;
                    let i = s as usize;
                    let f = s - i as f32;
                    bins[i] += 1. - f;
                    bins[i + 1] += f;
                }
                let power = bins.windows(2).map(|s| (s[0] + s[1]).powi(2)).sum::<f32>();
                if power > peak {
                    z = k;
                    peak = power;
                }
            }
        }
        let pad = 1.5 + 0.085 * self.height;
        let (mut l, mut r) = (f32::MAX, f32::MIN);
        for p in &mut ink {
            let [x, y] = *p;
            let u = x - z * y;
            *p = [u, y - self.slope * x - self.bottom];
            l = l.min(u);
            r = r.max(u);
        }
        let depth = taper(&spans, r - l);
        if self.slope.abs() < 0.065 && depth.abs() < 0.055 {
            return None;
        }
        let scale = |u: f32| 1. + depth * ((u - l) / (r - l) - 0.5);
        let (mut t, mut b) = (f32::MAX, f32::MIN);
        for [u, v] in ink {
            t = t.min(v / scale(u));
            b = b.max(v / scale(u));
        }
        let at = |u: f32, v: f32| {
            let v = v * scale(u);
            let x = (u + z * (self.bottom + v)) / (1. - z * self.slope);
            let y = v + self.bottom + self.slope * x;
            [
                (x + origin[0] as f32) / dims[0] as f32,
                (y + origin[1] as f32) / dims[1] as f32,
            ]
        };
        let q = [
            at(l - pad, t - pad),
            at(r + pad, t - pad),
            at(r + pad, b + pad),
            at(l - pad, b + pad),
        ];
        let q = q.map(|p| p.map(|x| x.clamp(0., 1.)));
        plane::valid(q).then_some(q)
    }
}

// Defocus can join several stems before the background disappears.
// Split just that connected patch at its *own* contrast, leaving nearby
// highlights and borders out of the threshold estimate.
fn split_ink(
    gray: &[u8],
    stride: usize,
    point: [f32; 2],
    patch: Particle,
    light: bool,
    level: u8,
) -> Option<Row> {
    let l = patch.l as usize - 1;
    let t = patch.t as usize - 1;
    let (w, h) = ((patch.w() + 2) as usize, (patch.h() + 2) as usize);
    let mut tile = Vec::with_capacity(w * h);
    for y in t..t + h {
        let start = y * stride + l;
        tile.extend_from_slice(&gray[start..start + w]);
    }
    if !light {
        for x in &mut tile {
            *x = 255 - *x;
        }
    }
    let shift = [point[0] - l as f32, point[1] - t as f32];
    let mut rows = vec![];
    let contrast = usize::from(patch.peak - level);
    // On a soft edge the interval from separating to breaking a
    // character can be just two code values. Bound work on crisp edges.
    for offset in (contrast / 3..4 * contrast / 5).step_by((contrast / 32).max(1)) {
        let value = level + offset as u8;
        let mut cc = components(&tile, w, h, value, h);
        cc.retain(|p| p.h() * 3 >= patch.h() && p.w() * 2 < patch.w());
        if cc.len() < 4 {
            continue;
        }
        cc.sort_unstable_by_key(|p| p.l + p.r);
        let mut found = None;
        candidate(&cc, shift, value, light, &mut found);
        // A stem can break short of the baseline while its top is
        // still intact. Fit the caps with the same line estimator.
        if found.is_none() {
            let flip = |p: &mut Particle| {
                (p.t, p.b) = (h as i32 - p.b, h as i32 - p.t);
            };
            cc.iter_mut().for_each(flip);
            candidate(
                &cc,
                [shift[0], h as f32 - shift[1]],
                value,
                light,
                &mut found,
            );
            if let Some(g) = &mut found {
                g.slope = -g.slope;
                g.bottom = h as f32 - g.bottom + g.height;
                g.letters.iter_mut().for_each(flip);
                g.score *= 0.75;
            }
        }
        if let Some(row) = found
            && row.slope.abs() >= 0.07
            && row.letters.first()?.l + w as i32 - row.letters.last()?.r <= w as i32 / 4
        {
            rows.push(row);
        }
    }
    let at = (0..rows.len())
        .filter(|&i| {
            rows.iter()
                .any(|s| s.level != rows[i].level && (s.slope - rows[i].slope).abs() < 0.075)
        })
        .max_by(|&i, &j| rows[i].score.total_cmp(&rows[j].score))?;
    let mut row = rows.swap_remove(at);
    for g in &mut row.letters {
        g.l += l as i32;
        g.r += l as i32;
        g.t += t as i32;
        g.b += t as i32;
    }
    row.bottom += t as f32 - l as f32 * row.slope;
    Some(row)
}

/// A small, local threshold sweep is only run at the pointer. The normal
/// whole-frame detector and its caches stay independent of the query.
pub(crate) fn find(im: &RgbaImage, uv: [f64; 2]) -> Option<(Quad, Option<Quad>)> {
    if !uv.iter().all(|v| (0.0..=1.0).contains(v)) {
        return None;
    }
    let [iw, ih] = [im.width() as usize, im.height() as usize];
    let (x, y) = ((uv[0] * iw as f64) as usize, (uv[1] * ih as f64) as usize);
    let rx = (iw / 3).min(460);
    let ry = (ih / 4).min(270);
    let (l, t) = (x.saturating_sub(rx), y.saturating_sub(ry));
    let (w, h) = ((x + rx).min(iw) - l, (y + ry).min(ih) - t);
    if w < 36 || h < 32 {
        return None;
    }
    let point = [(x - l) as f32, (y - t) as f32];
    let mut gray = Vec::with_capacity(w * h);
    let mut hist = [0; 256];
    let mut count = 0;
    let mut inner = [0; 256];
    let mut n = 0;
    for v in t..t + h {
        for (j, p) in im.as_raw()[4 * (v * iw + l)..4 * (v * iw + l + w)]
            .chunks_exact(4)
            .enumerate()
        {
            let z = ((77 * p[0] as u32 + 150 * p[1] as u32 + 29 * p[2] as u32) >> 8) as u8;
            gray.push(z);
            if v.abs_diff(y) <= ry / 4 && (j + l).abs_diff(x) <= rx / 5 {
                hist[z as usize] += 1;
                count += 1;
                if v.abs_diff(y) <= ry / 9 {
                    inner[z as usize] += 1;
                    n += 1;
                }
            }
        }
    }
    let percentile = |hist: &[i32; 256], count: i32, k: i32| {
        let mut n = 0;
        hist.iter()
            .position(|&f| {
                n += f;
                n * 100 >= count * k
            })
            .unwrap() as u8
    };
    let scan = |gray: &[u8], value, light, best: &mut Option<Row>| {
        // Limit glyph height relative to the source. Using the local
        // crop rejects the near end of a large foreshortened line.
        let mut cc = components(gray, w, h, value, ih / 3);
        // Wide radicals are excluded from the baseline vote but can
        // still be part of the final ink envelope.
        cc.retain(|c| c.h() >= 5);
        cc.sort_unstable_by_key(|c| c.l + c.r);
        candidate(&cc, point, value, light, best);
        cc
    };
    let level = |k| percentile(&hist, count, k);
    let mid = level(50);
    let mut best = None;
    let mut joined = None;
    for light in [true, false] {
        let range = if light {
            level(96).saturating_sub(mid)
        } else {
            mid.saturating_sub(level(4))
        };
        if !light {
            for l in &mut gray {
                *l = 255 - *l;
            }
        }
        if range < 16 {
            continue;
        }
        let base = if light { mid } else { 255 - mid };
        for part in [0.24, 0.45, 0.68, 0.85] {
            let value = base + (range as f32 * part).round() as u8;
            let cc = scan(&gray, value, light, &mut best);
            if part <= 0.45 && joined.is_none() {
                joined = cc
                    .into_iter()
                    .find(|g| {
                        (22..=134).contains(&g.h())
                            && (g.h()..=224).contains(&g.w())
                            && g.runs >= 2 * g.h()
                            && g.peak - value >= 24
                            && (g.x() - point[0]).abs() < 0.5 * g.w() as f32
                            && (g.y() - point[1]).abs() < 0.46 * g.h() as f32
                    })
                    .map(|p| (p, light, value))
            }
        }
    }
    for v in &mut gray {
        *v = 255 - *v
    }
    if let Some(mut row) = best
        && let Some(q) = row.envelope(&gray, w, [l, t], [iw, ih])
    {
        // Keep the smaller hit available when the user means one word.
        let split = row
            .letters
            .windows(2)
            .position(|v| (v[1].l - v[0].r) as f32 > row.height * 0.66);
        let part = split.and_then(|i| {
            if i < 1 || i + 3 > row.letters.len() {
                return None;
            }
            let mid = (row.letters[i].r + row.letters[i + 1].l) as f32 * 0.5;
            if point[0] < mid {
                row.letters.truncate(i + 1)
            } else {
                row.letters.drain(..=i);
            }
            row.envelope(&gray, w, [l, t], [iw, ih])
        });
        return Some((q, part));
    }
    if let Some((patch, light, level)) = joined
        && let Some(row) = split_ink(&gray, w, point, patch, light, level)
        && let Some(q) = row.envelope(&gray, w, [l, t], [iw, ih])
    {
        return Some((q, None));
    }
    // A bright border can dominate the outer histogram while the actual
    // lettering occupies only a few code values. Use the inner strip and
    // require the same baseline to recur across contrast levels.
    let [low, center, high] = [8, 50, 92].map(|k| percentile(&inner, n, k));
    let spread = high - low;
    if !(12..=76).contains(&spread) {
        return None;
    }
    let gain = (112 / spread as i32).clamp(2, 5);
    for z in &mut gray {
        *z = ((i32::from(*z) - i32::from(center)) * gain + 128).clamp(0, 255) as u8;
    }
    let mut rows = Vec::new();
    for (light, edge) in [(true, high), (false, low)] {
        let range = edge.abs_diff(center);
        if !light {
            for z in &mut gray {
                *z = 255 - *z;
            }
        }
        if range < 9 {
            continue;
        }
        for n in 2..=6 {
            let step = (range as i32 * gain * n + 4) / 8;
            if step >= 120 {
                break;
            }
            let threshold = 128 + step as u8;
            let mut found = None;
            scan(&gray, threshold, light, &mut found);
            if let Some(g) = found {
                rows.push(g)
            }
        }
    }
    for z in &mut gray {
        *z = 255 - *z;
    }
    let repeated = |g: &&Row| {
        rows.iter().any(|v| {
            v.light == g.light
                && v.level != g.level
                && (v.slope - g.slope).abs() < 0.095
                && (v.height - g.height).abs() < 0.22 * g.height
                && (v.bottom - g.bottom + (v.slope - g.slope) * point[0]).abs() < g.height * 0.16
        })
    };
    rows.iter()
        .filter(repeated)
        .max_by(|u, v| u.score.total_cmp(&v.score))?
        .envelope(&gray, w, [l, t], [iw, ih])
        .map(|q| (super::faded::isolate(im, q), None))
}

/// A nearby edge can explain the motion of a sign even after its letters
/// disappear. Compare only directional contrast *within* the rectified row.
pub(crate) struct Stems([f32; 46 * 20]);
impl Stems {
    pub(crate) fn read(gray: &image::GrayImage, q: Quad) -> Self {
        use crate::homography::{H, sized};
        let (w, h) = gray.dimensions();
        let map = H::new(sized(q, w as f32, h as f32));
        let mut samples = [f32::NAN; 46 * 20];
        for (y, row) in samples.chunks_exact_mut(46).enumerate() {
            for (x, p) in row.iter_mut().enumerate() {
                let [u, v] = map.at((x as f32 + 0.5) / 23. - 1., (y as f32 + 0.5) / 10. - 1.);
                if u >= 0.5 && v >= 0.5 && u < w as f32 - 0.5 && v < h as f32 - 0.5 {
                    *p = crate::flow::sample(gray, u - 0.5, v - 0.5);
                }
            }
        }
        Self(samples)
    }
    pub(crate) fn agrees(&self, gray: &image::GrayImage, q: Quad, scaled: bool) -> bool {
        let (mut aa, mut ab, mut bb, mut n) = (0., 0., 0., 0);
        let other = Self::read(gray, q);
        let rows = || self.0.chunks_exact(46).zip(other.0.chunks_exact(46));
        for (key, current) in rows() {
            for (a, b) in key.windows(2).zip(current.windows(2)) {
                let (a, b) = (a[1] - a[0], b[1] - b[0]);
                if (a + b).is_finite() {
                    n += 1;
                    aa += a * a;
                    ab += a * b;
                    bb += b * b;
                }
            }
        }
        if bb >= (aa * 0.105).max(n as f32 * 9.) {
            // A partially visible word must agree more strongly on
            // its remaining strokes than a fully visible one.
            if n < 36 || (n < 450 && !scaled) {
                return false;
            }
            let required = if n >= 450 { 0.16 } else { 0.62 };
            return ab > required * (aa * bb).sqrt();
        }
        if !scaled || n < 540 || bb < 24. * n as f32 {
            return false;
        }
        // Foreshortening merges adjacent strokes. Compare with the
        // reference at a matching bandwidth before rejecting a weak edge.
        let mut contrast = crate::homography::Contrast::default();
        let mut measured = 0;
        for (key, current) in rows() {
            for (s, &v) in key.windows(5).zip(&current[2..]) {
                let l = (s[0] + 4. * s[1] + 6. * s[2] + 4. * s[3] + s[4]) / 16.;
                if (l + v).is_finite() {
                    contrast.add(l, v);
                    measured += 1;
                }
            }
        }
        let (a, b, c) = contrast.covariance();
        measured >= 450 && a.min(b) > 100. * measured as f32 && c > 0.46 * (a * b).sqrt()
    }
}
