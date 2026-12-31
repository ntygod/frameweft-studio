//! Follow faint printed rows using stroke contrast within their own edges.
//! The surrounding surface often contains a much stronger unrelated rail.
//! Search width and height separately as the surface moves past the camera.
use crate::{
    flow,
    homography::{H, size, sized},
    plane::{self, Quad},
};
use image::{GrayImage, RgbaImage};

/// Keep a continuous, much brighter or darker rule outside the padding
/// around faint letters. A rule occupies almost every column at once.
pub(super) fn isolate(im: &RgbaImage, q: Quad) -> Quad {
    let map = H::new(sized(q, im.width() as f32, im.height() as f32));
    let edge = |sign: f32| {
        let row = |i: usize| -> [f32; 25] {
            std::array::from_fn(|x| {
                let xy = map.at((x as f32 - 12.) / 13., sign * (1. - (i as f32 + 0.5) / 32.));
                let [r, g, b] = crate::ocr::rgb(im, xy);
                0.299 * r + 0.587 * g + 0.114 * b
            })
        };
        let reference = row(7);
        let mut cut = 0;
        for i in 0..7 {
            let mut d = row(i);
            for (v, z) in d.iter_mut().zip(reference) {
                *v -= z;
            }
            let shift = *d.select_nth_unstable_by(12, f32::total_cmp).1;
            if shift.abs() < 16. || d.iter().filter(|v| **v * shift.signum() > 10.).count() < 17 {
                break;
            }
            cut = i + 1;
        }
        if cut == 0 {
            sign
        } else {
            sign * (1. - (cut + 2) as f32 / 32.)
        }
    };
    let (a, b) = (edge(-1.), edge(1.));
    let m = H::new(q);
    let r = [m.at(-1., a), m.at(1., a), m.at(1., b), m.at(-1., b)];
    if plane::valid(r) { r } else { q }
}

// Retain the general homography solver where the letters have enough
// contrast for its full intensity gradients. A thin stroke may disappear
// almost entirely in the smaller, temporally sampled strip.
pub(crate) const FAINT_RANGE: f32 = 32.;
const W: usize = 28;
const ROWS: usize = 8;
// Pixel displacement, two independent scales and baseline slope change.
// Measuring in image space also works on a non-uniformly scaled strip.
type Pose = [f32; 5];
const INITIAL: Pose = [0., 0., 1., 1., 0.];

pub(crate) struct Line {
    q: Quad,
    xy: [f32; 2],
    dims: [f32; 2],
    slope: f32,
    grid: [[[f32; 2]; W]; ROWS],
    key: [[f32; W]; ROWS],
    energy: [f32; 2],
    size: [f32; 2],
}
impl Line {
    fn project(&self, [x, y]: [f32; 2], p: Pose) -> [f32; 2] {
        [
            self.xy[0] + p[0] + x * p[2],
            self.xy[1] + p[1] + y * p[3] + (p[4] + self.slope) * x * p[2],
        ]
    }
    fn relative(&self, [x, y]: [f32; 2]) -> [f32; 2] {
        let u = x - self.xy[0];
        [u, y - self.xy[1] - self.slope * u]
    }
    pub(crate) fn read(im: &GrayImage, quad: Quad) -> Option<Self> {
        let w = im.width() as f32;
        let h = im.height() as f32;
        let q = sized(quad, w, h);
        let dims = size(q);
        let [a, b, c, d] = q;
        if dims[0] < 20. || dims[1] < 6. || (b[0] + c[0]) - (a[0] + d[0]) < 28. {
            return None;
        }
        let map = H::new(q);
        let mut line = Self {
            q,
            xy: map.at(0., 0.),
            dims,
            slope: ((b[1] + c[1]) - (a[1] + d[1])) / ((b[0] + c[0]) - (a[0] + d[0])),
            grid: [[[0.; 2]; W]; ROWS],
            key: [[0.; W]; ROWS],
            energy: [0.; 2],
            size: [w, h],
        };
        let mut sum = 0.;
        let mut sq = 0.;
        let mut prev = 0.;
        let mut edges = 0;
        let mut strong = 0;
        for i in 0..W * ROWS {
            let (x, y) = (i % W, i / W);
            let [u, v] = map.at(
                ((x as f32 + 0.5) * 2. / W as f32 - 1.) * 0.91,
                ((y as f32 + 0.5) * 2. / ROWS as f32 - 1.) * 0.91,
            );
            if u < 0.5 || u >= w - 0.5 || v < 0.5 || v >= h - 0.5 {
                return None;
            }
            line.grid[y][x] = line.relative([u, v]);
            let z = flow::sample(im, u - 0.5, v - 0.5);
            if x > 0 {
                strong += usize::from((z - prev).abs() > 0.8 * FAINT_RANGE);
                let d = (z - prev).clamp(-16., 16.);
                line.key[y][x] = d;
                line.energy[0] += d * d;
                if y % 2 == 0 {
                    line.energy[1] += d * d;
                }
                edges += usize::from(d.abs() > 4.);
            }
            sum += z;
            sq += z * z;
            prev = z;
        }
        let m = (W * ROWS) as f32;
        let var = (sq - sum * sum / m) / m;
        (var < (0.35 * FAINT_RANGE).powi(2)
            && strong < W / 4
            && line.energy[0] >= m * 4.
            && edges >= W)
            .then_some(line)
    }

