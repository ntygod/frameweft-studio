//! Estimate the lifetime and motion of a line on the decoded luma strip.
//! All searches compare to the clicked frame. The displacement prediction
//! only orders the search, it never supplies a missing observation.
use super::{Rect, Window};
use crate::plane::Quad;
use anyhow::Result;
mod similarity;
use similarity::{Pose, Track};

struct Probe {
    offsets: Vec<usize>,
    centered: Vec<f32>,
    norm: f32,
    limit: [i32; 4],
    stride: usize,
    radius: i32,
    area: [f64; 4],
    center: [f32; 2],
    aspect: f32,
}

impl Probe {
    fn new(im: &[u8], w: usize, h: usize, r: Rect, aspect: f32) -> Option<Self> {
        let [x, y, a, b] = [
            r[0] * w as f64,
            r[1] * h as f64,
            r[2] * w as f64,
            r[3] * h as f64,
        ];
        if a < 12. || b < 6. {
            return None;
        }
        let nx = (a as usize).min(44);
        let ny = (b as usize).min(10);
        let mut offsets = Vec::with_capacity(nx * ny);
        let mut centered = Vec::with_capacity(nx * ny);
        for j in 0..ny {
            let v = ((y + (j as f64 + 0.5) * b / ny as f64) as usize).min(h - 1);
            for i in 0..nx {
                let u = ((x + (i as f64 + 0.5) * a / nx as f64) as usize).min(w - 1);
                offsets.push(v * w + u);
                centered.push(im[v * w + u] as f32);
            }
        }
        let mean = centered.iter().sum::<f32>() / centered.len() as f32;
        let mut var = 0.;
        for c in &mut centered {
            *c -= mean;
            var += *c * *c;
        }
        if var < 144. * centered.len() as f32 {
            return None;
        }
        Some(Self {
            offsets,
            centered,
            norm: var,
            limit: [
                -(x.floor() as i32),
                -(y.floor() as i32),
                (w as f64 - x - a).floor() as i32,
                (h as f64 - y - b).floor() as i32,
            ],
            stride: w,
            radius: (b * 0.42).round().clamp(4., 10.) as i32,
            area: [x, y, a, b],
            center: [(x + a * 0.5 - 0.5) as f32, (y + b * 0.5 - 0.5) as f32],
            aspect,
        })
    }
    fn score(&self, im: &[u8], x: i32, y: i32) -> f32 {
        let [l, t, r, b] = self.limit;
        if x < l || y < t || x > r || y > b {
            return -1.;
        }
        let delta = (y * self.stride as i32 + x) as isize;
        let (mut sum, mut sq, mut dot) = (0u32, 0u32, 0f32);
        for (&off, &v) in self.offsets.iter().zip(&self.centered) {
            let c = im[off.wrapping_add_signed(delta)] as u32;
            sum += c;
            sq += c * c;
            dot += v * c as f32;
        }
        let var = sq as f32 - (sum as f32).powi(2) / self.offsets.len() as f32;
        // A first/last exposure of a dissolve may retain only a tenth of
        // the ink contrast. Still require a real, correlated shape there.
        if var < (self.norm * 0.0036).max(self.offsets.len() as f32 * 18.) {
            return -1.;
        }
        (dot / (var * self.norm).sqrt()).min(1.)
    }
    // A crossing object can remove the contrast over part of the line.
    // Require independently aligned support on a majority of the textured
    // blocks. Never carry an extrapolated pose through a fully hidden row.
    fn partial(&self, im: &[u8], x: i32, y: i32) -> f32 {
        let [l, t, r, b] = self.limit;
        if x < l || y < t || x > r || y > b {
            return -1.;
        }
        let nx = (self.area[2] as usize).min(44);
        let delta = (y * self.stride as i32 + x) as isize;
        let mut parts = [[0f32; 6]; 8];
        for (j, (&off, &a)) in self.offsets.iter().zip(&self.centered).enumerate() {
            let b = im[off.wrapping_add_signed(delta)] as f32;
            let p = &mut parts[8 * (j % nx) / nx];
            p[0] += a;
            p[1] += b;
            p[2] += a * a;
            p[3] += b * b;
            p[4] += a * b;
            p[5] += 1.;
        }
        let (mut count, mut support, mut sum) = (0, 0, 0.);
        for [a, b, aa, bb, ab, n] in parts {
            let da = aa - a * a / n;
            let db = bb - b * b / n;
            if da < n * 230. {
                continue;
            }
            count += 1;
            if db < da * 0.10 {
                continue;
            }
            let q = ((ab - a * b / n) / (da * db).sqrt()).clamp(0., 1.);
            if q > 0.70 {
                support += 1;
                sum += q;
            }
        }
        if count < 5 || support < 4 || support * 2 < count {
            return -1.;
        }
        sum / support as f32 * (0.66 + 0.34 * support as f32 / count as f32)
    }
    fn locate(&self, im: &[u8], pred: [f64; 2]) -> Option<([f64; 2], f32)> {
        let [x, y] = pred.map(|v| v.round() as i32);
        let mut best = (x, y, self.score(im, x, y));
        // The common path is nine small dot products. Widen only when
        // velocity failed to predict a strong, unambiguous local peak.
        for radius in [1, self.radius] {
            for j in -radius..=radius {
                for i in -radius..=radius {
                    if (i == 0 && j == 0) || (radius > 1 && i.abs() <= 1 && j.abs() <= 1) {
                        continue;
                    }
                    let v = self.score(im, x + i, y + j);
                    if v > best.2 {
                        best = (x + i, y + j, v);
                    }
                }
            }
            if best.2 > 0.79 {
                break;
            }
        }
        if best.2 < 0.69 {
            if best.2 < 0.39 || self.area[2] < 34. {
                return None;
            }
            let mut local = (x, y, 0.55);
            for j in y - 2..=y + 2 {
                for i in x - 2..=x + 2 {
                    let score = self.partial(im, i, j);
                    if score > local.2 {
                        local = (i, j, score);
                    }
                }
            }
            if local.2 <= 0.55 {
                return None;
            }
            best = (local.0, local.1, self.score(im, local.0, local.1));
            if best.2 < 0.39 {
                return None;
            }
        }
        let (x, y, score) = best;
        let refine = |l: f32, r: f32| {
            if l < -0.98 || r < -0.98 {
                0.
            } else {
                ((r - l) as f64 / (2. * (2. * score - l - r).max(1e-4)) as f64).clamp(-0.5, 0.5)
            }
        };
        let dx = refine(self.score(im, x - 1, y), self.score(im, x + 1, y));
        let dy = refine(self.score(im, x, y - 1), self.score(im, x, y + 1));
        Some(([x as f64 + dx, y as f64 + dy], score))
    }
}

