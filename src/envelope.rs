//! Exposure reconstruction in a shared stationary chart. Spatial passes only
//! act on sites with insufficient shadow clearance. They estimate the missing
//! illumination; the texture bands still come from actual observations.
use super::*;

#[derive(Clone, Copy, Default)]
struct Cell {
    color: Col,
    count: f32,
    trust: f32,
    rough: f32,
}
fn sample(p: &[Col], w: usize, h: usize, x: f32, y: f32) -> Col {
    let x = x.clamp(0., (w - 1) as f32);
    let y = y.clamp(0., (h - 1) as f32);
    let row = |j: usize| {
        let i = x as usize;
        mix(p[j * w + i], p[j * w + (i + 1).min(w - 1)], x.fract())
    };
    mix(row(y as usize), row((y as usize + 1).min(h - 1)), y.fract())
}
fn envelope(cells: &[Cell], w: usize, h: usize, depth: usize) -> Vec<Col> {
    let mut out;
    if w.max(h) > 5 {
        let (a, b) = (w.div_ceil(2), h.div_ceil(2));
        let mut small = vec![Cell::default(); a * b];
        for (i, v) in cells.iter().enumerate() {
            if v.count == 0. {
                continue;
            }
            let q = &mut small[i % w / 2 + i / w / 2 * a];
            let k = 0.015 + v.trust.powi(2);
            q.count += k;
            q.color = mix(q.color, v.color, k / q.count);
            q.trust = q.trust.max(v.trust);
        }
        let smooth = envelope(&small, a, b, depth + 1);
        out = (0..cells.len())
            .map(|i| {
                sample(
                    &smooth,
                    a,
                    b,
                    (i % w) as f32 * 0.5 - 0.25,
                    (i / w) as f32 * 0.5 - 0.25,
                )
            })
            .collect::<Vec<_>>();
    } else {
        out = cells.iter().map(|c| c.color).collect()
    }
    // Multigrid screened diffusion with no-flux boundaries, including at
    // the edge of the actual camera footprint.
    for pass in 0..if depth == 0 { 10 } else { 24 } {
        for k in 0..cells.len() {
            let i = if pass % 2 == 0 {
                k
            } else {
                cells.len() - 1 - k
            };
            let c = &cells[i];
            if c.count == 0. {
                continue;
            }
            let mut v = [0.; 3];
            let mut n = 0.;
            for j in [i.wrapping_sub(w), i + w, i.wrapping_sub(1), i + 1] {
                if j < cells.len() && (i % w).abs_diff(j % w) <= 1 && cells[j].count > 0. {
                    v = add(v, out[j]);
                    n += 1.;
                }
            }
            if n == 0. {
                continue;
            }
            let mean = mul(v, 1. / n);
            let prob = c.trust.powi(4);
            let anchor = if lum(c.color) > lum(mean) + 4. {
                0.05
            } else {
                0.
            };
            out[i] = mix(mean, c.color, 0.38 * prob + anchor);
        }
    }
    out
}
pub(super) fn balance(im: &mut RgbaImage, trust: &[u8]) {
    const STEP: usize = 5;
    let (a, b) = (im.width() as usize, im.height() as usize);
    let (w, h) = (a.div_ceil(STEP), b.div_ceil(STEP));
    let mut cells = vec![Cell::default(); w * h];
    for (i, p) in im.pixels().enumerate() {
        if p[3] == 0 {
            continue;
        }
        let q = &mut cells[(i % a) / STEP + i / a / STEP * w];
        let c = color(p);
        let delta = lum(sub(c, q.color));
        q.count += 1.;
        q.color = mix(q.color, c, 1. / q.count);
        q.rough += delta * lum(sub(c, q.color));
        q.trust += trust[i] as f32 / 255.;
    }
    for v in &mut cells {
        if v.count > 0. {
            v.trust /= v.count;
            v.rough = (v.rough / v.count).max(0.).sqrt();
        }
    }
    let guide = envelope(&cells, w, h, 0);
    let mut offsets = vec![[0.; 3]; w * h];
    for (i, v) in cells.iter().enumerate() {
        if v.count <= 0. {
            continue;
        }
        let mut near = [0.; 3];
        let mut sum = 0.;
        let mut rough = 0.;
        for y in (i / w).saturating_sub(1)..(i / w + 2).min(h) {
            for x in (i % w).saturating_sub(1)..(i % w + 2).min(w) {
                let c = &cells[y * w + x];
                if c.count > 0. {
                    let t = if x == i % w && y == i / w { 3. } else { 1. };
                    sum += t;
                    near = add(near, mul(c.color, t));
                    rough += t * c.rough;
                }
            }
        }
        let d = sub(guide[i], mul(near, 1. / sum));
        // Suppress large-scale changes over busy or differently coloured
        // surfaces: a brick joint is not a cast shadow.
        let flat = ((14. - rough / sum) / 9.).clamp(0., 1.);
        let scale = flat * (1. - v.trust.powi(2));
        offsets[i] = mul(d.map(|q| q.clamp(-16., 65.)), scale);
    }
    im.as_mut()
        .par_chunks_mut(4 * a)
        .enumerate()
        .with_min_len(32)
        .for_each(|(y, line)| {
            for (x, p) in line.chunks_exact_mut(4).enumerate() {
                let t = trust[y * a + x];
                if p[3] == 0 || t == 255 {
                    continue;
                }
                let v = sample(
                    &offsets,
                    w,
                    h,
                    (x as f32 + 0.5) / STEP as f32 - 0.5,
                    (y as f32 + 0.5) / STEP as f32 - 0.5,
                );
                let k = ((255 - t) as f32 / 60.).min(1.);
                for i in 0..3 {
                    p[i] = (p[i] as f32 + v[i] * k).round() as u8;
                }
            }
        });
}

