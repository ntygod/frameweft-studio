//! Thin limbs with a short gap in local contrast get rejected by a
//! pixel-connected flood. Integrate signed line contrast along a path
//! instead. Trace only out from the silhouette, with a curvature prior.
use super::*;
use std::collections::HashMap;

struct Line<'a> {
    gray: &'a [f32],
    cross: isize,
    along: isize,
    w: usize,
    h: usize,
    vertical: bool,
    sign: f32,
}
impl Line<'_> {
    fn at(&self, start: usize, t: isize, b: isize) -> Option<usize> {
        let (x, y) = (start % self.w, start / self.w);
        let (u, v) = if self.vertical {
            (b, t * self.along / self.w as isize)
        } else {
            (t * self.along, b)
        };
        let x = x.checked_add_signed(u)?;
        let y = y.checked_add_signed(v)?;
        if x < 6 || y < 6 || x + 6 >= self.w || y + 6 >= self.h {
            return None;
        }
        Some(y * self.w + x)
    }
    fn contrast(&self, i: usize) -> f32 {
        let a = self.gray[i.wrapping_add_signed(3 * self.cross)];
        let b = self.gray[i.wrapping_add_signed(-3 * self.cross)];
        let c = self.gray[i];
        (c - (a + b) * 0.5) * self.sign - (a - b).abs() * 0.38
    }
    fn advance(&self, mut i: usize, dist: &[u16], prior: &[u8], path: &mut Vec<usize>) {
        path.clear();
        path.push(i);
        let mut slope = 0isize;
        let mut energy = 0.;
        let mut good = 0;
        let mut misses = 0;
        let mut end = 0;
        for step in 0..16 {
            let mut best = -5.;
            let mut win = 0;
            let span = if step == 0 { 10 } else { 3 };
            for inc in -span..=span {
                let db = slope + inc;
                if db.abs() > 11 {
                    continue;
                }
                let mut score = 0.;
                let mut samples = 0;
                for t in 1..=8 {
                    let Some(k) = self.at(i, t, (t * db + 4) >> 3) else {
                        break;
                    };
                    if prior[k] > 160 {
                        break;
                    }
                    score += self.contrast(k).clamp(-21., 70.);
                    samples += 1;
                }
                if samples < 8 {
                    continue;
                }
                let score = score / 8.
                    - if step > 0 {
                        (inc * inc) as f32 * 0.68
                    } else {
                        0.
                    };
                if score > best {
                    win = db;
                    best = score
                }
            }
            if best < -4. {
                break;
            }
            slope = win;
            let mut next = i;
            for t in 1..=8 {
                let k = self.at(i, t, (t * win + 4) >> 3).unwrap();
                let d = self.contrast(k);
                energy += d.clamp(-12., 60.);
                good += usize::from(d > 11.);
                next = k;
                path.push(k);
            }
            if best < 11. {
                misses += 1;
            } else {
                misses = 0;
                end = path.len()
            }
            if misses >= 2 || dist[next] < dist[i].saturating_sub(10) {
                break;
            }
            i = next;
        }
        let n = path.len() as f32;
        if end < 33 || energy < 16. * n || (good as f32) < 0.64 * n || dist[path[end - 1]] < 175 {
            path.clear()
        } else {
            path.truncate(end)
        }
    }
}
// Reconstruct endpoint colour from the best supported foreground sample
// near the root. Recover narrow, partially covered pixels on either side.
pub(super) fn trace(
    im: &RgbaImage,
    prior: &[u8],
    dist: &[u16],
    appearance: &Appearance,
    out: &mut HashMap<usize, Estimate>,
    proven: &mut Vec<usize>,
    tracks: &mut Tracks,
    adaptive: bool,
) {
    let (w, h) = (im.width() as usize, im.height() as usize);
    if w < 32 || h < 32 {
        return;
    }
    let gray = im
        .as_raw()
        .chunks_exact(4)
        .map(|c| 0.25 * c[0] as f32 + 0.58 * c[1] as f32 + 0.17 * c[2] as f32)
        .collect::<Vec<f32>>();
    let mut path = Vec::new();
    let mut used = vec![false; w * h];
    let mut attempts = 0;
    let mut far_attempts = 0;
    for start in 0..w * h {
        if (!adaptive && dist[start] > 188)
            || !matches!(dist[start], 15..=648)
            || prior[start] >= 128
            || used[start]
        {
            continue;
        }
        let (x, y) = (start % w, start / w);
        if x < 14 || y < 14 || x + 14 >= w || y + 14 >= h {
            continue;
        }
        for vertical in [false, true] {
            let cross = if vertical { 1 } else { w };
            let offset = if vertical { w } else { 1 };
            let a = gray[start - 3 * cross];
            let b = gray[start + 3 * cross];
            let v = gray[start];
            let sign = (v - (a + b) * 0.5).signum();
            if (v - (a + b) * 0.5) * sign < 15. + 0.44 * (a - b).abs()
                || (v - gray[start - cross]) * sign < 0.
                || (v - gray[start + cross]) * sign <= 0.
            {
                continue;
            }
            let along = if dist[start + 4 * offset] > dist[start - 4 * offset] {
                offset as isize
            } else {
                -(offset as isize)
            };
            if dist[start.wrapping_add_signed(along * 5)] <= dist[start] {
                continue;
            }
            if dist[start] > 188 {
                far_attempts += 1;
                if far_attempts > 540 || (v - (a + b) * 0.5).abs() < 24. {
                    continue;
                }
            } else {
                attempts += 1;
                if attempts > 1080 {
                    continue;
                }
            }
            let line = Line {
                cross: cross as isize,
                along,
                w,
                h,
                vertical,
                sign,
                gray: &gray,
            };
            line.advance(start, dist, prior, &mut path);
            if path.is_empty() {
                continue;
            }
            let mut slope = if vertical {
                (path[8] % w) as isize - (path[0] % w) as isize
            } else {
                (path[8] / w) as isize - (path[0] / w) as isize
            };
            // Extrapolate the tangent back to the silhouette. Long
            // unrelated lines running along the surface are not limbs.
            if dist[start] > 188 {
                // Estimate the tangent over a longer baseline. Pixel-scale
                // phase error near the root magnifies across a faint gap.
                let k = path[16];
                slope = if vertical {
                    ((k % w) as isize - (start % w) as isize) / 2
                } else {
                    ((k / w) as isize - (start / w) as isize) / 2
                };
            }
            let mut contact = None;
            let mut support = 0;
            let max_gap = if adaptive { 72 } else { 38 };
            for t in 1isize..=max_gap {
                let Some(k) = line.at(start, -t, (4 - t * slope) >> 3) else {
                    break;
                };
                if prior[k] > 128 {
                    contact = Some(k);
                    break;
                }
                if line.contrast(k) > 7. {
                    support += 1
                }
            }
            let Some(base) = contact else { continue };
            if dist[start] > 412 && support < 8 {
                continue;
            }
            if dist[start] > 188 && (path.len() < 41 || support < 4) {
                continue;
            }
            if dist[start] > 156 && (path.len() < 41 || support < 2) {
                continue;
            }
            let mut root = None;
            let mut peak = -1.;
            let rgb = color(im, start);
            let bg = mix(
                color(im, start - 3 * cross),
                color(im, start + 3 * cross),
                0.5,
            );
            let ray = d(rgb, bg);
            for (dx, dy) in DIR {
                for r in [4, 7, 11, 15, 20, 26] {
                    let k = shift(
                        if dist[start] > 188 { base } else { start },
                        w,
                        h,
                        dx * r,
                        dy * r,
                    );
                    if prior[k] < 150 || (gray[k] - v) * sign < -20. {
                        continue;
                    }
                    let c = color(im, k);
                    let a = unit(dot(ray, d(c, bg)) / dot(d(c, bg), d(c, bg)).max(1.));
                    let err = norm(d(rgb, mix(bg, c, a)));
                    let score = appearance.score(c) - err / 360. + (gray[k] - v) * sign / 550.;
                    if err < 340. && score > peak {
                        peak = score;
                        root = Some(c)
                    }
                }
            }
            let Some(fg) = root else { continue };
            if peak < 0.36 {
                continue;
            }
            let mut plausible = 0;
            for &k in &path {
                let b = mix(color(im, k - 3 * cross), color(im, k + 3 * cross), 0.5);
                let ray = d(fg, b);
                let a = unit(dot(d(color(im, k), b), ray) / dot(ray, ray).max(1.));
                if a > 0.06 && norm(d(color(im, k), mix(b, fg, a))) < 390. {
                    plausible += 1
                }
            }
            if plausible * 5 < path.len() * 3 {
                continue;
            }
            let forward = path.len();
            // Back-fill the short, lower-contrast section between the
            // detected filament and the segmented silhouette. Never
            // insert synthetic pixels when there is no local evidence.
            for t in 1isize..=max_gap {
                let Some(k) = line.at(start, -t, (4 - t * slope) >> 3) else {
                    break;
                };
                if prior[k] >= 128 {
                    break;
                }
                path.push(k)
            }
            if forward < 41 && plausible * 5 < forward * 4 {
                continue;
            }
            if forward >= 33 {
                let mut ordered: Vec<_> = path[forward..]
                    .iter()
                    .rev()
                    .chain(&path[..forward])
                    .copied()
                    .collect();
                if along < 0 {
                    ordered.reverse()
                }
                let x = if vertical {
                    ordered[0] / w
                } else {
                    ordered[0] % w
                } as i32;
                let y = ordered
                    .iter()
                    .map(|&i| {
                        if vertical {
                            (i % w) as f32
                        } else {
                            (i / w) as f32
                        }
                    })
                    .collect();
                let initial = Curve {
                    vertical,
                    x,
                    y,
                    sign,
                    fg: fg.map(|q| q as u8),
                };
                if !initial.isolated(im) {
                    continue;
                }
                if tracks.len() < 5 && forward >= 41 && plausible * 4 >= forward * 3 {
                    tracks.push((initial, 0))
                }
            }
            for &k in &path {
                let a = color(im, k - 3 * cross);
                let b = color(im, k + 3 * cross);
                for delta in -2isize..=2 {
                    let j = k.wrapping_add_signed(delta * cross as isize);
                    used[j] = true;
                    if prior[j] > 128 {
                        continue;
                    }
                    let bg = mix(a, b, 0.5 + delta as f32 / 6.);
                    let ray = d(fg, bg);
                    let v = color(im, j);
                    let alpha = unit(dot(d(v, bg), ray) / dot(ray, ray).max(1.));
                    let err = norm(d(v, mix(bg, fg, alpha)));
                    if err < 450. && alpha > 0.065 && norm(d(v, bg)) > 75. {
                        let next = Estimate {
                            alpha,
                            fg,
                            bg,
                            reliability: unit(1. - err / 1000.),
                        };
                        if forward >= 41 {
                            proven.push(j);
                        }
                        out.entry(j)
                            .and_modify(|e| {
                                if e.alpha < alpha {
                                    *e = next
                                }
                            })
                            .or_insert(next);
                    }
                }
            }
        }
    }
}

