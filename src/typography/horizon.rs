//! Estimate residual horizontal foreshortening from the transcription.
//! Compare the ink distribution after shaping, before fitting point size
//! or tracking. Changing side lengths below leaves the word's ends fixed.
use super::*;

// Five horizontal bands retain ascenders and counters. Rectify the observed
// bands once per projective hypothesis, not once per font or glyph.
const BANDS: u32 = 5;
fn profile(im: &GrayImage, width: u32) -> Vec<f32> {
    mask_sample(im, width, BANDS)
        .into_raw()
        .into_iter()
        .map(f32::from)
        .collect()
}
fn rectify(row: &[f32], w: usize, k: f32) -> Vec<f32> {
    let mut data = vec![0.; row.len()];
    for i in 0..w {
        let x = (2 * i + 1) as f32 / w as f32 - 1.;
        let u = (x - k) / (1. - k * x);
        let p = ((1. + u) * w as f32 * 0.5 - 0.5).clamp(0., (w - 1) as f32);
        let a = p as usize;
        let b = (a + 1).min(w - 1);
        for (src, dst) in row.chunks_exact(w).zip(data.chunks_exact_mut(w)) {
            dst[i] = src[a] + (p - a as f32) * (src[b] - src[a]);
        }
    }
    data
}
fn energy(profile: &[f32]) -> f32 {
    profile.iter().map(|x| x * x).sum()
}

// A mixed line can have very different baselines for numbers and
// ideographs. Align the tilt and spread of the two ink distributions
// before asking a local gradient solver to match individual strokes.
fn moments(mask: &GrayImage) -> [f32; 3] {
    let (w, h) = mask.dimensions();
    let mut sum = [0f64; 6];
    for (i, p) in mask.as_raw().iter().enumerate() {
        let x = (2 * (i % w as usize) + 1) as f64 / w as f64 - 1.;
        let y = (2 * (i / w as usize) + 1) as f64 / h as f64 - 1.;
        for (s, v) in sum.iter_mut().zip([1., x, y, x * x, x * y, y * y]) {
            *s += *p as f64 * v;
        }
    }
    let [n, x, y, xx, xy, yy] = sum;
    let slope = (n * xy - x * y) / (n * xx - x * x).max(1.);
    let scatter = ((yy - y * y / n - slope * (xy - x * y / n)) / n).max(0.01);
    [
        ((y - slope * x) / n) as f32,
        slope as f32,
        scatter.sqrt() as f32,
    ]
}

