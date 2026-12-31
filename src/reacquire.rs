//! Reacquire after a gap without inventing observations. Keep the local
//! matte retry cheap. For longer gaps require the original anchor and a
//! round trip to the last clear frame, stopping at a competing exit.
use crate::clock::Rate;
use image::RgbaImage;

pub(crate) struct Search {
    short: usize,
    limit: usize,
    velocity: Option<[f32; 2]>,
    pattern: Option<Pattern>,
    anchor: Option<Pattern>,
    ambiguous: bool,
    pub misses: usize,
}

impl Search {
    pub fn new(rate: Rate) -> Self {
        Self {
            short: rate.frame(800, 1000).clamp(6, 36) as usize,
            limit: rate.frame(7, 2).clamp(24, 144) as usize,
            velocity: None,
            pattern: None,
            anchor: None,
            ambiguous: false,
            misses: 0,
        }
    }

    pub fn accept(&mut self, step: [f32; 2]) {
        self.velocity = Some(match self.velocity {
            Some(v) if self.misses == 0 => std::array::from_fn(|i| 0.6 * v[i] + 0.4 * step[i]),
            _ => step,
        });
        self.misses = 0;
        self.pattern = None;
    }

    pub fn miss(
        &mut self,
        make: impl FnOnce() -> Option<Pattern>,
        anchor: impl FnOnce() -> Option<Pattern>,
    ) -> bool {
        if self.ambiguous {
            return false;
        }
        if self.misses == 0 {
            self.pattern = make();
        }
        self.misses += 1;
        if self.pattern.is_none() {
            // Texture-poor subjects still get the short, local matte retry.
            return self.misses < 6;
        }
        if self.misses <= self.short {
            return true;
        }
        if self.misses > self.limit || self.velocity.is_none() {
            return false;
        }
        if self.anchor.is_none() {
            self.anchor = anchor();
        }
        self.anchor.is_some()
    }

    /// The appearance sample can predate the last trustworthy pose.
    /// Account for the intervening displacement exactly once.
    pub fn offset(
        &mut self,
        image: &RgbaImage,
        clear: &RgbaImage,
        elapsed: u64,
        moved: [f32; 2],
    ) -> Option<[i32; 2]> {
        let Some(pattern) = &self.pattern else {
            return Some([0, 0]);
        };
        let elapsed = elapsed as f32;
        let predicted = self
            .velocity
            .unwrap_or_default()
            .map(|v| (elapsed * v).round() as i32);
        let scale = (image.width().max(image.height()) as f32 / 960.).clamp(1., 2.5);
        let extra = self.misses.saturating_sub(self.short);
        let radius =
            (((6. + 2.4 * elapsed).min(54.) + (2.7 * extra as f32).min(88.)) * scale) as i32;
        let position = match pattern.locate(image, predicted, radius, extra > 0) {
            Match::Unique(d) => d,
            Match::Ambiguous => {
                self.ambiguous = true;
                return None;
            }
            Match::Missing => return None,
        };
        if extra > 0 && !pattern.verified(image, clear, self.anchor.as_ref()?, position) {
            return None;
        }
        Some(std::array::from_fn(|i| {
            position[i] - moved[i].round() as i32
        }))
    }
}

#[derive(PartialEq, Debug)]
enum Match {
    Unique([i32; 2]),
    Missing,
    Ambiguous,
}

#[derive(Clone, Copy)]
struct Probe {
    index: i32,
    color: [f32; 3],
}

struct Signature {
    samples: Vec<Probe>,
    mean: [f32; 3],
    power: f32,
}

pub(crate) struct Pattern {
    full: Signature,
    coarse: Option<Signature>,
    bounds: [i32; 4],
    separation: i32,
}

