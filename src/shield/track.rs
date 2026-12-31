//! Register to the hand-painted frame, never to a copy of the previous
//! mask. Motion estimates predict the next search centre only.
use super::*;

struct Sample {
    x: i32,
    y: i32,
    rgb: [u8; 3],
    edge: u8,
}
fn rgb(im: &RgbaImage, x: u32, y: u32) -> [u8; 3] {
    let [r, g, b, _] = im[(x, y)].0;
    [r, g, b]
}
fn distance(a: [u8; 3], b: [u8; 3]) -> u32 {
    (a[0].abs_diff(b[0]) as u32 + a[1].abs_diff(b[1]) as u32 + a[2].abs_diff(b[2]) as u32).min(204)
}
struct Reference {
    samples: Vec<Sample>,
    radius: i32,
    features: usize,
}
impl Reference {
    fn new(im: &RgbaImage, d: &Dab) -> Self {
        let [l, t, w, h] = d.rect;
        let mut samples = Vec::new();
        let step = ((w * h) as f32 / 9000.).sqrt().ceil().max(1.) as usize;
        for i in (0..d.alpha.len()).step_by(w as usize * step) {
            let y = t + (i / w as usize) as u32;
            for col in (0..w as usize).step_by(step) {
                if d.alpha[i + col] < 115 {
                    continue;
                }
                let x = l + col as u32;
                let color = rgb(im, x, y);
                let mut edge = 0;
                for (a, b) in [
                    (x.saturating_sub(2), y),
                    (x + 2, y),
                    (x, y.saturating_sub(2)),
                    (x, y + 2),
                ] {
                    if a < im.width() && b < im.height() {
                        edge = edge.max(distance(color, rgb(im, a, b)) as u8)
                    }
                }
                samples.push(Sample {
                    x: x as i32,
                    y: y as i32,
                    rgb: color,
                    edge,
                });
            }
        }
        let mut strong = Vec::new();
        let mut flat = Vec::new();
        for s in samples {
            if s.edge >= 45 {
                strong.push(s)
            } else {
                flat.push(s)
            }
        }
        let features = strong.len();
        let a = strong.len().div_ceil(120).max(1);
        let b = flat.len().div_ceil(88).max(1);
        let samples = strong
            .into_iter()
            .step_by(a)
            .chain(flat.into_iter().step_by(b))
            .collect();
        Self {
            samples,
            radius: (im.width().max(im.height()) / 40).clamp(18, 40) as i32,
            features,
        }
    }

    fn cost(&self, im: &RgbaImage, x: i32, y: i32, step: usize) -> f32 {
        let mut sum = 0;
        for s in self.samples.iter().step_by(step) {
            let u = (s.x + x) as u32;
            let v = (s.y + y) as u32;
            sum += if u < im.width() && v < im.height() {
                distance(s.rgb, rgb(im, u, v))
            } else {
                204
            };
        }
        sum as f32 / (3 * self.samples.len().div_ceil(step)) as f32
    }

