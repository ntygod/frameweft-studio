//! A light title can disappear into the sky. Estimate the line from
//! *visible* stroke boundaries on the original readout. Matching interiors
//! alone would reward a large white patch, or a narrow, very bold face.
use super::*;

impl Row {
    // A solid sky can be the colour of a stroke without having an edge.
    // Keep only observed cores near contrast, never the candidate's bitmap.
    pub(super) fn stroke_cores(&self) -> GrayImage {
        let [l, t, r, b] = self.bounds;
        let radius = (((b - t) as f32 * 0.15).ceil() as usize).clamp(3, 18);
        GrayImage::from_fn((r - l) as u32, (b - t) as u32, |x, y| {
            let (x, y) = (l + x as usize, t + y as usize);
            let test = |x: usize, y: usize| dist(self.raw[y * self.w + x], self.ink);
            let close = test(x, y) <= 34.
                && (1..=radius).any(|k| {
                    test(x.saturating_sub(k), y) > 44.
                        || test((x + k).min(self.w - 1), y) > 44.
                        || test(x, y.saturating_sub(k)) > 44.
                        || test(x, (y + k).min(self.h - 1)) > 44.
                });
            Luma([if close { 255 } else { 0 }])
        })
    }

    fn visibility(&self) -> GrayImage {
        let [l, t, r, b] = self.bounds;
        let radius = (((b - t) as f32 * 0.30).ceil() as usize).clamp(4, 30);
        GrayImage::from_fn((r - l) as u32, (b - t) as u32, |x, y| {
            let (x, y) = (l + x as usize, t + y as usize);
            let test = |x: usize, y: usize| dist(self.raw[y * self.w + x], self.ink) > 38.;
            if test(x, y) {
                return Luma([255]);
            }
            let mut sides = [false; 4];
            for k in 1..=radius {
                sides[0] |= test(x.saturating_sub(k), y);
                sides[1] |= test((x + k).min(self.w - 1), y);
                sides[2] |= test(x, y.saturating_sub(k));
                sides[3] |= test(x, (y + k).min(self.h - 1));
                if (sides[0] && sides[1]) || (sides[2] && sides[3]) {
                    return Luma([255]);
                }
            }
            Luma([if sides.contains(&true) { 108 } else { 30 }])
        })
    }

    pub(super) fn fragments(&self, text: &str) -> Option<(Self, Fit)> {
        if self.w < 30
            || self.h < 12
            || self.scale < 1.
            || text.chars().filter(|x| x.is_alphanumeric()).count() < 3
        {
            return None;
        }
        std::iter::once(self.ink)
            .chain(self.other_faces())
            .filter_map(|tone| self.aligned(text, tone))
            .filter(|(_, fit)| fit.value > 0.58)
            .max_by(|a, b| a.1.value.total_cmp(&b.1.value))
    }

    fn contours(&self, tone: Color) -> Option<Contours> {
        let (w, h) = (self.w, self.h);
        let d: Vec<_> = self.raw.iter().map(|&p| dist(p, tone)).collect();
        let mut top = vec![0usize; h];
        let mut bottom = vec![0usize; h];
        let mut edges = vec![];
        for y in 2..h - 2 {
            for x in 2..w - 2 {
                let i = y * w + x;
                if d[i] >= 19. {
                    continue;
                }
                // Two adjacent core pixels, then a definite transition.
                // Keep direction so an opposite contour cannot vote for us.
                let boundary = |a: usize, b: usize, c: usize| d[a] < 19. && d[b].max(d[c]) > 43.;
                if boundary(i + w, i - w, i - w * 2) {
                    top[y] += 1;
                    edges.push((x, y, 0, -2));
                }
                if boundary(i - w, i + w, i + w * 2) {
                    bottom[y] += 1;
                    edges.push((x, y, 0, 2));
                }
                if boundary(i + 1, i - 1, i - 2) {
                    edges.push((x, y, -2, 0));
                }
                if boundary(i - 1, i + 1, i + 2) {
                    edges.push((x, y, 2, 0));
                }
            }
        }
        let mut pairs = vec![];
        for a in (2..h - 2).filter(|&y| top[y] >= 4) {
            for b in (a + 8..h - 2).filter(|&y| bottom[y] >= 4) {
                pairs.push((top[a] * bottom[b] * (b - a), a, b));
            }
        }
        pairs.sort_by_key(|v| std::cmp::Reverse(v.0));
        let mut spans: Vec<(usize, usize)> = vec![];
        for (_, t, b) in pairs {
            if !spans
                .iter()
                .any(|&(a, z)| a.abs_diff(t) <= 3 && z.abs_diff(b) <= 3)
            {
                spans.push((t, b));
                if spans.len() == 3 {
                    break;
                }
            }
        }
        edges.retain(|&(_, y, _, _)| spans.iter().any(|&(t, b)| y >= t - 1 && y <= b + 1));
        if edges.len() < 36 {
            return None;
        }
        // Only a few hundred edges are needed for translation. Try the
        // original reading at a common size; the full type fit runs once
        // on the winning rectangle, with the original colours and margins.
        let stride = edges.len().div_ceil(256);
        let edges = edges.into_iter().step_by(stride).collect::<Vec<_>>();
        Some(Contours { spans, edges })
    }

