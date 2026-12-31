use super::*;
use std::collections::HashMap;

pub(super) fn smooth(path: &mut [Knot], i: usize) {
    let n = path.len();
    let (a, p, b) = (path[(i + n - 1) % n][0], path[i][0], path[(i + 1) % n][0]);
    let (l, r) = (length(sub(p, a)), length(sub(b, p)));
    let tangent = norm(add(norm(sub(p, a)), norm(sub(b, p))));
    let k = (1. + dot(norm(sub(p, a)), norm(sub(b, p)))).clamp(0., 2.) / 6.;
    path[i] = [p, sub(p, mul(tangent, k * l)), add(p, mul(tangent, k * r))]
}
fn simplify(src: &[V], eps: f32, nodes: &mut Vec<V>) {
    if src.len() < 3 {
        return;
    }
    let a = src[0];
    let b = src[src.len() - 1];
    let d = sub(b, a);
    let mut far = eps;
    let mut split = 0;
    for (i, &p) in src.iter().enumerate().skip(1).take(src.len() - 2) {
        let v = sub(p, a);
        let r = length(sub(
            v,
            mul(d, (dot(d, v) / dot(d, d).max(EPS)).clamp(0., 1.)),
        ));
        if r > far {
            split = i;
            far = r
        }
    }
    if split > 0 && nodes.len() < 2048 {
        simplify(&src[..=split], eps, nodes);
        nodes.push(src[split]);
        simplify(&src[split..], eps, nodes)
    }
}
// Ordered marching-square half edges. A user can request an inner contour
// by pointing near a hole, otherwise use the greatest enclosed area.
pub(super) fn trace(
    c: &Clip,
    t: i64,
    im: &RgbaImage,
    near: Option<V>,
    tol: f32,
) -> Result<Vec<Knot>> {
    ensure!(c.kind == "cutout" && c.applies(t), "请选择有轮廓的主体帧");
    let mask = cut(im, c, t);
    let [x, y, w, h] = crate::coords::pixel_rect(im.dimensions(), c.region(t));
    let pitch = w + 1;
    let mut links = HashMap::<u32, Vec<u32>>::new();
    let mut edge = |a, b| links.entry(a).or_default().push(b);
    let fg = |i, j| mask.get_pixel_checked(i, j).is_some_and(|p| p[3] >= 128);
    for j in 0..h {
        for i in 0..w {
            if !fg(i, j) {
                continue;
            }
            let a = j * pitch + i;
            if !fg(i, j.wrapping_sub(1)) {
                edge(a, a + 1)
            }
            if !fg(i + 1, j) {
                edge(a + 1, a + 1 + pitch)
            }
            if !fg(i, j + 1) {
                edge(a + 1 + pitch, a + pitch)
            }
            if !fg(i.wrapping_sub(1), j) {
                edge(a + pitch, a)
            }
        }
    }
    let sz = [im.width() as f32, im.height() as f32];
    let mut winner = vec![];
    let mut best = -f32::INFINITY;
    let mut starts = links.keys().copied().collect::<Vec<_>>();
    starts.sort_unstable();
    for s in starts {
        let mut v = s;
        let mut line = vec![];
        while let Some(next) = links.get_mut(&v).and_then(|l| l.pop()) {
            line.push([(x + v % pitch) as f32, (y + v / pitch) as f32]);
            v = next;
            if v == s {
                break;
            }
        }
        if line.len() < 10 {
            continue;
        }
        line.push(line[0]);
        let score = near.map_or_else(
            || {
                line.windows(2)
                    .map(|p| (p[1][0] - p[0][0]) * (p[1][1] + p[0][1]))
                    .sum::<f32>()
                    .abs()
            },
            |p| {
                -line
                    .iter()
                    .map(|v| length(sub(*v, scale(p, sz))))
                    .fold(f32::INFINITY, f32::min)
            },
        );
        if score > best {
            best = score;
            winner = line
        }
    }
    ensure!(!winner.is_empty(), "轮廓太小，请放大后用钢笔勾选");
    let mut tolerance = tol.clamp(0.7, 24.);
    let mut nodes = vec![];
    loop {
        nodes.clear();
        nodes.push(winner[0]);
        simplify(&winner, tolerance, &mut nodes);
        if nodes.len() < 3 && tolerance > 0.45 {
            tolerance = (tolerance * 0.55).max(0.45);
            continue;
        }
        if nodes.len() <= 128 {
            break;
        }
        tolerance *= 1.4
    }
    ensure!(nodes.len() >= 3, "轮廓过小，请降低简化值");
    let mut k = nodes.into_iter().map(|v| [v; 3]).collect::<Vec<_>>();
    for i in 0..k.len() {
        smooth(&mut k, i)
    }
    Ok(k.into_iter()
        .map(|p| p.map(|v| scale(v, inv(sz))))
        .collect())
}
fn color(im: &RgbaImage, p: V) -> [f32; 3] {
    let value = im[(
        (p[0] as u32).min(im.width() - 1),
        (p[1] as u32).min(im.height() - 1),
    )];
    [value[0] as f32, value[1] as f32, value[2] as f32]
}
fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).abs()).sum::<f32>() / 3.
}
// Search along the image-space normal. Reward a sustained cross-edge
// transition, and penalize fine background pattern and large jumps.
pub(super) fn snap(k: &[Knot], i: usize, im: &RgbaImage, limit: f32) -> V {
    let sz = [im.width() as f32, im.height() as f32];
    let n = k.len();
    let axis = |a, b| norm(scale(sub(a, b), sz));
    let mut tang = axis(k[i][2], k[i][1]);
    if length(tang) < 0.2 {
        tang = norm(add(
            axis(k[i][0], k[(i + n - 1) % n][0]),
            axis(k[(i + 1) % n][0], k[i][0]),
        ))
    }
    let normal = [-tang[1], tang[0]];
    let origin = scale(k[i][0], sz);
    let mut peak = (9., 0.);
    let r = limit.ceil().clamp(1., 24.) as i32;
    for step in -r * 2..=r * 2 {
        let shift = step as f32 * 0.5;
        let u = add(origin, mul(normal, shift));
        let mut cost = 0.;
        for j in -2..=2 {
            let p = add(u, mul(tang, j as f32 * 1.3));
            let sample = |s| color(im, add(p, mul(normal, s)));
            let (l, r) = (sample(-0.85), sample(0.85));
            cost += distance(l, r) - 0.27 * (distance(l, sample(-2.8)) + distance(r, sample(2.8)))
        }
        let score = cost / 5. - shift.abs() * 1.2 - 18. * (shift / (r as f32)).powi(2);
        if score > peak.0 {
            peak = (score, shift)
        }
    }
    scale(mul(normal, peak.1), inv(sz))
}
fn signature(im: &RgbaImage) -> Vec<[f32; 3]> {
    (0..252)
        .map(|i| {
            color(
                im,
                [
                    (i % 21) as f32 * im.width() as f32 / 21.,
                    (i / 21) as f32 * im.height() as f32 / 12.,
                ],
            )
        })
        .collect()
}
fn cut_between(a: &[[f32; 3]], b: &[[f32; 3]]) -> bool {
    let mut errors = a
        .iter()
        .zip(b)
        .map(|(p, q)| distance(*p, *q))
        .collect::<Vec<_>>();
    let n = errors.len();
    errors.sort_unstable_by(f32::total_cmp);
    errors[n / 2] > 41. && errors[n / 6] > 19.
}
pub(super) fn solve(
    p: &Project,
    c: &Clip,
    m: &mut Mark,
    t: i64,
    goal: Option<V>,
    mut progress: impl FnMut(f64) -> Result<()>,
) -> Result<()> {
    let src = source(p, c)?;
    let a = p.asset(&src.asset)?;
    ensure!(a.kind == "video", "静态图片无需跟踪");
    let (l, h) = c.bounds();
    let lo = l.max(m.lo);
    let hi = h.min(m.hi);
    let f = c.local(t);
    ensure!(lo <= f && f < hi, "在笔画范围内选择清晰的参考帧");
    crate::evidence::track_budget(hi - lo, 1024)?;
    if m.follow == Follow::Flow {
        return retrack(p, c, m, f, src.local(t) - f, lo, hi, goal, progress);
    }
    let (w, h) = fit(p, a);
    let z = (1440. / w.max(h) as f32).min(1.);
    let (w, h) = ((w as f32 * z).round() as u32, (h as f32 * z).round() as u32);
    let live = m.warp(c, t).unwrap_or_else(Warp::flat);
    let projected = m.display(c, t, &live);
    let mut v = [1f32, 1., 0., 0.];
    for p in &projected {
        for i in 0..2 {
            v[i] = v[i].min(p[0][i]);
            v[i + 2] = v[i + 2].max(p[0][i]);
        }
    }
    for (i, n) in [w, h].into_iter().enumerate() {
        let pad = (if m.mode.paint() {
            m.diameter * 0.72 / m.size[i]
        } else {
            0.
        })
        .max(38. / n as f32)
        .max((v[i + 2] - v[i]) * 0.14);
        v[i] = (v[i] - pad).clamp(0., 1.);
        v[i + 2] = (v[i + 2] + pad).clamp(0., 1.);
    }
    let [x, y, b, d] = v;
    let (rw, rh) = (b - x, d - y);
    ensure!(rw * w as f32 > 16. && rh * h as f32 > 16., "选区离开画面");
    let q = [[x, y], [b, y], [b, d], [x, d]];
    let mut plane = Plane {
        base: f,
        atlas: Default::default(),
        digits: None,
        halo: 0.,
        ink: String::new(),
        clean: None,
        margin: 0.35,
        protect: 0.,
        optics: crate::plane::Optics::Legacy,
        method: "none".into(),
        decal: String::new(),
        artwork: vec![],
        aspect: None,
        frames: vec![Hit {
            focus_match: false,
            f,
            q,
            key: true,
            score: 1.,
            support: 0,
        }],
        mesh: Some(bend::Mesh::new(bend::Grid::new(
            [rw * w as f32, rh * h as f32],
            8,
        ))),
    };
    let mut media = Media::default();
    let start = src.local(t) - f;
    let mut last = None;
    let mut signatures = BTreeMap::new();
    let mut get = |i| -> Result<Arc<RgbaImage>> {
        let backwards = last.replace(i).is_some_and(|j| i < j);
        let pic = media.measured(a, start + i, p.rate(), w, h, backwards)?;
        signatures.insert(i, signature(&pic));
        Ok(pic)
    };
    crate::fabric::follow(
        &mut plane,
        &plane_key(f, q),
        lo,
        hi,
        &mut get,
        &mut progress,
    )?;
    retain_segments(&mut plane, &signatures, lo, hi, &plane_key(f, q));
    ensure!(
        plane.frames.len() > 1 || lo + 1 == hi,
        "局部没有可靠纹理，请扩大范围或改用图层运动"
    );
    rebind(c, m, t, Follow::Flow, Some(Arc::new(plane)))?;
    Ok(())
}
fn plane_key(f: i64, q: Quad) -> [Hit; 1] {
    [Hit {
        focus_match: false,
        f,
        q,
        key: true,
        score: 1.,
        support: 0,
    }]
}

