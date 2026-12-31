//! A pan over several depths can give a convincing but distorted global
//! homography. Test a simpler translating surface where we actually need
//! background pixels, before baking any donor into the shared chart.
use super::{Frame, H, Pose};
use crate::flow::sample;
use image::GrayImage;

struct Detail {
    xy: [f32; 2],
    gradient: [f32; 2],
    side: usize,
}

pub(super) struct Surface {
    details: Vec<Detail>,
    center: [f32; 2],
}

#[derive(Default)]
struct Fit {
    sides: [f32; 4],
    count: [u32; 4],
}

impl Fit {
    fn score(&self) -> f32 {
        self.sides.iter().sum::<f32>() / self.count.iter().sum::<u32>().max(24) as f32
    }
    fn side(&self, k: usize) -> f32 {
        self.sides[k] / self.count[k].max(5) as f32
    }
}

fn gradient(im: &GrayImage, x: f32, y: f32) -> [f32; 2] {
    [
        sample(im, x + 2., y) - sample(im, x - 2., y),
        sample(im, x, y + 2.) - sample(im, x, y - 2.),
    ]
}

impl Surface {
    pub fn new(a: &Frame, poses: &[Pose], targets: &[(usize, [f64; 4])]) -> Option<Self> {
        let (w, h) = a.gray.dimensions();
        if w.min(h) < 24 {
            return None;
        }
        let (mut l, mut t, mut r, mut b) = (1f32, 1f32, 0f32, 0f32);
        for &(i, [x, y, dx, dy]) in targets {
            if poses[i].quality <= 0. {
                continue;
            }
            let inverse = H(poses[i].m).inverse();
            for px in [x, x + dx] {
                for py in [y, y + dy] {
                    let [u, v] = inverse.at(px as f32, py as f32);
                    l = l.min(u);
                    t = t.min(v);
                    r = r.max(u);
                    b = b.max(v);
                }
            }
        }
        let pad = (w.max(h) / 22).clamp(12, 40) as f32;
        let x0 = (l * w as f32 - pad).max(3.) as u32;
        let y0 = (t * h as f32 - pad).max(3.) as u32;
        let x1 = (r * w as f32 + pad).min((w - 4) as f32) as u32;
        let y1 = (b * h as f32 + pad).min((h - 4) as f32) as u32;
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        let center = [(x0 + x1) as f32 * 0.5, (y0 + y1) as f32 * 0.5];
        let step = (((x1 - x0) * (y1 - y0) / 320).isqrt()).max(6);
        let mut details = vec![];
        for j in (y0..y1).step_by(step as usize) {
            for i in (x0..x1).step_by(step as usize) {
                let mut best = 18. * 18.;
                let mut mark = None;
                for y in (j..(j + step).min(y1)).step_by(3) {
                    for x in (i..(i + step).min(x1)).step_by(3) {
                        if a.skip[(x, y)][0] != 0 {
                            continue;
                        }
                        let [u, v] = [x as f32, y as f32];
                        let [dx, dy] = gradient(&a.gray, u, v);
                        let power = dx * dx + dy * dy;
                        if power > best {
                            best = power;
                            mark = Some(Detail {
                                xy: [u, v],
                                gradient: [dx, dy],
                                side: usize::from(u >= center[0]) + 2 * usize::from(v >= center[1]),
                            });
                        }
                    }
                }
                details.extend(mark);
            }
        }
        (details.len() >= 35).then_some(Self { details, center })
    }

    pub fn refine(&self, b: &Frame, camera: H) -> H {
        let (w, h) = b.gray.dimensions();
        let (w, h) = (w as f32, h as f32);
        let warp = |[x, y]: [f32; 2]| {
            let [u, v] = camera.at((x + 0.5) / w, (y + 0.5) / h);
            [u * w - 0.5, v * h - 0.5]
        };
        let evaluate = |shift: Option<[f32; 2]>| {
            let mut fit = Fit::default();
            for q in &self.details {
                let [x, y] = match shift {
                    Some([dx, dy]) => [q.xy[0] + dx, q.xy[1] + dy],
                    None => warp(q.xy),
                };
                if !(x >= 2. && y >= 2. && x < w - 3. && y < h - 3.)
                    || b.skip[(x as u32, y as u32)][0] != 0
                {
                    continue;
                }
                let [dx, dy] = gradient(&b.gray, x, y);
                let [u, v] = q.gradient;
                fit.sides[q.side] += 2. * (dx * u + dy * v) / (dx * dx + dy * dy + u * u + v * v);
                fit.count[q.side] += 1;
            }
            fit
        };
        let base = evaluate(None);
        if base.score() > 0.86 {
            return camera;
        }
        let projected = warp(self.center);
        let mut shift = std::array::from_fn(|k| projected[k] - self.center[k]);
        let mut best = evaluate(Some(shift));
        for (scale, radius) in [(2., 6), (1., 1), (0.5, 1), (0.25, 1), (0.125, 1)] {
            let [x, y] = shift;
            for j in -radius..=radius {
                for i in -radius..=radius {
                    if i == 0 && j == 0 {
                        continue;
                    }
                    let offset = [x + i as f32 * scale, y + j as f32 * scale];
                    let fit = evaluate(Some(offset));
                    if fit.score() > best.score() {
                        best = fit;
                        shift = offset;
                    }
                }
            }
        }
        let votes = (0..4)
            .filter(|&k| best.side(k) > base.side(k) + 0.035)
            .count();
        if best.score() < 0.55 || best.score() < base.score() + 0.055 || votes < 3 {
            return camera;
        }
        H([[1., 0., shift[0] / w], [0., 1., shift[1] / h], [0., 0., 1.]])
    }
}
