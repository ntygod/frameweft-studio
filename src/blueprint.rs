//! Recover shot structure, graphic runs and relationships from flattened pixels.
//! The OCR catalogue remains the authority for actual readings.
use crate::{media::Media, model::*};
use anyhow::{Result, ensure};
use image::RgbaImage;
use rayon::prelude::*;
use serde_json::{Value, json};
#[path = "aperture.rs"]
mod aperture;
#[path = "motif.rs"]
mod motif;
pub(crate) use motif::{Matcher,Stencil,framed};
#[path="motif/plan.rs"]
mod plan;
pub(crate) use plan::AppearancePlan;
pub use motif::search;
mod correction;
pub use correction::correct;
type Rect = [f64; 4];
fn area(r: Rect) -> f64 {
    r[2] * r[3]
}
fn mid(r: Rect) -> [f64; 2] {
    [r[0] + r[2] * 0.5, r[1] + r[3] * 0.5]
}
fn overlap(a: Rect, b: Rect) -> f64 {
    let d = |i: usize| ((a[i] + a[i + 2]).min(b[i] + b[i + 2]) - a[i].max(b[i])).max(0.);
    d(0) * d(1) / area(a).min(area(b)).max(1e-9)
}
fn rect(v: &Value) -> Rect {
    serde_json::from_value(v["rect"].clone()).unwrap_or_default()
}
fn range(v: &Value) -> (i64, i64) {
    (num(v, "start", 0), num(v, "end", 0))
}
fn key(v: &Value) -> i64 {
    num(v, "t", 0)
}
fn norm(x: usize, y: usize, r: usize, b: usize, w: usize, h: usize) -> Rect {
    [
        x as f64 / w as f64,
        y as f64 / h as f64,
        (r - x) as f64 / w as f64,
        (b - y) as f64 / h as f64,
    ]
}
fn rgbdist(a: &[u8], b: &[u8]) -> u8 {
    (0..3).map(|d| a[d].abs_diff(b[d])).max().unwrap()
}
#[derive(Clone)]
pub(crate) struct Signature(Vec<f32>);
impl Signature {
    pub(crate) fn new(im: &RgbaImage) -> Self {
        let (w, h) = im.dimensions();
        let mut data = Vec::with_capacity(24 * 14 * 3);
        for y in 0..14 {
            for x in 0..24 {
                let mut sum = [0u32; 3];
                for j in 0..4 {
                    for i in 0..4 {
                        let px = im.get_pixel(
                            (x * 8 + 2 * i + 1) * w / 192,
                            (y * 8 + 2 * j + 1) * h / 112,
                        );
                        for c in 0..3 {
                            sum[c] += px[c] as u32;
                        }
                    }
                }
                data.extend(sum.map(|q| q as f32 / 16.));
            }
        }
        Self(data)
    }
    /// Repeated layouts dilute a hard cut below the global threshold. Measure
    /// changed blocks relative to both local motion floors and require that
    /// they persist. A short excursion returning to the old appearance is a
    /// flash, not two cuts.
    pub(crate) fn layout_cuts(frames: &[Self], start: i64, cuts: &mut Vec<i64>) {
        let n = frames.len();
        let mut delta = vec![0.0];
        delta.extend(frames.windows(2).map(|f| f[0].distance(&f[1])));
        for i in 1..n {
            let d = delta[i];
            if !(4.5..=23.).contains(&d) {
                continue;
            }
            let a = i.saturating_sub(4);
            let b = (i + 4).min(n - 1);
            let floor = |f: &[f32]| f.iter().sum::<f32>() / f.len().max(1) as f32;
            if d < 4.0 + 3.0 * floor(&delta[a + 1..i]).max(floor(&delta[i + 1..=b])) {
                continue;
            }
            let before = &frames[i - 1];
            let after = &frames[i];
            if frames[i..=b].iter().any(|f| before.distance(f) < d * 0.38)
                || frames[a..i].iter().any(|f| after.distance(f) < d * 0.38)
            {
                continue;
            }
            let mut wide = 0;
            let mut strong = 0;
            for (old, new) in before.0.chunks_exact(3).zip(after.0.chunks_exact(3)) {
                let diff = (0..3).map(|k| (old[k] - new[k]).abs()).sum::<f32>() / 3.;
                wide += usize::from(diff > 13.);
                strong += usize::from(diff > 42.);
            }
            if wide >= 48 || strong >= 26 {
                cuts.push(start + i as i64)
            }
        }
        cuts.sort_unstable();
        cuts.dedup();
    }
    pub(crate) fn texture(&self) -> f32 {
        self.0
            .chunks_exact(72)
            .map(|q| {
                q.windows(4)
                    .map(|v| (v[0] - v[3]).abs().min(55.))
                    .sum::<f32>()
            })
            .sum::<f32>()
            / self.0.len() as f32
    }
    pub(crate) fn distance(&self, b: &Self) -> f32 {
        self.0
            .iter()
            .zip(&b.0)
            .map(|(l, r)| (l - r).abs())
            .sum::<f32>()
            / self.0.len() as f32
    }
}
pub(crate) fn shots(frames: &[Signature], start: i64) -> (Vec<i64>, Vec<Value>) {
    let mut events = vec![];
    let mut cuts = vec![start];
    let n = frames.len();
    let mut delta = vec![0.];
    delta.extend(frames.windows(2).map(|q| q[0].distance(&q[1])));
    let mut used = vec![false; n];
    let mut t = 1;
    while t < n {
        if delta[t] > 23. {
            let flash = (t + 1..(t + 5).min(n))
                .find(|&j| delta[j] > 16. && frames[t - 1].distance(&frames[j]) < delta[t] * 0.36);
            if let Some(j) = flash {
                events.push(json!({"kind":"flash","start":start+t as i64,"end":start+j as i64}));
                used[t..=j].fill(true);
                t = j + 1;
                continue;
            }
            cuts.push(start + t as i64);
            events.push(json!({"kind":"cut","t":start+t as i64}));
            used[t] = true;
        }
        t += 1
    }
    // A dissolve moves most blocks towards an endpoint, even when two
    // independent subjects move inside them. Pans have high path length.
    let mut candidates = vec![];
    for i in 1..n {
        if delta[i] < 1.8 {
            continue;
        }
        let mut path = 0.;
        for j in i..(i + 36).min(n) {
            if used[j] || delta[j] < 1.1 {
                break;
            }
            path += delta[j];
            if j < i + 5 || path < 33. {
                continue;
            }
            let (a, b) = (&frames[i - 1], &frames[j]);
            let d = a.distance(b);
            if d < 32. || d < path * 0.59 {
                continue;
            }
            let k = &frames[(i + j) / 2];
            let mut e = 0.;
            let mut moving = 0;
            for u in 0..a.0.len() {
                e += (k.0[u] - (a.0[u] + b.0[u]) * 0.5).abs();
                moving += ((a.0[u] - b.0[u]).abs() > 24.) as usize;
            }
            let err = e / a.0.len() as f32;
            if moving * 10 > a.0.len() * 4 && err < 0.43 * d {
                candidates.push((d - 0.8 * (path - d) - err * 0.65, i, j));
            }
        }
    }
    candidates.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (_, i, j) in candidates {
        if used[i.saturating_sub(3)..(j + 4).min(n)].iter().any(|v| *v) {
            continue;
        }
        if frames[i - 1].same_under_light(&frames[j]) {
            continue;
        }
        let t = start + ((i + j) / 2) as i64;
        events.push(json!({"kind":"dissolve","start":start+i as i64,"end":start+j as i64+1,"t":t}));
        cuts.push(t);
        used[i..=j].fill(true)
    }
    cuts.push(start + n as i64);
    cuts.sort();
    events.sort_by_key(|v| num(v, "start", key(v)));
    (cuts, events)
}
#[derive(Clone)]
struct Shape {
    r: Rect,
    ink: [u8; 3],
    mask: u128,
    frame: bool,
}
impl Shape {
    fn alike(&self, a: &Self) -> bool {
        self.frame == a.frame
            && (self.frame || {
                let d: [i16; 3] = std::array::from_fn(|i| self.ink[i] as i16 - a.ink[i] as i16);
                (rgbdist(&self.ink, &a.ink) < 46
                    || d.iter().max().unwrap() - d.iter().min().unwrap() < 27)
                    && (self.mask ^ a.mask).count_ones() <= 22
            })
    }
}
/// Refine a sampled inset with the template tracker's continuous geometry.
/// Work in the source clock even on reversed and retimed clips.
pub(crate) fn inset_path(
    p: &Project,
    c: &Clip,
    area: Rect,
    span: [i64; 2],
    check: &mut dyn FnMut(f64, &str) -> Result<()>,
) -> Result<Vec<(i64, Rect)>> {
    let a = p.asset(&c.asset)?;
    let mut media = Media::linear();
    let ratio = (720. / a.w.max(a.h) as f64).min(1.);
    let (w, h) = (
        (a.w as f64 * ratio).round().max(64.) as u32,
        (a.h as f64 * ratio).round().max(64.) as u32,
    );
    let [l, r] = span;
    let mut scan = GraphRuns::default();
    for first in (l..r).step_by(10) {
        check((first - l) as f64 / (r - l) as f64, "核对小窗的出入画范围")?;
        let mut data = vec![];
        for t in first..r.min(first + 10) {
            data.push(media.get(&a.id, a, t, p.rate(), w, h)?)
        }
        let chunk = data
            .par_iter()
            .map(|im| {
                let mut v = shapes(im);
                windows(im, &mut v);
                v.retain(|s| s.frame && overlap(s.r, area) > 0.15);
                v
            })
            .collect::<Vec<_>>();
        scan.advance(chunk, first, &[l, r], &[]);
    }
    Ok(scan
        .finish()
        .into_iter()
        .filter(|v| v.path.iter().any(|u| overlap(u.1, area) > 0.75))
        .max_by_key(|v| v.path.len())
        .map_or_else(Vec::new, |v| v.path))
}
pub(crate) fn layout_shapes(im: &RgbaImage) -> Vec<([f64; 4], bool, [u8; 3])> {
    let mut v = shapes(im);
    windows(im, &mut v);
    v.into_iter().map(|s| (s.r, s.frame, s.ink)).collect()
}
// Flat-colour islands are only seeds. Evaluate the boundary against a
// robust colour estimate, topology and stability in *other* frames.
fn shapes(im: &RgbaImage) -> Vec<Shape> {
    let (w, h) = (im.width() as usize, im.height() as usize);
    let data = im.as_raw();
    let pixel = |i: usize| &data[i * 4..i * 4 + 3];
    let mut labels = vec![false; w * h];
    let mut q = Vec::new();
    let mut out = vec![];
    for y in (2..h - 2).step_by(2) {
        for x in (2..w - 2).step_by(2) {
            let i = y * w + x;
            if labels[i] {
                continue;
            }
            let seed = pixel(i);
            let hi = *seed.iter().max().unwrap();
            let lo = *seed.iter().min().unwrap();
            if hi - lo < 31 && hi < 220 && hi > 27 {
                continue;
            }
            let near = |u: usize| {
                let px = pixel(u);
                if (31..100).contains(&(hi - lo)) {
                    let mut d = [0i16; 3];
                    for k in 0..3 {
                        d[k] = px[k] as i16 - seed[k] as i16
                    }
                    let lo = *d.iter().min().unwrap();
                    let hi = *d.iter().max().unwrap();
                    hi - lo < 29 && lo >= -74 && hi < 74
                } else {
                    rgbdist(seed, px) < 28
                }
            };
            if (!near(i - 1) || !near(i + 1)) && (!near(i - w) || !near(i + w)) {
                continue;
            }
            let (mut l, mut u, mut r, mut b) = (x, y, x, y);
            labels[i] = true;
            q.clear();
            q.push(i);
            let mut a = 0;
            while a < q.len() {
                let p = q[a];
                a += 1;
                let (x, y) = (p % w, p / w);
                l = l.min(x);
                u = u.min(y);
                r = r.max(x);
                b = b.max(y);
                if x > 0 && y > 0 && x + 1 < w && y + 1 < h {
                    for j in [p - 1, p + 1, p - w, p + w] {
                        if !labels[j] && near(j) {
                            labels[j] = true;
                            q.push(j);
                        }
                    }
                }
            }
            let (dx, dy) = (r - l + 1, b - u + 1);
            if dx < 11
                || dy < 11
                || dx * dy > w * h / 2
                || q.len() < 55
                || l == 0
                || u == 0
                || r + 1 >= w
                || b + 1 >= h
            {
                continue;
            }
            let fill = q.len() as f32 / (dx * dy) as f32;
            let border = |x: usize, y: usize, s: usize, d: usize, n: usize| {
                (0..n)
                    .filter(|&j| (0..3).any(|k| near(y * w + x + j * s + k * d)))
                    .count()
                    * 4
                    > n * 3
            };
            if dx >= w / 10
                && dy >= h / 10
                && fill < 0.48
                && border(l, u, 1, w, dx)
                && border(l, b - 2, 1, w, dx)
                && border(l, u, w, 1, dy)
                && border(r - 2, u, w, 1, dy)
            {
                // Find inside edges using median perpendicular thickness, ignoring
                // incidental islands in the inserted footage.
                let edge = |x: usize, y: usize, s: usize, d: isize, n: usize| {
                    let mut depths = [0usize; 23];
                    for (j, k) in depths.iter_mut().enumerate() {
                        let e = y * w + x + (j + 1) * n / 24 * s;
                        *k = (1..=9)
                            .find(|&z| {
                                rgbdist(seed, pixel((e as isize + z as isize * d) as usize)) > 45
                            })
                            .unwrap_or(10);
                    }
                    depths.sort();
                    depths[11]
                };
                let (ul, ur, ut, ub) = (
                    edge(l, u, w, 1, dy),
                    edge(r, u, w, -1, dy),
                    edge(l, u, 1, w as isize, dx),
                    edge(l, b, 1, -(w as isize), dx),
                );
                if ul + ur < dx / 3 && ut + ub < dy / 3 {
                    out.push(Shape {
                        r: norm(l + ul, u + ut, r + 1 - ur, b + 1 - ub, w, h),
                        ink: [seed[0], seed[1], seed[2]],
                        mask: 0,
                        frame: true,
                    });
                    continue;
                }
            }
            if dx > w / 5
                || dy > h / 3
                || !(0.15..0.93).contains(&fill)
                || dx > dy * 4
                || dy > dx * 3
            {
                continue;
            }
            let mut mask = 0u128;
            let mut hist = [0; 100];
            let mut sum = [0usize; 3];
            for &p in &q {
                let j = (p % w - l) * 10 / dx + (p / w - u) * 10 / dy * 10;
                hist[j] += 1;
                for k in 0..3 {
                    sum[k] += pixel(p)[k] as usize
                }
            }
            for (i, z) in hist.into_iter().enumerate() {
                if z * 300 >= dx * dy {
                    mask |= 1 << i
                }
            }
            let pad = 3.min(l).min(u).min(w - 1 - r).min(h - 1 - b);
            out.push(Shape {
                r: norm(l - pad, u - pad, r + 1 + pad, b + 1 + pad, w, h),
                ink: sum.map(|v| (v / q.len()) as u8),
                mask,
                frame: false,
            })
        }
    }
    out.sort_by(|a, b| b.frame.cmp(&a.frame).then(area(b.r).total_cmp(&area(a.r))));
    out.truncate(42);
    out
}
struct Run {
    shape: Shape,
    path: Vec<(i64, Rect)>,
}
#[derive(Default)]
struct GraphRuns {
    finished: Vec<Run>,
    tracks: Vec<Run>,
    active: Vec<usize>,
}
impl GraphRuns {
    fn advance(&mut self, all: Vec<Vec<Shape>>, start: i64, cuts: &[i64], words: &[Value]) {
        let Self {
            tracks,
            active,
            finished,
        } = self;
        for (f, frame) in all.into_iter().enumerate() {
            let t = start + f as i64;
            if cuts.binary_search(&t).is_ok() {
                active.clear()
            }
            active.retain(|&ix: &usize| tracks[ix].path.last().unwrap().0 + 2 >= t);
            for s in frame {
                if !s.frame
                    && words.iter().any(|v| {
                        if v["needsReview"] == true
                            && v["text"].as_str().unwrap_or("").chars().count() < 2
                        {
                            return false;
                        }
                        let (a, b) = range(v);
                        t >= a && t < b && overlap(s.r, rect(v)) > 0.48
                    })
                {
                    continue;
                }
                let mut best = None;
                let mut cost = 0.51;
                for &ix in active.iter() {
                    let prev = &tracks[ix];
                    let (tt, r) = *prev.path.last().unwrap();
                    if t == tt || !prev.shape.alike(&s) {
                        continue;
                    }
                    let e = (0..2)
                        .map(|i| {
                            ((mid(r)[i] - mid(s.r)[i]).abs() + (s.r[i + 2] - r[i + 2]).abs())
                                / r[i + 2]
                        })
                        .sum::<f64>();
                    if e < cost {
                        cost = e;
                        best = Some(ix)
                    }
                }
                if let Some(ix) = best {
                    tracks[ix].path.push((t, s.r))
                } else {
                    active.push(tracks.len());
                    tracks.push(Run {
                        shape: s.clone(),
                        path: vec![(t, s.r)],
                    })
                }
            }
        }
        // No future image can lengthen a rejected, inactive trace.
        let mut tail = Vec::with_capacity(active.len());
        for (i, v) in tracks.drain(..).enumerate() {
            if active.binary_search(&i).is_ok() {
                tail.push(v)
            } else if v.path.len() >= if v.shape.frame { 6 } else { 12 } {
                finished.push(v)
            }
        }
        *tracks = tail;
        active.clear();
        active.extend(0..tracks.len());
    }
    fn finish(mut self) -> Vec<Run> {
        self.finished.extend(
            self.tracks
                .into_iter()
                .filter(|v| v.path.len() >= if v.shape.frame { 6 } else { 12 }),
        );
        self.finished.sort_by_key(|v| v.path.first().map(|a| a.0));
        self.finished
    }
}
fn text_items(mut items: Vec<Value>, cuts: &[i64], events: &[Value]) -> Vec<Value> {
    let mut words: Vec<Value> = vec![];
    items.sort_by_key(|x| range(x).0);
    for mut v in items {
        let (start, end) = range(&v);
        let id = cuts.partition_point(|&f| f <= key(&v));
        v["scene"] = id.into();
        if let Some(prev) = words.iter_mut().rev().find(|a| {
            let (_, b) = range(a);
            b <= start
                && start - b <= 2
                && a["scene"] == id
                && a["text"] == v["text"]
                && overlap(rect(a), rect(&v)) > 0.55
                && events
                    .iter()
                    .any(|e| e["kind"] == "flash" && (range(e).0 - start).abs() <= 5)
        }) {
            prev["end"] = end.into();
            for field in ["path", "evidence"] {
                if let Some(z) = prev[field].as_array_mut() {
                    z.extend(v[field].as_array().into_iter().flatten().cloned());
                }
            }
            if v["moving"] == true {
                prev["moving"] = true.into()
            }
            continue;
        }
        v["role"] = "text".into();
        v["enabled"] = (v["needsReview"] != true && v["existing"] != true).into();
        words.push(v);
    }
    words
}
fn assign(v: &mut [Value], p: &Project) {
    let mut keys = p
        .clips
        .iter()
        .map(|c| c.param.clone())
        .collect::<std::collections::BTreeSet<_>>();
    let next_group = p
        .clips
        .iter()
        .filter_map(|q| {
            q.slot
                .as_ref()?
                .group
                .strip_prefix("G")?
                .parse::<usize>()
                .ok()
        })
        .max()
        .unwrap_or_default();
    let mut n = 0;
    for i in 0..v.len() {
        let (before, rest) = v.split_at_mut(i);
        let item = &mut rest[0];
        let r = rect(item);
        let (a, b) = range(item);
        let role = item["role"].as_str().unwrap().to_owned();
        let close = |s: &Value| {
            let (l, u) = range(s);
            let h = rect(s);
            let sync = (b.min(u) - l.max(a)) as f64 / (b - a).min(u - l).max(1) as f64;
            let gap =
                |i: usize| ((mid(h)[i] - mid(r)[i]).abs() - 0.5 * (r[i + 2] + h[i + 2])).max(0.);
            matches!(role.as_str(), "text" | "mark")
                && s["scene"] == item["scene"]
                && s["role"] == "text"
                && sync > 0.63
                && gap(0) < 0.065
                && gap(1) < 0.075
        };
        let group = before
            .iter()
            .find(|s| close(s))
            .map(|s| s["group"].clone())
            .unwrap_or(json!(format!("G{}", next_group + i + 1)));
        // A shared binding is only proposed across scenes; never join simultaneous
        // readings indirectly through a third occurrence.
        let related = before.iter().find(|s| {
            if s["scene"] == item["scene"]
                || s["role"] != role
                || before
                    .iter()
                    .any(|o| o["param"] == s["param"] && o["scene"] == item["scene"])
            {
                return false;
            }
            if role == "mark" {
                return s["motif"] == item["motif"];
            }
            if role != "text" || s["original"] != item["original"] {
                return false;
            }
            let h = rect(s);
            let similar = (r[3] / h[3]).ln().abs() < 0.31
                && ((r[2] / r[3]) / (h[2] / h[3])).ln().abs() < 0.24;
            let number = s["text"]
                .as_str()
                .unwrap_or("")
                .chars()
                .any(|x| x.is_numeric());
            let contextual = before.iter().any(|o| {
                o["group"] == group
                    && before
                        .iter()
                        .any(|q| q["group"] == s["group"] && o["param"] == q["param"])
            });
            similar
                && (contextual
                    || (!number && s["text"].as_str().unwrap_or("").chars().count() >= 3))
        });
        let key = if let Some(s) = related {
            s["param"].clone()
        } else {
            loop {
                n += 1;
                let key = format!("{role}_{n:02}");
                if keys.insert(key.clone()) {
                    break key.into();
                }
            }
        };
        item["linked"] = related.is_some().into();
        item["group"] = group;
        item["param"] = key;
    }
}
pub fn analyze(
    p: &Project,
    id: &str,
    start: i64,
    end: i64,
    progress: impl FnMut(f64) -> Result<()>,
) -> Result<Value> {
    build(p, id, start, end, false, progress)
}
pub(crate) fn indexed(
    p: &Project,
    id: &str,
    start: i64,
    end: i64,
    progress: impl FnMut(f64) -> Result<()>,
) -> Result<Value> {
    build(p, id, start, end, true, progress)
}
fn build(
    p: &Project,
    id: &str,
    start: i64,
    end: i64,
    indexed_only: bool,
    progress: impl FnMut(f64) -> Result<()>,
) -> Result<Value> {
    let c = p.clip(id)?;
    let window = crate::evidence::Window::new(c, start, end)?;
    if c.warp.is_none() {
        let mut v = analyze_local(p, id, start, end, indexed_only, p, progress)?;
        window.stamp(&mut v);
        return Ok(v);
    }
    let (a, b) = window.film.bounds();
    let mut raw = window.project(p);
    if let Ok(mut cat) = crate::text_index::query(&raw, id, "", None)
        && range(&cat).0 <= a + 1
        && range(&cat).1 >= b - 1
    {
        cat["start"] = a.into();
        cat["end"] = b.into();
        crate::text_index::attach(&mut raw, id, &cat)?;
    }
    let mut result = analyze_local(&raw, id, a, b, indexed_only, p, progress)?;
    crate::evidence::project(&window.film, &window.edit, &mut result)?;
    result["index"] =
        crate::text_index::remap(p, &window.edit, 0, result["index"].take(), "", None)?;
    window.stamp(&mut result);
    Ok(result)
}
fn analyze_local(
    p: &Project,
    id: &str,
    start: i64,
    end: i64,
    indexed_only: bool,
    layout: &Project,
    mut progress: impl FnMut(f64) -> Result<()>,
) -> Result<Value> {
    let c = p.clip(id)?;
    let asset = p.asset(&c.asset)?;
    ensure!(
        c.kind == "video" && c.start <= start && start < end && end <= c.end(),
        "请选择片段内的时段"
    );
    let clock = std::time::Instant::now();
    let cached = crate::text_index::query(p, id, "", None)
        .ok()
        .filter(|v| range(v) == (start, end));
    let reused = cached.is_some();
    ensure!(
        !indexed_only || reused,
        "请先保存覆盖该时段的文字轨道，未调用识别服务"
    );
    let cat = if let Some(k) = cached {
        k
    } else {
        crate::spans::discover(
            p,
            id,
            start,
            end,
            (p.rate().hz() * 0.54).round().max(3.) as i64,
            |f| progress(f * 0.68),
        )?
    };
    let read = clock.elapsed();
    let mut scans = vec![];
    let mut observations = vec![];
    let mut media = Media::linear();
    let ratio = (720. / asset.w.max(asset.h) as f64).min(1.);
    let (w, h) = (
        (asset.w as f64 * ratio).round().max(64.) as u32,
        (asset.h as f64 * ratio).round().max(64.) as u32,
    );
    let mut words = cat["ops"].as_array().cloned().unwrap_or_default();
    words.sort_by_key(|q| range(q).0);
    let mut clips = Vec::<(usize, Film)>::new();
    let mut free = 96usize << 20;
    let mut upcoming = 0;
    let mut cutoff = start;
    let mut origin = start;
    let mut cuts = vec![start];
    let mut events = vec![];
    let mut graph = GraphRuns::default();
    let mut near = Vec::<Value>::new();
    let mut seen = 0;
    let mut deferred = 0;
    // Keep one sequential decoder. Process independent edge and colour
    // observations in small ordered waves, then advance temporal state.
    let wave = rayon::current_num_threads().clamp(2, 12);
    for first in (start..end).step_by(wave) {
        let mut frames = Vec::with_capacity(wave);
        for t in first..end.min(first + wave as i64) {
            let im = media.get(id, asset, c.local(t), p.rate(), w, h)?;
            // A completed title returns its crop budget to the next one.
            // Preserve the catalog's own animation where already fitted.
            while upcoming < words.len() && range(&words[upcoming]).0 - 6 <= t {
                let row = &words[upcoming];
                if !row["anim"].is_array() && row["projected"] != true && row["moving"] != true {
                    clips.push((upcoming, Film::new(std::slice::from_ref(row), w, h)));
                }
                upcoming += 1;
            }
            for (i, f) in &mut clips {
                if t < range(&words[*i]).1 + 6 {
                    f.remaining = free;
                    f.record(t, &im);
                    free = f.remaining;
                }
            }
            frames.push(im);
        }
        let batch: Vec<_> = frames
            .par_iter()
            .map(|im| {
                let sig = Signature::new(im);
                let mut objects = shapes(im);
                windows(im, &mut objects);
                (sig, objects)
            })
            .collect();
        for (sig, objects) in batch {
            scans.push(sig);
            observations.push(objects)
        }
        let done = (first + wave as i64).min(end);
        progress(0.68 + 0.30 * (done - start) as f64 / (end - start) as f64)?;
        if done < end && done - cutoff < 128 {
            continue;
        }
        // A 36-frame dissolve and a four-frame flash must be decidable
        // before opening or closing a shot. Each boundary has one owner.
        let until = if done == end { done } else { done - 48 };
        let (edges, changes) = shots(&scans, origin);
        cuts.extend(
            edges
                .into_iter()
                .filter(|&x| x > start && x >= cutoff && x < until),
        );
        events.extend(changes.into_iter().filter(|e| {
            let t = num(e, "t", range(e).0);
            t >= cutoff && t < until
        }));
        let first_word = words.partition_point(|q| range(q).0 < until);
        near.retain(|q| range(q).1 > cutoff);
        for row in &words[seen..first_word] {
            let (a, b) = range(row);
            if b > cutoff {
                near.push(json!({"start":a,"end":b,"rect":row["rect"],"text":row["text"],"needsReview":row["needsReview"]}))
            }
        }
        seen = first_word;
        graph.advance(
            observations.drain(..(until - cutoff) as usize).collect(),
            cutoff,
            &cuts,
            &near,
        );
        // During incremental discovery the last committed shot is still open.
        // Give the tracker its exclusive bound without creating a false cut.
        cuts.push(until);
        clips.retain(|(i, f)| {
            if done < end && range(&words[*i]).1 + 6 > until && f.cells[0].1 >= range(&words[*i]).1
            {
                return true;
            }
            let cell = &f.cells[0];
            free += cell.3.iter().map(|q| q.grey.len() * 2).sum::<usize>();
            if cell.1 < range(&words[*i]).1 {
                // No evidence for a full fit; expose the exact layer for
                // the continuous tracer instead of fitting a prefix.
                words[*i]["traceSuggested"] = true.into();
                deferred += 1;
            } else {
                f.animate(&mut words[*i], &cuts);
            }
            false
        });
        cuts.pop();
        let left = (until - 48).max(start);
        scans.drain(..(left - origin) as usize);
        origin = left;
        cutoff = until;
        std::thread::yield_now();
    }
    cuts.push(end);
    let mut layers = text_items(words, &cuts, &events);
    let visual = clock.elapsed();
    let runs = graph.finish();
    let mut motifs: Vec<Shape> = vec![];
    for item in &runs {
        let s = &item.shape;
        let a = item.path.first().unwrap().0;
        let b = item.path.last().unwrap().0 + 1;
        let scene = cuts.partition_point(|&x| x <= a);
        let (t, r) = item.path[item.path.len() / 2];
        if std::env::var_os("FRAMEWEFT_PROFILE").is_some() {
            eprintln!(
                "track {a}-{b} {} {:?} {:.3?} {:x}",
                s.frame, s.ink, r, s.mask
            );
        }
        let repeated = runs
            .iter()
            .any(|q| s.alike(&q.shape) && cuts.partition_point(|&x| x <= q.path[0].0) != scene);
        let ratio = (b - a) as f64 / (cuts[scene] - cuts[scene - 1]) as f64;
        let nearby = layers.iter().any(|v| {
            let u = rect(v);
            v["scene"] == scene
                && (mid(u)[0] - mid(r)[0]).abs() < u[2] * 0.5 + 0.12
                && (mid(u)[1] - mid(r)[1]).abs() < 0.14
        });
        let stable = item
            .path
            .iter()
            .filter(|(_, q)| (0..4).all(|i| (q[i] - r[i]).abs() <= 0.0045))
            .count()
            * 5
            >= item.path.len() * 4;
        if s.frame && area(r) < 0.023 {
            continue;
        }
        if !s.frame
            && (!stable
                || ratio < 0.36
                || (!repeated && !(ratio >= 0.65 && nearby))
                || runs.iter().any(|q| {
                    q.shape.frame
                        && q.path[0].0 <= t
                        && q.path.last().unwrap().0 >= t
                        && overlap(r, q.shape.r) > 0.7
                }))
        {
            continue;
        }
        let m = motifs.iter().position(|q| s.alike(q)).unwrap_or_else(|| {
            motifs.push(s.clone());
            motifs.len() - 1
        });
        let role = if s.frame { "inset" } else { "mark" };
        let strong = s.frame || repeated && (nearby || stable);
        layers.push(json!({"role":role,"start":a,"end":b,"scene":scene,"rect":r,"t":t,"motion":if stable{vec![(t,r)]}else{item.path.clone()},"motif":m,"silhouette":format!("{:x}",s.mask),"ink":s.ink,"enabled":strong,"needsReview":!strong,"fit":if s.frame{"contain"}else{"inside"},"confidence":(item.path.len()as f64/(b-a)as f64)*if strong{0.93}else{0.66}}));
    }
    aperture::refine(p, c, (w, h), &cuts, &mut layers, || progress(0.992))?;
    for (i, w) in cuts.windows(2).enumerate() {
        let (a, b) = (w[0], w[1]);
        let mut fade = [0, 0];
        let (mut first, mut last) = (a, b);
        for e in &events {
            if e["kind"] != "dissolve" {
                continue;
            }
            if key(e) == a {
                first = range(e).0;
                fade[0] = range(e).1 - first
            }
            if key(e) == b {
                last = range(e).1;
                fade[1] = last - range(e).0
            }
        }
        layers.push(json!({"role":"shot","scene":i+1,"start":first,"end":last,"t":(a+b)/2,"fade":fade,"fit":"cover","enabled":false,"rect":[0,0,1,1],"confidence":1.0}));
    }
    for i in 0..layers.len() {
        let v = &layers[i];
        let (a, b) = range(v);
        let r = rect(v);
        if v["role"] == "text"
            && layers.iter().enumerate().any(|(j, q)| {
                i != j && q["original"] == v["original"] && range(q).0 < b && range(q).1 > a
            })
        {
            let side = if mid(r)[0] < 0.4 {
                "左"
            } else if mid(r)[0] > 0.6 {
                "右"
            } else if mid(r)[1] < 0.5 {
                "上"
            } else {
                "下"
            };
            let label = format!("{} · {side}", v["original"].as_str().unwrap_or(""));
            layers[i]["label"] = label.into()
        }
    }
    assign(&mut layers, layout);
    for i in 0..layers.len() {
        let v = &layers[i];
        if v["role"] != "text" {
            continue;
        }
        let group = layers
            .iter()
            .filter(|q| q["role"] == "text" && q["group"] == v["group"])
            .map(rect)
            .collect::<Vec<_>>();
        if group.len() < 2 {
            continue;
        }
        let mut best = (0.016, "center");
        for (j, k) in [(0.5, "center"), (0., "left"), (1., "right")] {
            let mut lo = 1f64;
            let mut hi = 0f64;
            for r in &group {
                let x = r[0] + j * r[2];
                lo = lo.min(x);
                hi = hi.max(x);
            }
            let error = hi - lo;
            if error + 0.0015 < best.0 {
                best = (error, k)
            }
        }
        layers[i]["align"] = best.1.into();
    }
    for v in &mut layers {
        if v["role"] == "text" {
            continue;
        }
        let t = key(v);
        if let Some(k) = events
            .iter()
            .find(|e| e["kind"] == "flash" && range(e).0 <= t && t < range(e).1)
        {
            v["t"] = (range(k).0 - 4).max(range(v).0).into();
        }
    }
    let elapsed = clock.elapsed();
    Ok(
        json!({"op":"reconstruct","id":id,"base":p.revision,"start":start,"end":end,"cuts":cuts,"events":events,"reused":reused,"traceSuggested":deferred,"ms":[read.as_millis(),(visual-read).as_millis(),(elapsed-visual).as_millis()],"layers":layers,"index":cat}),
    )
}
// Paired straight runs cover borderless inserts as well as cases where a
// white surround is connected to the scene. Confirm both perpendicular sides.
fn windows(im: &RgbaImage, out: &mut Vec<Shape>) {
    let (w, h) = (im.width() as usize, im.height() as usize);
    let data = im.as_raw();
    let edge = |i: usize, d: usize| rgbdist(&data[4 * (i - d)..], &data[4 * i..]);
    let mut lines = vec![];
    for y in 1..h {
        let mut l = 0;
        let mut last = 0;
        let mut sum = 0;
        for x in 1..w {
            let i = y * w + x;
            let d = edge(i, w) as i32;
            if d > 13
                && (y < 2
                    || y + 1 == h
                    || d * 3 > 2 * (edge(i - w, w) as i32 + edge(i + w, w) as i32))
            {
                last = x;
                sum += 1;
            }
            if x - last >= 7 || x + 1 == w {
                if last > l + w / 11 && sum * 2 > last - l {
                    lines.push((y, l, last + 1));
                }
                l = x + 1;
                sum = 0;
            }
        }
    }
    for (i, &(u, l, r)) in lines.iter().enumerate() {
        if r - l > w * 4 / 5 {
            continue;
        }
        for &(b, ll, rr) in &lines[i + 1..] {
            if b - u < h / 10 || b - u > h * 4 / 5 || l.abs_diff(ll) + r.abs_diff(rr) > 36 {
                continue;
            }
            let side = |x: usize| {
                (x.saturating_sub(12).max(1)..(x + 13).min(w))
                    .map(|q| {
                        let score = (u..b).filter(|&y| edge(y * w + q, 1) > 15).count();
                        (score, q)
                    })
                    .max()
                    .unwrap_or_default()
            };
            let (a, x) = side((l + ll) / 2);
            let (c, z) = side((r + rr) / 2);
            if a.min(c) * 2 < (b - u) || x >= z {
                continue;
            }
            let p = norm(x, u, z, b, w, h);
            if let Some(o) = out.iter_mut().find(|s| s.frame && overlap(s.r, p) > 0.8) {
                if (area(p) / area(o.r)) > 0.89 && area(p) < area(o.r) {
                    o.r = p
                }
            } else {
                out.push(Shape {
                    frame: true,
                    ink: [0; 3],
                    mask: 0,
                    r: p,
                });
            }
        }
    }
}
// A bounded strip cache, not a video-sized RGB frame list. Retain a
// margin around the observed path for scale changes and weak fades.
struct Crop {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    grey: Vec<i16>,
}
impl Crop {
    fn at(&self, x: i32, y: i32) -> i16 {
        let (x, y) = (x - self.x, y - self.y);
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            return 0;
        }
        self.grey[(y * self.w + x) as usize]
    }
}
pub(crate) struct Film {
    w: f64,
    h: f64,
    remaining: usize,
    cells: Vec<(i64, i64, [i32; 4], Vec<Crop>)>,
}
impl Film {
    pub(crate) fn new(items: &[Value], w: u32, h: u32) -> Self {
        let (w, h) = (w as f64, h as f64);
        let cells = items
            .iter()
            .map(|v| {
                let (a, b) = range(v);
                let r = rect(v);
                let (x, y, dx, dy) = (r[0] * w, r[1] * h, r[2] * w, r[3] * h);
                let pad = (dx * 0.46).clamp(18., 90.);
                (
                    a - 6,
                    b + 6,
                    [
                        (x - pad).max(0.) as i32,
                        (y - dy * 0.9).max(0.) as i32,
                        (x + dx + pad).min(w) as i32,
                        (y + dy * 1.9).min(h) as i32,
                    ],
                    vec![],
                )
            })
            .collect();
        Self {
            w,
            h,
            remaining: 96 << 20,
            cells,
        }
    }
    fn record(&mut self, t: i64, im: &RgbaImage) {
        self.record_with(t, |x, y| {
            let p = im.get_pixel(x, y);
            (p[0] as i16 + 2 * p[1] as i16 + p[2] as i16) / 4
        });
    }
    pub(crate) fn record_with(&mut self, t: i64, pixel: impl Fn(u32, u32) -> i16) {
        for (start, end, [x, y, r, b], list) in &mut self.cells {
            if t < *start || t >= *end {
                continue;
            }
            if list.is_empty() {
                *start = t
            }
            let (w, h) = (*r - *x, *b - *y);
            let n = (w * h) as usize;
            if self.remaining < n * 2 {
                *end = t;
                continue;
            }
            self.remaining -= n * 2;
            let mut grey = Vec::with_capacity(n);
            for j in *y..*b {
                for i in *x..*r {
                    grey.push(pixel(i as u32, j as u32))
                }
            }
            list.push(Crop {
                x: *x,
                y: *y,
                w,
                h,
                grey,
            });
        }
    }
    pub(crate) fn animate(&self, v: &mut Value, cuts: &[i64]) {
        if v["projected"] == true {
            return;
        }
        let (a, b) = range(v);
        let t = key(v);
        let r = rect(v);
        let (cx, cy) = (
            (mid(r)[0] * self.w).round() as i32,
            (mid(r)[1] * self.h).round() as i32,
        );
        let (w, h) = ((r[2] * self.w / 2.) as i32, (r[3] * self.h / 2.) as i32);
        if w < 7 || h < 5 || b - a < 6 {
            return;
        }
        let get = |f: i64| {
            self.cells
                .iter()
                .filter_map(|(s, _, _, z)| z.get((f - *s) as usize))
                .find(|im| {
                    cx - w >= im.x && cy - h >= im.y && cx + w < im.x + im.w && cy + h < im.y + im.h
                })
        };
        let Some(im) = get(t) else { return };
        // Signed contrast pairs give both evidence of alignment (cosine)
        // and a photometric estimate of opacity (regression slope).
        let mut pairs = vec![];
        for y in (-h..h).step_by(2) {
            for x in (-w..w).step_by(2) {
                for (i, j) in [(3, 0), (0, 3)] {
                    let z = im.at(cx + x, cy + y) - im.at(cx + x + i, cy + y + j);
                    if z.abs() >= 37 {
                        pairs.push((x, y, x + i, y + j, z))
                    }
                }
            }
        }
        if pairs.len() < 35 {
            return;
        }
        pairs.sort_by_key(|u| -u.4.abs());
        pairs.truncate(470);
        let layout = |scale: f64| {
            let s = |x: i32| (x as f64 * scale).round() as i32;
            pairs
                .iter()
                .map(|&(l, u, r, b, z)| (s(l), s(u), s(r), s(b), z as f64))
                .collect::<Vec<_>>()
        };
        let scene = cuts.partition_point(|&q| q <= t);
        let mut track = vec![(t, [0., 0., 1., 1.])];
        let mut weak = 0;
        for sign in [-1, 1] {
            let mut f = t;
            let (mut x, mut y, mut zoom) = (cx, cy, 1.);
            let mut vx = 0;
            let mut vy = 0;
            loop {
                f += sign;
                if f < cuts[scene - 1].max(a - 6) || f >= cuts[scene].min(b + 6) {
                    break;
                }
                let Some(frame) = get(f) else { break };
                let rate = |px, py, pts: &[(i32, i32, i32, i32, f64)], limit| {
                    let (mut ab, mut aa, mut bb) = (0., 0., 0.);
                    for &(l, u, r, b, z) in pts.iter().take(limit) {
                        let q = (frame.at(px + l, py + u) - frame.at(px + r, py + b)) as f64;
                        ab += z * q;
                        aa += z * z;
                        bb += q * q;
                    }
                    (ab / ((aa * bb).sqrt() + 0.01), ab / (aa + 0.01))
                };
                let pts = layout(zoom);
                let (score, gain) = rate(x, y, &pts, 500);
                let mut best = (score, gain, x, y, zoom);
                if score < 0.89 {
                    for ds in [0., -0.023, 0.023, -0.046, 0.046] {
                        let scale = zoom + ds;
                        if !(0.55..1.7).contains(&scale) {
                            continue;
                        }
                        let pts = layout(scale);
                        for px in x + vx - 5..=x + vx + 5 {
                            for py in y + vy - 3..=y + vy + 3 {
                                if rate(px, py, &pts, 45).0 < best.0 - 0.12 {
                                    continue;
                                }
                                let (s, g) = rate(px, py, &pts, 500);
                                if s > best.0 + 0.009 {
                                    best = (s, g, px, py, scale)
                                }
                            }
                        }
                    }
                }
                if best.0 < 0.43 || best.1 < 0.075 {
                    if a < f - 2 && f + 2 < b {
                        weak += 1
                    }
                    break;
                }
                vx = (best.2 - x).clamp(-7, 7);
                vy = (best.3 - y).clamp(-5, 5);
                x = best.2;
                y = best.3;
                zoom = best.4;
                let opacity = if best.1 > 0.88 { 1. } else { best.1 };
                track.push((
                    f,
                    [
                        (x - cx) as f64 / self.w,
                        (y - cy) as f64 / self.h,
                        zoom,
                        opacity,
                    ],
                ));
            }
        }
        track.sort_by_key(|q| q.0);
        if weak > 0 || track.len() as i64 + 3 < b - a {
            return;
        }
        let lo = track[0].0;
        let hi = track.last().unwrap().0 + 1;
        // Only extend into weak fades. Never overwrite another indexed value.
        if track
            .iter()
            .filter(|(_, q)| q[0] != 0. || q[1] != 0. || q[2] != 1. || q[3] < 0.86)
            .count()
            < 2
        {
            return;
        }
        let fades = track
            .iter()
            .take(4)
            .chain(track.iter().rev().take(4))
            .filter(|(_, q)| q[3] < 0.76)
            .count()
            >= 2;
        if fades {
            v["start"] = lo.into();
            v["end"] = hi.into();
        } else {
            track.retain(|(f, _)| *f >= a && *f < b);
            for q in &mut track {
                q.1[3] = 1.
            }
        }
        v["anim"] = json!(track);
    }
}
