//! Restore local detail in the stable plate, never on each output frame.
//! A donor under a penumbra may still supply a reliable contrast measurement.
//! Unobserved flat patches use deterministic texture quilting; provenance
//! stays "painted", even if texture rather than radiance was observed.
use super::*;

fn relief(d: &Donor, u: f32, v: f32, base: Col) -> Option<f32> {
    let (w, h) = d.im.dimensions();
    let [a, b] = H(d.pose.m).at(u, v);
    let x = (a * w as f32) as u32;
    let y = (b * h as f32) as u32;
    if x < 4
        || y < 4
        || x >= w.saturating_sub(4)
        || y >= h.saturating_sub(4)
        || d.mask.at(x, y) == 255
    {
        return None;
    }
    let c = color(&d.im[(x, y)]);
    let k = (lum(base) + 8.) / (lum(c) + 8.);
    if !(0.73..=1.85).contains(&k) || length(sub(base, mul(c, k))) > 39. {
        return None;
    }
    let mut mean = 0.;
    for (a, b) in [
        (x - 4, y),
        (x + 4, y),
        (x, y - 4),
        (x, y + 4),
        (x + 3, y - 3),
        (x - 3, y + 3),
        (x - 3, y - 3),
        (x + 3, y + 3),
    ] {
        if d.mask.at(a, b) == 255 {
            return None;
        }
        mean += lum(color(&d.im[(a, b)]));
    }
    Some(((lum(c) - mean * 0.125) * k).clamp(-28., 28.))
}