    fn find(&self, im: &RgbaImage, prediction: Point) -> std::result::Result<(Point, f32), String> {
        if self.samples.len() < 5 || self.features < 3 {
            return Err("纹理不足".into());
        }
        let [cx, cy] = prediction.map(|v| v.round() as i32);
        let penalty = |x: i32, y: i32| 0.035 * ((x - cx).abs() + (y - cy).abs()) as f32;
        let mut best = f32::MAX;
        let mut location = [cx, cy];
        let d = self.radius;
        // Coarse registration uses a spatially dispersed subset of the
        // foreground. Only the final neighbourhood visits all samples.
        let stride = (self.samples.len() / 38).max(1);
        for y in (cy - d..=cy + d).step_by(2) {
            for x in (cx - d..=cx + d).step_by(2) {
                let v = self.cost(im, x, y, stride) + penalty(x, y);
                if v < best {
                    best = v;
                    location = [x, y];
                }
            }
        }
        let [u, v] = location;
        best = f32::MAX;
        for y in v - 2..=v + 2 {
            for x in u - 2..=u + 2 {
                let score = self.cost(im, x, y, 1) + penalty(x, y);
                if score < best {
                    best = score;
                    location = [x, y];
                }
            }
        }
        let [x, y] = location;
        let cost = self.cost(im, x, y, 1);
        if cost > 19. || (x - cx).abs() >= d || (y - cy).abs() >= d {
            return Err("未可靠跟上前景".into());
        }
        // Refine in each constrained direction. A long, straight edge can
        // pin the normal but provides no information along the tangent.
        let refine = |a: f32, b: f32| {
            let curvature = a + b - 2. * cost;
            if curvature <= 0.6 || cost < 0.12 {
                0.
            } else {
                ((a - b) * 0.5 / curvature).clamp(-0.5, 0.5)
            }
        };
        let dx = refine(self.cost(im, x - 1, y, 1), self.cost(im, x + 1, y, 1));
        let dy = refine(self.cost(im, x, y - 1, 1), self.cost(im, x, y + 1, 1));
        Ok(([x as f32 + dx, y as f32 + dy], cost))
    }
}

// Pixels of a similarly coloured background can pass the single-frame
// edge test. Check whether the outer brush actually moves with the core.
// Require two independent disagreements so one compression spike is harmless.
struct Stability {
    i: usize,
    x: i32,
    y: i32,
    low: f32,
    high: f32,
    moving: f32,
    fixed: f32,
    count: u32,
    cap: u8,
}
impl Stability {
    fn band(d: &Dab) -> Vec<Self> {
        let Some(band) = &d.edge else {
            return Vec::new();
        };
        let [l, t, w, _] = d.rect;
        band.iter()
            .enumerate()
            .filter(|&(_, &v)| v != 0)
            .map(|(i, &cap)| Self {
                i,
                x: (l + i as u32 % w) as i32,
                y: (t + i as u32 / w) as i32,
                low: 0.,
                high: 0.,
                count: 0,
                moving: 0.,
                fixed: 0.,
                cap,
            })
            .collect()
    }
    fn add(&mut self, origin: &RgbaImage, now: &RgbaImage, [dx, dy]: [i32; 2], error: f32) {
        let (x, y) = ((self.x + dx) as u32, (self.y + dy) as u32);
        if x >= now.width() || y >= now.height() {
            return;
        }
        let reference = rgb(origin, self.x as u32, self.y as u32);
        let diff = distance(reference, rgb(now, x, y)) as f32 / 3. - 0.45 * error;
        if dx.abs().max(dy.abs()) >= 3 {
            let fixed = rgb(now, self.x as u32, self.y as u32);
            self.fixed += (distance(reference, fixed) as f32 / 3. - 0.45 * error).max(0.);
            self.moving += diff.max(0.);
            self.count += 1;
        }
        self.low = self.low.max(self.high.min(diff));
        self.high = self.high.max(diff);
    }

    fn anchored(&self, alpha: &[u8], outside: &[bool], w: usize) -> bool {
        // A stripe within the painted silhouette can have a different
        // colour from the stroke. A moving backdrop can also look stable,
        // so never grow the outer contour on motion evidence alone.
        let i = self.i;
        let h = alpha.len() / w;
        let (x, y) = (i % w, i / w);
        let across = |step: usize| {
            let left = (1..=3).any(|d| alpha[i - d * step] >= 170);
            let right = (1..=3).any(|d| alpha[i + d * step] >= 170);
            // At a hard silhouette the colour test is often one pixel
            // short. Require a stable interior AND a sharp motion break.
            left && right
                || alpha[i - step] >= 230 && outside[i + step] && outside[i + 2 * step]
                || alpha[i + step] >= 230 && outside[i - step] && outside[i - 2 * step]
        };
        x >= 3 && x + 3 < w && across(1) || y >= 3 && y + 3 < h && across(w)
    }

    fn supports_ink(&self) -> bool {
        self.count >= 4
            && self.cap >= 250
            && self.moving < 12. * self.count as f32
            && self.fixed - self.moving > 16. * self.count as f32
    }
}

