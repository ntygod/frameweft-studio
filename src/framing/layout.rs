//! Classify fixed overlays in source space. Reliable editable layers use
//! the same removal and repaint operations as the template editor.
use super::*;
use crate::template::{self, Dock, Slot};
#[derive(Debug)]
pub(super) struct Object {
    pub area: Rect,
    pub l: i64,
    pub r: i64,
    pub moved: bool,
    pub protect: bool,
    kind: Kind,
    row: Option<Value>,
    known: bool,
    limit: [i64; 2],
}
fn area(b: Rect) -> f64 {
    b[2] * b[3]
}
pub(super) fn intersect(a: Rect, b: Rect) -> f64 {
    (0..2)
        .map(|k| ((a[k] + a[k + 2]).min(b[k] + b[k + 2]) - a[k].max(b[k])).max(0.))
        .product()
}
fn same(a: Rect, b: Rect) -> bool {
    intersect(a, b) > 0.52 * area(a).min(area(b))
}
fn match_score(a: Rect, b: Rect) -> bool {
    (0..2).all(|k| (a[k] - b[k]).abs() < 0.018 && (a[k + 2] - b[k + 2]).abs() < 0.024)
}
pub(super) fn objects(p: &Project, c: &Clip, s: &Window) -> Vec<Object> {
    let hz = p.rate().hz();
    let mut all = vec![];
    // A transcript can protect text that has never been turned into a layer.
    if c.catalog.is_some()
        && let Ok(doc) = crate::text_index::query(p, &c.id, "", None)
    {
        for row in doc["ops"].as_array().into_iter().flatten() {
            if let Ok(area) = serde_json::from_value(row["rect"].clone())
                && valid_rect(area)
            {
                let (l, r) = c.source_window(num(row, "start", c.start), num(row, "end", c.end()));
                if s.local && (l >= s.shots[1] || r <= s.shots[0]) {
                    continue;
                }
                all.push(Object {
                    l,
                    r,
                    area,
                    kind: Kind::Word,
                    moved: false,
                    protect: true,
                    row: Some(row.clone()),
                    known: false,
                    limit: [l, r],
                })
            }
        }
    }
    for pair in s.shots.windows(2) {
        let (first, last) = (pair[0], pair[1]);
        let sl = &s.data
            [s.data.partition_point(|v| v.f < first)..s.data.partition_point(|v| v.f < last)];
        // Only repeatable geometry survives. Natural textures in a single
        // frame never become compulsory framing constraints.
        struct Line {
            b: Rect,
            k: Kind,
            l: i64,
            r: i64,
            hits: usize,
            score: f32,
            mask: u128,
            avg: u8,
        }
        let mut runs: Vec<Line> = vec![];
        let mut active: Vec<usize> = vec![];
        for sample in sl {
            active.retain(|&j| sample.f - runs[j].r < (hz * 1.25).round() as i64);
            for &(b, k, score, mask, avg) in &sample.stills {
                if let Some(&index) = active.iter().rev().find(|&&j| {
                    let v = &runs[j];
                    if v.k != k || sample.f - v.r > (hz * 1.25) as i64 || !match_score(v.b, b) {
                        return false;
                    }
                    if k == Kind::Inset {
                        return true;
                    }
                    (v.mask ^ mask).count_ones() < 32
                        && avg.abs_diff(v.avg) < 50
                        && (0..2).all(|j| {
                            (center(b)[j] - center(v.b)[j]).abs()
                                < (b[j + 2] * 0.072).clamp(0.004, 0.009)
                        })
                }) {
                    let v = &mut runs[index];
                    if v.r != sample.f {
                        for j in 0..4 {
                            v.b[j] += (b[j] - v.b[j]) / (v.hits + 1) as f64
                        }
                        v.r = sample.f;
                        v.hits += 1;
                        v.score += score;
                    }
                } else {
                    active.push(runs.len());
                    runs.push(Line {
                        b,
                        k,
                        l: sample.f,
                        r: sample.f,
                        hits: 1,
                        score,
                        mask,
                        avg,
                    })
                }
            }
        }
        runs.sort_by_key(|v| {
            std::cmp::Reverse((
                v.k == Kind::Inset,
                v.k == Kind::Word,
                (v.hits as f64 * area(v.b).sqrt() * 1000.) as usize,
            ))
        });
        for Line {
            b,
            k,
            l: start,
            r: end,
            hits: n,
            score,
            ..
        } in runs
        {
            let span = end - start + 1;
            if n < if k == Kind::Inset { 2 } else { 4 }
                || n as f64 * hz < if k == Kind::Inset { 0.9 } else { 1.38 } * span as f64
                || !valid_rect(b)
            {
                continue;
            }
            // Broad texture patches are easy to mistake for letter baselines.
            // Require sustained, repeatable evidence for a large proposed erasure.
            if k == Kind::Word
                && (b[3] > 0.18 || area(b) > 0.072)
                && (n < 7 || n * 2 < sl.len().min(24) || score / (n as f32) < 13.)
            {
                continue;
            }
            let [x, y] = center(b);
            if !(x < 0.29 || x > 0.71 || y < 0.30 || y > 0.64)
                || k == Kind::Word
                    && (b[2] < 0.055 || b[2] / b[3] < 1.08 || score / (n as f32) < 6.8)
                || k == Kind::Bug
                    && (n < 5 || score / n as f32 <= 27. || (n as f64 * hz < 3.4 * span as f64))
            {
                continue;
            }
            let guard = (hz * 0.2).round() as i64;
            if let Some(v) = all.iter_mut().rev().take(160).find(|o| {
                o.l < last
                    && o.r > first
                    && o.l <= end + guard * 4
                    && o.r + guard * 4 > start
                    && (same(b, o.area)
                        || o.kind == Kind::Inset && intersect(b, o.area) > 0.24 * area(b))
            }) {
                if v.row.is_none() && v.kind == k && match_score(v.area, b) {
                    v.l = v.l.min(start - guard).max(first);
                    v.r = v.r.max(end + guard + 1).min(last)
                }
                continue;
            }
            all.push(Object {
                area: b,
                l: (start - guard).max(first),
                r: (end + guard + 1).min(last),
                moved: false,
                protect: true,
                kind: k,
                row: None,
                known: false,
                limit: [first, last],
            });
        }
    }
    for v in p
        .clips
        .iter()
        .filter(|v| v.parent == c.id && v.slot.as_ref().is_none_or(|s| s.role != "shot"))
    {
        let (l, r) = c.source_window(v.start, v.end());
        for o in all.iter_mut().filter(|o| o.l < r && o.r > l) {
            if same(o.area, v.region(c.timeline((o.l.max(l) + o.r.min(r)) / 2))) {
                o.known = true;
                o.moved = v.slot.as_ref().is_some_and(|s| s.dock.is_some());
                o.protect = false;
            }
        }
    }
    if std::env::var_os("FRAMEWEFT_PROFILE").is_some() {
        for v in &all {
            eprintln!(
                "layout {:?} {}-{} {:.3?} layer={}",
                v.kind, v.l, v.r, v.area, v.known
            )
        }
    }
    all
}
// A window must have long coherent edges on both axes. A partially
// occluded side is permitted only with three other strong edges.
fn edge_score(im: &image::RgbaImage, b: Rect) -> f32 {
    let size = [im.width(), im.height()];
    let mut strengths = [0.; 4];
    for j in 0..4 {
        let k = j % 2;
        let u = 1 - k;
        let edge = ((b[k] + if j > 1 { b[k + 2] } else { 0. }) * size[k] as f64).round() as i32;
        let mut best = 0f32;
        for offset in -4..=4 {
            let t = edge + offset;
            if t < 2 || t + 1 >= size[k] as i32 {
                continue;
            }
            let mut val = 0.;
            for i in 0..40 {
                let mut pt = [0u32; 2];
                pt[u] = ((b[u] + b[u + 2] * (i as f64 + 0.5) / 40.) * size[u] as f64) as u32;
                pt[u] = pt[u].min(size[u] - 1);
                pt[k] = t as u32 - 2;
                let a = im.get_pixel(pt[0], pt[1]);
                pt[k] += 3;
                let z = im.get_pixel(pt[0], pt[1]);
                let d = (0..3).map(|v| a[v].abs_diff(z[v]) as f32).sum::<f32>() / 3.;
                val += ((d - 9.) / 36.).clamp(0., 1.)
            }
            best = best.max(val / 40.)
        }
        strengths[j] = best
    }
    strengths.sort_by(f32::total_cmp);
    0.3 * strengths[0] + 0.42 * strengths[1] + 0.28 * strengths[2]
}
fn lift(
    p: &mut Project,
    c: &Clip,
    o: &Object,
    media: &mut Media,
    cb: &mut Progress,
) -> Result<String> {
    let (start, end) = c.interval(o.l as f64, o.r as f64);
    ensure!(end > start, "没有可见区间");
    let t = (start + end) / 2;
    let (lower, upper) = c.interval(o.limit[0] as f64, o.limit[1] as f64);
    if o.kind == Kind::Inset {
        let b = o.area;
        // Resolve the leading and trailing edge with continuous source
        // images. Do not sample neighbouring scenes into the backing plate.
        let span = [
            (o.l - p.rate().frames(1)).max(o.limit[0]),
            (o.r + p.rate().frames(1)).min(o.limit[1]),
        ];
        let path = crate::blueprint::inset_path(p, c, b, span, cb)?;
        let mut range = [start, end];
        if let (Some(x), Some(y)) = (path.first(), path.last()) {
            (range[0], range[1]) = c.interval(x.0 as f64, y.0 as f64 + 1.);
        } else {
            let radius = (p.rate().hz() * 0.72).ceil() as i64;
            let a = p.asset(&c.asset)?;
            let k = (688. / a.w.max(a.h) as f64).min(1.);
            let (w, h) = (
                (a.w as f64 * k).round() as u32,
                (a.h as f64 * k).round() as u32,
            );
            for j in 0..2 {
                let mut hits = vec![];
                for u in (range[j] - radius).max(lower)..(range[j] + radius).min(upper) {
                    let im = media.get(&a.id, a, c.local(u), p.rate(), w, h)?;
                    if edge_score(&im, b) > 0.72 {
                        hits.push(u)
                    }
                }
                if let (Some(&first), Some(&last)) = (hits.first(), hits.last()) {
                    range[j] = if j == 0 { first } else { last + 1 }
                }
            }
        }
        let [start, end] = range;
        ensure!(start <= t && t < end, "小窗边界不稳定");
        let idx = p.free_track(c.track + 1, start, end);
        let im = media.source(p, c, t)?;
        let border = template::border(&im, b);
        let offset = c.local(start);
        let id = p.push(Clip {
            kind: "patch".into(),
            motion: path.into_iter().map(|(f, r)| (f - offset, r)).collect(),
            start,
            len: end - start,
            track: idx,
            parent: c.id.clone(),
            rect: b,
            slot: Some(Box::new(Slot {
                role: "inset".into(),
                border,
                ..Default::default()
            })),
            ..Default::default()
        });
        return Ok(id);
    }
    if let Some(row) = &o.row {
        let mut layer = row.clone();
        layer["role"] = "text".into();
        layer["param"] = format!("text_{}", uid()).into();
        return template::reconstruct(p, &json!({"id":c.id,"layers":[layer]}), |v| {
            cb(v, "分离字轨并估计原片样式")
        });
    }
    // Unread lettering stays an editable graphic. No OCR, model or generated
    // character string is needed for moving its real stroke pixels.
    let edge = p.rate().frames(1);
    let start = (start - edge).max(lower);
    let end = (end + edge).min(upper);
    let lettering = o.kind == Kind::Word;
    let mut rect = o.area;
    if lettering {
        // Allow for the cast shadow and anti-aliased overshoot. Keep
        // neighbouring lines out of the matting colour samples.
        let asset = p.asset(&c.asset)?;
        let dy = rect[3] * 0.106;
        let dx = dy * asset.h as f64 / asset.w as f64;
        rect = clip_box([
            rect[0] - dx,
            rect[1] - dy,
            rect[2] + 2. * dx,
            rect[3] + 2. * dy,
        ]);
    }
    // One exposure clock, matte and editable spline. The tracer checkpoints
    // internally without inventing new overlay instances at block edges.
    let op = crate::cue::Change {
        rect: Some(rect),
        lettering,
        start: Some(start),
        end: Some(end),
        ..Default::default()
    };
    crate::cue::recover(p, &c.id, t, &op, media, cb)
}
pub(super) fn prepare(
    p: &mut Project,
    c: &Clip,
    a: &mut Camera,
    obs: &mut [Object],
    discover: bool,
    progress: &mut Progress,
) -> Result<()> {
    let mut media = Media::default();
    let count = obs.iter().filter(|o| !o.known).count().max(1);
    let mut n = 0;
    if discover && c.kind == "video" {
        for o in obs.iter_mut().filter(|o| !o.known) {
            let before = p.clips.len();
            let tracks = p.tracks;
            let result = lift(p, c, o, &mut media, &mut |v, s| {
                progress(0.52 * (n as f64 + v) / count as f64, s)
            });
            n += 1;
            if result.is_err() {
                p.clips.truncate(before);
                p.tracks = tracks;
                a.warn(o.l, "未可靠分离，已保留原位置");
            }
            progress(0.52 * n as f64 / count as f64, "提取固定文字与小窗")?;
        }
    }
    let inserts: Vec<_> = p
        .clips
        .iter()
        .filter(|v| {
            v.parent == c.id
                && v.slot
                    .as_ref()
                    .is_some_and(|s| s.role == "inset" && s.bottom.is_none())
                && !v.hidden
                && !a.priority.contains(&v.id)
        })
        .map(|v| v.id.clone())
        .collect();
    for (i, id) in inserts.iter().enumerate() {
        progress(0.52, "分离画中画，修补原位")?;
        if template::detach(p, &json!({"id":id,"method":"texture"}), |v, s| {
            progress(0.52 + 0.48 * (i as f64 + v) / inserts.len() as f64, s)
        })
        .is_err()
        {
            a.warn(c.local(p.clip(id)?.start), "小窗缺少可靠底图，已保留原位置");
        }
    }
    let (w, h) = fit(p, p.asset(&c.asset)?);
    for v in p.clips.iter_mut().filter(|v| {
        v.parent == c.id
            && v.kind == "patch"
            && v.plane.is_none()
            && !v.hidden
            && !a.priority.contains(&v.id)
    }) {
        if v.slot.is_none() && !v.text.is_empty() && !v.original.is_empty() {
            v.slot = Some(Box::default())
        }
        let Some(slot) = &mut v.slot else { continue };
        if !(matches!(slot.role.as_str(), "text" | "mark")
            || slot.role == "inset" && slot.bottom.is_some())
        {
            continue;
        }
        slot.dock = Some(Dock {
            x: 0.,
            y: 0.,
            zoom: 1.,
            size: [w, h],
        });
        let (l, r) = c.source_window(v.start, v.end());
        for o in obs.iter_mut().filter(|o| o.l < r && o.r > l) {
            if same(o.area, v.region(c.timeline((o.l.max(l) + o.r.min(r)) / 2))) {
                o.moved = true
            }
        }
    }
    Ok(())
}

