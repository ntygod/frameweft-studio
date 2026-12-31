//! Continue a boundary across an opaque graphic only when the same edge
//! exits on another side. The surrounding pixels have to support its slope,
//! polarity and colour profile on *both* ends. Confirmed profiles constrain
//! the harmonic fill, so a line or a horizon can split the hole into regions.
use super::{Color, Hole, add, bilinear, norm, scale, sub};

type Point = [f32; 2];
const N: usize = 13;
const R: f32 = (N / 2) as f32;
type Profile = [Color; N];

struct Edge {
    p: Point,
    inward: Point,
    gradient: Color,
}

fn dot([a, b]: Point, [x, y]: Point) -> f32 {
    a * x + b * y
}
fn advance([x, y]: Point, [u, v]: Point, d: f32) -> Point {
    [x + u * d, y + v * d]
}
fn rgb_dot(a: Color, b: Color) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn edges(hole: &Hole, side: usize, start: i32, end: i32, at: i32) -> Vec<Edge> {
    let axis = side / 2;
    let sign = if side % 2 == 0 { 1 } else { -1 };
    let fixed = at - sign * 3;
    let bound = [hole.w as i32, hole.h as i32];
    if fixed < 2 || fixed + 2 >= bound[axis] {
        return vec![];
    }
    let mut inward = [0.; 2];
    inward[axis] = sign as f32;
    let start = (start - 7).max(0);
    let end = (end + 7).min(bound[1 - axis] - 1);
    let strip: Vec<Color> = (start..=end)
        .map(|i| {
            let sample = |j: i32| {
                let (x, y) = if axis == 0 { (j, i) } else { (i, j) };
                hole.data[y as usize * hole.w + x as usize]
            };
            scale(
                add(sample(fixed), add(sample(fixed - 1), sample(fixed + 1))),
                1. / 3.,
            )
        })
        .collect();
    let slopes: Vec<_> = strip.windows(3).map(|w| sub(w[2], w[0])).collect();
    let mut out = vec![];
    for (i, local) in slopes.windows(3).enumerate() {
        let [a, b, c] = std::array::from_fn(|k| norm(local[k]).sqrt());
        if b < 13. || b < a || b <= c {
            continue;
        }
        let peak = (c - a) * 0.5 / (2. * b - a - c).max(0.1);
        let mut p = [fixed as f32; 2];
        p[1 - axis] = (start + i as i32 + 2) as f32 + peak;
        out.push(Edge {
            p,
            inward,
            gradient: local[1],
        });
    }
    if out.len() > 32 {
        out.sort_by(|a, b| norm(b.gradient).total_cmp(&norm(a.gradient)));
        out.truncate(32);
    }
    out
}

fn sample(hole: &Hole, [x, y]: Point) -> Color {
    bilinear((hole.w as u32, hole.h as u32), x, y, |(u, v)| {
        hole.data[v as usize * hole.w + u as usize]
    })
}
fn follows(hole: &Hole, edge: &Edge, dir: Point, normal: Point, sign: f32) -> bool {
    let expected = scale(edge.gradient, sign.signum());
    let mut hits = 0;
    for distance in [4., 9., 14.] {
        let p = advance(edge.p, dir, distance);
        let d = sub(
            sample(hole, advance(p, normal, 1.25)),
            sample(hole, advance(p, normal, -1.25)),
        );
        let k = rgb_dot(expected, d);
        hits += usize::from(k > norm(expected) * 0.23 && k * k > norm(expected) * norm(d) * 0.42);
    }
    hits >= 2
}

