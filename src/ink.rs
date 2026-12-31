//! Sparse stroke runs and independent baseline hypotheses. Work in the
//! decode grid, returning a rectified, contrast-normalised mask per line.
//! No operating-system OCR or recognition network on this path.

#[path = "ink/faded.rs"]
pub(crate) mod faded;
#[path = "ink/oblique.rs"]
pub(crate) mod oblique;

#[derive(Clone, Copy, Default, Debug)]
struct Particle {
    l: i32,
    t: i32,
    r: i32,
    b: i32,
    area: i32,
    peak: u8,
    edge: i32,
    runs: i32,
}
impl Particle {
    fn h(self) -> i32 {
        self.b - self.t
    }
    fn w(self) -> i32 {
        self.r - self.l
    }
    fn x(self) -> f32 {
        (self.l + self.r) as f32 * 0.5
    }
    fn y(self) -> f32 {
        (self.t + self.b) as f32 * 0.5
    }
    fn combine(&mut self, s: Self) {
        self.l = self.l.min(s.l);
        self.r = self.r.max(s.r);
        self.t = self.t.min(s.t);
        self.b = self.b.max(s.b);
        self.area += s.area;
        self.runs += s.runs;
        self.edge += s.edge;
        self.peak = self.peak.max(s.peak);
    }
}
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Band {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub slope: f32,
    pub tone: f32,
    pub light: bool,
    pub strength: f32,
    pub mask: Vec<u8>,
}
pub const HEIGHT: usize = 16;
impl Band {
    pub fn corners(&self, w: f32, h: f32, pad: f32) -> [[f32; 2]; 4] {
        let cos = 1. / (1. + self.slope * self.slope).sqrt();
        let sin = self.slope * cos;
        [[-1., -1.], [1., -1.], [1., 1.], [-1., 1.]].map(|[u, v]| {
            let dx = u * (self.w * 0.5 + pad);
            let dy = v * (self.h * 0.5 + pad);
            [
                ((self.x + cos * dx - sin * dy) / w).clamp(0., 1.),
                ((self.y + sin * dx + cos * dy) / h).clamp(0., 1.),
            ]
        })
    }
    pub fn overlap(&self, b: &Self) -> f32 {
        let x = 0.5 * (self.w + b.w) - (self.x - b.x).abs();
        let y = 0.5 * (self.h + b.h) - (self.y - b.y).abs();
        let a = x.clamp(0., self.w.min(b.w)) * y.clamp(0., self.h.min(b.h));
        a / (self.w * self.h + b.w * b.h - a).max(1.)
    }
}
struct Run {
    l: usize,
    r: usize,
    id: usize,
}
fn root(parent: &mut [usize], mut i: usize) -> usize {
    while i != parent[i] {
        parent[i] = parent[parent[i]];
        i = parent[i]
    }
    i
}
fn components(a: &[u8], w: usize, h: usize, level: u8, max_height: usize) -> Vec<Particle> {
    let mut parent: Vec<usize> = vec![];
    let mut cc: Vec<Particle> = vec![];
    let mut prev = Vec::<Run>::new();
    let mut next = Vec::new();
    for y in 0..h {
        let row = &a[y * w..(y + 1) * w];
        let mut x = 0;
        let mut hit = 0;
        while x < w {
            while x < w && row[x] < level {
                x += 1;
            }
            if x == w {
                break;
            }
            let l = x;
            let mut peak = level;
            while x < w && row[x] >= level {
                peak = peak.max(row[x]);
                x += 1;
            }
            while hit < prev.len() && prev[hit].r < l {
                hit += 1;
            }
            let mut id: Option<usize> = None;
            for s in &prev[hit..] {
                if s.l > x {
                    break;
                }
                let i = root(&mut parent, s.id);
                if let Some(u) = id {
                    if i != u {
                        parent[i] = u;
                        let tail = cc[i];
                        cc[u].combine(tail);
                    }
                } else {
                    id = Some(i)
                }
            }
            // The horizontal ray runs between opposing stroke edges. Looking a
            // few samples outside both boundaries discounts shallow texture.
            let flank = row[l.saturating_sub(3)..l]
                .iter()
                .min()
                .copied()
                .unwrap_or(level)
                .max(
                    row[x..(x + 3).min(w)]
                        .iter()
                        .min()
                        .copied()
                        .unwrap_or(level),
                );
            let item = Particle {
                l: l as i32,
                t: y as i32,
                r: x as i32,
                b: y as i32 + 1,
                area: (x - l) as i32,
                peak,
                edge: i32::from(peak.saturating_sub(flank)),
                runs: 1,
            };
            let id = if let Some(u) = id {
                cc[u].combine(item);
                u
            } else {
                let u = cc.len();
                parent.push(u);
                cc.push(item);
                u
            };
            next.push(Run { l, r: x, id });
        }
        std::mem::swap(&mut next, &mut prev);
        next.clear()
    }
    let mut glyphs = vec![];
    for (i, c) in cc.into_iter().enumerate() {
        if parent[i] != i
            || c.area < 4
            || c.h() < 2
            || c.h() > max_height as i32
            || c.w() > 3 * c.h() + 2
            || c.w() < 1
            || c.l < 1
            || c.t < 1
            || c.r == w as i32
            || c.b == h as i32
        {
            continue;
        }
        if c.area * 13 < c.w() * c.h() || c.edge < c.runs * 16 {
            continue;
        }
        glyphs.push(c)
    }
    glyphs.sort_unstable_by_key(|a| a.l);
    glyphs
}
/// Fit the top and bottom from tall components only, accepting shorter
/// punctuation after the robust baseline has been established.
fn group(
    a: &[u8],
    w: usize,
    h: usize,
    cc: &[Particle],
    light: bool,
    level: u8,
    out: &mut Vec<Band>,
) {
    let mut taken = vec![false; cc.len()];
    let mut order: Vec<usize> = (0..cc.len())
        .filter(|&i| {
            let g = cc[i];
            g.h() >= 7 && g.h() <= g.w() * 8 + 3 && g.edge >= g.runs * 22
        })
        .collect();
    order.sort_unstable_by_key(|&i| std::cmp::Reverse(cc[i].h()));
    let mut members = Vec::new();
    for n in order {
        if taken[n] {
            continue;
        }
        let seed = cc[n];
        let height = seed.h() as f32;
        let left = cc.partition_point(|a| a.l < seed.l - 25 * seed.h());
        let right = cc.partition_point(|a| a.l < seed.r + 24 * seed.h());
        let mut slopes: Vec<f32> = vec![0.0];
        for g in &cc[left..right] {
            let dx = g.x() - seed.x();
            if dx.abs() < height * 0.91
                || dx.abs() > 4.7 * height
                || (g.h() as f32) < height * 0.77
                || g.peak.abs_diff(seed.peak) > 28
            {
                continue;
            }
            let s = (g.y() - seed.y()) / dx;
            if (0.035..0.58).contains(&s.abs()) && slopes.iter().all(|&q| (q - s).abs() > 0.03) {
                slopes.push(s);
                if slopes.len() > 8 {
                    break;
                }
            }
        }
        let mut best = (0., 0., 0usize, 0usize);
        for s in slopes {
            let mut lo = seed.l;
            let mut hi = seed.r;
            let mut score = 0.;
            let mut strong = 0;
            let mut before = n;
            let mut after = n;
            for i in (left..n).rev().chain(n..right) {
                let g = cc[i];
                if g.l - hi > seed.h() * 2 {
                    break;
                }
                if lo - g.r > seed.h() * 2
                    || g.peak.abs_diff(seed.peak) > 39
                    || g.h() as f32 > 1.34 * height
                    || (g.h() as f32) < height * 0.30
                {
                    continue;
                }
                let dev = (g.y() - seed.y() - (g.x() - seed.x()) * s).abs() / height;
                if dev > 0.34 {
                    continue;
                }
                let ratio = g.h() as f32 / height;
                if ratio > 0.63 {
                    strong += 1;
                }
                score += ratio.min(1.) * (1.05 - 1.95 * dev);
                lo = lo.min(g.l);
                hi = hi.max(g.r);
                before = before.min(i);
                after = after.max(i);
            }
            if score > best.0 && strong >= 2 && (hi - lo) as f32 > 1.05 * height {
                best = (score, s, before, after);
            }
        }
        if best.0 < 1.62 {
            continue;
        }
        let (_, s, first, last) = best;
        let mut slope = s;
        let mut base = seed.y();
        for _ in 0..2 {
            members.clear();
            let mut xx = 0.;
            let mut xy = 0.;
            let mut sx = 0.;
            let mut sy = 0.;
            let mut mass = 0.;
            for i in first..=last {
                let c = cc[i];
                if c.peak.abs_diff(seed.peak) > 44 || c.h() as f32 > 1.42 * height {
                    continue;
                }
                let x = c.x() - seed.x();
                let dy = (c.y() - base - slope * x).abs() / height;
                if dy > 0.5 || dy * 1.15 + 0.5 * c.h() as f32 / height > 0.82 {
                    continue;
                }
                members.push(i);
                if c.h() as f32 >= 0.69 * height {
                    let q = (1. - dy).powi(2) * (c.h() as f32 / height).min(1.);
                    xx += q * x * x;
                    xy += q * x * c.y();
                    sx += q * x;
                    sy += q * c.y();
                    mass += q;
                }
            }
            let denom = xx * mass - sx * sx;
            if denom > 1. {
                slope = ((xy * mass - sx * sy) / denom).clamp(s - 0.055, s + 0.055);
                if slope.abs() < 0.021 {
                    slope = 0.;
                }
                base = (sy - sx * slope) / mass;
            }
        }
        if members.len() < 2 {
            continue;
        }
        let mut sx = 0.;
        let mut count = 0;
        let mut quality = 0.;
        let mut contrast = 0.;
        let mut plate = 0;
        let mut lo = seed.l;
        let mut hi = seed.r;
        for &i in &members {
            let c = cc[i];
            lo = lo.min(c.l);
            hi = hi.max(c.r);
            if c.h() as f32 > 0.6 * height {
                let dev = (c.y() - base - slope * (c.x() - seed.x())).abs() / height;
                count += 1;
                sx += c.peak as f32;
                let edge = c.edge as f32 / c.runs as f32;
                contrast += edge;
                quality += 1. - (dev * 2.8 + (1. - c.h() as f32 / height).abs() * 0.57).min(1.);
                if c.w() > 3 && c.area * 10 > c.w() * c.h() * 9 {
                    plate += 1
                }
            }
        }
        if count < 2 || plate == count {
            continue;
        }
        let tone = sx / count as f32;
        quality /= count as f32;
        contrast /= count as f32;
        if quality < 0.52 || contrast < 26. || count == 2 && (quality < 0.76 || contrast < 44.) {
            continue;
        }
        let extra = (height * 0.51) as i32;
        let mut top = 0f32;
        let mut bot = 0f32;
        for i in left..right {
            let c = cc[i];
            if c.l > hi + extra {
                break;
            }
            if c.r < lo - extra
                || c.h() as f32 > height * 1.42
                || (c.peak as f32 - tone).abs() > 43.
            {
                continue;
            }
            let mid = base + slope * (c.x() - seed.x());
            if (mid - c.t as f32).max(c.b as f32 - mid) > height * 0.84 {
                continue;
            }
            if (c.r < lo || c.l > hi) && c.h() as f32 > 0.7 * height {
                continue;
            }
            lo = lo.min(c.l);
            hi = hi.max(c.r);
            top = top.min(c.t as f32 - mid);
            bot = bot.max(c.b as f32 - mid);
        }
        // An isolated highlight or a thin rule can extend both the
        // bounding box and the tracking template. Tighten only an upright
        // line with repeated, high-contrast cap and baseline measurements.
        // Mixed case, diacritics and short labels keep their full extent.
        if slope == 0. && count >= 5 {
            let tol = (height * 0.065).round().max(1.) as i32;
            let mut caps: Vec<_> = members
                .iter()
                .map(|&i| cc[i])
                .filter(|c| c.edge > c.runs * 54 && c.h() as f32 > height * 0.55)
                .collect();
            if caps.len() >= 5 {
                let k = caps.len() / 2;
                let t = caps.select_nth_unstable_by_key(k, |c| c.t).1.t;
                let b = caps.select_nth_unstable_by_key(k, |c| c.b).1.b;
                let aligned = |c: &Particle| (c.t - t).abs() <= tol && (c.b - b).abs() <= tol;
                let common = caps.iter().filter(|c| aligned(c)).count();
                if common >= 5 && common * 5 >= 4 * caps.len() && common * 3 >= 2 * count {
                    let first = caps
                        .iter()
                        .filter(|c| aligned(c))
                        .map(|c| c.l)
                        .min()
                        .unwrap();
                    let last = caps
                        .iter()
                        .filter(|c| aligned(c))
                        .map(|c| c.r)
                        .max()
                        .unwrap();
                    if (last - first) * 3 >= (hi - lo) * 2 && last - first > (b - t) * 3 {
                        // Do not drop a legitimate short suffix or tall
                        // accent when the outlier is still a sharp glyph.
                        let max_gap = (b - t) / 2;
                        let (outer_l, outer_h) = (lo.max(first - max_gap), hi.min(last + max_gap));
                        let top_limit = base + top;
                        let bottom_limit = base + bot;
                        let adjacent = cc[left..right].iter().filter(|c| {
                            c.r >= outer_l
                                && c.l <= outer_h
                                && c.t as f32 >= top_limit
                                && c.b as f32 <= bottom_limit
                                && ((c.b.min(b) - c.t.max(t)) * 3 >= c.h() * 2 || c.h() * 3 < b - t)
                                && c.edge > c.runs * 56
                                && (c.peak as f32 - tone).abs() < 32.
                                && c.h() <= (b - t) * 3 / 2
                        });
                        lo = first;
                        hi = last;
                        top = t as f32 - base;
                        bot = b as f32 - base;
                        for c in adjacent {
                            lo = lo.min(c.l);
                            hi = hi.max(c.r);
                            top = top.min(c.t as f32 - base);
                            bot = bot.max(c.b as f32 - base);
                        }
                    }
                }
            }
        }
        let mid_x = (lo + hi) as f32 * 0.5;
        let mid_y = base + slope * (mid_x - seed.x()) + 0.5 * (top + bot);
        let width = (hi - lo) as f32;
        let mut band = Band {
            x: mid_x,
            y: mid_y,
            w: width * (1. + slope * slope).sqrt(),
            h: (bot - top).max(height * 0.9),
            slope,
            tone: if light { tone } else { 255. - tone },
            light,
            strength: quality * contrast.min(160.).sqrt() * (count as f32).min(14.).sqrt(),
            mask: vec![],
        };
        if band.w < band.h * 1.04 || band.w > band.h * 49. {
            continue;
        }
        if out
            .iter()
            .any(|b| b.overlap(&band) > 0.52 && b.strength > band.strength * 1.20)
        {
            continue;
        }
        band.mask = profile(a, w, h, &band, level);
        let fill =
            band.mask.iter().map(|&x| x as f32).sum::<f32>() / (255. * band.mask.len() as f32);
        if !(0.07..0.83).contains(&fill) {
            continue;
        }
        for &i in &members {
            taken[i] = true
        }
        out.push(band);
    }
}
fn profile(a: &[u8], w: usize, h: usize, b: &Band, level: u8) -> Vec<u8> {
    let n = ((b.w / b.h * HEIGHT as f32).round() as usize).clamp(16, 512);
    let mut mask = vec![0; n * HEIGHT];
    let scale = (1. + b.slope * b.slope).sqrt();
    let mut px = 0;
    for j in 0..HEIGHT {
        let dy = ((j as f32 + 0.5) / HEIGHT as f32 - 0.5) * b.h;
        for i in 0..n {
            let dx = ((i as f32 + 0.5) / n as f32 - 0.5) * b.w;
            let mut val = 0;
            for u in [-0.23, 0.23] {
                for v in [-0.23, 0.23] {
                    let (xx, yy) = (dx + u * b.w / n as f32, dy + v * b.h / HEIGHT as f32);
                    let x = ((b.x + (xx - b.slope * yy) / scale) as i32).clamp(0, w as i32 - 1);
                    let y = ((b.y + (yy + b.slope * xx) / scale) as i32).clamp(0, h as i32 - 1);
                    val += i32::from(a[y as usize * w + x as usize] >= level);
                }
            }
            mask[px] = (val * 255 / 4) as u8;
            px += 1
        }
    }
    mask
}
pub fn detect(data: &[u8], w: usize, h: usize) -> Vec<Band> {
    let mut gray = data.to_vec();
    let mut lines = vec![];
    for light in [true, false] {
        for level in [198, 151] {
            let cc = components(&gray, w, h, level, h / 3);
            group(&gray, w, h, &cc, light, level, &mut lines);
        }
        if light {
            for x in &mut gray {
                *x = 255 - *x
            }
        }
    }
    lines.sort_by(|a, b| b.strength.total_cmp(&a.strength));
    let mut out = Vec::new();
    for band in lines {
        if out.iter().any(|b: &Band| band.overlap(b) > 0.44) {
            continue;
        }
        out.push(band);
        if out.len() >= 48 {
            break;
        }
    }
    out
}