impl Signature {
    fn new(mut samples: Vec<Probe>) -> Option<Self> {
        let n = samples.len() as f32;
        if n < 24. {
            return None;
        }
        let mean = std::array::from_fn(|k| samples.iter().map(|p| p.color[k]).sum::<f32>() / n);
        let mut power = 0.;
        for p in &mut samples {
            for (c, avg) in p.color.iter_mut().zip(mean) {
                *c -= avg;
                power += *c * *c;
            }
        }
        (power >= n * 300.).then_some(Self {
            samples,
            mean,
            power,
        })
    }
    fn correlation(&self, image: &RgbaImage, [x, y]: [i32; 2]) -> f32 {
        let offset = x + y * image.width() as i32;
        let mut sum = [0.; 3];
        let (mut power, mut dot) = (0., 0.);
        for p in &self.samples {
            let i = (offset + p.index) as usize * 4;
            let rgb = &image.as_raw()[i..i + 3];
            for k in 0..3 {
                let c = rgb[k] as f32 - self.mean[k];
                dot += p.color[k] * c;
                power += c * c;
                sum[k] += c;
            }
        }
        let n = self.samples.len() as f32;
        let change = sum.iter().map(|c| c * c).sum::<f32>() / n;
        let variance = power - change;
        if change > n * 3. * 42. * 42. || variance < self.power * 0.32 || variance > self.power * 3.
        {
            return 0.;
        }
        dot / (self.power * variance).sqrt()
    }
}

impl Pattern {
    /// Store only samples inside the last accepted mask. The mask may be
    /// on a coarser lattice but search displacements are in image pixels.
    pub fn new(
        image: &RgbaImage,
        grid: [u32; 2],
        [l, t, r, b]: [usize; 4],
        inside: impl Fn(usize) -> bool,
    ) -> Option<Self> {
        let (w, h) = (r - l, b - t);
        let (iw, ih) = image.dimensions();
        let (nx, ny) = (w.min(16), h.min(16));
        let mut samples = Vec::with_capacity(nx * ny);
        let mut bounds = [-(iw as i32), -(ih as i32), iw as i32, ih as i32];
        for j in 0..ny {
            let y = (2 * j + 1) * h / (2 * ny);
            for i in 0..nx {
                let x = (2 * i + 1) * w / (2 * nx);
                if !inside(x + y * w) {
                    continue;
                }
                let u = ((2 * (x + l) + 1) * iw as usize / (2 * grid[0] as usize)) as i32;
                let v = ((2 * (y + t) + 1) * ih as usize / (2 * grid[1] as usize)) as i32;
                let p = image[(u as u32, v as u32)];
                let color = std::array::from_fn(|k| p[k] as f32);
                samples.push(Probe {
                    index: v * iw as i32 + u,
                    color,
                });
                bounds[0] = bounds[0].max(-u);
                bounds[1] = bounds[1].max(-v);
                bounds[2] = bounds[2].min(iw as i32 - 1 - u);
                bounds[3] = bounds[3].min(ih as i32 - 1 - v);
            }
        }
        let separation = ((iw as i32 - bounds[2] - 1 + bounds[0])
            .min(ih as i32 - bounds[3] - 1 + bounds[1])
            / 5)
        .clamp(5, 20);
        let coarse = if samples.len() >= 96 {
            let step = samples.len() / 48;
            Signature::new(samples.iter().step_by(step).copied().collect())
        } else {
            None
        };
        Some(Self {
            full: Signature::new(samples)?,
            coarse,
            bounds,
            separation,
        })
    }

    // Resample only the foreground at the candidate exit. An unrelated
    // high-correlation crop must not lead back to a different source patch.
    fn verified(&self, image: &RgbaImage, clear: &RgbaImage, anchor: &Self, pos: [i32; 2]) -> bool {
        let center = std::array::from_fn(|i| {
            pos[i]
                + (anchor.bounds[i] + anchor.bounds[i + 2] - self.bounds[i] - self.bounds[i + 2])
                    / 2
        });
        if !matches!(anchor.locate(image, center, 6, false), Match::Unique(_)) {
            return false;
        }
        let d = pos[0] + pos[1] * image.width() as i32;
        let reverse = self
            .full
            .samples
            .iter()
            .map(|p| {
                let i = (d + p.index) as usize * 4;
                Probe {
                    index: p.index,
                    color: std::array::from_fn(|k| image.as_raw()[i + k] as f32),
                }
            })
            .collect();
        let Some(full) = Signature::new(reverse) else {
            return false;
        };
        let inverse = Pattern {
            full,
            coarse: None,
            bounds: self.bounds,
            separation: self.separation,
        };
        matches!(inverse.locate(clear,[0,0],self.separation * 2, false),
            Match::Unique([x,y]) if x.abs().max(y.abs()) <= 2)
    }

