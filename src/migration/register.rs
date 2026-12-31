//! Sparse camera features give the initial map. Verify a frame using
//! samples distributed over the overlap, then recover time from the actual
//! images. A title alone cannot give an entire shot a high score.
use super::{H, Picture, Take, W, camera};
use crate::{
    flow::{Pyramid, sample},
    homography::{H as Map, solve},
};
use frameweft_core::migration::{Matrix, TimeStatus, timing};
use image::GrayImage;

pub(super) struct Match {
    pub matrix: Option<Matrix>,
    pub score: f32,
    pub appearance: f32,
    pub motion: Option<f32>,
    pub spatial: bool,
    pub pairs: Vec<[i64; 2]>,
    pub time_status: TimeStatus,
}

fn position(m: Map, x: usize, y: usize) -> [f32; 2] {
    let [u, v] = m.at((x as f32 + 0.5) / W as f32, (y as f32 + 0.5) / H as f32);
    [u * W as f32 - 0.5, v * H as f32 - 0.5]
}
struct Overlap(Vec<(usize, f32, f32)>);
impl Overlap {
    fn new(m: Map, step: usize) -> Self {
        let mut data = Vec::with_capacity(W * H / (step * step));
        for y in (step / 2..H).step_by(step) {
            for x in (step / 2..W).step_by(step) {
                let [u, v] = position(m, x, y);
                if (0.0..(W - 1) as f32).contains(&u) && (0.0..(H - 1) as f32).contains(&v) {
                    data.push((y * W + x, u, v));
                }
            }
        }
        if data.len() * step * step * 2 < W * H {
            data.clear();
        }
        Self(data)
    }
    // Correlate temporal differences after registration. Two shots from
    // the same camera may share a highly distinctive stationary background
    // without sharing a single moving frame.
    fn motion(&self, pairs: &[(&Picture, &Picture)]) -> Option<f32> {
        let (mut xx, mut xy, mut yy) = (0f64, 0f64, 0f64);
        for pair in pairs.windows(2) {
            let [(a, b), (c, d)] = [pair[0], pair[1]];
            for &(i, u, v) in &self.0 {
                let x = (f64::from(c.image.as_raw()[i]) - f64::from(a.image.as_raw()[i]))
                    .clamp(-42., 42.);
                let y = f64::from(sample(&d.image, u, v) - sample(&b.image, u, v)).clamp(-42., 42.);
                xx += x * x;
                xy += x * y;
                yy += y * y;
            }
        }
        let n = self.0.len() * pairs.len().saturating_sub(1);
        if n == 0 || xx.max(yy) < 4. * n as f64 {
            return None;
        }
        Some((xy / (xx * yy).sqrt().max(1.)).clamp(0., 1.) as f32)
    }

    fn score(&self, a: &Picture, b: &Picture) -> f32 {
        if self.0.is_empty() {
            return 0.;
        }
        let (mut xx, mut xy, mut yy, mut sa, mut sb, mut e) = (0f32, 0f32, 0f32, 0f32, 0f32, 0f32);
        for &(i, u, v) in &self.0 {
            let x = a.image.as_raw()[i] as f32 - 128.;
            let y = sample(&b.image, u, v) - 128.;
            sa += x;
            sb += y;
            xx += x * x;
            xy += x * y;
            yy += y * y;
            e += (x - y).abs().min(64.);
        }
        let n = self.0.len() as f32;
        let v1 = (xx - sa * sa / n).max(0.);
        let v2 = (yy - sb * sb / n).max(0.);
        let corr = ((xy - sa * sb / n) / (v1 * v2).sqrt().max(n * 4.)).clamp(0., 1.);
        let tint = (0..3)
            .map(|k| (a.colour[k] - b.colour[k]).abs())
            .sum::<f32>()
            / 3.;
        // Flat title cards have no spatial variance. Keep matching solid
        // colours eligible for review without claiming a registration.
        if v1.max(v2) < n * 4. && e <= n * 6. && tint <= 8. {
            return 0.62;
        }
        (0.55 * corr + 0.45 * (1. - e / (n * 60.)).max(0.) - 0.002 * (tint - 8.).max(0.))
            .clamp(0., 1.)
    }
}

