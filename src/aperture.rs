//! Temporal verification of the hypotheses from the component detector.
//! Store 1-D response profiles, not frames. Weak edges are admissible when
//! the opposite edge is moving with the same velocity.
use super::*;
struct Edges {
    signals: [Vec<f32>; 4],
    origin: [i32; 4],
}
impl Edges {
    fn new(im: &RgbaImage, r: Rect) -> Self {
        let (w, h) = (im.width() as i32, im.height() as i32);
        let mut origin = [0; 4];
        let signals = std::array::from_fn(|n| {
            let d = (n % 2) as usize;
            let (wide, long, step) = if d == 0 { (w, h, 1) } else { (h, w, w) };
            let m = 1 - d;
            let margin = (r[d + 2] * wide as f64 * 0.52).clamp(24., 84.) as i32;
            let q = ((r[d] + if n > 1 { r[d + 2] } else { 0. }) * wide as f64).round() as i32;
            let from = (q - margin).max(2);
            let to = (q + margin).min(wide - 2);
            origin[n] = from;
            let bottom = r[m] * long as f64;
            let len = r[m + 2] * long as f64;
            let data = im.as_raw();
            let mut sums = vec![0.; (to - from).max(0) as usize];
            for k in 0..32 {
                let v = (bottom + len * (0.10 + 0.8 * (k as f64 + 0.5) / 32.)) as i32;
                if v < 0 || v >= long {
                    continue;
                }
                for (i, val) in sums.iter_mut().enumerate() {
                    let u = from + i as i32;
                    let p = if d == 0 { v * w + u } else { u * w + v };
                    let a = |off: i32| &data[((p + step * off) * 4) as usize..];
                    let e = rgbdist(a(-1), a(0)) as f32;
                    let bg = (rgbdist(a(-2), a(-1)) as f32 + rgbdist(a(0), a(1)) as f32) * 0.5;
                    *val += (e - 0.81 * bg).clamp(-14., 42.) / 32.;
                }
            }
            sums
        });
        Self { signals, origin }
    }
    fn near(&self, n: usize, z: i32, range: i32) -> (i32, f32) {
        let mut best = (z, 0.);
        for k in -range..=range {
            if let Some(&raw) = self.signals[n].get((z + k - self.origin[n]) as usize) {
                let score = raw - 0.55 * k.abs() as f32;
                if score > best.1 {
                    best = (z + k, score)
                }
            }
        }
        best
    }
    fn locate(&self, prev: [i32; 4], velocity: [i32; 2]) -> Option<[i32; 4]> {
        let mut point = prev;
        let mut total = 0.;
        let mut strong = 0;
        for i in 0..2 {
            let mut best = (0., 0, 0, 0., 0.);
            for u in -5..=5 {
                let (x, a) = self.near(i, prev[i] + velocity[i] + u, 0);
                for delta in -2i32..=2 {
                    let (y, b) = self.near(i + 2, prev[i + 2] + velocity[i] + u + delta, 0);
                    let q = a + b - 0.60 * u.abs() as f32 - 1.7 * delta.abs() as f32;
                    if q > best.0 {
                        best = (q, x, y, a, b)
                    }
                }
            }
            if best.0 < 7. || best.2 - best.1 < 12 {
                return None;
            }
            point[i] = best.1;
            point[i + 2] = best.2;
            total += best.0;
            strong += (best.3 > 6.) as usize + (best.4 > 6.) as usize;
        }
        (total > 35. && strong >= 3).then_some(point)
    }
}
fn alpha_response(im: &RgbaImage, r: Rect) -> Vec<i16> {
    // Differential cue at two sides of a soft stroke. Suppress slow shading
    // and separate chroma from exposure; do not threshold a particular hue.
    let mut features = Vec::with_capacity(42 * 28 * 6);
    let at = |i: usize, j: usize| {
        let u = r[0] + r[2] * (i as f64 + 0.5) / 44.;
        let v = r[1] + r[3] * (j as f64 + 0.5) / 30.;
        let p = im.get_pixel(
            ((u * im.width() as f64) as u32).min(im.width() - 1),
            ((v * im.height() as f64) as u32).min(im.height() - 1),
        );
        [
            p[0] as i16 - p[1] as i16,
            p[2] as i16 - p[1] as i16,
            (p[0] as i16 + 2 * p[1] as i16 + p[2] as i16) / 9,
        ]
    };
    for j in 1..29 {
        for i in 1..43 {
            for (q, z) in [(at(i - 1, j), at(i + 1, j)), (at(i, j - 1), at(i, j + 1))] {
                for k in 0..3 {
                    features.push(q[k] - z[k])
                }
            }
        }
    }
    features
}
fn response(history: &[Vec<i16>], a: usize, b: usize) -> Option<Vec<f64>> {
    if history.len() < 12 {
        return None;
    }
    let center = (a + b) / 2;
    let before = &history[0];
    let after = history.last()?;
    let mut points = vec![];
    // The best landmarks have an orientation that persists in the plateau
    // but is absent on both sides. An unrelated moving flower may change some
    // of them but cannot sustain the same signed response all around the mark.
    for i in 0..before.len() {
        let central = history[center][i] as f64;
        let other = history[(center + a) / 2][i] as f64;
        let third = history[(center + b) / 2][i] as f64;
        let level = (before[i] as f64 + after[i] as f64) * 0.5;
        let gain = (central + other + third) / 3. - level;
        let noise =
            (central - other).abs() + (central - third).abs() + (before[i] - after[i]).abs() as f64;
        if gain.abs() > 7. + noise * 0.48 {
            points.push((i, gain, level));
        }
    }
    if points.len() < 24 {
        return None;
    }
    let mut curve = Vec::new();
    for frame in history {
        let (mut dot, mut weight) = (0., 0.);
        for &(i, gain, level) in &points {
            let v = (frame[i] as f64 - level) / gain;
            let w = gain.abs().min(30.);
            dot += w * v.clamp(-0.18, 1.25);
            weight += w;
        }
        curve.push((dot / weight).clamp(0., 1.))
    }
    Some(curve)
}

