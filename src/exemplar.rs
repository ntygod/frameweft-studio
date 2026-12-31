//! Exemplar synthesis in one stationary chart, only where no reliable
//! observation exists. The same patch decisions are reused by every frame.
//! A pull/push hierarchy supplies the low frequencies. Fine texture comes
//! exclusively from complete neighbourhoods of observed colours.
use image::RgbaImage;
type C = [f32; 3];
fn mix(a: C, b: C, k: f32) -> C {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * k)
}
fn sample(p: &[C], w: usize, h: usize, x: f32, y: f32) -> C {
    let x = x.clamp(0., (w - 1) as f32);
    let y = y.clamp(0., (h - 1) as f32);
    let row = |v: usize| {
        mix(
            p[v * w + x as usize],
            p[v * w + (x as usize + 1).min(w - 1)],
            x.fract(),
        )
    };
    mix(row(y as usize), row((y as usize + 1).min(h - 1)), y.fract())
}
fn repair(w: usize, h: usize, raw: &mut [C], good: &[bool], level: usize) {
    let holes = (0..raw.len()).filter(|&i| !good[i]).collect::<Vec<_>>();
    if holes.is_empty() {
        return;
    }
    if w.min(h) > 12 || w.max(h) > 32 {
        let (a, b) = (w.div_ceil(2), h.div_ceil(2));
        let mut small = vec![[0.; 3]; a * b];
        let mut ok = vec![false; a * b];
        for j in 0..b {
            for i in 0..a {
                let k = i + j * a;
                let mut n = 0;
                for y in j * 2..(j * 2 + 2).min(h) {
                    for x in i * 2..(i * 2 + 2).min(w) {
                        let t = x + y * w;
                        if good[t] {
                            n += 1;
                            small[k] = mix(small[k], raw[t], 1. / n as f32);
                            ok[k] = true
                        }
                    }
                }
            }
        }
        repair(a, b, &mut small, &ok, level + 1);
        for &i in &holes {
            raw[i] = sample(
                &small,
                a,
                b,
                (i % w) as f32 * 0.5 - 0.25,
                (i / w) as f32 * 0.5 - 0.25,
            )
        }
    } else {
        let mut n = 0;
        let mut base = [0.; 3];
        for (i, &c) in raw.iter().enumerate() {
            if good[i] {
                n += 1;
                base = mix(base, c, 1. / n as f32);
            }
        }
        for &i in &holes {
            raw[i] = base
        }
    }
    // Directional smooth start with fixed Dirichlet boundary.
    for _ in 0..if level >= 3 { 14 } else { 2 } {
        for &i in &holes {
            let q = |d: usize| mix(raw[i - d], raw[i + d], 0.5);
            if i < w || i + w >= raw.len() || i % w == 0 || i % w == w - 1 {
                continue;
            }
            raw[i] = mix(raw[i], mix(q(1), q(w), 0.5), 1.18);
        }
    }
    if w.min(h) < 10 || holes.len() > 480000 {
        return;
    }
    let mut valid = vec![false; w * h];
    let mut pool = Vec::new();
    for j in 2..h - 2 {
        for i in 2..w - 2 {
            let p = i + j * w;
            if good[p]
                && (p - 2 * w..=p + 2 * w)
                    .step_by(w)
                    .all(|i| good[i - 2..=i + 2].iter().all(|a| *a))
            {
                valid[p] = true;
                pool.push(p);
            }
        }
    }
    if pool.len() < 8 {
        return;
    }
    let guide = raw.to_vec();
    let lum = |a: C| a[0] * 0.28 + a[1] * 0.56 + a[2] * 0.16;
    let offsets = [-2, -1, 0, 1, 2].map(|i: i32| i * w as i32);
    let mut rng = 1385247u32;
    let mut next = || {
        rng ^= rng << 13;
        rng ^= rng >> 17;
        rng ^= rng << 5;
        rng as usize
    };
    let mut map = vec![0i32; raw.len()];
    let mut err = vec![f32::MAX; raw.len()];
    let mut tmp = raw.to_vec();
    for pass in 0..if holes.len() > 90000 { 3 } else { 5 } {
        let dir = if pass % 2 == 0 { 1 } else { -1 };
        let gray: Vec<f32> = raw.iter().copied().map(lum).collect();
        for z in 0..holes.len() {
            let i = holes[if dir == 1 { z } else { holes.len() - 1 - z }];
            let x = i % w;
            let y = i / w;
            if x < 2 || x + 2 >= w || y < 2 || y + 2 >= h {
                continue;
            }
            let mut best = f32::MAX;
            let mut chosen = 0;
            let mut attempt = |o: i32| {
                let j = (i as i32 + o) as usize;
                if j >= valid.len() || !valid[j] {
                    return;
                }
                let a = guide[i];
                let b = raw[j];
                let shift = (lum(a) - gray[j]).clamp(-24., 24.);
                let mut cost = 0.42 * shift * shift;
                for k in 0..3 {
                    cost += 1.2 * (a[k] - b[k] - shift).powi(2)
                }
                for off in offsets {
                    let r = (i as i32 + off - 2) as usize;
                    let s = (j as i32 + off - 2) as usize;
                    for k in 0..5 {
                        let dl = gray[r + k] - gray[s + k] - shift;
                        cost += dl * dl * if good[r + k] { 3. } else { 0.55 };
                    }
                    if cost >= best {
                        return;
                    }
                }
                best = cost;
                chosen = o;
            };
            if pass > 0 {
                attempt(map[i]);
            }
            for d in [1, w as i32] {
                attempt(map[(i as i32 - d * dir) as usize]);
            }
            for _ in 0..if pass == 0 { 8 } else { 3 } {
                attempt(pool[next() % pool.len()] as i32 - i as i32);
            }
            drop(attempt);
            map[i] = chosen;
            err[i] = best;
        }
        for &i in &holes {
            if i < 2 * w || i + 2 * w >= raw.len() || i % w < 2 || i % w + 2 >= w {
                continue;
            }
            let mut q = [0.; 3];
            let mut n = 0.;
            for off in offsets {
                let a = (i as i32 + off - 2) as usize;
                for j in a..a + 5 {
                    let o = map[j];
                    if o == 0 {
                        continue;
                    }
                    let v = (i as i32 + o) as usize;
                    let f = 1. / (500. + err[j]);
                    let delta = (lum(guide[j]) - gray[(j as i32 + o) as usize]).clamp(-24., 24.);
                    n += f;
                    q = mix(q, raw[v].map(|t| t + delta), f / n);
                }
            }
            if n > 0. {
                tmp[i] = mix(guide[i], q, if level == 0 { 0.92 } else { 0.8 })
            }
        }
        for &i in &holes {
            raw[i] = tmp[i];
        }
    }
}
pub(crate) fn extend(w: usize, h: usize, raw: &mut [C], known: &[bool]) {
    repair(w, h, raw, known, 0);
}