// A traced silhouette isn't a decal. Transport each edited arc to the
// matching signed crossing in the *current* solved matte. Never draw these
// estimates as a new silhouette: they just locate an author's deformation.
pub(super) fn conform(c: &Clip, t: i64, m: &Mark, w: &mut Warp) {
    if m.mode != Mode::Reshape || c.local(t) == m.base || m.follow == Follow::Fixed {
        return;
    }
    let Some(h) = c.rig.as_ref().and_then(|r| r.sample(c, t)) else {
        return;
    };
    let Some(alpha) = h.soft.as_ref().and_then(|s| s.coverage()) else {
        return;
    };
    let origin = [h.rect[0] as f32, h.rect[1] as f32];
    let dims = [alpha.width() as f32, alpha.height() as f32];
    let factor = [dims[0] / h.rect[2] as f32, dims[1] / h.rect[3] as f32];
    let at = |p: V| {
        let [x, y] = p.map(|a| a - 0.5);
        let (a, b) = (x.floor() as i32, y.floor() as i32);
        let read = |x: i32, y: i32| {
            alpha
                .get_pixel_checked(x as u32, y as u32)
                .map_or(0., |s| s[0] as f32 / 255.)
        };
        let line = |j| read(a, j) + (x - a as f32) * (read(a + 1, j) - read(a, j));
        line(b) + (y - b as f32) * (line(b + 1) - line(b))
    };
    let k = m
        .original
        .iter()
        .map(|s| scale(sub(w.at(s[0]), origin), factor))
        .collect::<Vec<_>>();
    let n = k.len();
    let mut obs = vec![];
    let radius = (dims[0].min(dims[1]) * 0.085).clamp(3., 21.) as i32;
    for i in 0..n {
        let u = norm(sub(k[i], k[(i + n - 1) % n]));
        let v = norm(sub(k[(i + 1) % n], k[i]));
        let a = norm(add(u, v));
        let b = [-a[1], a[0]];
        let mut best = (0.13, ZERO);
        let value = |s: f32| {
            let o = add(k[i], mul(b, s));
            0.6 * at(o) + 0.2 * (at(add(o, a)) + at(sub(o, a)))
        };
        let mut prev = value(-1. - radius as f32);
        for j in -radius..=radius {
            let t = j as f32;
            let p = value(t);
            if prev < 0.5 && p >= 0.5 {
                let z = t - (p - 0.5) / (p - prev).max(EPS);
                let support = value(z + 1.5) - value(z - 1.5);
                let quality = (0.56 * support + 0.44 * (p - prev).sqrt())
                    / (1. + (z / (radius as f32 * 0.68)).powi(2));
                if quality > best.0 {
                    best = (quality, mul(b, z))
                }
            }
            prev = p;
        }
        obs.push(best)
    }
    // Robust cyclic relaxation. Adjacent controls vote less across a cusp
    // and a dubious observation can never drag an entire contour.
    let mut offsets = obs
        .iter()
        .map(|&(q, p)| mul(p, (q * 1.65).min(1.)))
        .collect::<Vec<_>>();
    for _ in 0..4 {
        let prev = offsets.clone();
        for i in 0..n {
            let (q, p) = obs[i];
            let mut sum = mul(p, q);
            let mut z = q + 0.082;
            for j in [(i + n - 1) % n, (i + 1) % n] {
                let d = length(sub(k[i], k[j]));
                let jump = length(sub(prev[i], prev[j]));
                let wt = 0.45 / (1. + d / 18. + (jump / (2.4 + d * 0.26)).powi(2));
                sum = add(sum, mul(prev[j], wt));
                z += wt
            }
            offsets[i] = mul(sum, 1. / z)
        }
    }
    w.edge = offsets.into_iter().map(|d| scale(d, inv(factor))).collect();
}