// Estimate a cross-section independent of the edge detector. Drift along the
// proposed tangent smears the profile, even if two unrelated points agree.
fn profile(hole: &Hole, edge: &Edge, dir: Point, normal: Point) -> Option<(Profile, f32)> {
    let mut section = [[0.; 3]; N];
    let mut noise = 0.;
    for (i, mean) in section.iter_mut().enumerate() {
        let p = advance(edge.p, normal, i as f32 - R);
        let mut energy = 0.;
        let mut count = 0usize;
        let mut samples = [[0.; 3]; 5];
        for d in [2., 5., 8., 11., 14.] {
            let [x, y] = advance(p, dir, d);
            if x < 0. || y < 0. || x >= (hole.w - 1) as f32 || y >= (hole.h - 1) as f32 {
                continue;
            }
            let k = y as usize * hole.w + x as usize;
            if hole.weight[k]
                + hole.weight[k + 1]
                + hole.weight[k + hole.w]
                + hole.weight[k + hole.w + 1]
                > 0.
            {
                continue;
            }
            let color = sample(hole, [x, y]);
            samples[count] = color;
            *mean = add(*mean, color);
            energy += norm(color);
            count += 1;
        }
        if count < 3 {
            return None;
        }
        if count >= 4 {
            let avg = scale(*mean, 1. / count as f32);
            let worst = samples[..count]
                .iter()
                .copied()
                .max_by(|a, b| norm(sub(*a, avg)).total_cmp(&norm(sub(*b, avg))))
                .unwrap();
            *mean = sub(*mean, worst);
            energy -= norm(worst);
            count -= 1;
        }
        *mean = scale(*mean, 1. / count as f32);
        noise += (energy / count as f32 - norm(*mean)).max(0.);
    }
    Some((section, noise))
}

struct Bridge {
    from: usize,
    to: usize,
    dir: Point,
    normal: Point,
    length: f32,
    ends: [Profile; 2],
    score: f32,
}
fn connect(hole: &Hole, edges: &[Edge], from: usize, to: usize) -> Option<Bridge> {
    let (a, b) = (&edges[from], &edges[to]);
    if a.inward == b.inward {
        return None;
    }
    let delta = [b.p[0] - a.p[0], b.p[1] - a.p[1]];
    let length = dot(delta, delta).sqrt();
    if length < 15. {
        return None;
    }
    let dir = delta.map(|v| v / length);
    if dot(a.inward, dir) < 0.31 || dot(b.inward, dir) > -0.31 {
        return None;
    }
    let normal = [-dir[1], dir[0]];
    let sign = |e: &Edge| {
        if e.inward[0] != 0. {
            normal[1]
        } else {
            normal[0]
        }
    };
    let (ea, eb) = (norm(a.gradient), norm(b.gradient));
    if rgb_dot(a.gradient, b.gradient) * (sign(a) * sign(b)).signum() < 0.32 * (ea * eb).sqrt()
        || ea.max(eb) > ea.min(eb) * 8.
    {
        return None;
    }
    if !follows(hole, a, dir.map(|x| -x), normal, sign(a))
        || !follows(hole, b, dir, normal, sign(b))
    {
        return None;
    }
    let (left, nl) = profile(hole, a, dir.map(|x| -x), normal)?;
    let (right, nr) = profile(hole, b, dir, normal)?;
    let mut power = 0.;
    let mut difference = 0.;
    let mut peak = 0f32;
    for i in 1..N - 1 {
        let l = sub(left[i + 1], left[i - 1]);
        let r = sub(right[i + 1], right[i - 1]);
        let response = 0.6 * rgb_dot(l, r) + 0.4 * (norm(l) * norm(r)).sqrt();
        power += response.max(0.);
        if i.abs_diff(N / 2) <= 1 {
            peak = peak.max(response)
        }
        difference += norm(sub(l, r)) * 0.35 + (norm(l).sqrt() - norm(r).sqrt()).powi(2) * 0.65;
    }
    if peak < 132. || peak < (ea * eb).sqrt() * 0.24 {
        return None;
    }
    let cost = nl + nr + difference * 0.6;
    if cost > power * 0.77 + 205. {
        return None;
    }
    let score = power / (cost + 260. + 0.15 * power);
    Some(Bridge {
        from,
        to,
        dir,
        normal,
        length,
        ends: [left, right],
        score,
    })
}

