//! Find new starting positions for a label that moved too far for a local
//! homography step. Return coarse proposals only. The caller scores the
//! rectified interior at full resolution before reporting any observation.
use crate::{
    flow::Pyramid,
    homography::{H, size, sized},
    plane::Quad,
};
use image::GrayImage;
use rayon::prelude::*;

pub(super) struct Pattern {
    sample: Vec<([f32; 2], f32)>,
    offsets: Quad,
    level: usize,
    deviation: f32,
    dims: [f32; 2],
}

impl Pattern {
    pub(super) fn new(reference: &Pyramid, quad: Quad) -> Self {
        let dims = [
            reference.0[0].width() as f32,
            reference.0[0].height() as f32,
        ];
        let [w, h] = size(sized(quad, dims[0], dims[1]));
        let level = if w.min(h) >= 34. {
            2
        } else if w.min(h) >= 16. {
            1
        } else {
            0
        };
        let im = &reference.0[level];
        let factor = (1 << level) as f32;
        let map = H::new(sized(quad, dims[0] / factor, dims[1] / factor));
        let [cx, cy] = map.at(0., 0.);
        let offsets = map.quad().map(|[x, y]| [x - cx, y - cy]);
        let cols = (10. * (w / h).sqrt()).round().clamp(6., 24.) as usize;
        let rows = 112usize.div_ceil(cols);
        let mut sample = Vec::with_capacity(cols * rows);
        for y in 0..rows {
            for x in 0..cols {
                let [a, b] = map.at(
                    (2 * x + 1) as f32 / cols as f32 - 1.,
                    (2 * y + 1) as f32 / rows as f32 - 1.,
                );
                let (u, v) = (
                    (a as u32).min(im.width() - 1),
                    (b as u32).min(im.height() - 1),
                );
                let offset = [u as f32 + 0.5 - cx, v as f32 + 0.5 - cy];
                sample.push((offset, im[(u, v)][0] as f32));
            }
        }
        let n = sample.len() as f32;
        let mean = sample.iter().map(|x| x.1).sum::<f32>() / n;
        for (_, v) in &mut sample {
            *v -= mean;
        }
        sample.sort_unstable_by(|a, b| a.1.total_cmp(&b.1));
        let deviation = (sample.iter().map(|v| v.1 * v.1).sum::<f32>() / n).sqrt();
        Self {
            sample,
            offsets,
            level,
            deviation,
            dims,
        }
    }

    pub(super) fn seeds(&self, p: &Pyramid, oblique: bool) -> Vec<Quad> {
        if self.deviation < 3. {
            return vec![];
        }
        let im = &p.0[self.level];
        // Turning toward the camera changes apparent width and height at
        // different rates. Only spend these extra searches after a miss.
        let scales = if oblique {
            [
                [0.85, 1.38],
                [1.38, 0.85],
                [0.72, 1.],
                [1., 0.72],
                [1.18, 1.5],
                [1.5, 1.18],
            ]
        } else {
            [1., 0.85, 1.18, 0.72, 1.38, 0.6].map(|s| [s, s])
        };
        let mut hits: Vec<_> = scales
            .into_par_iter()
            .filter_map(|s| self.best(im, s))
            .collect();
        hits.sort_by(|a, b| b.0.total_cmp(&a.0));
        hits.into_iter().take(3).map(|(_, q)| q).collect()
    }

    // Very little of a frame is text. Reject flat background before computing
    // zero-mean correlation over all samples, using both light and dark ink.
    fn best(&self, im: &GrayImage, [sx, sy]: [f32; 2]) -> Option<(f32, Quad)> {
        let (w, h) = (im.width() as usize, im.height() as usize);
        let mut q = self.offsets.map(|[x, y]| [x * sx, y * sy]);
        let low = |k: usize| q.iter().map(|v| v[k]).fold(f32::MAX, f32::min);
        let (x0, y0) = (low(0), low(1));
        for [x, y] in &mut q {
            *x -= x0;
            *y -= y0;
        }
        let high = |k: usize| q.iter().map(|v| v[k]).fold(0f32, f32::max).ceil() as usize;
        let (width, height) = (high(0), high(1));
        if width >= w || height >= h {
            return None;
        }
        let taps = self
            .sample
            .iter()
            .map(|&([x, y], v)| {
                let col = ((x * sx - x0) as usize).min(width - 1);
                let row = ((y * sy - y0) as usize).min(height - 1);
                (row * w + col, v)
            })
            .collect::<Vec<_>>();
        let n = taps.len() as f32;
        let contrast = (self.deviation * 3.5).max(24.) as i32;
        let mut best = 0.53;
        let mut pos = None;
        let pixels = im.as_raw();
        for y in 0..=h - height {
            for x in 0..=w - width {
                let at = y * w + x;
                let mut jump = 0;
                for j in 0..6 {
                    jump += pixels[at + taps[taps.len() - 1 - j].0] as i32
                        - pixels[at + taps[j].0] as i32;
                }
                if jump < contrast {
                    continue;
                }
                let (mut sum, mut sq, mut dot) = (0., 0., 0.);
                for &(offset, weight) in &taps {
                    let v = pixels[at + offset] as f32;
                    sum += v;
                    sq += v * v;
                    dot += weight * v;
                }
                let power = n * sq - sum * sum;
                if power <= 9. * n * n {
                    continue;
                }
                let score = dot / (self.deviation * power.sqrt());
                if score > best {
                    best = score;
                    pos = Some((x as f32, y as f32));
                }
            }
        }
        let (u, v) = pos?;
        let k = (1 << self.level) as f32;
        Some((
            best,
            q.map(|[x, y]| [(x + u) * k / self.dims[0], (y + v) * k / self.dims[1]]),
        ))
    }
}