pub fn fill(im: &mut RgbaImage) {
    let known: Vec<_> = im.pixels().map(|p| p[3] > 0).collect();
    if known.iter().all(|v| *v) {
        return;
    }
    let mut raw: Vec<C> = im
        .pixels()
        .map(|p| std::array::from_fn(|i| p[i] as f32))
        .collect();
    extend(im.width() as usize, im.height() as usize, &mut raw, &known);
    for ((p, q), ok) in im.pixels_mut().zip(raw).zip(known) {
        if !ok {
            for j in 0..3 {
                p[j] = q[j].round() as u8
            }
            p[3] = 1;
        }
    }
}
// Axis-aligned diagrams often have subpixel rules against a flat field.
// A single dominant continuation direction would erase one of the two
// axes at crossings. Demand two coherent, observed ends on every line.
fn ruled_field(im: &mut RgbaImage, ids: &[usize], [l, t, r, b]: [usize; 4]) -> bool {
    const N: usize = 9;
    let (w, h) = (im.width() as usize, im.height() as usize);
    if l < N || t < N || r + N > w || b + N > h || ids.len() * 2 < (r - l) * (b - t) {
        return false;
    }
    let distance = |a: C, b: C| (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>();
    let sample = |x, y, dx, dy| -> Option<C> {
        let mut strip = [[0.; 3]; N];
        for (i, c) in strip.iter_mut().enumerate() {
            let p = im.get_pixel((x + i * dx) as u32, (y + i * dy) as u32);
            if p[3] <= 1 {
                return None;
            }
            *c = std::array::from_fn(|k| p[k] as f32);
        }
        let center = std::array::from_fn(|k| {
            let mut v = strip.map(|c| c[k]);
            *v.select_nth_unstable_by(N / 2, f32::total_cmp).1
        });
        (strip
            .iter()
            .filter(|&&c| distance(c, center) <= 25.)
            .count()
            >= N - 2)
            .then_some(center)
    };
    let pair = |a: Option<C>, b: Option<C>| {
        a.zip(b)
            .and_then(|(a, b)| (distance(a, b) < 49.).then(|| mix(a, b, 0.5)))
    };
    let across = (t..b)
        .map(|y| pair(sample(l - N, y, 1, 0), sample(r, y, 1, 0)))
        .collect::<Vec<_>>();
    let down = (l..r)
        .map(|x| pair(sample(x, t - N, 0, 1), sample(x, b, 0, 1)))
        .collect::<Vec<_>>();
    let ends = across
        .iter()
        .chain(&down)
        .flatten()
        .copied()
        .collect::<Vec<_>>();
    let count = across.len() + down.len();
    if ends.len() * 10 < count * 9 {
        return false;
    }
    let base = std::array::from_fn(|k| {
        let mut v = ends.iter().map(|a| a[k]).collect::<Vec<_>>();
        *v.select_nth_unstable_by(ends.len() / 2, f32::total_cmp).1
    });
    if ends.iter().filter(|&&c| distance(c, base) < 36.).count() * 5 < count * 4
        || !ends.iter().any(|&c| distance(c, base) > 64.)
    {
        return false;
    }
    for &i in ids {
        let (x, y) = (i % w, i / w);
        let row = across[y - t].unwrap_or(base);
        let col = down[x - l].unwrap_or(base);
        let ink = if distance(row, base) > distance(col, base) {
            row
        } else {
            col
        };
        let p = im.get_pixel_mut(x as u32, y as u32);
        for k in 0..3 {
            p[k] = ink[k].round() as u8;
        }
    }
    true
}

// For small enclosed holes on a registered chart, estimate dominant
// across-hole directions from pairs of supported edge continuations. This
// only adjusts synthesized pixels; available camera observations stay fixed.
pub(crate) fn bridge(im: &mut RgbaImage) -> bool {
    let (w, h) = (im.width() as usize, im.height() as usize);
    let mut state = im
        .pixels()
        .map(|p| if p[3] == 1 { 0u8 } else { 1 })
        .collect::<Vec<_>>();
    let mut unresolved = state.iter().filter(|&&v| v == 0).count();
    let valid = state.clone();
    let lum = |p: &image::Rgba<u8>| 0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32;
    for seed in 0..state.len() {
        if state[seed] != 0 {
            continue;
        }
        let mut ids = vec![seed];
        state[seed] = 2;
        let (mut left, mut top, mut right, mut bottom) = (w, h, 0, 0);
        let mut pos = 0;
        while pos < ids.len() {
            let i = ids[pos];
            pos += 1;
            let x = i % w;
            let y = i / w;
            left = left.min(x);
            top = top.min(y);
            right = right.max(x + 1);
            bottom = bottom.max(y + 1);
            for k in [i.wrapping_sub(w), i + w, i + 1, i.wrapping_sub(1)] {
                if k < state.len() && (k % w).abs_diff(x) <= 1 && state[k] == 0 {
                    state[k] = 2;
                    ids.push(k)
                }
            }
        }
        let wide = right - left;
        let tall = bottom - top;
        if left < 6
            || top < 6
            || right + 6 >= w
            || bottom + 6 >= h
            || ids.len() < 45
            || ids.len() > 22000
            || wide.max(tall) > 220
        {
            continue;
        }
        if ruled_field(im, &ids, [left, top, right, bottom]) {
            unresolved -= ids.len();
            continue;
        }
        let sample = |x: usize, y: usize| lum(im.get_pixel(x as u32, y as u32));
        let mut probes = vec![];
        for y in top - 5..bottom + 5 {
            for x in left - 5..right + 5 {
                let i = y * w + x;
                if [i, i - 1, i + 1, i - w, i + w]
                    .iter()
                    .any(|&j| valid[j] == 0)
                {
                    continue;
                }
                let dx = (sample(x + 1, y) - sample(x - 1, y)) * 0.5;
                let dy = (sample(x, y + 1) - sample(x, y - 1)) * 0.5;
                let mag = dx.hypot(dy);
                if mag > 8. {
                    probes.push((x as f32, y as f32, dx / mag, dy / mag, mag.min(65.)))
                }
            }
        }
        if probes.len() < 12 {
            continue;
        }
        let mut best = (0., 0., 0.);
        for a in 0..90 {
            let (sn, cs) = (a as f32 * std::f32::consts::PI / 90.).sin_cos();
            let mut sum = 0.;
            for &(x, y, nx, ny, m) in &probes {
                let agree = (ny * cs - nx * sn).abs().powi(14);
                if agree < 0.4 {
                    continue;
                }
                for k in [-1., 1.] {
                    let (u, v) = (
                        (x + k * cs * 5.).round() as usize,
                        (y + k * sn * 5.).round() as usize,
                    );
                    if u < w && v < h && valid[v * w + u] == 0 {
                        sum += m * agree
                    }
                }
            }
            if sum > best.0 {
                best = (sum, cs, sn)
            }
        }
        if best.0 < 180. {
            continue;
        }
        let (_, dx, dy) = best;
        let ray = |i: usize, k: f32| -> Option<(C, f32)> {
            let mut dist = 0.;
            for _ in 0..(wide + tall + 4) {
                dist += 1.;
                let x = (i % w) as f32 + dx * dist * k;
                let y = (i / w) as f32 + dy * dist * k;
                let (u, v) = (x as usize, y as usize);
                if u + 1 >= w || v + 1 >= h {
                    return None;
                }
                if [0, 1, w, w + 1].iter().all(|j| valid[v * w + u + j] != 0) {
                    let col = |x, y| {
                        let p = im.get_pixel(x as u32, y as u32);
                        [p[0] as f32, p[1] as f32, p[2] as f32]
                    };
                    return Some((
                        mix(
                            mix(col(u, v), col(u + 1, v), x.fract()),
                            mix(col(u, v + 1), col(u + 1, v + 1), x.fract()),
                            y.fract(),
                        ),
                        dist,
                    ));
                }
            }
            None
        };
        let mut changes = vec![];
        for &i in &ids {
            if let (Some((a, d)), Some((b, e))) = (ray(i, 1.), ray(i, -1.)) {
                let diff = (0..3).map(|j| (a[j] - b[j]).abs()).sum::<f32>() / 3.;
                let fuse = 0.16 + 0.81 / (1. + (diff / 52.).powi(2));
                let t = d * d / (d * d + e * e);
                let p = im.get_pixel((i % w) as u32, (i / w) as u32);
                changes.push((
                    i,
                    mix(std::array::from_fn(|k| p[k] as f32), mix(a, b, t), fuse),
                ))
            }
        }
        for (i, c) in changes {
            let p = im.get_pixel_mut((i % w) as u32, (i / w) as u32);
            for k in 0..3 {
                p[k] = c[k].round() as u8
            }
        }
    }
    unresolved == 0
}