fn residual(text: &str, row: &Row) -> Option<H> {
    let image = row.reference();
    let w = (text.chars().count() as u32 * 16).clamp(72, 224);
    let signal = profile(&image, w);
    let targets = (-32..=32)
        .map(|step| {
            let k = step as f32 * 0.005;
            let sample = rectify(&signal, w as usize, k);
            (k, energy(&sample), sample)
        })
        .collect::<Vec<_>>();
    let (_, families) = super::common_faces(text);
    let targets = &targets;
    let mut matches = families
        .par_iter()
        .filter(|&&family| installed(family))
        .flat_map_iter(|&family| {
            [false, true].into_iter().filter_map(move |bold| {
                let c = Clip {
                    font: family.into(),
                    text: text.into(),
                    bold,
                    size: 72.,
                    ..Clip::default()
                };
                let mask = crate::compose::proof(&c, &Finish::default()).ok()?;
                let trial = profile(&mask, w);
                let norm = energy(&trial);
                let mut best = (0., 0.);
                let mut current = 0.;
                for (k, total, sample) in targets {
                    let dot: f32 = trial.iter().zip(sample).map(|(a, b)| a * b).sum();
                    let score = 2. * dot / (norm + total).max(1.) - k.abs() * 0.065;
                    if *k == 0. {
                        current = score;
                    }
                    if score > best.0 {
                        best = (score, *k);
                    }
                }
                Some((best.0, best.1, current, mask))
            })
        })
        .collect::<Vec<_>>();
    let raw = matches.iter().map(|m| m.2).fold(0., f32::max);
    matches.sort_by(|a, b| b.0.total_cmp(&a.0));
    let &(quality, k, _, _) = matches.first()?;
    if quality <= 0.80 {
        return None;
    }
    let [l, t, r, b] = row.bounds;
    let (w, h) = ((r - l) as f32, (b - t) as f32);
    let seed = |k: f32, [dy, roll, gain]: [f32; 3]| {
        H::new(CORNERS.map(|[x, y]| {
            [
                l as f32 + w * 0.5 * (1. + x),
                t as f32 + h * 0.5 * (1. + dy + roll * x + gain * y * (1. + k * x)),
            ]
        }))
    };
    // Only comparable silhouettes may influence the baseline. In particular
    // a displaced dot must not redefine the top of the whole word.
    if w > 60. && h > 24. && quality < 0.985 {
        let pyramid = crate::flow::Pyramid::new(row.mask.clone());
        let [c, m, sigma] = moments(&image);
        let best = matches
            .par_iter()
            .take(3)
            .filter_map(|&(s, k, _, ref mask)| {
                if s + 0.055 < quality {
                    return None;
                }
                let face = mask_sample(mask, w as u32, h as u32);
                let [anchor, angle, height] = moments(&face);
                let ratio = (sigma / height).clamp(0.75, 1.08);
                let guess = seed(
                    k,
                    [
                        (c - anchor * ratio).clamp(-0.12, 0.12),
                        (m - angle * ratio).clamp(-0.33, 0.33),
                        ratio,
                    ],
                );
                let (fit, value) = crate::homography::fit_ink(face, &pyramid, guess)?;
                let movement = fit
                    .quad()
                    .iter()
                    .zip(guess.quad())
                    .map(|(u, v)| (u[0] - v[0]).hypot(u[1] - v[1]))
                    .fold(0., f32::max);
                (movement < 0.23 * h).then_some((fit, value))
            })
            .max_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((fit, _)) = best {
            return Some(fit);
        }
    }
    (quality > raw + 0.009).then(|| seed(k, [0., 0., 1.]))
}

pub(super) fn tune(frame: &RgbaImage, q: Quad, text: &str) -> Option<Quad> {
    let text = text.trim();
    if !(4..=80).contains(&text.chars().count()) {
        return None;
    }
    let [w, h] = size(sized(q, frame.width() as f32, frame.height() as f32));
    let factor = (720. / w).min(160. / h).min(1.);
    let (w, h) = ((w * factor).round() as usize, (h * factor).round() as usize);
    if w < 48 || h < 16 {
        return None;
    }
    let mut row = Row::measure(vec![tile(frame, q, w, h)], w, h, factor).ok()?;
    if !row.on_paper() {
        return None;
    }
    let [l, t, r, b] = row.bounds;
    let fit = residual(text, &row)?;
    // The registration maximises agreement with a candidate typeface.
    // A close match to its middle strokes can still crop the photographed
    // capitals. Keep the supplied corners if moving the trim there would
    // sacrifice a measurable part of the original ink to the seam.
    let inverse = fit.inverse();
    let mut total = 0.;
    let mut lost = 0.;
    for (x, y, px) in row.mask.enumerate_pixels() {
        if px[0] < 96 {
            continue;
        }
        let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
        let [u, v] = inverse.at(x, y);
        let gap =
            (w as f32 - u.abs() * (r - l) as f32).min(h as f32 - v.abs() * (b - t) as f32) * 0.5;
        let original = x.min(w as f32 - x).min(y).min(h as f32 - y);
        let mass = px[0] as f32 / 255.;
        total += mass;
        lost += mass * (original.min(1.) - gap.clamp(0., 1.)).max(0.);
    }
    if lost > (0.005_f32 * total).max(2.) {
        return None;
    }
    // Move the pin with the fitted word and keep its original breathing room.
    let map = H::new(q);
    let refined = CORNERS.map(|[x, y]| {
        let [a, b] = fit.at(x * w as f32 / (r - l) as f32, y * h as f32 / (b - t) as f32);
        map.at(2. * a / w as f32 - 1., 2. * b / h as f32 - 1.)
    });
    crate::plane::valid(refined).then_some(refined)
}