    fn aligned(&self, text: &str, tone: Color) -> Option<(Self, Fit)> {
        let contours = self.contours(tone)?;
        let mut trials = common_faces(text)
            .1
            .par_iter()
            .filter(|&&name| installed(name))
            .filter_map(|&name| contours.search(text, name, self.w))
            .collect::<Vec<_>>();
        trials.sort_by_key(|z| std::cmp::Reverse(z.score));
        let best = trials.first()?;
        let [l, t, r, b] = best.bounds;
        let seen = contours
            .edges
            .iter()
            .filter(|&&(x, y, _, _)| (l..r).contains(&x) && (t..b).contains(&y))
            .map(|&(x, y, _, _)| self.raw[y * self.w + x])
            .collect::<Vec<_>>();
        if seen.len() < 24 || best.score < (contours.edges.len() + 2 * seen.len()) as i32 * 29 {
            return None;
        }
        let mut trial = self.clone();
        trial.ink = middle(&seen);
        trial.tol = self.tol.min(34.);
        trial.bounds = best.bounds;
        // The type rasterizer can move a hinted stem by a full pixel.
        // Compare a short list at actual size, counting only visible cuts.
        let visibility = trial.visibility();
        let target: Vec<_> = self
            .raw
            .iter()
            .map(|&p| ((33. - dist(p, trial.ink)) / 22.).clamp(0., 1.))
            .collect();
        let field = Field {
            row: &trial,
            contours: &contours,
            target: &target,
            visibility,
        };
        let (fit, bounds) = trials
            .par_iter()
            .take(5)
            .filter(|z| z.score * 2 >= best.score)
            .filter_map(|z| field.refine(text, z))
            .collect::<Vec<_>>()
            .into_iter()
            .max_by(|a, b| a.0.value.total_cmp(&b.0.value))?;
        trial.bounds = trial.trim_fringe(bounds);
        let [l, t, r, b] = trial.bounds;
        for (i, pixel) in trial.mask.as_mut().iter_mut().enumerate() {
            *pixel = if (l..r).contains(&(i % self.w)) && (t..b).contains(&(i / self.w)) {
                (255. * target[i]) as u8
            } else {
                0
            };
        }
        Some((trial, fit))
    }

    // A faint fringe of a proof can survive cropping even though the
    // film has no ink there. Keep thin features and ambiguous edges.
    fn trim_fringe(&self, [l, mut t, r, mut b]: [usize; 4]) -> [usize; 4] {
        let count = |a: usize, y: usize, z: usize| {
            (l..r)
                .filter(|&x| {
                    let d = |j: usize| dist(self.raw[j * self.w + x], self.ink);
                    d(y) < 28. && d(z) < 28. && d(a) > 39.
                })
                .count()
        };
        if b - t > 10 {
            if t > 0 && count(t - 1, t, t + 1) <= 1 && count(t, t + 1, t + 2) >= 6 {
                t += 1;
            }
            if b < self.h && count(b, b - 1, b - 2) <= 1 && count(b - 1, b - 2, b - 3) >= 6 {
                b -= 1;
            }
        }
        [l, t, r, b]
    }
}

struct Contours {
    spans: Vec<(usize, usize)>,
    edges: Vec<(usize, usize, i32, i32)>,
}

struct Pose {
    bounds: [usize; 4],
    font: &'static str,
    bold: bool,
    size: f32,
    score: i32,
}

