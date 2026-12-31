//! Recover ink transmission for flat marks repeated on different backgrounds.
//! Read short pairs around entry and exit. In the observed sRGB space
//! O=(1-alpha)*B+alpha*F. For the right alpha, O-(1-alpha)*B forms one
//! concentrated colour mode even though the camera and backgrounds differ.
use super::*;
use std::collections::BTreeMap;
type Rgb = [f32; 3];
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Transfer {
    Flat(Ink),
    Color(unmix::Layer),
}
impl Transfer {
    pub fn peak(&self) -> f32 {
        match self {
            Self::Flat(q) => q.peak,
            Self::Color(q) => q.display().peak,
        }
    }
    pub fn bytes(&self) -> usize {
        match self {
            Self::Flat(q) => q.bytes(),
            Self::Color(q) => q.bytes(),
        }
    }
    pub fn valid(&self) -> bool {
        match self {
            Self::Flat(q) => q.valid(),
            Self::Color(q) => q.valid(),
        }
    }
    pub(super) fn undo(
        &self,
        dst: &mut RgbaImage,
        c: &Clip,
        t: i64,
        film: Option<&mut crate::linear::Film>,
    ) {
        match self {
            Self::Flat(q) => q.undo(dst, c, t, film),
            Self::Color(q) => q.undo(dst, c, t, film),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Ink {
    peak: f32,
    ink: Rgb,
    w: usize,
    h: usize,
    data: Vec<u8>,
    gain: Vec<(i64, f64)>,
}
impl Ink {
    pub fn bytes(&self) -> usize {
        self.data.capacity() + 16 * self.gain.capacity()
    }
    pub fn valid(&self) -> bool {
        self.w > 0
            && self.h > 0
            && self.w <= 1536
            && self.h <= 1536
            && self.w * self.h == self.data.len()
            && (0.15..=0.9).contains(&self.peak)
            && !self.gain.is_empty()
    }
    fn amount(&self, t: i64) -> f32 {
        let Some((l, r, k)) = bracket(&self.gain, t) else {
            return 1.;
        };
        mix(*l, *r, k) as f32
    }
    // The support is in local UV coordinates. Source coverage remains
    // independent of the editable replacement opacity.
    pub(super) fn undo(
        &self,
        dst: &mut RgbaImage,
        c: &Clip,
        t: i64,
        mut film: Option<&mut crate::linear::Film>,
    ) {
        let [x, y, w, h] = crate::vision::pixels(dst, c.region(t));
        let peak = self.peak * self.amount(c.local(t));
        if w < 3 || h < 3 {
            return;
        }
        let mut map = Vec::with_capacity(w as usize * h as usize);
        let mut mean = [0.; 3];
        let mut n = 0f32;
        let mut energy = 0.;
        for j in 0..h {
            for i in 0..w {
                let u = ((i as f32 + 0.5) * self.w as f32 / w as f32 - 0.5).max(0.);
                let v = ((j as f32 + 0.5) * self.h as f32 / h as f32 - 0.5).max(0.);
                let (l, a) = (u as usize, v as usize);
                let (r, b) = ((l + 1).min(self.w - 1), (a + 1).min(self.h - 1));
                let k = u - l as f32;
                let q = |j: usize| {
                    (1. - k) * self.data[j * self.w + l] as f32
                        + k * self.data[j * self.w + r] as f32
                };
                let support = ((1. - v.fract()) * q(a) + v.fract() * q(b)) / 255.;
                map.push(support);
                if support < 0.07 {
                    let px = dst[(x + i, y + j)];
                    n += 1.;
                    for k in 0..3 {
                        let v = px[k] as f32;
                        mean[k] += v;
                        energy += v * v
                    }
                }
                let alpha = peak * support;
                if alpha < 0.01 {
                    continue;
                }
                let px = &mut dst[(x + i, y + j)];
                let sample = film.as_ref().map_or_else(
                    || [px[0] as f32, px[1] as f32, px[2] as f32],
                    |f| f.code(x + i, y + j),
                );
                let mut delta = [0.; 3];
                let mut amount = alpha / (1. - alpha).max(0.17);
                for ch in 0..3 {
                    let value = sample[ch];
                    let diff = value - self.ink[ch];
                    delta[ch] = diff;
                    if diff.abs() > 2. {
                        amount = amount.min(if diff > 0. {
                            (266_f32.max(value) - value) / diff
                        } else {
                            (-10. - value) / diff
                        });
                    }
                }
                if let Some(f) = film.as_deref_mut() {
                    let rebuilt = std::array::from_fn(|k| sample[k] + amount * delta[k]);
                    f.tint(x + i, y + j, px, f.space.light(rebuilt), 1.);
                    continue;
                }
                for ch in 0..3 {
                    px[ch] = (px[ch] as f32 + amount * delta[ch]).round() as u8
                }
            }
        }
        // A single compressed chroma sample represents several luma pixels.
        // Near a partial-coverage edge, inverting its nominal alpha produces
        // a bright contour. Keep the recovered interior and interpolate only
        // the narrow collar where the two sampling grids disagree.
        let (w, h) = (w as usize, h as usize);
        let mut ring = vec![];
        for j in 1..h - 1 {
            for i in 1..w - 1 {
                let l = j * w + i;
                let mut lo = 1f32;
                let mut hi = 0f32;
                for r in [l - w, l, l + w] {
                    for &a in &map[r - 1..r + 2] {
                        lo = lo.min(a);
                        hi = hi.max(a)
                    }
                }
                if hi - lo > 0.21 || lo > 0.09 && hi < 0.88 {
                    ring.push((x + i as u32, y + j as u32))
                }
            }
        }
        for k in 0..14 {
            for n in 0..ring.len() {
                let (i, j) = ring[if k % 2 == 0 { n } else { ring.len() - 1 - n }];
                if let Some(f) = film.as_deref_mut() {
                    let neighbours = [
                        f.at(i - 1, j),
                        f.at(i + 1, j),
                        f.at(i, j - 1),
                        f.at(i, j + 1),
                    ];
                    let mean = std::array::from_fn(|k| {
                        neighbours.iter().map(|v| v[k]).sum::<f32>() * 0.25
                    });
                    f.tint(i, j, &mut dst[(i, j)], mean, 1.);
                    continue;
                }
                let a = dst[(i - 1, j)];
                let b = dst[(i + 1, j)];
                let u = dst[(i, j - 1)];
                let v = dst[(i, j + 1)];
                let q = &mut dst[(i, j)];
                for k in 0..3 {
                    q[k] = ((a[k] as u16 + b[k] as u16 + u[k] as u16 + v[k] as u16 + 2) / 4) as u8
                }
            }
        }
        // In nearly flat regions the codec's 1/(1-alpha) noise amplification
        // carries little texture, so prefer low-frequency continuation there.
        let ave = mean.map(|q| q / n.max(1.));
        let spread = (energy / n.max(1.) - dot(ave, ave)).max(0.).sqrt();
        if n >= 48. && spread < 28. {
            let mut guide = c.clone();
            let mut ranges: Vec<(usize, usize)> = vec![];
            for (i, &a) in self.data.iter().enumerate() {
                if a < 92 {
                    continue;
                }
                if let Some(r) = ranges.last_mut()
                    && r.1 == i
                {
                    r.1 += 1
                } else {
                    ranges.push((i, i + 1))
                }
            }
            guide.slot.as_mut().unwrap().stamp = Some(Arc::new(Stamp {
                w: self.w,
                h: self.h,
                rows: ranges,
                fade: None,
            }));
            guide.halo = (3. * w as f64 / self.w as f64).max(1.5);
            let before = Piece::take(dst, [x, y, w as u32, h as u32], film.as_deref());
            let original = before.tile;
            crate::retouch::spatial(dst, &guide, t, film.as_deref_mut());
            let blend = ((28. - spread) / 14.).clamp(0., 1.) * 0.86 * (peak * 2.4).min(1.);
            for (i, j, q) in original.enumerate_pixels() {
                let pixel = &mut dst[(x + i, y + j)];
                if let (Some(f), Some(data)) = (film.as_deref_mut(), before.native.as_ref()) {
                    let src = data[j as usize * w + i as usize];
                    if src != f.at(x + i, y + j) {
                        f.tint(
                            x + i,
                            y + j,
                            pixel,
                            crate::linear::local::rgb(src),
                            1. - blend,
                        )
                    }
                    continue;
                }
                for k in 0..3 {
                    pixel[k] = (q[k] as f32 + (pixel[k] as f32 - q[k] as f32) * blend).round() as u8
                }
            }
        }
    }
}
struct Evidence {
    idx: usize,
    w: usize,
    h: usize,
    pairs: [Vec<(Rgb, Rgb)>; 2],
}
fn dot(a: Rgb, b: Rgb) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn sub(a: Rgb, b: Rgb) -> Rgb {
    std::array::from_fn(|j| a[j] - b[j])
}
fn model(evidence: &[Evidence]) -> Option<(Rgb, f32)> {
    let mut set = vec![];
    for e in evidence.iter().take(6) {
        for pair in &e.pairs {
            for &(bg, obs) in pair.iter().step_by((pair.len() / 3600).max(1)) {
                let d = sub(bg, obs);
                if dot(d, d) > 24. * 24. {
                    set.push((bg, obs))
                }
            }
        }
    }
    if set.len() < 96 {
        return None;
    }
    let mut histogram = vec![0usize; 32 * 32 * 32];
    let mut best = 0.;
    let mut answer = None;
    for level in 10..=40 {
        let alpha = level as f32 / 40.;
        histogram.fill(0);
        let offset =
            |bg: Rgb, obs: Rgb| std::array::from_fn::<_, 3, _>(|i| obs[i] - (1. - alpha) * bg[i]);
        let mut winner = 0;
        for &(bg, obs) in &set {
            let d = offset(bg, obs);
            if d.iter().any(|&v| v < -7. || v > alpha * 255. + 7.) {
                continue;
            }
            let idx = d
                .into_iter()
                .fold(0usize, |n, v| n * 32 + ((v / 10.).round() as usize));
            histogram[idx] += 1;
            if histogram[idx] > histogram[winner] {
                winner = idx
            }
        }
        if histogram[winner] * 40 < set.len() {
            continue;
        }
        let mut mid = std::array::from_fn(|j| ((winner >> (10 - j * 5)) & 31) as f32 * 10.);
        let mut support = 0.;
        let mut mean = [0.; 3];
        let mut scatter = 0.;
        for radius in [23., 15., 11., 10.] {
            let mut total = [0.; 3];
            support = 0.;
            mean = [0.; 3];
            scatter = 0.;
            for &(bg, obs) in &set {
                let d = offset(bg, obs);
                let q = sub(d, mid);
                let strength = (1. - dot(q, q) / (2. * radius * radius)).max(0.);
                support += strength;
                for j in 0..3 {
                    total[j] += strength * d[j];
                    mean[j] += strength * bg[j]
                }
                scatter += dot(bg, bg) * strength;
            }
            if support < 1. {
                break;
            }
            mid = total.map(|x| x / support)
        }
        let mean = mean.map(|v| v / support);
        let spread = scatter / support - dot(mean, mean);
        if spread < 31. * 31. || support < set.len() as f32 * 0.14 || support <= best {
            continue;
        }
        best = support;
        answer = Some((mid.map(|v| (v / alpha).clamp(0., 255.)), alpha))
    }
    answer.filter(|&(_, a)| a <= 0.82)
}
struct Sheet {
    w: usize,
    h: usize,
    values: Vec<f32>,
    weight: Vec<f32>,
    score: f32,
}
fn solve(e: &Evidence, ink: Rgb, peak: f32) -> Sheet {
    let mut values = Vec::new();
    let mut weight = Vec::new();
    let mut score = 0.;
    for (&(b1, i1), &(b2, i2)) in e.pairs[0].iter().zip(&e.pairs[1]) {
        let mut total = 0.;
        let mut n = 0.;
        for (bg, obs) in [(b1, i1), (b2, i2)] {
            let signal = sub(ink, bg);
            let d = sub(obs, bg);
            let energy = dot(signal, signal);
            let a = dot(d, signal) / (energy + 8.);
            let residual = sub(d, signal.map(|v| v * a));
            let strength =
                energy.sqrt() / (energy.sqrt() + 35.) / (1. + dot(residual, residual) / 196.);
            total += strength * (a / peak).clamp(0., 1.);
            n += strength;
        }
        let v = total / (n + 0.001);
        score += n * (0.6 + (v - 0.5).abs());
        values.push(v);
        weight.push(n);
    }
    Sheet {
        w: e.w,
        h: e.h,
        values,
        weight,
        score: score / (e.w * e.h) as f32,
    }
}
// Align the best-conditioned observation to each other occurrence. Reject
// look-alikes with little agreement, rather than transferring their support.
fn combine(a: &Sheet, b: &Sheet) -> Option<Vec<u8>> {
    let (w, h) = (a.w, a.h);
    if w.abs_diff(b.w) > w / 10 || h.abs_diff(b.h) > h / 10 {
        return None;
    }
    let len = (w.min(h) / 9).clamp(2, 10) as isize;
    let at = |i: usize, x: isize, y: isize| {
        let (u, v) = ((i % w) as isize + x, (i / w) as isize + y);
        ((0..b.w as isize).contains(&u) && (0..b.h as isize).contains(&v))
            .then(|| v as usize * b.w + u as usize)
    };
    let mut best = (f32::MAX, 0, 0);
    if std::ptr::eq(a, b) {
        best.0 = 0.
    } else {
        for y in -len..=len {
            for x in -len..=len {
                let mut error = 0.;
                let mut n = 0.;
                for i in (0..w * h).step_by(1 + w * h / 2200) {
                    let q = at(i, x, y).map_or(0., |j| b.values[j]);
                    let cost = (q - a.values[i]).abs().min(0.7);
                    error += cost * a.weight[i];
                    n += a.weight[i];
                }
                let err = error / n.max(1.);
                if err < best.0 {
                    best = (err, x, y)
                }
            }
        }
    }
    if best.0 > 0.245 {
        return None;
    }
    let mut tmp = Vec::with_capacity(w * h);
    for i in 0..w * h {
        let mut gain = a.weight[i] * 0.75;
        let mut val = gain * a.values[i];
        if let Some(j) = at(i, best.1, best.2) {
            val += b.weight[j] * b.values[j];
            gain += b.weight[j]
        }
        tmp.push(val / (gain + 0.001));
    }
    let mut out = vec![0; w * h];
    for i in 0..w * h {
        let x = i % w;
        let y = i / w;
        let mut val = 0.;
        for u in -1isize..=1 {
            for v in -1isize..=1 {
                let j = x.saturating_add_signed(u).min(w - 1)
                    + y.saturating_add_signed(v).min(h - 1) * w;
                val += tmp[j] * (if u == 0 { 2. } else { 1. }) * (if v == 0 { 2. } else { 1. });
            }
        }
        out[i] = (((val / 16. - 0.095) * 1.21).clamp(0., 1.) * 255.).round() as u8;
    }
    Some(out)
}

pub(super) fn recover(
    p: &mut Project,
    parent: &Clip,
    first: usize,
    media: &mut Media,
    mut tick: impl FnMut() -> Result<()>,
) -> Result<()> {
    let mut by_id: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, c) in p.clips.iter().enumerate().skip(first) {
        if c.slot.as_ref().is_some_and(|s| s.role == "mark" && s.rectangular() != Some(true))
            && !c.param.is_empty()
            && c.keys.contains_key("opacity")
            && c.motion.len() <= 1
            && c.start > parent.start
            && c.end() < parent.end()
        {
            by_id.entry(c.param.clone()).or_default().push(i)
        }
    }
    let raw = crate::evidence::Window::new(parent, parent.start, parent.end())?.film;
    for ids in by_id.values().filter(|v| v.len() > 1) {
        let mut evidence = vec![];
        let mut pixels = 0;
        for &idx in ids {
            tick()?;
            // Compare the exposures immediately outside the mark, even in
            // reverse or at 4x. A repeated visit is not a second background.
            let c = &p.clips[idx];
            let (lo, hi) = c.bounds();
            let mut film = c.clone();
            film.start = lo + parent.local(c.start) - c.local(c.start);
            film.offset = lo;
            film.len = hi - lo;
            film.warp = None;
            film.binding = None;
            let c = &film;
            if c.start <= raw.start || c.end() >= raw.end() {
                continue;
            }
            let Some(a) = (c.start..c.end()).find(|&t| c.val("opacity", t) >= 0.965) else {
                continue;
            };
            let Some(b) = (c.start..c.end())
                .rev()
                .find(|&t| c.val("opacity", t) >= 0.965)
            else {
                continue;
            };
            if a + 3 > b || a - c.start > 50 || c.end() - b > 50 {
                continue;
            }
            let (w, h) = crate::media::fit(p, p.asset(&parent.asset)?);
            let r = c.region(a);
            let n = (r[2] * w as f64 * r[3] * h as f64) as usize;
            if n < 240 || n > 240000 || pixels + n > 800000 {
                continue;
            }
            let mut get = |f: i64| -> Result<(usize, usize, Vec<Rgb>)> {
                let im = media.source(p, &raw, f)?;
                let [x, y, w, h] = crate::vision::pixels(&im, r);
                let mut v = Vec::with_capacity((w * h) as usize);
                for j in y..y + h {
                    for i in x..x + w {
                        let px = im[(i, j)];
                        v.push([px[0] as f32, px[1] as f32, px[2] as f32])
                    }
                }
                Ok((w as usize, h as usize, v))
            };
            let (w, h, before) = get(c.start - 1)?;
            if w > 1536 || h > 1536 {
                continue;
            }
            let entry = get(a)?.2;
            let exit = get(b)?.2;
            let after = get(c.end())?.2;
            evidence.push(Evidence {
                idx,
                w,
                h,
                pairs: [
                    before.into_iter().zip(entry).collect(),
                    after.into_iter().zip(exit).collect(),
                ],
            });
            pixels += n;
        }
        let distinct = evidence
            .iter()
            .map(|e| {
                let layer = &p.clips[e.idx];
                parent.source_window(layer.start, layer.end())
            })
            .collect::<std::collections::BTreeSet<_>>();
        if distinct.len() < 2 {
            continue;
        }
        let Some((ink, peak)) = model(&evidence) else {
            continue;
        };
        let sheets = evidence
            .iter()
            .map(|e| solve(e, ink, peak))
            .collect::<Vec<_>>();
        let guide = sheets
            .iter()
            .max_by(|a, b| a.score.total_cmp(&b.score))
            .unwrap();
        let mut results = vec![];
        for (e, m) in evidence.iter().zip(sheets.iter()) {
            let Some(map) = combine(m, guide) else {
                continue;
            };
            let cover = map.iter().filter(|&&v| v >= 128).count() as f64 / map.len() as f64;
            if !(0.04..0.84).contains(&cover) {
                continue;
            }
            results.push((e, map))
        }
        if results.len() < 2 {
            continue;
        }
        for (e, data) in results {
            let c = &mut p.clips[e.idx];
            let [r, g, b] = ink.map(|v| v.round() as u8);
            c.ink_color = format!("#{r:02x}{g:02x}{b:02x}");
            let keys = c.keys.get_mut("opacity").unwrap();
            let gain = keys.clone();
            for q in keys {
                q.1 *= peak as f64
            }
            let s = c.slot.as_mut().unwrap();
            s.stamp = None;
            s.transfer = Some(Arc::new(Transfer::Flat(Ink {
                peak,
                ink,
                w: e.w,
                h: e.h,
                data,
                gain,
            })));
        }
    }
    Ok(())
}
