//! Estimate the residual *at the hole*, after the scene camera solve. A
//! foreground plane can have a different parallax from the rest of the shot.
//! This correction affects sampling only. It has no playback history.
use super::*;

struct Edge {
    x: f32,
    y: f32,
    dx: f32,
    dy: f32,
    side: usize,
}

impl Projector {
    // Register against the same evidence in preview and export. Invalid or
    // synthesised pixels must not vote for their own displacement.
    #[inline]
    fn observed_luma(&self, x: f32, y: f32) -> Option<f32> {
        let [u, v] = self.mat.at(x, y);
        if u >= 0.
            && v >= 0.
            && u < (self.im.width() - 1) as f32
            && v < (self.im.height() - 1) as f32
            && (self.im[(u as u32, v as u32)][3] & 31) >= 2
        {
            Some(lum(rgb(&self.im, u, v)))
        } else {
            None
        }
    }
    pub(super) fn align(
        &mut self,
        src: &RgbaImage,
        mask: &Mask,
        guard: &Mask,
        distance: &[f32],
        expand: f32,
    ) {
        let (w, h) = mask.map.dimensions();
        let stride = ((w.max(h) / 144).clamp(3, 9)) as usize;
        let mut edges = Vec::new();
        for j in (0..h).step_by(stride) {
            for i in (0..w).step_by(stride) {
                let d = distance[(j * w + i) as usize] - expand;
                if !(5.0..=37.0).contains(&d) {
                    continue;
                }
                let (x, y) = (i + mask.left, j + mask.top);
                if x < 2
                    || y < 2
                    || x + 2 >= src.width()
                    || y + 2 >= src.height()
                    || guard.at(x, y) > 16
                {
                    continue;
                }
                let l = |x, y| lum(color(&src[(x, y)]));
                let dx = l(x + 2, y) - l(x - 2, y);
                let dy = l(x, y + 2) - l(x, y - 2);
                if dx * dx + dy * dy < 19. * 19. {
                    continue;
                }
                edges.push(Edge {
                    x: x as f32 + 0.5,
                    y: y as f32 + 0.5,
                    dx,
                    dy,
                    side: usize::from(i >= w / 2) + 2 * usize::from(j >= h / 2),
                });
            }
        }
        if edges.len() < 24 {
            return;
        }
        let edges: Vec<_> = edges.iter().step_by(edges.len().div_ceil(192)).collect();
        let evaluate = |u: f32, v: f32| {
            let mut scores = [0f32; 4];
            for e in &edges {
                let (x, y) = (e.x + u, e.y + v);
                let (Some(a), Some(b), Some(c), Some(d)) = (
                    self.observed_luma(x + 2., y),
                    self.observed_luma(x - 2., y),
                    self.observed_luma(x, y + 2.),
                    self.observed_luma(x, y - 2.),
                ) else {
                    continue;
                };
                let (dx, dy) = (a - b, c - d);
                // Bounded signed gradient agreement rejects colour offsets
                // and stops a single high-contrast moving edge dominating.
                let dot = dx * e.dx + dy * e.dy;
                let energy = dx * dx + dy * dy + e.dx * e.dx + e.dy * e.dy;
                scores[e.side] += 2. * dot / energy;
            }
            (scores.iter().sum::<f32>() / edges.len() as f32, scores)
        };
        let initial = evaluate(0., 0.);
        if initial.0 > 0.78 {
            return;
        }
        let mut best = initial;
        let mut motion = [0., 0.];
        let size = (src.width() as f32 / self.dim[0] as f32).clamp(0.5, 2.);
        for (step, r) in [(2. * size, 2), (size, 1), (size * 0.5, 1), (size * 0.25, 1)] {
            let [a, b] = motion;
            for j in -r..=r {
                for i in -r..=r {
                    if i == 0 && j == 0 {
                        continue;
                    }
                    let (u, v) = (a + i as f32 * step, b + j as f32 * step);
                    let score = evaluate(u, v);
                    if score.0 > best.0 {
                        best = score;
                        motion = [u, v];
                    }
                }
            }
        }
        if best.0 < 0.50 || best.0 < initial.0 + 0.055 {
            return;
        }
        let votes = (0..4).filter(|&i| best.1[i] > initial.1[i] + 0.5).count();
        if votes < 2 {
            return;
        }
        for row in &mut self.mat.0 {
            row[2] += row[0] * motion[0] + row[1] * motion[1];
        }
    }
}