pub(crate) struct Moving {
    pub range: [i64; 2],
    pub path: Vec<(i64, Quad)>,
    pub score: f32,
    pub open: bool,
}
impl Window {
    /// Motion hints are intentionally separate from verified full
    /// resolution plane hits. They never bypass the render-time tracker.
    pub(crate) fn moving_line(
        &self,
        r: Rect,
        mut check: impl FnMut() -> Result<()>,
    ) -> Result<Option<Moving>> {
        let anchor = (self.t - self.first) as usize;
        let Some(probe) = self
            .strip
            .get(anchor)
            .and_then(|im| Probe::new(im, self.w, self.h, r, self.aspect))
        else {
            return Ok(None);
        };
        let [start, end] = self.motion_span;
        let mut hits = vec![(Pose::STILL, 1.); (end - start) as usize];
        let mut lo = self.t;
        let mut hi = self.t + 1;
        let mut moving = 0;
        for sign in [-1, 1] {
            let mut prior = [0., 0.];
            let mut pred = prior;
            let mut f = self.t + sign;
            while (start..end).contains(&f) {
                if f % 12 == 0 {
                    check()?;
                }
                let im = &self.strip[(f - self.first) as usize];
                let Some((xy, score)) = probe.locate(im, pred) else {
                    break;
                };
                hits[(f - start) as usize] = (Pose::translation(xy), score);
                pred = std::array::from_fn(|i| xy[i] + (xy[i] - prior[i]).clamp(-8., 8.));
                prior = xy;
                if xy[0].hypot(xy[1]) > 1.35 {
                    moving += 1;
                }
                lo = lo.min(f);
                hi = hi.max(f + 1);
                f += sign;
            }
        }
        let initial = Track {
            from: lo,
            to: hi,
            hits,
        };
        let more = if lo > start || hi < end || initial.hits.iter().any(|h| h.1 < 0.84) {
            similarity::follow(self, &probe, &initial, &mut check)?
        } else {
            None
        };
        if moving < 2 && more.is_none() {
            return Ok(None);
        }
        let Track {
            from: mut lo,
            to: mut hi,
            hits,
        } = more.unwrap_or(initial);
        // A last digit can change while the whole line is moving. Reuse
        // the local change detector after compensating for translation.
        let profiles = (lo..hi)
            .map(|f| {
                hits[(f - start) as usize]
                    .0
                    .profile(&probe, &self.strip[(f - self.first) as usize])
            })
            .collect::<Vec<_>>();
        let [a, b] = crate::reading::profile_span(&profiles, (self.t - lo) as usize, true);
        if std::env::var_os("FRAMEWEFT_PROFILE").is_some() {
            eprintln!(
                "Title shot {start}..{end}, layout {:?}, motion {lo}..{hi}, matched {}..{}",
                self.film_span,
                lo + a as i64,
                lo + b as i64
            );
        }
        let clipped_edge = self.open_edge([lo, hi]);
        hi = lo + b as i64;
        lo += a as i64;
        let sample = |local| {
            let (pose, s) = hits[(local - start) as usize];
            (pose.quad(&probe, self.h), s)
        };
        Ok(self.motion_hint([lo, hi], clipped_edge, sample))
    }