/// A visibility transition should not create an image edge. Measure local
/// derivatives in one exposure, then integrate only a correction field.
/// Every reliable colour is a fixed constraint. A soft screen stops drift
/// across large and permanently hidden regions.
pub(super) fn seams(
    chart: &mut RgbaImage,
    origin: [i32; 2],
    dim: [u32; 2],
    observations: &[Donor],
    trust: &[u8],
) {
    let (w, h) = (chart.width() as usize, chart.height() as usize);
    let (a, b) = (dim[0] as f32, dim[1] as f32);
    let pixel = |k: usize| chart[((k % w) as u32, (k / w) as u32)];
    let read = |s: u8, k: usize| -> Option<Col> {
        let d = observations.get((s & 31).checked_sub(2)? as usize)?;
        let u = (origin[0] as f32 + (k % w) as f32 + 0.5) / a;
        let v = (origin[1] as f32 + (k / w) as f32 + 0.5) / b;
        let [x, y] = H(d.pose.m).at(u, v);
        let (x, y) = (x * a - 0.5, y * b - 0.5);
        if !(x >= 0. && x < a - 1. && y >= 0. && y < b - 1.) || d.mask.at(x as u32, y as u32) == 255
        {
            return None;
        }
        Some(d.pose.to_chart(rgb(&d.im, x, y), u, v))
    };
    let wanted = |i: usize, j: usize| -> Col {
        let (p, q) = (pixel(i), pixel(j));
        let raw = sub(color(&p), color(&q));
        if p[3] == 0 || q[3] == 0 || (p[3] & 31) == (q[3] & 31) || length(raw) < 1.5 {
            return [0.; 3];
        }
        let slope = |tag| Some(sub(read(tag, i)?, read(tag, j)?));
        let (s, t): (Option<Col>, Option<Col>) = (slope(p[3]), slope(q[3]));
        let (g, weight) = match (s, t) {
            (Some(x), Some(y)) => (
                mix(x, y, 0.5),
                1. / (1. + (length(sub(x, y)) / 48.).powi(2)),
            ),
            (Some(x), _) | (_, Some(x)) => (x, 0.86),
            _ => ([0.; 3], 0.53),
        };
        let k = length(raw);
        // Do not propagate the colour of an unrelated occluder or suppress
        // a high-contrast, unsupported edge in the original texture.
        let w = weight * (1. - ((k - 86.) / 120.).clamp(0., 0.97));
        mul(sub(g, raw).map(|q| q.clamp(-29., 29.)), w)
    };
    #[derive(Copy, Clone)]
    struct Constraint {
        k: usize,
        r: Col,
        damp: f32,
    }
    let rows: Vec<_> = (1..h - 1)
        .into_par_iter()
        .map(|y| {
            let mut v = Vec::new();
            for i in y * w + 1..(y + 1) * w - 1 {
                let p = pixel(i);
                if p[3] == 0 || trust[i] == 255 {
                    continue;
                }
                let mut r = [0.; 3];
                for j in [i - 1, i + 1, i - w, i + w] {
                    r = add(r, wanted(i, j));
                }
                let conf = trust[i] as f32 / 255.;
                v.push(Constraint {
                    k: i,
                    r,
                    damp: 1. / (4.033 + 0.5 * conf * conf),
                });
            }
            v
        })
        .collect();
    if rows.iter().all(Vec::is_empty) {
        return;
    }
    let mut d = vec![[0f32; 3]; w * h];
    for _ in 0..20 {
        for line in &rows {
            for &Constraint { k: i, r, damp } in line {
                let sum = add(add(d[i - 1], d[i + 1]), add(d[i - w], d[i + w]));
                d[i] = mix(d[i], mul(add(sum, r), damp), 1.56);
            }
        }
    }
    for row in rows {
        for c in row {
            let p = &mut chart[((c.k % w) as u32, (c.k / w) as u32)];
            for j in 0..3 {
                p[j] = (p[j] as f32 + d[c.k][j].clamp(-19., 19.)).round() as u8;
            }
        }
    }
}
