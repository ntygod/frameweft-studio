//! Estimate the camera translation from the *outside* of the mark.
//! Searching the requested rectangle would instead lock on to its artwork.
use super::{Pair, Reference};
use anyhow::{Result, ensure};
use image::{Rgba, RgbaImage, imageops};

fn distance(a: Rgba<u8>, b: Rgba<u8>) -> f32 {
    (a[0].abs_diff(b[0]) as f32 + a[1].abs_diff(b[1]) as f32 + a[2].abs_diff(b[2]) as f32) / 3.
}

fn sample(im: &RgbaImage, x: f32, y: f32) -> Rgba<u8> {
    let (i, j) = (x as u32, y as u32);
    let (dx, dy) = (x.fract(), y.fract());
    if dx == 0. && dy == 0. {
        return im[(i, j)];
    }
    let r = (i + 1).min(im.width() - 1);
    let b = (j + 1).min(im.height() - 1);
    let mut p = Rgba([0, 0, 0, 255]);
    for k in 0..3 {
        let top = im[(i, j)][k] as f32 * (1. - dx) + im[(r, j)][k] as f32 * dx;
        let bot = im[(i, b)][k] as f32 * (1. - dx) + im[(r, b)][k] as f32 * dx;
        p[k] = (top + (bot - top) * dy).round() as u8;
    }
    p
}

pub(super) fn align(
    source: [i64; 2],
    on: &RgbaImage,
    off: &RgbaImage,
    rect: [f64; 4],
) -> Result<Pair> {
    let (iw, ih) = on.dimensions();
    ensure!(off.dimensions() == (iw, ih), "参考帧的画幅不一致");
    let [x, y, w, h] = crate::vision::pixels(on, rect);
    ensure!(
        w >= 6 && h >= 6 && w <= 4096 && h <= 4096 && w * h <= 1_500_000,
        "请框选图形，宽高至少 6 像素，总面积不超过 150 万像素"
    );
    let pad = (w.min(h) / 5).clamp(7, 22);
    let step = (((w + h) as f64 * 2. * pad as f64 / 900.).sqrt().ceil() as usize).max(1);
    let mut ring = vec![];
    for j in (y.saturating_sub(pad)..(y + h + pad).min(ih)).step_by(step) {
        for i in (x.saturating_sub(pad)..(x + w + pad).min(iw)).step_by(step) {
            if i + 2 < x || i >= x + w + 2 || j + 2 < y || j >= y + h + 2 {
                ring.push((i, j, on[(i, j)]));
            }
        }
    }
    ensure!(ring.len() >= 32, "请缩小选区，在图形四周保留可比较的背景");
    let score = |dx: f32, dy: f32| {
        if x as f32 + dx < 0.
            || y as f32 + dy < 0.
            || (x + w) as f32 + dx > iw as f32
            || (y + h) as f32 + dy > ih as f32
        {
            return f32::INFINITY;
        }
        let mut sum = 0.;
        let mut count = 0;
        for &(i, j, px) in &ring {
            let (u, v) = (i as f32 + dx, j as f32 + dy);
            if u >= 0. && v >= 0. && u <= (iw - 1) as f32 && v <= (ih - 1) as f32 {
                sum += distance(px, sample(off, u, v)).min(36.);
                count += 1;
            }
        }
        if count * 3 < ring.len() * 2 {
            return f32::INFINITY;
        }
        sum / count as f32 + 0.022 * (dx.abs() + dy.abs())
    };
    // A tie over a flat or repetitive border favours the unshifted plate.
    let mut best = (score(0., 0.), 0., 0.);
    if best.0 > 1. {
        for (radius, spacing) in [(6, 2.), (2, 1.), (1, 0.5), (1, 0.25)] {
            let (_, u, v) = best;
            for j in -radius..=radius {
                for i in -radius..=radius {
                    let (dx, dy) = (u + i as f32 * spacing, v + j as f32 * spacing);
                    let e = score(dx, dy);
                    if e + 0.015 < best.0 {
                        best = (e, dx, dy);
                    }
                }
            }
        }
    }
    let (error, dx, dy) = best;
    let (clean, border_error) = if error > 9. && error < 22. {
        // Measure the compensated ring again when a single translation
        // cannot explain both foreground and background motion.
        let l = x.saturating_sub(pad);
        let t = y.saturating_sub(pad);
        let right = (x + w + pad).min(iw);
        let bottom = (y + h + pad).min(ih);
        let tile = local_plate(on, off, [l, t, right - l, bottom - t], [dx, dy], true);
        let local = ring
            .iter()
            .map(|&(i, j, p)| distance(p, tile[(i - l, j - t)]).min(36.))
            .sum::<f32>()
            / ring.len() as f32;
        (
            imageops::crop_imm(&tile, x - l, y - t, w, h).to_image(),
            local,
        )
    } else if error > 1.4 && error <= 9. {
        (local_plate(on, off, [x, y, w, h], [dx, dy], false), error)
    } else {
        (
            RgbaImage::from_fn(w, h, |i, j| {
                sample(off, (x + i) as f32 + dx, (y + j) as f32 + dy)
            }),
            error,
        )
    };
    ensure!(
        border_error < 11.,
        "源帧 {} 与 {} 周围画面对不上，请换成背景更接近、图形已消失的参考",
        source[0],
        source[1]
    );
    let marked = imageops::crop_imm(on, x, y, w, h).to_image();
    Ok(Pair {
        info: Reference {
            source,
            shift: [dx, dy],
            border_error,
            evidence: None,
        },
        marked,
        clean,
    })
}