    fn strip_image(&self, t: i64) -> image::GrayImage {
        image::GrayImage::from_raw(
            self.w as u32,
            self.h as u32,
            self.strip[(t - self.first) as usize].to_vec(),
        )
        .unwrap()
    }

    // On a faded print a bright trim or a nearby window often outvotes
    // the actual letters in an axis-aligned box. Only the strokes inside
    // the original quadrilateral can extend this selection in time.
    pub(crate) fn faded_line(
        &self,
        q: Quad,
        mut check: impl FnMut() -> Result<()>,
    ) -> Result<Option<Moving>> {
        let Some(line) = crate::reading::ink::faded::Line::read(&self.strip_image(self.t), q)
        else {
            return Ok(None);
        };
        let [start, end] = self.motion_span;
        let mut hits = vec![(q, 1.); (end - start) as usize];
        let (mut lo, mut hi) = (self.t, self.t + 1);
        for dir in [-1, 1] {
            let mut walk = line.walk();
            let mut t = self.t + dir;
            while (start..end).contains(&t) {
                check()?;
                let Some((hit, score, _)) = walk.track(&self.strip_image(t)) else {
                    break;
                };
                hits[(t - start) as usize] = (hit, score);
                lo = lo.min(t);
                hi = hi.max(t + 1);
                t += dir;
            }
        }
        let hint = self.motion_hint([lo, hi], false, |f| hits[(f - start) as usize]);
        Ok(Some(hint.unwrap_or_else(|| Moving {
            range: [self.at, self.at + 1],
            path: vec![(self.at, q)],
            score: 0.,
            open: self.open_edge([lo, hi]),
        })))
    }

