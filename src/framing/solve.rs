//! Per-shot 1D camera search in the dimension subject to cropping. First
//! solve a feasible zoom envelope, then a discrete path (including a cost
//! for starting camera moves), then a constrained sub-bin curvature pass.
use super::*;
use layout::Object;
struct Target {
    f: i64,
    peaks: Vec<(f64, f64)>, // soft visual evidence
    look: Option<(f64, f64)>,
    guard: Option<(f64, f64)>, // hard extent
    pin: Option<Pin>,
    width: f64,
    lo: f64,
    hi: f64,
    travel: Pt,
}
impl Target {
    fn include(&mut self, r: Rect, k: usize, margin: f64) {
        if r[k] >= 1. || r[k] + r[k + 2] <= 0. {
            return;
        }
        let pad = (r[k + 2] * 0.11).clamp(0.006, 0.035) + margin;
        let l = (r[k] - pad).max(0.);
        let u = (r[k] + r[k + 2] + pad).min(1.);
        self.guard = Some(self.guard.map_or((l, u), |(a, b)| (a.min(l), b.max(u))));
    }
    fn cost(&self, v: f64) -> f64 {
        let w = self.width;
        let dx = |x: f64| (x - v) / w;
        let mut cost = (v - 0.5).powi(2) * 0.35;
        for &(x, s) in &self.peaks {
            let d = dx(x);
            cost += s * (1. - (-4.4 * d * d).exp())
        }
        if let Some((x, s)) = self.look {
            cost += s * dx(x).powi(2)
        }
        if let Some((l, h)) = self.guard {
            cost += 0.74 * dx((l + h) * 0.5).powi(2)
        }
        cost
    }
}
// A change in relative saliency (an insert fading in or a dissolve at
// a cut) is not motion. In unconstrained shots anchor the coarse path
// to actual feature displacement over overlapping windows. A robust
// estimate of the desired offset to each feature is shared by the
// observations that still see it. No feature track may overrule a pin,
// measured silhouette, lettering or guard, even briefly.
fn tether(
    q: &[Target],
    obs: &[Sample],
    fields: &[scan::Peaks],
    guide: &mut [f64],
    k: usize,
    smooth: f64,
) {
    let n = q.len();
    if n != obs.len()
        || n < 6
        || smooth < 0.05
        || q.iter()
            .any(|v| v.look.is_some() || v.guard.is_some() || v.pin.is_some())
    {
        return;
    }
    let mut sums = vec![[0f64; 2]; n];
    let mut l = 0;
    while l < n {
        let r = if l + 28 >= n { n } else { l + 21 };
        let m = (l + r) / 2;
        let w = q[m].width;
        let mut seeds: Vec<_> = fields[m]
            .iter()
            .filter_map(|&(pt, e)| {
                let dx = (pt[k] - guide[m]) / w;
                (dx.abs() < 0.48).then_some((e / (1. + 15. * dx * dx), pt))
            })
            .collect();
        seeds.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (strength, [x, y]) in seeds.into_iter().take(2) {
            let track = scan::follow(
                &obs[l..r],
                obs[m].f,
                clip_box([x - 0.077, y - 0.119, 0.154, 0.238]),
            );
            let mut offsets: Vec<f64> = track
                .iter()
                .enumerate()
                .filter_map(|(j, v)| {
                    let (pt, c) = (*v)?;
                    (c > 0.32).then_some(guide[l + j] - pt[k])
                })
                .collect();
            if offsets.len() * 2 < r - l {
                continue;
            }
            offsets.sort_by(f64::total_cmp);
            let med = offsets[offsets.len() / 2];
            let (mut mean, mut mass) = (0., 0.);
            for off in &offsets {
                let weight = 1. / (1. + ((off - med) / (w * 0.116)).powi(4));
                mean += off * weight;
                mass += weight;
            }
            if mass < offsets.len() as f64 * 0.50 {
                continue;
            }
            let mean = mean / mass;
            let mut xs = vec![None; r - l];
            for (j, obs) in track.iter().enumerate() {
                if let Some((pt, c)) = obs
                    && *c >= 0.30
                {
                    xs[j] = Some((pt[k] + mean, *c))
                }
            }
            for j in l..r {
                let i = j - l;
                let Some((target, confidence)) = xs[i].or_else(|| {
                    // A short missing prefix or suffix can use measured
                    // background travel. Do not extrapolate across cuts.
                    let a = (i.saturating_sub(4)..(i + 5).min(xs.len()))
                        .filter(|&t| xs[t].is_some())
                        .min_by_key(|t| t.abs_diff(i))?;
                    let (x, c) = xs[a]?;
                    Some((
                        x + (q[j].travel[k] - q[l + a].travel[k]).clamp(-w * 0.14, w * 0.14),
                        c * 0.62,
                    ))
                }) else {
                    continue;
                };
                if (target - guide[j]).abs() > w * 0.72 {
                    continue;
                }
                let ramp = ((if l == 0 { 10 } else { i + 1 }).min(if r == n { 10 } else { r - j })
                    as f64
                    / 5.)
                    .min(1.);
                let weight = ramp * confidence * strength.clamp(0.18, 1.2);
                sums[j][0] += weight * target;
                sums[j][1] += weight;
            }
        }
        if r == n {
            break;
        }
        l += 12;
    }
    for (i, [sum, weight]) in sums.into_iter().enumerate() {
        if weight > 0. {
            let alpha = (weight * 2.4).min(1.) * (smooth * 1.56).min(0.96);
            guide[i] += (sum / weight - guide[i]) * alpha;
            guide[i] = guide[i].clamp(q[i].lo, q[i].hi)
        }
    }
}
fn axis_track(
    q: &[Target],
    smooth: f64,
    hz: f64,
    obs: &[Sample],
    fields: &[scan::Peaks],
    axis: usize,
) -> Vec<f64> {
    let n = q.len();
    if n == 0 {
        return vec![];
    }
    const N: usize = 53;
    let pos = |i: usize, k: usize| (k as f64 / (N - 1) as f64).clamp(q[i].lo, q[i].hi);
    let mut prev = [0.; N];
    let mut trace = vec![[0u8; N]; n];
    for i in 0..n {
        let mut next = [0.; N];
        let delta = if i == 0 {
            1.
        } else {
            ((q[i].f - q[i - 1].f) as f64 * 6. / hz).clamp(0.3, 3.)
        };
        for j in 0..N {
            let x = pos(i, j);
            let mut best = if i == 0 { 0. } else { f64::INFINITY };
            if i > 0 {
                for (k, &d) in prev.iter().enumerate() {
                    if d >= best {
                        continue;
                    }
                    let v = (pos(i - 1, k) - x).abs();
                    let value = d + (0.14 + smooth * smooth) * (1.65 * v + 68. * v * v / delta);
                    if value < best {
                        best = value;
                        trace[i][j] = k as u8
                    }
                }
            }
            next[j] = best + q[i].cost(x)
        }
        prev = next
    }
    let mut k = (0..N).min_by(|&a, &b| prev[a].total_cmp(&prev[b])).unwrap();
    let mut x = vec![0.; n];
    for i in (0..n).rev() {
        x[i] = pos(i, k);
        k = trace[i][k] as usize
    }
    let mut guide = x.clone();
    tether(q, obs, fields, &mut guide, axis, smooth);
    if std::env::var_os("FRAMEWEFT_PROFILE").is_some() {
        let at = |xs: &[f64]| [xs[0], xs[n / 2], xs[n - 1]];
        eprintln!(
            "camera {}..{} {} samples, coarse {:.3?} registered {:.3?}",
            q[0].f,
            q[n - 1].f,
            n,
            at(&x),
            at(&guide)
        );
    }
    // Banded second differences with actual sample intervals. Project every
    // iteration so shortening a plateau never sacrifices a protected object.
    let mut weights = vec![[0.; 3]; n];
    for i in 1..n.saturating_sub(1) {
        let r = (q[i].f - q[i - 1].f) as f64 / (q[i + 1].f - q[i - 1].f) as f64;
        weights[i] = [1. - r, -1., r];
    }
    let strength = 0.65 + smooth.powi(2) * 21.;
    for pass in 0..24 {
        for step in 0..n {
            let i = if pass % 2 == 0 { step } else { n - 1 - step };
            let mut b = guide[i];
            let mut diag = 1.;
            for j in i.saturating_sub(1).max(1)..=(i + 1).min(n.saturating_sub(2)) {
                let w = weights[j];
                let a = w[i + 1 - j];
                let error = w[0] * x[j - 1] + w[1] * x[j] + w[2] * x[j + 1];
                let k = strength / (1. + (error * 22.).powi(2));
                b += k * a * (a * x[i] - error);
                diag += k * a * a;
            }
            x[i] = (b / diag).clamp(q[i].lo, q[i].hi)
        }
    }
    x
}
// A change in the framing required for a pair of distant subjects
// should be anticipated, not a single-frame zoom jump.
// Ease the width and the second axis towards both adjacent locks.
// Nearest-pin interpolation jumps half-way through a zoom.
fn locked(pins: &[&Pin], f: i64, hz: f64, auto: f64, value: impl Fn(&Pin) -> f64) -> f64 {
    let i = pins.partition_point(|p| p.f < f);
    let left = i.checked_sub(1).map(|j| pins[j]);
    let right = pins.get(i).copied();
    let ease = |x: f64| {
        let s = x.clamp(0., 1.);
        s * s * (3. - 2. * s)
    };
    if let (Some(a), Some(b)) = (left, right) {
        let gap = (b.f - a.f) as f64;
        if gap <= hz * 3. {
            return value(a) + (value(b) - value(a)) * ease((f - a.f) as f64 / gap);
        }
    }
    let Some(p) = left
        .into_iter()
        .chain(right)
        .min_by_key(|p| p.f.abs_diff(f))
    else {
        return auto;
    };
    auto + (value(p) - auto) * ease(1. - p.f.abs_diff(f) as f64 / (hz * 1.5))
}
fn zoom(q: &mut [Target], a: &Camera, k: usize, hz: f64) {
    let nominal = a.ratios()[k] / a.cover();
    let base = nominal / if a.steady { 1.05 } else { 1. };
    let locks = a
        .pins
        .iter()
        .filter(|p| p.f >= q[0].f && p.f <= q.last().unwrap().f && p.zoom.is_some())
        .collect::<Vec<_>>();
    let mut widths = vec![];
    for v in q.iter() {
        let need = v.guard.map_or(0., |(l, r)| r - l);
        widths.push(need.max(base).min(1.));
    }
    let relax = 0.8 - a.smooth * 0.43;
    for i in 1..q.len() {
        widths[i] = widths[i].max(widths[i - 1] - relax * (q[i].f - q[i - 1].f) as f64 / hz)
    }
    for i in (1..q.len()).rev() {
        widths[i - 1] = widths[i - 1].max(widths[i] - relax * (q[i].f - q[i - 1].f) as f64 / hz)
    }
    for i in 0..q.len() {
        let mut w = widths[i];
        let mut weight = 1.;
        for j in i.saturating_sub(2)..(i + 3).min(q.len()) {
            w += widths[j];
            weight += 1.
        }
        let mut width = widths[i].max(w / weight);
        if width > base + 0.01 && width <= nominal {
            width = nominal
        }
        width = locked(&locks, q[i].f, hz, width, |pin| nominal / pin.zoom.unwrap());
        let v = &mut q[i];
        let half = width.min(1.) * 0.5;
        v.width = half * 2.;
        let (mut lo, mut hi) = (half, 1. - half);
        if let Some((l, h)) = v.guard
            && h - l <= v.width
        {
            lo = lo.max(h - half);
            hi = hi.min(l + half).max(lo);
        }
        if let Some(ref pin) = v.pin {
            let x = if pin.track.is_some() {
                v.look.map_or(pin.at[k], |a| a.0).clamp(lo, hi)
            } else {
                pin.at[k].clamp(half, 1. - half)
            };
            lo = x;
            hi = x;
        }
        v.lo = lo;
        v.hi = hi
    }
}
fn smooth_travel(q: &[Target], i: usize) -> Pt {
    let mut sum = [0.; 2];
    let mut n = 0.;
    for j in i.saturating_sub(3)..(i + 4).min(q.len()) {
        let s = (4 - i.abs_diff(j)) as f64;
        for k in 0..2 {
            sum[k] += (q[i].travel[k] - q[j].travel[k]) * s
        }
        n += s
    }
    sum.map(|x| (x / n).clamp(-0.023, 0.023))
}
fn take(s: &Window, f: i64) -> usize {
    s.data.partition_point(|v| v.f < f)
}
// A framed selection on an existing tracked subject is more precise
// than following the background inside the selection. Only use it when
// the match is unambiguous. Never change which layer is being edited.
fn selected_mask<'a>(actors: &[&'a Clip], camera: &Camera, rect: Rect, t: i64) -> Option<&'a Clip> {
    let mut found = None;
    let mut best = 0.;
    let mut second: f64 = 0.;
    for &v in actors {
        if v.kind != "cutout"
            || v.rig.is_none()
            || !v.applies(t)
            || !crate::lift::foreground(v, t)
            || !camera.priority.is_empty() && !camera.priority.contains(&v.id)
        {
            continue;
        }
        let b = crate::coords::silhouette(v, t);
        let overlap = layout::intersect(b, rect);
        let size = b[2] * b[3];
        let hint = rect[2] * rect[3];
        let score = 0.64 * overlap / size.min(hint).max(1e-8)
            + 0.36 * overlap / (size + hint - overlap).max(1e-8);
        if score > best {
            second = best;
            best = score;
            found = Some(v)
        } else {
            second = second.max(score)
        }
    }
    found.filter(|_| best > 0.56 && best - second > 0.12)
}
fn shot(
    p: &Project,
    c: &Clip,
    a: &mut Camera,
    obs: &[Sample],
    l: i64,
    r: i64,
    objs: &[&Object],
    actors: &[&Clip],
    fields: &mut [scan::Peaks],
) {
    let k = a.axis();
    let hz = p.rate().hz();
    let pins = a
        .pins
        .iter()
        .filter(|v| v.f >= l && v.f < r)
        .cloned()
        .collect::<Vec<_>>();
    let named = actors.iter().any(|v| a.priority.contains(&v.id));
    let size = p
        .asset(&c.asset)
        .map(|asset| fit(p, asset))
        .unwrap_or((1, 1));
    let mut linked = Vec::new();
    let mut guide = vec![(0., 0., 0., 0.); obs.len()];
    for pin in &pins {
        let Some(rect) = pin.track else { continue };
        if let Some(v) = selected_mask(actors, a, rect, c.timeline(pin.f)) {
            linked.push(&v.id);
            for (i, s) in obs.iter().enumerate() {
                let t = c.timeline(s.f);
                if !v.applies(t) || !crate::lift::foreground(v, t) {
                    continue;
                }
                let b = crate::coords::subject_bounds(p, c, v, t);
                let w = 1.3 / (1. + s.f.abs_diff(pin.f) as f64 / (3. * hz)).min(2.);
                if w > guide[i].1 {
                    guide[i] = (center(b)[k], w, b[k + 2], center(b)[1 - k]);
                }
            }
            continue;
        }
        let track = scan::follow(obs, pin.f, rect);
        for (i, v) in track.into_iter().enumerate() {
            if let Some((pt, score)) = v {
                let w = score / (1. + pin.f.abs_diff(obs[i].f) as f64 / (2. * hz)).min(2.25);
                if w > guide[i].1 {
                    guide[i] = (pt[k], w, rect[k + 2], pt[1 - k])
                }
            }
        }
    }
    // Fill short occlusions and decimated sample gaps only between
    // mutually plausible observations of this selected object.
    if !pins.is_empty() {
        let mut last: Option<usize> = None;
        for i in 0..obs.len() {
            if guide[i].1 == 0. {
                continue;
            }
            if let Some(j) = last
                && j + 1 < i
                && ((obs[i].f - obs[j].f) as f64) < 1.35 * hz
            {
                let (x, u, s, y) = guide[j];
                let (xx, v, r, yy) = guide[i];
                if (x - xx).hypot(y - yy) < 0.32 {
                    for m in j + 1..i {
                        let a = (obs[m].f - obs[j].f) as f64 / (obs[i].f - obs[j].f) as f64;
                        guide[m] = (
                            x + (xx - x) * a,
                            u.min(v) * 0.74,
                            s + (r - s) * a,
                            y + (yy - y) * a,
                        );
                    }
                }
            }
            last = Some(i)
        }
    }
    let mut prev = None;
    let mut travel = [0.; 2];
    let mut q = Vec::with_capacity(obs.len());
    let guided = pins.iter().any(|v| v.track.is_some());
    let mut failed = 0.;
    for (i, s) in obs.iter().enumerate() {
        let t = c.timeline(s.f).clamp(c.start, c.end() - 1);
        let mut guard: Vec<Rect> = vec![];
        let mut primary = vec![];
        let mut decor = vec![];
        for o in objs.iter().filter(|o| o.l <= s.f && s.f < o.r) {
            if o.moved {
                decor.push(o.area)
            } else if o.protect {
                guard.push(o.area)
            }
        }
        for v in actors.iter().filter(|v| v.applies(t)) {
            let rect = if v.captured() {
                let (w, h) = size;
                let Some([x, y, r, b]) = crate::cue::footprint(v, t, w, h) else {
                    continue;
                };
                [
                    x as f64 / w as f64,
                    y as f64 / h as f64,
                    r as f64 / w as f64,
                    b as f64 / h as f64,
                ]
            } else {
                v.region(t)
            };
            if v.slot.as_ref().is_some_and(|s| s.dock.is_some()) {
                decor.push(rect);
                continue;
            }
            let priority = a.priority.contains(&v.id);
            if v.kind == "cutout" {
                if !crate::lift::foreground(v, t) {
                    decor.push(rect);
                    continue;
                }
                if priority || !named && !guided {
                    primary.push(crate::coords::subject_bounds(p, c, v, t))
                }
            } else if priority {
                primary.push(rect);
            } else if v.kind == "patch"
                && v.slot
                    .as_ref()
                    .is_none_or(|s| s.role != "shot" && !s.suppressed)
            {
                guard.push(rect)
            }
        }
        if i > 0 {
            for axis in 0..2 {
                travel[axis] += s.flow[axis]
            }
        }
        let mut x = Target {
            f: s.f,
            guard: None,
            look: None,
            pin: None,
            width: 0.,
            lo: 0.,
            hi: 1.,
            travel,
            peaks: vec![],
        };
        for &b in &guard {
            x.include(b, k, a.safe * 0.27)
        }
        for &b in &primary {
            x.include(b, k, a.safe * 0.42)
        }
        let (loc, w, span, _) = guide[i];
        if w > 0.055 {
            let mut b = [0.; 4];
            b[k] = loc - span * 0.5;
            b[k + 2] = span;
            x.include(b, k, a.safe * 0.28);
            x.look = Some((loc, 5. * w.sqrt()));
            failed = 0.;
        } else if guided {
            failed += (s.f - obs[i.saturating_sub(1)].f) as f64 / hz;
            if failed >= 0.64 && failed < 0.91 {
                a.warn(s.f, "目标可能被遮挡，请补一个跟随点")
            }
        }
        if !primary.is_empty() && x.look.is_none() {
            let m = primary.iter().map(|r| center(*r)[k]).sum::<f64>() / primary.len() as f64;
            x.look = Some((m, if named { 7. } else { 2.4 }))
        }
        if let Some((z, s)) = x.look {
            let d: f64 = prev.map_or(0., |v: f64| (z - v) * 1.3);
            x.look = Some((z + d.clamp(-0.04, 0.04), s));
            prev = Some(z)
        }
        let visual = if x.look.is_some() {
            0.14
        } else if guided || named {
            0.018
        } else {
            1.
        };
        fields[i] = s.peaks(&decor);
        for &(pt, weight) in &fields[i] {
            x.peaks.push((pt[k], weight.min(1.25) * visual));
        }
        // A direct subject selection also reserves space during docking.
        if w > 0.055 {
            let mut pt = [0.5; 2];
            pt[k] = loc;
            pt[1 - k] = guide[i].3;
            fields[i].push((pt, 8. * w.sqrt()))
        }
        q.push(x)
    }
    if q.is_empty() {
        return;
    }
    // Add the exact edit and cut instants. Pin influence must not move to the
    // preceding sampled frame, or bleed across a cut in either direction.
    q[0].f = l;
    for pin in pins.iter().cloned() {
        let i = match q.binary_search_by_key(&pin.f, |v| v.f) {
            Ok(i) => i,
            Err(i) => {
                let b = &q[i.saturating_sub(1)];
                q.insert(
                    i,
                    Target {
                        f: pin.f,
                        guard: b.guard,
                        look: b.look,
                        pin: None,
                        travel: b.travel,
                        width: 0.,
                        lo: 0.,
                        hi: 1.,
                        peaks: vec![],
                    },
                );
                i
            }
        };
        if let Some(r) = pin.track
            && q[i].look.is_none()
        {
            q[i].include(r, k, a.safe * 0.28);
            q[i].look = Some((pin.at[k], 7.));
        }
        q[i].pin = Some(pin)
    }
    // Use measured extrema on intermediate exposures, including turns
    // faster than the visual analysis rate. Do not decode them a second
    // time. An excursion larger than the safe margin expands the two
    // bracketing constraints; straight movement keeps its original zoom.
    for &v in actors.iter().filter(|v| {
        v.kind == "cutout"
            && v.rig.is_some()
            && ((!guided && !named) || linked.contains(&&v.id) || a.priority.contains(&v.id))
    }) {
        let mut i = 0;
        let (first, last) = c.source_window(v.start, v.end());
        for f in first.max(l)..last.min(r) {
            while i + 1 < q.len() && q[i + 1].f <= f {
                i += 1
            }
            if f == q[i].f {
                continue;
            }
            let t = c.timeline(f);
            if !v.applies(t) || !crate::lift::foreground(v, t) || c.local(t).abs_diff(f) > 1 {
                continue;
            }
            let b = crate::coords::subject_bounds(p, c, v, t);
            let j = (i + 1).min(q.len() - 1);
            if let (Some((left, right)), Some((u, w))) = (q[i].guard, q[j].guard) {
                let z = (f - q[i].f) as f64 / (q[j].f - q[i].f).max(1) as f64;
                if b[k] >= left + z * (u - left) && b[k] + b[k + 2] <= right + z * (w - right) {
                    continue;
                }
            }
            q[i].include(b, k, 0.);
            q[j].include(b, k, 0.);
        }
    }
    zoom(&mut q, a, k, hz);
    let axis = axis_track(&q, a.smooth, hz, obs, fields, k);
    let start = a.poses.len();
    let mut widened = false;
    let holds = pins
        .iter()
        .filter(|v| v.track.is_none() || v.zoom.is_some())
        .collect::<Vec<_>>();
    for (i, v) in q.iter().enumerate() {
        let z = a.ratios()[k] / v.width;
        let mut xy = [0.5; 2];
        xy[k] = axis[i];
        if z < a.cover() * 0.93 && !widened && v.guard.is_some() && holds.is_empty() {
            a.warn(v.f, "为保留分散内容，已放宽取景");
            widened = true
        }
        if a.steady {
            let d = smooth_travel(&q, i);
            for j in 0..2 {
                xy[j] += d[j]
            }
            xy[k] = xy[k].clamp(v.lo, v.hi)
        }
        let j = 1 - k;
        xy[j] = locked(&holds, v.f, hz, xy[j], |p| p.at[j]);
        let half = (a.ratios()[j] / z).min(1.) * 0.5;
        xy[j] = xy[j].clamp(half, 1. - half);
        if v.guard.is_some_and(|(l, r)| {
            l < xy[k] - v.width * 0.5 - 0.005 || r > xy[k] + v.width * 0.5 + 0.005
        }) {
            a.warn(v.f, "手动构图会裁到保护区")
        }
        a.poses.push(Pose {
            f: v.f,
            xy,
            zoom: z,
            cut: i == 0,
        });
        let n = a.poses.len();
        if n > start + 2
            && (n == 3 || !a.poses[n - 2].cut)
            && a.poses[n - 3..]
                .windows(2)
                .all(|b| b[0].xy == b[1].xy && b[0].zoom == b[1].zoom)
        {
            a.poses.remove(n - 2);
        }
    }
}
pub(super) fn solve(
    p: &Project,
    c: &Clip,
    a: &mut Camera,
    s: &Window,
    obstacles: &[Object],
) -> Result<Vec<scan::Peaks>> {
    let mut fields = vec![vec![]; s.data.len()];
    let actors = p
        .clips
        .iter()
        .filter(|v| !v.hidden && v.linked(c))
        .collect::<Vec<_>>();
    for pair in s.shots.windows(2) {
        let (l, r) = (pair[0], pair[1]);
        let objs = obstacles
            .iter()
            .filter(|v| v.l < r && v.r > l)
            .collect::<Vec<_>>();
        let links = actors
            .iter()
            .copied()
            .filter(|v| {
                let (x, y) = c.source_window(v.start, v.end());
                x < r && y > l || v.start <= c.start && v.end() >= c.end()
            })
            .collect::<Vec<_>>();
        let obs = &s.data[take(s, l)..take(s, r)];
        shot(
            p,
            c,
            a,
            obs,
            l,
            r,
            &objs,
            &links,
            &mut fields[take(s, l)..take(s, r)],
        )
    }
    ensure!(!a.poses.is_empty(), "镜头没有可用的取景范围");
    Ok(fields)
}