fn render(text: &str, font: &str, bold: bool, size: f32) -> Option<GrayImage> {
    let label = Clip {
        font: font.into(),
        text: text.into(),
        bold,
        size: size as f64,
        ..Default::default()
    };
    crate::compose::proof(&label, &Finish::default()).ok()
}

impl Contours {
    fn score(&self, mask: &GrayImage, l: usize, t: usize) -> i32 {
        let at = |x: i32, y: i32| {
            mask.get_pixel_checked(x as u32, y as u32)
                .map_or(0, |p| i32::from(p[0]))
        };
        self.edges
            .iter()
            .map(|&(x, y, dx, dy)| {
                let (u, v) = (x as i32 - l as i32, y as i32 - t as i32);
                at(u, v) - at(u + dx, v + dy)
            })
            .sum()
    }

    fn search(&self, text: &str, font: &'static str, w: usize) -> Option<Pose> {
        let mut best = None;
        let mut high = 0;
        for bold in [false, true] {
            let Some(mask) = render(text, font, bold, 55.) else {
                continue;
            };
            for &(first, last) in &self.spans {
                for (t, b) in [
                    (first - 1, last + 2),
                    (first - 1, last + 1),
                    (first, last + 2),
                    (first - 2, last + 2),
                ] {
                    let height = b - t;
                    let width = (mask.width() as f32 * height as f32 / mask.height() as f32).round()
                        as usize;
                    if width > w || width < height {
                        continue;
                    }
                    let shape = mask_sample(&mask, width as u32, height as u32);
                    for l in 0..=w - width {
                        let score = self.score(&shape, l, t);
                        if score > high {
                            high = score;
                            best = Some(Pose {
                                bounds: [l, t, l + width, b],
                                font,
                                bold,
                                size: 55. * height as f32 / mask.height() as f32,
                                score,
                            });
                        }
                    }
                }
            }
        }
        best
    }
}

struct Field<'a> {
    row: &'a Row,
    contours: &'a Contours,
    target: &'a [f32],
    visibility: GrayImage,
}

impl Field<'_> {
    fn similarity(&self, mask: &GrayImage, left: usize, top: usize) -> f32 {
        let [l, t, r, b] = self.row.bounds;
        let mut mass = 0.;
        let mut dot = 0.;
        let stride = mask.as_raw().len().div_ceil(12_000).max(1);
        for (i, row) in mask
            .as_raw()
            .chunks_exact(mask.width() as usize)
            .enumerate()
        {
            let sy = top + i;
            for k in (i % stride..row.len()).step_by(stride) {
                let sx = left + k;
                let weight = if sx >= l && sx < r && sy >= t && sy < b {
                    self.visibility.as_raw()[(sy - t) * (r - l) + sx - l] as f32 / 255.
                } else {
                    1.
                };
                let observed = self.target[sy * self.row.w + sx];
                let ink = row[k] as f32 / 255.;
                mass += weight * (ink * ink + observed * observed);
                dot += weight * ink * observed;
            }
        }
        let cut = self.contours.score(mask, left, top) as f32;
        0.76 * 2. * dot / mass.max(1.) + 0.24 * cut / (255. * self.contours.edges.len() as f32)
    }

    fn refine(&self, text: &str, pose: &Pose) -> Option<(Fit, [usize; 4])> {
        let (w, h) = (self.row.w, self.row.h);
        let [a, y, z, j] = pose.bounds;
        let mut best: Option<(Fit, [usize; 4])> = None;
        for delta in [-2., -1., 0., 1.] {
            let size = pose.size.round() + delta;
            let Some(mask) = render(text, pose.font, pose.bold, size) else {
                continue;
            };
            let (mw, mh) = (mask.width() as usize, mask.height() as usize);
            if mw > w || mh > h {
                continue;
            }
            let cx = (a + z).saturating_sub(mw) / 2;
            let cy = (y + j).saturating_sub(mh) / 2;
            for top in cy.saturating_sub(2)..=(cy + 2).min(h - mh) {
                for left in cx.saturating_sub(3)..=(cx + 3).min(w - mw) {
                    let value = self.similarity(&mask, left, top);
                    if best.as_ref().is_none_or(|z| z.0.value < value) {
                        best = Some((
                            Fit {
                                font: pose.font.into(),
                                bold: pose.bold,
                                size,
                                value,
                                italic: false,
                                weight: None,
                                stretch: 1.,
                                tracking: 0.,
                            },
                            [left, top, left + mw, top + mh],
                        ));
                    }
                }
            }
        }
        best
    }
}