    pub(crate) fn oblique_line(
        &self,
        q: Quad,
        detail: Option<&super::Project>,
        mut check: impl FnMut() -> Result<()>,
    ) -> Result<Option<Moving>> {
        use crate::{
            flow::Pyramid,
            homography::{Boundary, Relay, Template, pyramid, tracking_size},
        };
        let [start, end] = self.motion_span;
        // The first gesture stays on the decoded strip. On a receding
        // sign its letters eventually occupy a single proxy pixel. For
        // the final suggestion sample the same exposures as the edit.
        let mut media = super::Media::default();
        let mut level = |t| -> Result<Pyramid> {
            let Some(p) = detail else {
                return Ok(Pyramid::new(self.strip_image(t)));
            };
            let asset = p.asset(&self.edit.asset)?;
            let (w, h) = tracking_size(super::fit(p, asset));
            let image = media.measured(asset, t, p.rate(), w, h, t < self.t)?;
            Ok(pyramid(&image))
        };
        let key = level(self.t)?;
        let stems = crate::reading::ink::oblique::Stems::read(&key.0[0], q);
        let mut hits = vec![(q, 1.); (end - start) as usize];
        let (mut lo, mut hi) = (self.t, self.t + 1);
        for dir in [-1, 1] {
            let margin = crate::reading::ink::oblique::MARGIN;
            let mut track = Template::new(&key, q, margin);
            let mut last = None;
            let mut relay = Relay::new(true);
            let mut recent = [(q, 1.); 3];
            let mut edge = None;
            let mut t = self.t + dir;
            while (start..end).contains(&t) {
                check()?;
                let current = level(t)?;
                let mut hit = if edge.is_some() {
                    None
                } else if detail.is_some() {
                    relay.follow(&mut track, &current, t, margin, &mut level)?
                } else {
                    track.track(&current)
                };
                if hit.is_none()
                    && let Some(previous) = last.take()
                {
                    let [(prev, _), (before, _), _] = recent;
                    if detail.is_some() && track.departed(prev) && t.abs_diff(self.t) >= 3 {
                        if edge.is_none() {
                            edge = Boundary::new(recent, true);
                        }
                        if let Some(edge) = &mut edge {
                            hit = edge.observe(&track, &current, margin, || Ok(previous))?;
                        }
                    } else {
                        // Match the last exposure for one step. Still require
                        // agreement with the originally selected strokes.
                        let pred = std::array::from_fn(|i| {
                            std::array::from_fn(|k| 2. * prev[i][k] - before[i][k])
                        });
                        track = Template::new(&previous, prev, 0.065);
                        track.seed(pred);
                        hit = track.track(&current);
                    }
                }
                let Some((raw, score, _)) = hit else { break };
                let scaled = detail.is_some() && track.departed(raw);
                let hit = if scaled && score < 0.85 {
                    track.register(&current, raw).unwrap_or(raw)
                } else {
                    raw
                };
                // A departing fragment already had to match the visible
                // part of the key in Boundary. A second, whole-word
                // score would discard the last few columns of ink.
                let fragment = edge.is_some() && crate::plane::inside(hit) <= 0.35;
                if !fragment
                    && !stems.agrees(&current.0[0], hit, scaled)
                    && (detail.is_none() || track.print_agreement(&current, hit).is_none())
                {
                    break;
                }
                let hit = if scaled {
                    track.shoulders(&current.0[0], hit)
                } else {
                    hit
                };
                recent.rotate_right(1);
                recent[0] = (raw, score);
                last = Some(current);
                hits[(t - start) as usize] = (hit, score);
                lo = lo.min(t);
                hi = hi.max(t + 1);
                t += dir;
            }
        }
        if std::env::var_os("FRAMEWEFT_PROFILE").is_some() {
            eprintln!("Slanted line {lo}..{hi} in {start}..{end}");
        }
        Ok(self.motion_hint([lo, hi], false, |f| hits[(f - start) as usize]))
    }

    fn motion_hint(
        &self,
        [lo, hi]: [i64; 2],
        clipped_edge: bool,
        sample: impl Fn(i64) -> (Quad, f32),
    ) -> Option<Moving> {
        let [l, h] = self.at_head([lo, hi]);
        if h - l < 3 {
            return None;
        }
        let mut path = Vec::new();
        let mut score = 0.;
        // Holds and reversals must not allocate one row per presentation
        // frame of a multi-hour freeze. Keep the pivot and both endpoints.
        let step = ((h - l + 511) / 512) as usize;
        let mut times = (l..h).step_by(step).collect::<Vec<_>>();
        times.extend([self.at, h - 1]);
        times.sort_unstable();
        times.dedup();
        for t in times {
            let local = self.edit.local(t);
            if !(lo..hi).contains(&local) {
                return None;
            }
            let (q, s) = sample(local);
            path.push((t, q));
            score += s;
        }
        let open = clipped_edge || self.open_edge([lo, hi]);
        Some(Moving {
            range: [l, h],
            score: score / path.len() as f32,
            path,
            open,
        })
    }
}