// Add a new chart anchor at a weak or missing frame, and solve ONLY the
// span between the adjacent hard chart anchors. Coordinates outside that
// span, including those hidden by a trim, survive byte-for-byte.
fn retrack(
    p: &Project,
    c: &Clip,
    m: &mut Mark,
    f: i64,
    start: i64,
    from: i64,
    to: i64,
    goal: Option<V>,
    mut progress: impl FnMut(f64) -> Result<()>,
) -> Result<()> {
    let old = m.motion.as_ref().context("先跟踪一个清晰的参考帧")?.clone();
    let mut plane = (*old).clone();
    let near = *old
        .frames
        .iter()
        .min_by_key(|h| (h.f - f).abs())
        .context("没有轨迹")?;
    let direct = Clip {
        start: 0,
        offset: 0,
        ..Default::default()
    };
    let view = |a: &Plane, u| Warp::view(a, &direct, u);
    let mut q = near.q;
    if let Some(center) = goal {
        ensure!(
            center.iter().all(|v| (0.0..=1.).contains(v)),
            "请在画面内重定位"
        );
        let w = view(&old, near.f).context("缺少参考姿态")?;
        let body = m.at(f as f64);
        let anchor = w.at(body[0][0]);
        let shift = sub(center, anchor);
        q = q.map(|v| add(v, shift));
        ensure!(crate::plane::valid(q), "路径离开画面，请对准路径起点");
    } else {
        ensure!(near.f == f, "请先在画面上指出路径起点")
    }
    let lo = old
        .frames
        .iter()
        .rev()
        .find(|h| h.key && h.f < f)
        .map_or(from, |h| h.f.max(from));
    let hi = old
        .frames
        .iter()
        .find(|h| h.key && h.f > f)
        .map_or(to, |h| (h.f + 1).min(to));
    let mut keys = old
        .frames
        .iter()
        .copied()
        .filter(|h| h.key && h.f >= lo && h.f < hi && h.f != f)
        .collect::<Vec<_>>();
    let anchor = plane_key(f, q)[0];
    match plane.frames.binary_search_by_key(&f, |h| h.f) {
        Ok(i) => plane.frames[i] = anchor,
        Err(i) => plane.frames.insert(i, anchor),
    }
    keys.push(anchor);
    keys.sort_by_key(|k| k.f);
    let a = p.asset(&source(p, c)?.asset)?;
    let (w, h) = fit(p, a);
    let z = (1440. / w.max(h) as f32).min(1.);
    let mut media = Media::default();
    let mut prev = None;
    let mut edges = BTreeMap::new();
    let mut get = |i| {
        let backwards = prev.replace(i).is_some_and(|j| i < j);
        let pic = media.measured(
            a,
            start + i,
            p.rate(),
            (w as f32 * z).round() as u32,
            (h as f32 * z).round() as u32,
            backwards,
        )?;
        edges.insert(i, signature(&pic));
        Ok(pic)
    };
    crate::fabric::follow(&mut plane, &keys, lo, hi, &mut get, &mut progress)?;
    retain_segments(&mut plane, &edges, lo, hi, &keys);
    if let Some(target) = goal
        && let Some(mut mapped) = view(&plane, f)
    {
        conform(c, c.timeline(f), m, &mut mapped);
        let residual = sub(target, mapped.point(0, m.at(f as f64)[0][0]));
        let i = plane.frames.binary_search_by_key(&f, |h| h.f).unwrap();
        let adjusted = plane.frames[i].q.map(|v| add(v, residual));
        ensure!(
            crate::plane::valid(adjusted),
            "贴合过远，请在附近帧重新定位"
        );
        plane.frames[i].q = adjusted;
    }
    // A pin is an observation, not an offset from the latest estimate.
    // Reparameterize all observed pins once, preserving their source pixels.
    for (f, indices) in per_frame(&m.keys).range(lo..hi) {
        if let (Some(mut a), Some(mut b)) = (view(&old, *f), view(&plane, *f)) {
            let t = c.timeline(*f);
            conform(c, t, m, &mut a);
            conform(c, t, m, &mut b);
            for &i in indices {
                let k = &mut m.keys[i];
                let base = m.nodes[k.node];
                k.delta = std::array::from_fn(|j| {
                    sub(
                        b.local_point(k.node, a.point(k.node, add(base[j], k.delta[j]))),
                        base[j],
                    )
                })
            }
        }
    }
    m.motion = Some(Arc::new(plane));
    Ok(())
}
fn retain_segments(
    plane: &mut Plane,
    sigs: &BTreeMap<i64, Vec<[f32; 3]>>,
    lo: i64,
    hi: i64,
    keys: &[Hit],
) {
    let splits = sigs
        .iter()
        .filter_map(|(&i, v)| {
            sigs.get(&(i + 1))
                .filter(|next| cut_between(v, next))
                .map(|_| i + 1)
        })
        .collect::<Vec<_>>();
    if splits.is_empty() {
        return;
    }
    let segment = |f| splits.partition_point(|a| *a <= f);
    let supported = keys
        .iter()
        .map(|h| segment(h.f))
        .collect::<std::collections::HashSet<_>>();
    let keep = |f| f < lo || f >= hi || supported.contains(&segment(f));
    plane.frames.retain(|h| keep(h.f));
    Arc::make_mut(&mut plane.mesh.as_mut().unwrap().frames).retain(|h| keep(h.f));
}

