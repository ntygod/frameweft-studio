//! A rotated title can be picked at any point along its trajectory. Estimate
//! orientation in the clicked crop, independently of the relative motion.
use super::{CORNERS, Clip, H, Quad, RgbaImage, Row, tile};
use std::sync::Arc;

pub(super) struct Baseline {
    pub angle: f64,
    ratio: [f64; 2],
}

impl Baseline {
    pub fn measure(row: &Row) -> Option<Self> {
        let (w, h) = (row.w as f32, row.h as f32);
        if w < 50. || h < 15. || w < h * 1.23 {
            return None;
        }
        let ink = row.mask.as_raw();
        let step = (ink.iter().filter(|&&v| v > 132).count() / 6000).max(1);
        let points: Vec<_> = ink
            .iter()
            .enumerate()
            .filter(|(_, v)| **v > 132)
            .step_by(step)
            .map(|(i, _)| {
                (
                    (i % row.w) as f32 + 0.5 - w * 0.5,
                    (i / row.w) as f32 + 0.5 - h * 0.5,
                )
            })
            .collect();
        if points.len() < 60 {
            return None;
        }
        // Maximise the concentration of the strokes along the proposed
        // baseline. Linear binning keeps the zero-degree peak unbiased.
        let radius = (w.hypot(h) * 0.5).ceil() as usize + 1;
        let mut bins = vec![0f32; 2 * radius + 2];
        let mut cost = |degrees: f32| {
            bins.fill(0.);
            let (s, c) = degrees.to_radians().sin_cos();
            for &(x, y) in &points {
                let v = radius as f32 + c * y - s * x;
                let j = v as usize;
                let f = v - j as f32;
                bins[j] += 1. - f;
                bins[j + 1] += f;
            }
            bins.iter().map(|a| a * a).sum::<f32>()
        };
        let ordinary = cost(0.);
        let mut best = (0., ordinary);
        for stride in [2., 0.25, 0.05] {
            let mid = best.0;
            let n = if stride == 2. { 15 } else { 6 };
            for k in -n..=n {
                let angle = mid + k as f32 * stride;
                let score = cost(angle);
                if score > best.1 {
                    best = (angle, score);
                }
            }
        }
        if best.0.abs() < 0.9 || best.1 < ordinary * 1.09 {
            return None;
        }
        let (s, c) = best.0.to_radians().sin_cos();
        let mut extent = [0f32; 2];
        for (x, y) in points {
            extent[0] = extent[0].max((c * x + s * y).abs());
            extent[1] = extent[1].max((c * y - s * x).abs());
        }
        // Stay inside the selected source rectangle. Reject a diagonal rule
        // or a second row whose ink could only be explained by clipping it.
        let [a, b] = extent.map(|r| 2. * r + 5.);
        let k = (w / (a * c + b * s.abs()))
            .min(h / (b * c + a * s.abs()))
            .min(1.);
        if k < 0.955 || b < 6. || a < 1.85 * b {
            return None;
        }
        Some(Self {
            angle: best.0.into(),
            ratio: [(a * k / w).into(), (b * k / h).into()],
        })
    }

    pub fn sample(&self, row: &Row, q: Quad, frame: &RgbaImage) -> Option<Row> {
        let map = H::new(q);
        let (s, c) = (self.angle as f32).to_radians().sin_cos();
        let (u, v) = (row.w as f32, row.h as f32);
        let [a, b] = self.ratio.map(|k| k as f32);
        let corners = CORNERS
            .map(|[x, y]| map.at(c * x * a - s * y * b * v / u, c * y * b + s * x * a * u / v));
        let (w, h) = ((u * a).round() as usize, (v * b).round() as usize);
        Row::measure(vec![tile(frame, corners, w, h)], w, h, row.scale).ok()
    }

    pub fn apply(&self, layer: &mut Clip, offset: &mut [f64; 2]) {
        let (s, c) = self.angle.to_radians().sin_cos();
        let [x, y] = *offset;
        *offset = [c * x + s * y, c * y - s * x];
        let apply = |rect: &mut [f64; 4]| {
            for i in 0..2 {
                let len = rect[i + 2] * self.ratio[i];
                rect[i] = (rect[i] + (rect[i + 2] - len) * 0.5).clamp(0., 1. - len.min(1.));
                rect[i + 2] = len.min(1.);
            }
        };
        layer.tilt += self.angle;
        apply(&mut layer.rect);
        if let Some(track) = &mut layer.type_track {
            for hit in Arc::make_mut(track) {
                hit.tilt += self.angle;
                apply(&mut hit.rect);
            }
        }
    }
}