pub(super) fn bridge(hole: &Hole, pixels: &mut [Color], known: &mut [bool]) -> Vec<Trail> {
    let mut x0 = hole.w;
    let mut y0 = hole.h;
    let (mut x1, mut y1) = (0, 0);
    for &i in &hole.pixels {
        let (x, y) = (i % hole.w, i / hole.w);
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    if x1 < x0 + 7 || y1 < y0 + 7 {
        return Vec::new();
    }
    let (l, r, t, b) = (x0 as i32, x1 as i32, y0 as i32, y1 as i32);
    let mut rim = edges(hole, 0, t, b, l);
    rim.extend(edges(hole, 1, t, b, r));
    rim.extend(edges(hole, 2, l, r, t));
    rim.extend(edges(hole, 3, l, r, b));
    // Repeated marks have many plausible exits. Estimate motion normal
    // to the side independently, before committing to a straight line.
    let related = |a: &Edge, b: &Edge| {
        let j = usize::from(a.inward[0] != 0.);
        a.inward == b.inward
            && (7.0..=26.).contains(&(a.p[j] - b.p[j]).abs())
            && rgb_dot(a.gradient, b.gradient) > 0.7 * (norm(a.gradient) * norm(b.gradient)).sqrt()
    };
    let trails: Vec<_> = rim
        .iter()
        .map(|a| {
            if rim.iter().any(|b| related(a, b)) {
                Trail::fit(hole, a)
            } else {
                None
            }
        })
        .collect();
    let repeating: Vec<_> = trails
        .iter()
        .enumerate()
        .map(|(i, trail)| {
            trail.as_ref().is_some_and(|a| {
                trails.iter().enumerate().any(|(j, b)| {
                    b.as_ref().is_some_and(|b| {
                        (a.slope - b.slope).abs() < 0.14 && related(&rim[i], &rim[j])
                    })
                })
            })
        })
        .collect();
    let mut lines = vec![];
    for i in 0..rim.len() {
        for j in i + 1..rim.len() {
            if let Some(line) = connect(hole, &rim, i, j) {
                lines.push(line)
            }
        }
    }
    // Match each crossing once. Fill a narrow band in its own coordinates;
    // fall back to short, tapered extensions for unpaired parallel lines.
    lines.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut priority = vec![0u8; if lines.is_empty() { 0 } else { pixels.len() }];
    let mut used = vec![false; rim.len()];
    for line in lines {
        if used[line.from] || used[line.to] {
            continue;
        }
        let deviates = |index: usize| {
            repeating[index]
                && trails[index].as_ref().is_some_and(|fit| {
                    let slope = -fit.sign * fit.slope;
                    let deviation = line.dir[1 - fit.axis] - slope * line.dir[fit.axis];
                    deviation.abs() * line.length > 1.0 + 0.002 * line.length
                })
        };
        if deviates(line.from) || deviates(line.to) {
            continue;
        }
        used[line.from] = true;
        used[line.to] = true;
        let p = rim[line.from].p;
        let major = usize::from(line.dir[1].abs() > line.dir[0].abs());
        let minor = 1 - major;
        let q = rim[line.to].p;
        let lo = [l, t];
        let hi = [r, b];
        let start = lo[major].max(p[major].min(q[major]) as i32 - 7);
        let end = hi[major].min(p[major].max(q[major]) as i32 + 7);
        for i in start..=end {
            let center = p[minor] + (i as f32 - p[major]) * line.dir[minor] / line.dir[major];
            let bound = (R / line.dir[major].abs()).ceil() as i32;
            for j in (center as i32 - bound).max(lo[minor])..=(center as i32 + bound).min(hi[minor])
            {
                let (x, y) = if major == 0 { (i, j) } else { (j, i) };
                let k = y as usize * hole.w + x as usize;
                if hole.weight[k] == 0. {
                    continue;
                }
                let v = [x as f32 - p[0], y as f32 - p[1]];
                let d = dot(v, line.normal) + R;
                let s = dot(v, line.dir) / line.length;
                if !(0. ..2. * R).contains(&d) || !(0. ..=1.).contains(&s) {
                    continue;
                }
                let read = |profile: &Profile| {
                    let i = d as usize;
                    add(
                        profile[i],
                        scale(sub(profile[i + 1], profile[i]), d.fract()),
                    )
                };
                let (a, b) = (read(&line.ends[0]), read(&line.ends[1]));
                // At a crossing, the flanks of one stripe must not erase
                // the centre of the other. Prefer local contrast over order.
                let detail =
                    |p: &Profile, q: Color| norm(sub(q, scale(add(p[0], p[N - 1]), 0.5))).sqrt();
                let signal = detail(&line.ends[0], a) + detail(&line.ends[1], b);
                let rank = (8. + 168. * signal / (signal + 56.) + 12. * (R - (d - R).abs())) as u8;
                if priority[k] >= rank {
                    continue;
                }
                priority[k] = rank;
                pixels[k] = add(a, scale(sub(b, a), s));
                known[k] = true;
            }
        }
    }
    trails
        .into_iter()
        .zip(repeating)
        .zip(used)
        .filter_map(|((t, repeat), used)| if repeat && !used { t } else { None })
        .collect()
}
// When there is no reliable exit, follow only the short length of an edge
// that can be measured on the exposed side. Fade it into the smooth solve.
pub(super) struct Trail {
    origin: Point,
    axis: usize,
    sign: f32,
    slope: f32,
    values: Profile,
}
impl Trail {
    fn fit(hole: &Hole, edge: &Edge) -> Option<Self> {
        let axis = usize::from(edge.inward[1] != 0.);
        let sign = edge.inward[axis];
        let read = |d: i32, shift: i32| -> Option<Profile> {
            let fixed = edge.p[axis] as i32 - d * sign as i32;
            let start = edge.p[1 - axis].round() as i32 + shift - R as i32;
            let dims = [hole.w as i32, hole.h as i32];
            if fixed < 0 || fixed >= dims[axis] || start < 0 || start + N as i32 > dims[1 - axis] {
                return None;
            }
            Some(std::array::from_fn(|j| {
                let pos = start as usize + j;
                let at = if axis == 0 {
                    pos * hole.w + fixed as usize
                } else {
                    fixed as usize * hole.w + pos
                };
                hole.data[at]
            }))
        };
        let src = read(0, 0)?;
        let signal = src.windows(3).map(|p| norm(sub(p[0], p[2]))).sum::<f32>();
        if signal < 420. {
            return None;
        }
        let error = |d: i32, shift: i32| -> f32 {
            let Some(row) = read(d, shift) else {
                return f32::INFINITY;
            };
            src.iter().zip(row).map(|(a, b)| norm(sub(*a, b))).sum()
        };
        // Track the cross-section outwards. Estimate the shift to a fraction
        // of a pixel with a quadratic fit to the three neighbouring costs.
        let mut slope = 0f32;
        for d in [4, 9, 14] {
            let guess = (slope * d as f32).round() as i32;
            let radius = if d == 4 { 6 } else { 3 };
            let (cost, shift) = (guess - radius..=guess + radius)
                .map(|s| (error(d, s), s))
                .min_by(|a, b| a.0.total_cmp(&b.0))?;
            if cost > signal * 0.54 {
                return None;
            }
            let (l, r) = (error(d, shift - 1), error(d, shift + 1));
            let fine = if (l + r).is_finite() {
                ((l - r) * 0.5 / (l + r - 2. * cost).max(0.1)).clamp(-0.5, 0.5)
            } else {
                0.
            };
            let rate = (shift as f32 + fine) / d as f32;
            if d > 4 && (slope - rate).abs() > 0.18 {
                return None;
            }
            slope = rate;
        }
        // The edge must reach the last unmasked row as well.
        if error(-2, (-slope * 2.).round() as i32) > signal * 0.7 {
            return None;
        }
        let mut origin = edge.p;
        origin[1 - axis] = origin[1 - axis].round();
        Some(Self {
            origin,
            axis,
            sign,
            slope,
            values: src,
        })
    }
}

pub(super) fn taper(hole: &Hole, pixels: &mut [Color], known: &[bool], trails: Vec<Trail>) {
    for trail in trails {
        let Trail {
            origin,
            axis,
            sign,
            slope,
            values,
        } = trail;
        let dims = [hole.w as i32, hole.h as i32];
        let depth = 21. / (1. + slope * slope).sqrt();
        for d in 3..=depth as i32 {
            let fixed = origin[axis] as i32 + d * (sign as i32);
            if fixed < 0 || fixed >= dims[axis] {
                break;
            }
            let center = origin[1 - axis] - d as f32 * slope;
            let a = ((depth - d as f32) / (depth - 6.)).min(1.);
            let alpha = a * a * (3. - 2. * a);
            for j in ((center - R).ceil() as i32).max(0)
                ..=((center + R).floor() as i32).min(dims[1 - axis] - 1)
            {
                let k = if axis == 0 {
                    j as usize * hole.w + fixed as usize
                } else {
                    fixed as usize * hole.w + j as usize
                };
                if known[k] {
                    continue;
                }
                let z = j as f32 - center + R;
                let i = (z as usize).min(N - 2);
                let val = add(
                    values[i],
                    scale(sub(values[i + 1], values[i]), z - i as f32),
                );
                let w = alpha * ((R - (z - R).abs()) / 3.).clamp(0., 1.);
                pixels[k] = add(pixels[k], scale(sub(val, pixels[k]), w))
            }
        }
    }
}