// Carry only the geometry and an estimate of the material colour. Ask
// the current pixels to confirm the line, its root and its signed contrast
// again. A line that disappears must not turn into an empty brush stroke.
use crate::strand::Curve;
// The two sides of a fine line may differ more than the line differs
// from its background. Fit the measured cross sections to the confirmed
// path, keeping short, bracketed gaps in the original colour solve. Use
// their neighbouring width and opacity only to regularise the inverse;
// no extrapolation to open ends. Called also on backwards-registered lines.
pub(super) fn sample(im: &RgbaImage, curve: &Curve, out: &mut Vec<crate::strand::Fringe>) {
    let first = out.len();
    curve.fringe(im, out);
    let n = curve.y.len();
    if n < 32 || out.len() - first < n / 2 {
        return;
    }
    let mut profile = vec![(0., 0., 0u8); n];
    for p in &out[first..] {
        let (along, v) = if curve.vertical {
            (p.y, p.x)
        } else {
            (p.x, p.y)
        };
        let i = (along - curve.x) as usize;
        let (moment, area, peak) = &mut profile[i];
        *moment += v as f32 * f32::from(p.alpha);
        *area += f32::from(p.alpha);
        *peak = (*peak).max(p.alpha);
    }
    let (w, h) = (im.width() as i32, im.height() as i32);
    let coord = |x, y| if curve.vertical { (y, x) } else { (x, y) };
    let fg = curve.fg.map(f32::from);
    let mut previous = None;
    for r in 0..n {
        if profile[r].2 < 18 {
            continue;
        }
        let Some(l) = previous.replace(r) else {
            continue;
        };
        if r == l + 1 || r - l > 6 {
            continue;
        }
        let pos = |i: usize| profile[i].0 / profile[i].1;
        let width = |i: usize| (profile[i].1 / f32::from(profile[i].2)).clamp(1., 3.);
        if (pos(l) - pos(r)).abs() > 2. * (r - l) as f32 + 1. {
            continue;
        }
        for j in l + 1..r {
            let t = (j - l) as f32 / (r - l) as f32;
            let x = curve.x + j as i32;
            let y = curve.y[j] + (pos(l) - curve.y[l]) * (1. - t) + (pos(r) - curve.y[r]) * t;
            let center = y.round() as i32;
            let (u, v) = coord(x, center);
            if u < 4 || v < 4 || u + 4 >= w || v + 4 >= h {
                continue;
            }
            let get = |d: i32| {
                let (u, v) = coord(x, center + d);
                color(im, (v * w + u) as usize)
            };
            let (a, b) = (get(-3), get(3));
            let peak =
                (f32::from(profile[l].2) * (1. - t) + f32::from(profile[r].2) * t).min(135.) / 255.;
            let sigma = 0.42 * (width(l) * (1. - t) + width(r) * t);
            for d0 in -2..=2 {
                let distance = (center + d0) as f32 - y;
                let prior = peak * (-0.5 * (distance / sigma).powi(2)).exp();
                if prior < 0.035 {
                    continue;
                }
                let bg = mix(a, b, 0.5 + d0 as f32 / 6.);
                let c = get(d0);
                let ray = d(fg, bg);
                let opacity = unit((dot(d(c, bg), ray) + 5400. * prior) / (dot(ray, ray) + 5400.));
                let residual = norm(d(c, mix(bg, fg, opacity)));
                let alpha = opacity.min(prior * 1.1) * unit(1. - residual / 1050.);
                if alpha > 0.03 {
                    let (x, y) = coord(x, center + d0);
                    out.push(crate::strand::Fringe {
                        x,
                        y,
                        alpha: (alpha * 255.).round() as u8,
                        fg: curve.fg,
                    });
                }
            }
        }
    }
}