// Retarget a path without moving any manually constrained control point
// on its own source frame. Missed observations keep their old constraints.
// Several hundred controls may share a pose. Decode its alpha and fit
// the local edge correction once, then drop it before moving to the next.
fn per_frame(keys: &[Key]) -> BTreeMap<i64, Vec<usize>> {
    let mut frames = BTreeMap::new();
    for (i, k) in keys.iter().enumerate() {
        frames.entry(k.f).or_insert_with(Vec::new).push(i)
    }
    frames
}
pub(super) fn rebind(
    c: &Clip,
    m: &mut Mark,
    t: i64,
    follow: Follow,
    motion: Option<Arc<Plane>>,
) -> Result<()> {
    let mut next = m.clone();
    next.follow = follow;
    next.motion = motion;
    let src = m
        .warp(c, t)
        .or_else(|| m.warp(c, c.timeline(m.base)))
        .context("请在定位帧调整")?;
    if let Some(s) = next.donor.as_mut() {
        // When a different frame becomes the tracking reference, preserve
        // the current live sample, not coordinates in the previous chart.
        if s.frame.is_none() {
            let from = m.warp(c, c.timeline(m.base)).unwrap_or_else(Warp::flat);
            let p = src.at(from.unwarp(s.point));
            ensure!(
                p.iter().all(|v| (-0.0001..=1.0001).contains(v)),
                "取样超出画面，请在此帧重新取样"
            );
            s.point = p.map(|v| v.clamp(0., 1.));
        }
        next.base = c.local(t);
    }
    let dst = next.warp(c, t).context("目标帧无法定位")?;
    let convert = |q: V| dst.unwarp(src.at(q));
    next.nodes = m.nodes.iter().map(|n| n.map(convert)).collect();
    next.original = m.original.iter().map(|n| n.map(convert)).collect();
    for (f, indices) in per_frame(&next.keys) {
        let t = c.timeline(f);
        let (Some(from), Some(to)) = (m.warp(c, t), next.warp(c, t)) else {
            continue;
        };
        for i in indices {
            let key = &mut next.keys[i];
            for j in 0..3 {
                let q = add(m.nodes[key.node][j], key.delta[j]);
                key.delta[j] = sub(
                    to.local_point(key.node, from.point(key.node, q)),
                    next.nodes[key.node][j],
                );
            }
        }
    }
    *m = next;
    Ok(())
}