#[derive(Default, Clone, Copy)]
struct Swatch {
    color: Col,
    noise: f32,
    peak: f32,
    missing: u32,
}
const D: usize = 10;
pub(super) fn restore(
    chart: &mut RgbaImage,
    origin: [i32; 2],
    dim: [u32; 2],
    donors: &[Donor],
    shadows: bool,
) {
    let (w, h) = (chart.width() as usize, chart.height() as usize);
    if w < 6 * D || h < 6 * D || w * h > 9_000_000 {
        return;
    }
    let solid = |i: usize| chart.as_raw()[4 * i + 3] != 1;
    let n = w * h;
    let image = chart.as_raw();
    let rgb = |i: usize| {
        [
            image[i * 4] as f32,
            image[i * 4 + 1] as f32,
            image[i * 4 + 2] as f32,
        ]
    };
    let mut high = vec![0f32; n];
    high.par_chunks_mut(w)
        .enumerate()
        .with_min_len(24)
        .for_each(|(y, line)| {
            if y < 4 || y + 4 >= h {
                return;
            }
            for x in 4..w - 4 {
                let i = y * w + x;
                let mut sum = 0.;
                for d in [4, w * 4, 3 * w + 3, 3 * w - 3] {
                    sum += lum(rgb(i + d)) + lum(rgb(i - d));
                }
                line[x] = lum(rgb(i)) - sum * 0.125
            }
        });
    let (cols, rows) = ((w - 1) / D, (h - 1) / D);
    let mut tiles = vec![Swatch::default(); cols * rows];
    for v in 1..rows {
        for u in 1..cols {
            let p = &mut tiles[v * cols + u];
            for y in (v - 1) * D..(v + 1) * D {
                for i in y * w + (u - 1) * D..y * w + (u + 1) * D {
                    p.color = add(p.color, rgb(i));
                    p.missing += (!solid(i)) as u32;
                    p.peak = p.peak.max(high[i].abs());
                    p.noise += high[i].abs().min(18.);
                }
            }
            p.color = mul(p.color, 1. / (4 * D * D) as f32);
            p.noise /= (4 * D * D) as f32;
        }
    }
    let mut patch = vec![None; tiles.len()];
    // Match low frequencies and the *typical* contrast of nearby intact
    // patches. A single hairline crack or an out-of-focus patch should
    // not be copied repeatedly into the centre of the hole.
    patch
        .par_iter_mut()
        .enumerate()
        .with_min_len(32)
        .for_each(|(i, out)| {
            let a = tiles[i];
            if a.missing < 12 || a.noise > 6. {
                return;
            }
            let (x, y) = (i % cols, i / cols);
            let mut nearby = Vec::with_capacity(128);
            let mut total = 0.;
            let mut weight = 0.;
            for v in y.saturating_sub(15).max(2)..(y + 16).min(rows - 1) {
                for u in x.saturating_sub(15).max(2)..(x + 16).min(cols - 1) {
                    let k = v * cols + u;
                    let b = tiles[k];
                    if b.missing > 0 || b.peak > 48. || b.noise > 8. {
                        continue;
                    }
                    let dist = (u.abs_diff(x).pow(2) + v.abs_diff(y).pow(2)) as f32;
                    let delta = length(sub(a.color, b.color));
                    if delta > 74. {
                        continue;
                    }
                    let cost = 1. + dist / 16. + (delta / 26.).powi(2);
                    let w = 1. / (cost * cost);
                    total += w * b.noise;
                    weight += w;
                    nearby.push((k, cost))
                }
            }
            if weight < 0.008 || nearby.len() < 6 {
                return;
            }
            let expected = total / weight;
            if expected < 0.75 || a.noise > expected * 0.86 {
                return;
            }
            let mut best = f32::INFINITY;
            for (k, cost) in nearby {
                let b = tiles[k];
                let tie = ((i as u32).wrapping_mul(2654435761)
                    ^ (k as u32).wrapping_mul(1640531513))
                    >> 22;
                let error = cost
                    * (1.
                        + ((b.noise / expected - 1.24) * 2.2).powi(2)
                        + tie as f32 / 2600.
                        + (b.peak / (15. + 10. * expected)).powi(2));
                if error < best {
                    best = error;
                    *out = Some((k, ((1. - a.noise / expected) * 1.52).clamp(0., 1.22)));
                }
            }
        });
    let mut corrections = vec![0i16; n];
    corrections
        .par_chunks_mut(w)
        .enumerate()
        .with_min_len(12)
        .for_each(|(y, row)| {
            if y < D || y / D + 1 >= rows {
                return;
            }
            for x in D..(cols - 1) * D {
                let i = y * w + x;
                if solid(i) {
                    continue;
                }
                let mut residual = 0.;
                let mut amount_sum = 0.;
                let u = x / D;
                let v = y / D;
                for z in [v, v + 1] {
                    for q in [u, u + 1] {
                        if let Some((k, amount)) = patch[z * cols + q] {
                            let src = (y + (k / cols) * D - z * D) * w + x + (k % cols) * D - q * D;
                            let f = |p: usize, b: usize| {
                                let t = 1. - p.abs_diff(b * D) as f32 / D as f32;
                                t * t * (3. - 2. * t)
                            };
                            let a = amount * f(x, q) * f(y, z);
                            residual += high[src] * a;
                            amount_sum += a;
                        }
                    }
                }
                if shadows && amount_sum > 0.03 {
                    let u = (origin[0] as f32 + x as f32 + 0.5) / dim[0] as f32;
                    let v = (origin[1] as f32 + y as f32 + 0.5) / dim[1] as f32;
                    let mut samples = [0f32; 40];
                    let mut m = 0;
                    for d in donors {
                        if let Some(e) = relief(d, u, v, rgb(i)) {
                            samples[m] = e;
                            m += 1
                        }
                    }
                    if m >= 2 {
                        let (lo, middle, hi) =
                            samples[..m].select_nth_unstable_by(m / 2, |a, b| a.total_cmp(b));
                        let mut center = *middle;
                        if m % 2 == 0 {
                            center = (center + lo.iter().copied().fold(f32::NEG_INFINITY, f32::max))
                                * 0.5
                        }
                        let agreement = 1 + lo
                            .iter()
                            .chain(hi.iter())
                            .filter(|v| (**v - center).abs() < 4.)
                            .count();
                        let k = 0.92 * (agreement as f32 / m as f32).powi(2);
                        residual += k * (center - high[i] - residual);
                    }
                }
                row[x] = residual.clamp(-19., 19.).round() as i16;
            }
        });
    for (p, k) in chart.pixels_mut().zip(corrections) {
        if k != 0 {
            for i in 0..3 {
                p[i] = (p[i] as i16 + k).clamp(0, 255) as u8
            }
        }
    }
}