// A moving subject can cross an otherwise well-aligned ring. Follow
// texture on the exposed background into the marked image. A patch
// attached to the overlay itself would incorrectly prefer zero motion.
fn local_plate(
    on: &RgbaImage,
    off: &RgbaImage,
    [x, y, w, h]: [u32; 4],
    [dx, dy]: [f32; 2],
    wide: bool,
) -> RgbaImage {
    use crate::flow::Patch;
    use image::GrayImage;
    use rayon::prelude::*;

    const STEP: usize = 6;
    const PAD: f32 = 14.;
    let gray = |image: &RgbaImage, tx: f32, ty: f32| {
        GrayImage::from_fn(w + 28, h + 28, |u, v| {
            let a = (x as f32 + u as f32 + tx - PAD).clamp(0., (image.width() - 1) as f32);
            let b = (y as f32 + v as f32 + ty - PAD).clamp(0., (image.height() - 1) as f32);
            let p = sample(image, a, b);
            image::Luma([
                ((77 * p[0] as u32 + 150 * p[1] as u32 + 29 * p[2] as u32 + 128) >> 8) as u8,
            ])
        })
    };
    let a = gray(off, dx, dy);
    let b = gray(on, 0., 0.);
    let cols = w as usize / STEP + 2;
    let rows = h as usize / STEP + 2;
    let offsets: Vec<_> = (0..cols * rows)
        .into_par_iter()
        .with_min_len(32)
        .map(|i| {
            let r = [
                PAD + ((i % cols) * STEP) as f32,
                PAD + ((i / cols) * STEP) as f32,
            ];
            let probe = |seed: [f32; 2]| {
                let (q, s) = Patch::create(&a, seed)?.align(&b, r, [1., 0.])?;
                if (r[0] - q[0]).powi(2) + (r[1] - q[1]).powi(2) > 36. {
                    return None;
                }
                Some((s, seed[0] - q[0], seed[1] - q[1]))
            };
            let mut best = probe(r).unwrap_or((0., 0., 0.));
            // Resolve parallax only at unreliable nodes. Require a better
            // local correlation to override the ring's single translation.
            if wide && best.0 < 0.84 {
                for x in [-6., 0., 6.] {
                    for y in [-6., 0., 6.] {
                        if x == 0. && y == 0. {
                            continue;
                        }
                        if let Some((s, u, v)) = probe([r[0] + x, r[1] + y]) {
                            let score = s - 0.00055 * (u * u + v * v);
                            if score > best.0 {
                                best = (score, u, v)
                            }
                        }
                    }
                }
            }
            let (s, u, v) = best;
            if s < 0.72 {
                return [0.; 3];
            }
            let weight = (s - 0.72).powi(2);
            [u * weight, v * weight, weight]
        })
        .collect();
    let mut field = vec![[0.; 2]; offsets.len()];
    for (i, d) in field.iter_mut().enumerate() {
        let (cx, cy) = (i % cols, i / cols);
        let mut mass = 0.006;
        for y in cy.saturating_sub(1)..=(cy + 1).min(rows - 1) {
            for x in cx.saturating_sub(1)..=(cx + 1).min(cols - 1) {
                let [u, v, z] = offsets[y * cols + x];
                let weight = if x == cx && y == cy { 4. } else { 1. };
                d[0] += u * weight;
                d[1] += v * weight;
                mass += z * weight;
            }
        }
        d[0] /= mass;
        d[1] /= mass;
    }
    RgbaImage::from_fn(w, h, |i, j| {
        let idx = j as usize / STEP * cols + i as usize / STEP;
        let u = (i as usize % STEP) as f32 / STEP as f32;
        let v = (j as usize % STEP) as f32 / STEP as f32;
        let shift = |k: usize| {
            let lerp = |j: usize| field[j][k] * (1. - u) + field[j + 1][k] * u;
            lerp(idx) * (1. - v) + lerp(idx + cols) * v
        };
        let a = ((x + i) as f32 + dx + shift(0)).clamp(0., (off.width() - 1) as f32);
        let b = ((y + j) as f32 + dy + shift(1)).clamp(0., (off.height() - 1) as f32);
        sample(off, a, b)
    })
}