pub(super) fn follow(
    stroke: &mut Stroke,
    history: &Shield,
    c: &Clip,
    parent: &Clip,
    span: Span,
    q: &Request,
    origin: Arc<RgbaImage>,
    get: &mut impl FnMut(i64) -> Result<Arc<RgbaImage>>,
    progress: &mut impl FnMut(f64) -> Result<()>,
) -> Result<()> {
    let search = Reference::new(&origin, &stroke.dab);
    let mut band = Stability::band(&stroke.dab);
    let mut done = 0;
    for (side, step) in [-1, 1].into_iter().enumerate() {
        let mut shift = [0.; 2];
        let mut speed = [0.; 2];
        let mut last = origin.clone();
        let mut t = q.t;
        let mut direction = 0;
        let mut earlier = Vec::new();
        while (span.0..span.1).contains(&(t + step)) {
            t += step;
            done += 1;
            progress(done as f64 / (span.1 - span.0) as f64)?;
            let at = parent.position(t);
            let delta = at - parent.position(t - step);
            let sign = if delta.abs() < 0.0001 {
                0
            } else if delta > 0. {
                1
            } else {
                -1
            };
            if !c.applies(t) || delta.abs() > 8. || sign * direction < 0 {
                stroke.stops[side] = Some("时段或播放方向改变".into());
                break;
            }
            if sign != 0 {
                direction = sign;
            }
            if history
                .0
                .iter()
                .any(|s| s.anchor == parent.raw(t) && s.pose(parent, &stroke.source, t).is_some())
            {
                stroke.stops[side] = Some("遇到手工锚点".into());
                break;
            }
            let mut error = 0.;
            if sign != 0 {
                let now = get(t)?;
                if crate::reacquire::change(&last, &now) > 38. {
                    stroke.stops[side] = Some("镜头变化".into());
                    break;
                }
                if q.follow == Follow::Motion {
                    let predicted = std::array::from_fn(|i| shift[i] + speed[i]);
                    match search.find(&now, predicted) {
                        Ok((next, cost)) => {
                            speed = std::array::from_fn(|i| {
                                0.25 * speed[i] + 0.75 * (next[i] - shift[i])
                            });
                            shift = next;
                            error = cost;
                            if done <= 16 || done % 6 == 0 {
                                let offset = shift.map(|x| x.round() as i32);
                                for v in &mut band {
                                    v.add(&origin, &now, offset, error);
                                }
                            }
                        }
                        Err(reason) => {
                            stroke.stops[side] = Some(reason);
                            break;
                        }
                    }
                }
                last = now;
            }
            let pose = Pose {
                time: at,
                pace: parent.edge(t + 1) - parent.edge(t),
                flow: parent.blend_at(t).is_some(),
                shift,
                error,
            };
            if step > 0 {
                stroke.path.push(pose)
            } else {
                earlier.push(pose)
            }
        }
        if !earlier.is_empty() {
            stroke.first -= earlier.len() as i64;
            earlier.reverse();
            earlier.append(&mut stroke.path);
            stroke.path = earlier;
        }
    }
    if !band.is_empty() {
        let mut alpha = stroke.dab.alpha.to_vec();
        let mut outside = vec![false; alpha.len()];
        for v in &band {
            outside[v.i] = v.count >= 4 && v.moving > 28. * v.count as f32;
            let weight = (1. - (v.low - 6.) / 14.).clamp(0., 1.);
            alpha[v.i] = (alpha[v.i] as f32 * weight).round() as u8;
        }
        let w = stroke.dab.rect[2] as usize;
        let recover = band
            .iter()
            .filter(|v| alpha[v.i] < v.cap && v.supports_ink() && v.anchored(&alpha, &outside, w))
            .map(|v| (v.i, v.cap))
            .collect::<Vec<_>>();
        for (i, k) in recover {
            alpha[i] = k;
        }
        stroke.dab.alpha = Matte::new(alpha);
    }
    Ok(())
}