fn drift(a: Map, b: Map) -> f32 {
    let mut peak = 0f32;
    for x in [0.1, 0.9] {
        for y in [0.1, 0.9] {
            let [u, v] = a.at(x, y);
            let [p, q] = b.at(x, y);
            peak = peak.max(((u - p) * W as f32).hypot((v - q) * H as f32));
        }
    }
    peak
}

// A fixed crop has four parameters. Refitting it from all visible samples
// prevents small projective errors in the corners of the sparse solution.
fn crop(seed: Map, a: &Picture, b: &Picture) -> Option<Map> {
    let [left, top] = seed.at(0., 0.);
    let [right, bottom] = seed.at(1., 1.);
    let mut m = Map([
        [right - left, 0., left],
        [0., bottom - top, top],
        [0., 0., 1.],
    ]);
    if drift(seed, m) > 5. {
        return None;
    }
    for _ in 0..7 {
        let mut eq = [[0f32; 5]; 4];
        for y in (2..H - 2).step_by(2) {
            for x in (2..W - 2).step_by(2) {
                let [u, v] = position(m, x, y);
                if !(1.0..(W - 2) as f32).contains(&u) || !(1.0..(H - 2) as f32).contains(&v) {
                    continue;
                }
                let target = &b.image;
                let delta = a.image.as_raw()[y * W + x] as f32 - sample(target, u, v);
                let dx = (sample(target, u + 1., v) - sample(target, u - 1., v)) * 0.5;
                let dy = (sample(target, u, v + 1.) - sample(target, u, v - 1.)) * 0.5;
                let weight = 1. / (1. + (delta / 12.).powi(2));
                let row = [
                    dx * (x as f32 + 0.5) / W as f32,
                    dx,
                    dy * (y as f32 + 0.5) / H as f32,
                    dy,
                    delta,
                ];
                for i in 0..4 {
                    for j in i..5 {
                        eq[i][j] += weight * row[i] * row[j];
                    }
                }
            }
        }
        let d = solve(eq)?;
        for i in 0..2 {
            let size = [W, H][i] as f32;
            m.0[i][i] += d[i * 2].clamp(-3., 3.) / size;
            m.0[i][2] += d[i * 2 + 1].clamp(-2., 2.) / size;
        }
        if d.iter().all(|v| v.abs() < 0.004) {
            break;
        }
    }
    (drift(seed, m) < 5.).then_some(m)
}

fn register(a: &Take, b: &Take) -> (Map, bool) {
    let mask = GrayImage::new(W as u32, H as u32);
    let mut maps = vec![camera::ID];
    let id = Overlap::new(camera::ID, 8);
    let mut pairs = vec![];
    for (i, first) in a
        .frames
        .iter()
        .enumerate()
        .skip(a.frames.len() / 6)
        .step_by((a.frames.len() / 3).max(1))
        .take(3)
    {
        let near = (2 * i + 1) * b.frames.len() / (2 * a.frames.len());
        let second = &b.frames[near];
        let mut choice = second;
        let mut similarity = id.score(first, second);
        // Crops and trims are independent. Propose the best nearby image
        // from the whole take before solving the spatial correspondence.
        for other in &b.frames {
            let score = id.score(first, other);
            if score > similarity + 0.015 {
                choice = other;
                similarity = score;
            }
        }
        pairs.push((first, choice));
        let reference = Pyramid::new(first.image.clone());
        let view = camera::View::new(&reference, &mask, camera::ID);
        let target = Pyramid::new(choice.image.clone());
        if let Some((m, _)) = view.register(&target, &mask, camera::ID, true) {
            maps.push(m);
            if let Some(fit) = crop(m, first, choice) {
                maps.push(fit);
            }
        }
    }
    let mut best = (0., camera::ID);
    for &m in &maps {
        let grid = Overlap::new(m, 4);
        let s = pairs.iter().map(|&(x, y)| grid.score(x, y)).sum::<f32>() / pairs.len() as f32;
        if s > best.0 {
            best = (s, m);
        }
    }
    let support = maps.iter().skip(1).any(|&m| drift(best.1, m) < 1.5);
    (best.1, support || best.0 > 0.955)
}