fn projected(a: &Camera, f: f64, b: Rect) -> Rect {
    let (xy, z) = a.sample(f);
    let s = a.ratios().map(|v| z / v);
    [
        0.5 + (b[0] - xy[0]) * s[0],
        0.5 + (b[1] - xy[1]) * s[1],
        b[2] * s[0],
        b[3] * s[1],
    ]
}
pub(super) fn overlay(p: &mut Project, safe: f64) {
    let (w, h) = (p.width as f64, p.height as f64);
    for v in p.clips.iter_mut().filter(|v| {
        matches!(v.kind.as_str(), "text" | "caption") && v.keys.is_empty() && v.cue.is_none()
    }) {
        if v.typeset
            .as_ref()
            .is_some_and(|s| s.adapt == crate::compose::Adapt::Locked)
        {
            continue;
        }
        let cap = v.kind == "caption";
        if cap {
            v.width = w * (1. - 2. * safe);
            v.size = v.size.clamp(w.min(h) * 0.039, w.min(h) * 0.082);
        } else {
            v.width = v.width.min(w * (1. - 2. * safe))
        }
        let (mut width, mut height) = (v.width, v.size * 1.5);
        if let Ok(page) = crate::compose::compose(v) {
            width = page.bitmap.width() as f64;
            height = page.bitmap.height() as f64;
        }
        let fit = ((1. - 2. * safe) * (w / width.max(1.)).min(h / height.max(1.))).min(v.scale);
        v.scale = fit.max(0.01);
        let (x, y) = (
            (w * safe + fit * width * 0.5).min(w * 0.5),
            (h * safe + fit * height * 0.5).min(h * 0.5),
        );
        v.x = v.x.clamp(x, w - x);
        v.y = v.y.clamp(y, h - y)
    }
}
pub(super) fn place(
    p: &mut Project,
    c: &Clip,
    a: &mut Camera,
    scan: &Window,
    peaks: &[scan::Peaks],
) {
    if !a.separate {
        return;
    }
    let (w, h) = (p.width as f64, p.height as f64);
    let mut groups: Vec<(String, bool, Vec<usize>)> = vec![];
    let mut busy = vec![];
    for (i, v) in p
        .clips
        .iter()
        .enumerate()
        .filter(|(_, v)| !v.hidden && v.start < c.end() && v.end() > c.start)
    {
        if v.kind == "caption" || v.kind == "text" {
            let hh = ((v.size * 2.1) / h).min(0.26);
            let ww = v.width.min(w) / w;
            busy.push((
                [v.x / w - ww * 0.5, v.y / h - hh * 0.5, ww, hh],
                v.start,
                v.end(),
            ));
        }
        if v.parent != c.id {
            continue;
        }
        let Some(s) = v.slot.as_ref().filter(|s| s.dock.is_some()) else {
            continue;
        };
        if scan.local {
            let (left, right) = c.source_window(v.start, v.end());
            if right <= scan.shots[0] || left >= scan.shots[1] {
                continue;
            }
            if left < scan.shots[0] || right > scan.shots[1] {
                // A persistent badge crossing a cut must not move in the
                // adjacent shot just because this framing was nudged.
                let d = s.dock.unwrap();
                let [sw, sh] = d.size.map(f64::from);
                let (l, u, r, b, _, _) = template::swept_bounds(p, &[i], sw, sh);
                busy.push((
                    [
                        (l * d.zoom + d.x) / w,
                        (u * d.zoom + d.y) / h,
                        (r - l) * d.zoom / w,
                        (b - u) * d.zoom / h,
                    ],
                    v.start,
                    v.end(),
                ));
                continue;
            }
        }
        let inset = s.role == "inset";
        let key = if !s.group.is_empty() {
            s.group.as_str()
        } else {
            v.cue.as_ref().map_or("", |k| k.group.as_str())
        };
        let r = v.rect;
        if let Some(g) = groups.iter_mut().find(|(id, win, members)| {
            if inset || *win {
                return false;
            }
            if !key.is_empty() {
                return id == key;
            }
            id.is_empty()
                && members.iter().any(|&j| {
                    let other = &p.clips[j];
                    let b = other.rect;
                    (0..2).all(|k| r[k] < b[k] + b[k + 2] + 0.042 && b[k] < r[k] + r[k + 2] + 0.042)
                        && other.start < v.end()
                        && v.start < other.end()
                })
        }) {
            g.2.push(i)
        } else {
            groups.push((key.into(), inset, vec![i]))
        }
    }
    groups.sort_by_key(|q| std::cmp::Reverse(q.2.len()));
    let actors = p
        .clips
        .iter()
        .filter(|v| v.kind == "cutout" && v.linked(c) && !v.hidden)
        .map(|v| v.id.clone())
        .collect::<Vec<_>>();
    for (_, inset, ids) in groups {
        let [iw, ih] = p.clips[ids[0]].slot.as_ref().unwrap().dock.unwrap().size;
        let (sw, sh) = (iw as f64, ih as f64);
        let (l, u, r, b, start, end) = template::swept_bounds(p, &ids, sw, sh);
        let (l, u, r, b) = (l - 3., u - 3., r + 3., b + 3.);
        let (tw, th) = ((r - l).max(1.), (b - u).max(1.));
        let (cx, cy) = ((r + l) * 0.5, (u + b) * 0.5);
        let wide = w >= h;
        let (mw, mh) = if inset {
            if wide { (0.38, 0.47) } else { (0.61, 0.28) }
        } else if wide {
            (0.62, 0.41)
        } else {
            (0.9, 0.245)
        };
        let free = 1. - 2. * a.safe;
        let natural = (w / sw).max(h / sh);
        let zoom = (w * free.min(mw) / tw)
            .min(h * free.min(mh) / th)
            .min(natural.min(2.5))
            .min(5.);
        if zoom < 0.1 {
            a.warn(c.local(start), "图组过大，请拆组或手动缩小");
            for i in ids {
                p.clips[i].slot.as_mut().unwrap().dock = None
            }
            continue;
        }
        let (first, last) = c.source_window(start, end);
        let data = &scan.data
            [scan.data.partition_point(|q| q.f < first)..scan.data.partition_point(|q| q.f < last)];
        // Reuse a single importance field for every candidate placement.
        let mut energy = vec![];
        let mut mass = 0.01;
        let from = scan.data.partition_point(|q| q.f < first);
        for (s, peaks) in data
            .iter()
            .zip(&peaks[from..])
            .step_by((data.len() / 70).max(1))
        {
            for &(pt, e) in peaks {
                if l <= pt[0] * sw && r >= pt[0] * sw && u <= pt[1] * sh && b >= pt[1] * sh {
                    continue;
                }
                let v = clip_box(projected(
                    a,
                    s.f as f64,
                    [pt[0] - 0.063, pt[1] - 0.09, 0.126, 0.18],
                ));
                if area(v) > 0.0001 {
                    energy.push((v, e));
                    mass += e
                }
            }
            let t = c.timeline(s.f);
            for v in actors
                .iter()
                .filter_map(|id| p.clip(id).ok())
                .filter(|v| v.applies(t) && crate::lift::foreground(v, t))
            {
                let v = clip_box(projected(
                    a,
                    s.f as f64,
                    crate::coords::subject_bounds(p, c, v, t),
                ));
                if area(v) > 0.0001 {
                    energy.push((v, 4.));
                    mass += 4.
                }
            }
        }
        let mut best = (f64::INFINITY, [0.; 4], 0.);
        for factor in [1., 0.85, 0.71, 0.56] {
            let z = (zoom * factor).max(0.1);
            let (rw, rh) = (tw * z / w, th * z / h);
            for i in [0., 0.5, 1.] {
                for j in [0., 1., 0.23, 0.77, 0.5] {
                    let left = a.safe + (free - rw) * i;
                    let top = a.safe + (free - rh) * j;
                    let rect = [left, top, rw, rh];
                    let drift = (cx / sw - i).powi(2) * 0.58 + (cy / sh - j).powi(2) * 0.76;
                    let mut cost = drift + 1.1 * (1. - factor) + (j * (1. - j)) * 0.91;
                    for &(v, e) in &energy {
                        cost += 5.5 * e * intersect(rect, v) / area(v) / mass
                    }
                    let pad = [left - 0.014, top - 0.014, rw + 0.028, rh + 0.028];
                    for &(v, l, r) in &busy {
                        if end > l && start < r {
                            let o = intersect(pad, v);
                            if o > 0. {
                                cost += 2. + o * 65.
                            }
                        }
                    }
                    if cost < best.0 {
                        best = (cost, rect, z)
                    }
                }
            }
        }
        if best.0 > 2.2 {
            a.warn(first, "图层可能重叠，请检查版面")
        }
        let [x, y] = center(best.1);
        let zoom = best.2;
        let pos = Dock {
            x: x * w - cx * zoom,
            y: y * h - cy * zoom,
            zoom,
            size: [iw, ih],
        };
        for i in ids {
            p.clips[i].slot.as_mut().unwrap().dock = Some(pos)
        }
        busy.push((best.1, start, end));
    }
}