struct Probe {
    idx: usize,
    isolated: bool,
    scene: [i64; 2],
    a: i64,
    b: i64,
    r: Rect,
    edges: Vec<Edges>,
    ink: Vec<Vec<i16>>,
    mask: u128,
}
impl Probe {
    fn sample(&mut self, im: &RgbaImage) {
        if self.mask == 0 {
            self.edges.push(Edges::new(im, self.r));
            return;
        }
        self.ink.push(alpha_response(im, self.r));
    }
    fn resolve(&self, v: &mut Value, w: u32, h: u32) {
        let start = self.scene[0];
        if self.mask != 0 {
            if self.a - start < 3 || self.scene[1] - self.b < 3 {
                return;
            }
            let Some(curve) = response(
                &self.ink,
                (self.a - start) as usize,
                (self.b - start) as usize,
            ) else {
                return;
            };
            let val = |f: i64| curve[(f - start) as usize];
            let mut a = self.a;
            let mut b = self.b;
            // A faint plateau can fall below the template matcher’s threshold.
            // Only grow a solitary occurrence on a continuous measured signal.
            // If the object reappeared in this shot, keep both gaps intact.
            if self.isolated {
                while a > start && val(a - 1) > 0.075 {
                    a -= 1
                }
                while b < self.scene[1] && val(b) > 0.075 {
                    b += 1
                }
            }
            let mut keys = vec![];
            for f in a..b {
                let gain = if f > self.a + 2 && f + 3 < self.b {
                    1.
                } else {
                    val(f)
                };
                keys.push((f, gain));
            }
            v["start"] = a.into();
            v["end"] = b.into();
            v["opacity"] = json!(keys);
            return;
        }
        let t = key(v);
        let [x, y, dx, dy] = self.r;
        let init = [
            x * w as f64,
            y * h as f64,
            (x + dx) * w as f64,
            (y + dy) * h as f64,
        ]
        .map(|s| s.round() as i32);
        let mut curve = vec![(t, self.r)];
        for dir in [-1, 1] {
            let mut prior = init;
            let mut vel = [0; 2];
            let mut f = t;
            loop {
                f += dir;
                if f < self.scene[0] || f >= self.scene[1] {
                    break;
                }
                let Some(q) = self.edges[(f - start) as usize].locate(prior, vel) else {
                    break;
                };
                vel = std::array::from_fn(|i| {
                    ((q[i] - prior[i] + q[i + 2] - prior[i + 2]) / 2).clamp(-5, 5)
                });
                prior = q;
                curve.push((
                    f,
                    norm(
                        q[0] as usize,
                        q[1] as usize,
                        q[2] as usize,
                        q[3] as usize,
                        w as usize,
                        h as usize,
                    ),
                ));
            }
        }
        if (curve.len() as i64) < self.b - self.a {
            return;
        }
        curve.sort_by_key(|q| q.0);
        v["start"] = curve[0].0.into();
        v["end"] = (curve.last().unwrap().0 + 1).into();
        v["motion"] = json!(curve)
    }
}
pub(super) fn refine(
    p: &Project,
    c: &Clip,
    wh: (u32, u32),
    cuts: &[i64],
    layers: &mut Vec<Value>,
    mut tick: impl FnMut() -> Result<()>,
) -> Result<()> {
    let mut probes = vec![];
    let mut per_scene = vec![0; cuts.len()];
    for v in layers.iter().filter(|q| q.get("reference").is_some()) {
        per_scene[num(v, "scene", 1) as usize] += 1;
    }
    for (i, v) in layers.iter().enumerate() {
        let idx = num(v, "scene", 1) as usize;
        let (a, b) = range(v);
        let scene = [cuts[idx - 1].max(a - 90), cuts[idx].min(b + 90)];
        // A verified appearance already has frame-accurate motion. Only
        // refine a static, isolated mark's transparency ramp.
        if v.get("reference").is_some()
            && (v["role"] != "mark"
                || v["ambiguous"] == true
                || v["motion"].as_array().is_some_and(|p| p.len() > 1))
        {
            continue;
        }
        if b - a > 1200 {
            continue;
        }
        let mask = u128::from_str_radix(v["silhouette"].as_str().unwrap_or(""), 16).unwrap_or(0);
        if v["role"] == "inset" && v["ink"] == json!([0, 0, 0])
            || v["role"] == "mark" && mask != 0 && a >= scene[0] + 3
        {
            probes.push(Probe {
                idx: i,
                isolated: per_scene[idx] <= 1,
                scene,
                a,
                b,
                r: rect(v),
                edges: vec![],
                ink: vec![],
                mask,
            })
        }
    }
    let mut media = Media::linear();
    let asset = p.asset(&c.asset)?;
    probes.sort_by_key(|q| q.scene[0]);
    let mut pending = probes.into_iter().peekable();
    let mut active = Vec::<Probe>::new();
    let mut f = cuts[0];
    while !active.is_empty() || pending.peek().is_some() {
        if active.is_empty() {
            f = pending.peek().unwrap().scene[0];
        }
        while pending.peek().is_some_and(|q| q.scene[0] == f) {
            active.push(pending.next().unwrap());
        }
        tick()?;
        let im = media.observation(c, asset, f, p.rate(), wh.0, wh.1)?;
        active.retain_mut(|q| {
            q.sample(&im);
            if f + 1 == q.scene[1] {
                q.resolve(&mut layers[q.idx], wh.0, wh.1);
                false
            } else {
                true
            }
        });
        f += 1;
    }
    // Search runs already deduplicate in space and time. Comparing their
    // best-frame rectangles here would merge tracks that cross later.
    if layers.first().is_some_and(|v| v.get("reference").is_some()) {
        return Ok(());
    }
    let mut keep = vec![true; layers.len()];
    for (i, v) in layers.iter().enumerate() {
        let (a, b) = range(v);
        if v["role"] == "inset" {
            for (j, u) in layers.iter().enumerate() {
                let (l, r) = range(u);
                if j != i
                    && u["role"] == "inset"
                    && b > l
                    && r > a
                    && overlap(rect(v), rect(u)) > 0.68
                    && (r - l, j) > (b - a, i)
                {
                    keep[i] = false
                }
            }
        }
        if v["role"] == "text"
            && v["needsReview"] == true
            && v["text"].as_str().unwrap_or("").chars().count() <= 1
            && layers.iter().any(|o| {
                matches!(o["role"].as_str(), Some("mark" | "inset"))
                    && range(o).0 < b
                    && range(o).1 > a
                    && overlap(rect(o), rect(v)) > 0.5
            })
        {
            keep[i] = false
        }
    }
    let mut it = keep.into_iter();
    layers.retain(|_| it.next().unwrap());
    Ok(())
}