pub(super) fn align(a: &Take, b: &Take) -> Match {
    let (map, registered) = register(a, b);
    let grid = Overlap::new(map, 4);
    let mut evidence = Vec::new();
    let mut views = Vec::new();
    let n = a.frames.len().min(9);
    for i in 0..n {
        let source = (2 * i + 1) * a.frames.len() / (2 * n);
        let x = &a.frames[source];
        let scores = b
            .frames
            .iter()
            .map(|y| grid.score(x, y))
            .collect::<Vec<_>>();
        let j = (0..scores.len())
            .max_by(|&l, &r| scores[l].total_cmp(&scores[r]))
            .unwrap();
        let rival = scores
            .iter()
            .enumerate()
            .filter(|(k, _)| k.abs_diff(j) > 1)
            .map(|(_, s)| *s)
            .fold(0., f32::max);
        let y = &b.frames[j];
        views.push((x, y));
        // A frame cut off the head often maps to the first remaining
        // frame by default. Verify it backwards before using it as time
        // evidence. Adjacent samples may be the same decoded image.
        let margin = scores[j] - rival;
        let mutual = scores[j] >= 0.75
            && margin > 0.003
            && a.frames
                .iter()
                .enumerate()
                .filter(|(k, _)| k.abs_diff(source) > 1)
                .all(|(_, other)| grid.score(other, y) + 0.001 < scores[j]);
        evidence.push(([x.t, y.t], scores[j], mutual));
    }
    let appearance = evidence.iter().map(|e| e.1).sum::<f32>() / n as f32;
    let motion = grid.motion(&views);
    let spatial = registered && appearance >= 0.65;
    let mut pairs = Vec::new();
    for &(point, _, mutual) in &evidence {
        if mutual && pairs.last().is_none_or(|q: &[i64; 2]| q[1] != point[1]) {
            pairs.push(point);
        }
    }
    let step = (b.range[1] - b.range[0]) as f64 / b.frames.len() as f64;
    let time_status = timing(a.range, b.range, &pairs, 0.55 * step + 0.5);
    // Preserve a strongly supported subrange when a new cut trims the
    // ends. A matching still can be reviewed but does not establish time.
    let continuity = motion
        .unwrap_or(1.)
        .max(if pairs.len() >= 3 { 0.55 } else { 0. });
    let score = appearance * (0.56 + 0.44 * continuity);
    let map = if spatial && pairs.len() >= 3 {
        let mut axes = views
            .iter()
            .filter_map(|&(a, b)| crop(map, a, b))
            .collect::<Vec<_>>();
        if axes.len() >= 3 {
            let mut fit = camera::ID;
            for (r, c) in [(0, 0), (1, 1), (0, 2), (1, 2)] {
                let k = axes.len() / 2;
                fit.0[r][c] = axes
                    .select_nth_unstable_by(k, |a, b| a.0[r][c].total_cmp(&b.0[r][c]))
                    .1
                    .0[r][c];
            }
            let grid = Overlap::new(fit, 4);
            let support = views.iter().map(|&(a, b)| grid.score(a, b)).sum::<f32>() / n as f32;
            if support + 0.002 >= appearance && drift(map, fit) < 1.5 {
                fit
            } else {
                map
            }
        } else {
            map
        }
    } else {
        map
    };
    let matrix = spatial.then(|| {
        let full = b.to_source.compose(map).compose(a.to_source.inverse());
        std::array::from_fn(|i| full.0[i / 3][i % 3] as f64)
    });
    Match {
        matrix,
        score,
        appearance,
        motion,
        spatial,
        pairs,
        time_status,
    }
}
