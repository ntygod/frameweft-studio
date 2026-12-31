//! Complete the small gaps still covered in every borrowed view. A stroke
//! can interrupt an otherwise continuous window frame or road marking.
//! The two visible ends must agree both at the centre and across the edge.
//! These are estimates. Never include them in the observed pixel count.
use super::synthesis::error;
use super::*;
use rayon::prelude::*;

fn stripe(hole: &Hole, i: usize) -> Option<(Color, f32)> {
    let (w, h) = (hole.w as i32, hole.h as i32);
    let (x, y) = (i as i32 % w, i as i32 / w);
    let sample = |x: i32, y: i32| {
        if !(0..w).contains(&x) || !(0..h).contains(&y) {
            return None;
        }
        let k = (y * w + x) as usize;
        (hole.weight[k] == 0.).then_some(hole.data[k])
    };
    let mut sum = [0.; 3];
    let mut total = 0.;
    let mut best = 24.;
    for slope in -5i32..5 {
        for (u, v) in [(5, slope), (-slope, 5)] {
            let ray = |sign: i32| {
                for step in 1..=32 {
                    let p = x + sign * ((u * step + 2).div_euclid(5));
                    let q = y + sign * ((v * step + 2).div_euclid(5));
                    let Some(mid) = sample(p, q) else {
                        continue;
                    };
                    let tx = (-v * 3 + 2).div_euclid(5);
                    let ty = (u * 3 + 2).div_euclid(5);
                    if let (Some(a), Some(b)) = (sample(p - tx, q - ty), sample(p + tx, q + ty)) {
                        return Some((mid, a, b, step as f32));
                    }
                }
                None
            };
            let (Some((a, l, r, m)), Some((b, ll, rr, n))) = (ray(-1), ray(1)) else {
                continue;
            };
            let span = (m + n) * ((u * u + v * v) as f32).sqrt() / 5.;
            if span > 48. {
                continue;
            }
            let diff = error(a, b) * 0.6 + 0.2 * (error(l, ll) + error(r, rr));
            let peak = (error(l, a) + error(r, a)).min(error(b, ll) + error(b, rr));
            let cost = diff + span * 0.44 - 0.095 * peak.min(60.);
            if cost > 24. {
                continue;
            }
            let weight = (-cost * 0.2).exp();
            let fill = scale(add(scale(a, n), scale(b, m)), 1. / (m + n));
            sum = add(sum, scale(fill, weight));
            total += weight;
            if cost < best {
                best = cost;
            }
        }
    }
    (best < 23.).then(|| (scale(sum, 1. / total), ((23. - best) / 14.).min(1.)))
}

pub(super) fn bridge(hole: &Hole, filled: &mut [Color]) -> Vec<f32> {
    let mut confidence = vec![0.; filled.len()];
    let selected: Vec<_> = hole
        .pixels
        .par_iter()
        .filter_map(|&i| {
            if hole.weight[i] == 0. {
                return None;
            }
            stripe(hole, i).map(|(color, a)| (i, color, a))
        })
        .collect();
    if selected.is_empty() {
        return confidence;
    }
    let mut guided = filled.to_vec();
    for (i, rgb, a) in selected {
        guided[i] = add(filled[i], scale(sub(rgb, filled[i]), a));
        confidence[i] = a;
    }
    // Keep measured samples and unmasked surroundings fixed while
    // softening direction changes inside the gap.
    let w = hole.w;
    for &i in &hole.pixels {
        if confidence[i] == 0. || i < w || i + w >= filled.len() || i % w == 0 || i % w == w - 1 {
            continue;
        }
        let mut sum = scale(guided[i], 4.);
        for j in [i - 1, i + 1, i - w, i + w] {
            sum = add(sum, scale(guided[j], 2.));
        }
        for j in [i - w - 1, i - w + 1, i + w - 1, i + w + 1] {
            sum = add(sum, guided[j]);
        }
        filled[i] = add(scale(filled[i], 0.12), scale(sum, 0.88 / 16.));
    }
    confidence
}