pub(super) type Tracks = Vec<(Curve, u8)>;
pub(super) fn extend(
    im: &RgbaImage,
    prior: &[u8],
    dist: &[u16],
    origin: [i32; 2],
    previous: &Previous,
    tracks: &mut Tracks,
) -> Vec<crate::strand::Fringe> {
    let (w, h) = (im.width() as usize, im.height() as usize);
    let mut result = Vec::new();
    for (old, age) in &previous.strands {
        if *age >= 12 || tracks.len() >= 6 {
            continue;
        }
        let offset = [
            previous.origin[0] - origin[0],
            previous.origin[1] - origin[1],
        ];
        let motion = offset.map(|a| -a.clamp(-22, 22) as f32);
        let Some((next, v)) = old.shifted(offset[0], offset[1]).seek(im, motion, 12) else {
            continue;
        };
        if v < 16. || !next.isolated(im) {
            continue;
        }
        let idx = |k: usize| {
            let (a, b) = ((next.x + k as i32) as usize, next.y[k].round() as usize);
            let (x, y) = if next.vertical { (b, a) } else { (a, b) };
            if x < w && y < h {
                Some(y * w + x)
            } else {
                None
            }
        };
        let n = next.y.len();
        let root = [idx(0), idx(n - 1)]
            .into_iter()
            .flatten()
            .any(|k| dist[k] < 190);
        let outside = (0..n)
            .filter_map(idx)
            .filter(|&i| prior[i] < 128 && dist[i] > 80)
            .count();
        if !root || outside * 2 < n {
            continue;
        }
        next.fringe(im, &mut result);
        let dup = tracks.iter().any(|(a, _)| {
            if next.vertical != a.vertical {
                return false;
            }
            let l = a.x.max(next.x);
            let r = (a.x + a.y.len() as i32).min(next.x + n as i32);
            if r - l < 14 {
                return false;
            }
            let k = (l + r) / 2;
            (a.y[(k - a.x) as usize] - next.y[(k - next.x) as usize]).abs() < 5.
        });
        if !dup {
            tracks.push((next, age + 1))
        }
    }
    result
}
