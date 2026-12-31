//! Sparse, motion-compensated inspection of the repaired source patch.
//! Each cached row is independent of its neighbours. A change to one
//! pose can affect three comparisons but only one source observation.
use super::{Axes, RgbaImage, lum, read};
use serde_json::{Value, json};

const W: usize = 56;
const H: usize = 18;
const N: usize = W * H;
const PAINT: u8 = 128;
pub(super) const REASON: &str = "修复区相对周围出现瞬时亮度变化";

// The outer rows follow the same pose as the title but extend beyond
// the glyphs. They provide controls for motion and changes in exposure.
pub(super) fn sample(frame: &RgbaImage, g: Axes) -> Vec<u8> {
    let mut out = Vec::with_capacity(W * H);
    for row in 0..H {
        let v = g.b * (2. * row as f64 + 1. - H as f64) / (H - 6) as f64;
        for col in 0..W {
            let u = g.a * (2. * col as f64 + 1. - W as f64) / W as f64;
            let x = (g.x + g.c * u - g.s * v - 0.5) as f32;
            let y = (g.y + g.s * u + g.c * v - 0.5) as f32;
            out.push(lum(read(frame, x, y)).round() as u8);
        }
    }
    out
}

pub(super) fn repaired(before: &mut [u8], frame: &RgbaImage, g: Axes) {
    for (slot, after) in before.iter_mut().zip(sample(frame, g)) {
        *slot = codes(*slot, after);
    }
}

fn codes(before: u8, after: u8) -> u8 {
    (after >> 1)
        | if before.abs_diff(after) >= 10 {
            PAINT
        } else {
            0
        }
}

/// Plane samples extend above and below the ink, like the affine patch.
/// Map both readings with the very same pose, including surface bends.
/// Keep support separate from colour. Border clamping would duplicate
/// the last visible pixel across the part of the plane outside the shot.
pub(crate) fn projected(mut pair: impl FnMut([f32; 2]) -> Option<[u8; 2]>) -> Vec<u8> {
    let mut out = vec![0; 3 * N];
    for y in 0..H {
        for x in 0..W {
            let Some([before, after]) = pair([
                (x as f32 + 0.5) / W as f32,
                (y as f32 - 2.5) / (H - 6) as f32,
            ]) else {
                continue;
            };
            let i = y * W + x;
            out[i] = codes(before, after);
            out[i + N] = before;
            out[i + 2 * N] = 1;
        }
    }
    out
}

pub(crate) fn clipped(trace: &[u8]) -> bool {
    trace.len() == 3 * N && trace[2 * N..].contains(&0)
}

fn visible(trace: &[u8], i: usize) -> bool {
    trace.len() == N || trace[i + 2 * N] != 0
}

fn difference(a: u8, b: u8) -> f32 {
    f32::from(i16::from(a & 127) - i16::from(b & 127)) * 2.
}
fn interior() -> impl Iterator<Item = usize> {
    (2..H - 2).flat_map(|y| (2..W - 2).map(move |x| y * W + x))
}

// Fit residual background displacement after the title motion. Never
// use repaired pixels to explain away their own discontinuity.
fn align(a: &[u8], b: &[u8]) -> Option<(isize, f32)> {
    let mut best = (f32::INFINITY, 0, 0.);
    for dy in -2isize..=2 {
        for dx in -2isize..=2 {
            let step = dy * W as isize + dx;
            let (mut n, mut sum, mut sq) = (0., 0., 0.);
            for i in interior().step_by(2) {
                let j = i.wrapping_add_signed(step);
                if !visible(a, i) || !visible(b, j) {
                    continue;
                }
                let (p, q) = (a[i], b[j]);
                if (p | q) & PAINT != 0 {
                    continue;
                }
                let d = difference(p, q).clamp(-48., 48.);
                n += 1.;
                sum += d;
                sq += d * d;
            }
            if n < 48. {
                continue;
            }
            let bias = sum / n;
            let cost = sq / n - bias * bias + (dx * dx + dy * dy) as f32 * 1.5;
            if cost < best.0 {
                best = (cost, step, bias);
            }
        }
    }
    (best.0 < 26. * 26.).then_some((best.1, best.2))
}

fn residual(left: &[u8], center: &[u8], right: &[u8]) -> Option<f32> {
    let source = center.len() == 3 * N;
    if (!source && center.len() != N) || left.len() != center.len() || right.len() != center.len() {
        return None;
    }
    let (dl, al) = align(center, left)?;
    let (dr, ar) = align(center, right)?;
    let mut sum = [0f32; 2];
    let mut count = [0usize; 2];
    for i in interior() {
        let l = i.wrapping_add_signed(dl);
        let r = i.wrapping_add_signed(dr);
        if !visible(center, i) || !visible(left, l) || !visible(right, r) {
            continue;
        }
        let a = difference(center[i], left[l]) - al;
        let b = difference(center[i], right[r]) - ar;
        // The mask at adjacent title poses also exposes a missing stroke
        // when a single frame failed to remove it.
        let changed = (center[i] | (left[i] & right[i])) & PAINT != 0;
        let k = usize::from(changed);
        if a * b > 0. {
            // A passing foreground can produce a genuine one-frame
            // pulse on its own. Count only the part of the pulse that
            // the redraw added to the observed source, in the same direction.
            let mut pulse = a.abs().min(b.abs());
            if source && changed {
                let current = center[N + i] as f32;
                let l = current - left[N + l] as f32 - al;
                let r = current - right[N + r] as f32 - ar;
                if l * a > 0. && r * b > 0. {
                    pulse = (pulse - l.abs().min(r.abs())).max(0.);
                }
            }
            sum[k] += pulse.min(96.);
        }
        count[k] += 1;
    }
    if count[1] < 12 || count[0] < 60 {
        return None;
    }
    let control = sum[0] / count[0] as f32;
    Some((sum[1] / count[1] as f32 - control).max(0.))
}

#[derive(Default)]
pub(crate) struct Monitor {
    samples: usize,
    total: f64,
    peak: Option<(i64, f32)>,
    flagged: usize,
    worst: Vec<(i64, f32)>,
}
impl Monitor {
    pub fn observe(&mut self, t: i64, left: &[u8], center: &[u8], right: &[u8]) -> Option<bool> {
        let score = residual(left, center, right)?;
        self.samples += 1;
        self.total += score as f64;
        if self.peak.is_none_or(|p| score > p.1) {
            self.peak = Some((t, score));
        }
        if score < 10. {
            return Some(false);
        }
        self.flagged += 1;
        if let Some(near) = self.worst.iter_mut().find(|p| t - p.0 < 3) {
            if score > near.1 {
                *near = (t, score)
            }
        } else {
            self.worst.push((t, score));
        }
        self.worst.sort_by(|a, b| b.1.total_cmp(&a.1));
        self.worst.truncate(6);
        Some(true)
    }
    pub fn summary(&self) -> Value {
        json!({"samples":self.samples,"flagged":self.flagged,
            "peakFrame":self.peak.map(|p|p.0),"peakResidual":self.peak.map(|p|p.1),
            "meanResidual":(self.samples>0).then(||self.total/self.samples as f64)})
    }
    pub fn worst(&self) -> Vec<Value> {
        self.worst
            .iter()
            .map(|&(t, score)| json!({"t":t,"score":score,"reason":REASON}))
            .collect()
    }
}