    #[inline]
    fn affinity<const COARSE: bool>(&self, im: &GrayImage, p: Pose) -> (f32, u16) {
        let mut dot = 0.;
        let mut sum = 0.;
        let mut support = 0u32;
        let [w, h] = self.size;
        for y in (0..ROWS).step_by(if COARSE { 2 } else { 1 }) {
            let mut prev = 0.;
            for (x, &pt) in self.grid[y].iter().enumerate() {
                let [u, v] = self.project(pt, p);
                if u < 0.5 || u >= w - 0.5 || v < 0.5 || v >= h - 0.5 {
                    return (-1., 0);
                }
                let z = flow::sample(im, u - 0.5, v - 0.5);
                if x > 0 {
                    let d = (z - prev).clamp(-16., 16.);
                    let alignment = d * self.key[y][x];
                    dot += alignment;
                    if alignment > 18. {
                        support |= 1 << x;
                    }
                    sum += d * d;
                }
                prev = z;
            }
        }
        let e = self.energy[usize::from(COARSE)];
        (
            dot / (e * sum.max(e * 0.09)).sqrt(),
            support.count_ones() as u16,
        )
    }
    pub(crate) fn walk(&self) -> Walk<'_> {
        Walk {
            line: self,
            pose: INITIAL,
            velocity: [0.; 5],
        }
    }
}
pub(crate) struct Walk<'a> {
    line: &'a Line,
    pose: Pose,
    velocity: Pose,
}
impl Walk<'_> {
    pub(crate) fn track(&mut self, im: &GrayImage) -> Option<(Quad, f32, u16)> {
        let k = self.line;
        let [w, h] = k.dims;
        let mut best = (0., self.pose);
        let old = self.pose;
        let pred: Pose = std::array::from_fn(|i| old[i] + self.velocity[i]);
        // An inexpensive alternate-row scan rejects poor candidates.
        // Rank surviving poses with every row before the fine search.
        for ratio in [1., 0.92, 1.08, 0.84, 1.17, 0.76, 1.27] {
            let mut p = pred;
            p[2] = old[2] * ratio;
            for j in -4..=4 {
                p[1] = pred[1] + j as f32 * h * old[3] / 8.;
                for i in -18..=18 {
                    p[0] = pred[0] + i as f32 * w * old[2] / 54.;
                    let fit = k.affinity::<true>(im, p).0;
                    if fit > best.0 - 0.13 {
                        let score = k.affinity::<false>(im, p).0;
                        if score > best.0 {
                            best = (score, p);
                        }
                    }
                }
            }
            if best.0 > 0.83 {
                break;
            }
        }
        for level in [1., 0.5, 0.25, 0.125] {
            for _ in 0..2 {
                let mut changed = false;
                for (axis, unit) in [
                    (2, 0.045 * old[2]),
                    (0, w * old[2] * 0.011),
                    (1, h * old[3] * 0.06),
                    (3, 0.11 * old[3]),
                    (4, 0.105 * h * old[3] / (w * old[2])),
                ] {
                    let p = best.1;
                    for sign in [-1., 1.] {
                        let mut q = p;
                        q[axis] += sign * level * unit;
                        if !(0.5..1.9).contains(&q[3]) || !(0.18..3.2).contains(&q[2]) {
                            continue;
                        }
                        let s = k.affinity::<false>(im, q).0;
                        if s > best.0 {
                            best = (s, q);
                            changed = true;
                        }
                    }
                }
                if !changed {
                    break;
                }
            }
        }
        let (score, pose) = best;
        let support = k.affinity::<false>(im, pose).1;
        let [mw, mh] = k.size;
        let q = k.q.map(|v| {
            let [x, y] = k.project(k.relative(v), pose);
            [x / mw, y / mh]
        });
        // A weak alignment in the opposite direction often belongs to a
        // different letter as the word exits the frame. Stop at that edge.
        let jump =
            ((pose[0] - pred[0]) / (w * old[2])).hypot((pose[1] - pred[1]) / (h * old[3]) * 0.5);
        if !plane::valid(q)
            || support < 7
            || score < 0.38
            || (score < 0.56 && jump > 0.16)
            || q.iter().flatten().any(|v| !(0.0..=1.).contains(v))
        {
            return None;
        }
        self.velocity[0] = 0.74 * (pose[0] - old[0]);
        self.velocity[1] = 0.74 * (pose[1] - old[1]);
        self.pose = pose;
        Some((q, score.min(1.), support))
    }
}