    fn locate(&self, image: &RgbaImage, [px, py]: [i32; 2], radius: i32, long: bool) -> Match {
        let [l, t, r, b] = self.bounds;
        let mut candidates = Vec::new();
        let stride = (radius / 30).clamp(2, 4);
        let sieve = self.coarse.as_ref().filter(|_| radius >= 36);
        for y in ((py - radius).max(t)..=(py + radius).min(b)).step_by(stride as usize) {
            for x in ((px - radius).max(l)..=(px + radius).min(r)).step_by(stride as usize) {
                if sieve.is_some_and(|s| s.correlation(image, [x, y]) < 0.22) {
                    continue;
                }
                let score = self.full.correlation(image, [x, y]);
                if score > if long { 0.36 } else { 0.48 } {
                    candidates.push((score, [x, y]));
                }
            }
        }
        // Refine several *spatially distinct* maxima. A runner-up sampled
        // between grid points can have the higher score after refinement.
        let mut best = (0., [0, 0]);
        let mut second = 0f32;
        let separated = |[x, y]: [i32; 2], [a, b]: [i32; 2]| {
            (x - a).abs().max((y - b).abs()) >= self.separation
        };
        for _ in 0..if long { 6 } else { 2 } {
            let Some(&(_, [x, y])) = candidates.iter().max_by(|a, b| a.0.total_cmp(&b.0)) else {
                break;
            };
            let mut peak = (0., [x, y]);
            let d = (stride + 1) / 2;
            for v in (y - d).max(t)..=(y + d).min(b) {
                for u in (x - d).max(l)..=(x + d).min(r) {
                    let score = self.full.correlation(image, [u, v]);
                    if score > peak.0 {
                        peak = (score, [u, v]);
                    }
                }
            }
            if peak.0 > best.0 {
                if separated(best.1, peak.1) {
                    second = best.0;
                }
                best = peak;
            } else if separated(best.1, peak.1) {
                second = second.max(peak.0);
            }
            candidates.retain(|(_, p)| separated(*p, peak.1));
        }
        if best.0 < if long { 0.82 } else { 0.76 } {
            return Match::Missing;
        }
        if second + (if long { 0.09 } else { 0.055 }) >= best.0 {
            return Match::Ambiguous;
        }
        Match::Unique(best.1)
    }
}

/// Independent of the moving crop. Never search across a global jump.
pub(crate) fn change(a: &RgbaImage, b: &RgbaImage) -> f32 {
    let mut sum = 0u64;
    let mut count = 0;
    for (p, q) in a
        .as_raw()
        .chunks_exact(4)
        .zip(b.as_raw().chunks_exact(4))
        .step_by((a.as_raw().len() / 4096).max(1) | 1)
    {
        sum += p[0].abs_diff(q[0]) as u64 + p[1].abs_diff(q[1]) as u64 + p[2].abs_diff(q[2]) as u64;
        count += 3;
    }
    sum as f32 / count.max(1) as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn two_indistinguishable_exits_need_an_anchor() {
        let mut original = RgbaImage::new(80, 40);
        let mut now = original.clone();
        let draw = |im: &mut RgbaImage, left: u32| {
            for y in 0..16 {
                for x in 0..16 {
                    let c = ((x * x + y * 61 + x * y * 17) % 223) as u8;
                    im[(left + x, y + 12)] = Rgba([c, 255 - c, c / 2, 255]);
                }
            }
        };
        draw(&mut original, 32);
        let pattern = Pattern::new(&original, [80, 40], [32, 12, 48, 28], |_| true).unwrap();
        draw(&mut now, 44);
        assert_eq!(
            pattern.locate(&now, [0, 0], 24, false),
            Match::Unique([12, 0])
        );
        draw(&mut now, 20);
        assert_eq!(pattern.locate(&now, [0, 0], 24, false), Match::Ambiguous);
    }
}
