//! Continue thin rules and straight edges through the stroke matte.
use super::{Chart, Color, d, dot, lerp, norm, smooth};

// Restore thin ruled lines and strong edges behind separated lettering.
// Require matching cross sections at both ends and continuation beyond them.
pub(super) fn continue_edges(c: &Chart, raw: &[Color], a: &[f32], out: &mut [Color]) {
    // Positions and gradients at entry and exit are sorted along the
    // traversal axis. A straight edge has slope <= 1 on at least one pass.
    let mut strength = vec![0.; a.len()];
    for (len, height, step, cross) in [(c.w, c.h, 1, c.w), (c.h, c.w, c.w, 1)] {
        let at = |x: usize, y: usize| x * step + y * cross;
        let mut enter = vec![];
        let mut exit = vec![];
        for x in 4..len - 4 {
            for y in 3..height - 4 {
                let i = at(x, y);
                let grad = d(raw[i + cross], raw[i]);
                if norm(grad) < 27. || (y - 2..=y + 3).any(|yy| a[at(x, yy)] > 0.) {
                    continue;
                }
                let touches = |u| (y - 2..=y + 3).any(|yy| a[at(u, yy)] > 0.);
                if touches(x + 1) && !touches(x - 1) {
                    enter.push((x, y, grad))
                }
                if touches(x - 1) && !touches(x + 1) {
                    exit.push((x, y, grad))
                }
            }
        }
        let row =
            |x: usize, y: usize| -> [Color; 6] { std::array::from_fn(|j| raw[at(x, y + j - 2)]) };
        // Comparison work is bounded even on a noisy, fragmented mask.
        let mut first = 0;
        for (x, y, g) in enter {
            while first < exit.len() && exit[first].0 < x + 4 {
                first += 1
            }
            let src = row(x, y);
            let signal = src.windows(2).map(|p| norm(d(p[0], p[1]))).sum::<f32>();
            let mut best = None;
            let mut quality = 0.;
            for &(u, v, h) in exit[first..].iter().take(256).take_while(|t| t.0 <= x + 46) {
                if y.abs_diff(v) > u - x || dot(g, h) < 1.9 * norm(g).max(norm(h)) {
                    continue;
                }
                let dst = row(u, v);
                let diff = (0..6).map(|j| norm(d(src[j], dst[j]))).sum::<f32>();
                if diff > signal * 0.64 {
                    continue;
                }
                let n = (u - x) as f32;
                let slope = (v as f32 - y as f32) / n;
                // Reject accidental matches between unrelated colours. A chord
                // must predict the observed profiles three pixels past each end.
                let valid = |x: usize, y: usize, sign: isize, src: &[Color; 6]| {
                    let mut err = 0.;
                    for m in [1, 3] {
                        let q = sign * m;
                        let x = x.wrapping_add_signed(q);
                        let r = (y as f32 + slope * q as f32).round() as usize;
                        if r < 2 || r + 3 >= height || (r - 2..=r + 3).any(|j| a[at(x, j)] > 0.) {
                            return false;
                        }
                        err += (0..6)
                            .map(|j| norm(d(src[j], raw[at(x, r + j - 2)])))
                            .sum::<f32>();
                    }
                    err < signal * 1.48
                };
                if !valid(x, y, -1, &src) || !valid(u, v, 1, &dst) {
                    continue;
                }
                let weight = (1. - diff / (signal * 0.82)) / (1. + n * 0.024);
                if weight > quality {
                    quality = weight;
                    best = Some((u, slope, dst));
                }
            }
            if let Some((u, slope, dst)) = best {
                // Interpolate perpendicular to the line, retaining its phase.
                for k in x + 1..u {
                    let center = y as f32 + slope * (k - x) as f32;
                    let t = (k - x) as f32 / (u - x) as f32;
                    for j in center.ceil() as usize - 2..=center.floor() as usize + 3 {
                        let i = at(k, j);
                        if a[i] <= 0. {
                            continue;
                        }
                        let z = j as f32 - center + 2.;
                        let w = (2.5 - (z - 2.5).abs()).clamp(0., 1.) * smooth(quality * 2.);
                        if w * quality <= strength[i] {
                            continue;
                        }
                        let l = (z as usize).min(4);
                        let sample = |q| lerp(src[q], dst[q], t);
                        let b = lerp(sample(l), sample(l + 1), z - l as f32);
                        out[i] = lerp(out[i], b, w);
                        strength[i] = w * quality;
                    }
                }
            }
        }
    }
}
