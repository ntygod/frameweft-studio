//! Source time is expressed in project-frame units, never in decoder ordinals.
//! A trim moves the window into an immutable curve. It never refits the curve.
use crate::{captiming as ct, model::*};
use anyhow::{Result, ensure};
pub use frameweft_core::retime::{Binding, Curve, PassCut, Sampling};
use serde::Deserialize;
use std::sync::Arc;

/// Original time and the exclusive source edge. Both are expressed
/// in rational project-frame units, not decoder frame numbers.
#[derive(Clone, Copy)]
pub(crate) struct ReadAt {
    pub time: f64,
    pub end: f64,
    pub reverse: bool,
    pub sampling: Sampling,
    pub hold: bool,
}
/// Report in the same output frames as playback. One source measurement
/// can cover a long hold, or be skipped entirely at fast rates.
pub(crate) struct Exposure<'a, T> {
    pub runs: Vec<([i64; 2], &'a T)>,
    pub lost: Vec<[i64; 2]>,
    pub review: Vec<[i64; 2]>,
    pub count: i64,
}
impl<T> Exposure<'_, T> {
    pub fn visible(&self) -> impl Iterator<Item = (i64, &T)> {
        self.runs
            .iter()
            .flat_map(|([l, r], h)| (*l..*r).map(move |t| (t, *h)))
    }
}
pub(crate) fn exposure<'a, T>(
    c: &Clip,
    hits: &'a [T],
    f: impl Fn(&T) -> i64,
    weak: impl Fn(&T) -> bool,
) -> Exposure<'a, T> {
    let mut out = Exposure {
        runs: vec![],
        lost: vec![],
        review: vec![],
        count: 0,
    };
    let mut next = c.start;
    let runs = c.passes();
    let mut idx = 0;
    for [left, right] in c.visible_ranges() {
        if next < left {
            out.lost.push([next, left]);
            next = left;
        }
        while idx < runs.len() && runs[idx].1 <= left {
            idx += 1;
        }
        for &(a, b, rev) in runs[idx..].iter().take_while(|v| v.0 < right) {
            let (a, b) = (a.max(left), b.min(right));
            if b <= a {
                continue;
            }
            let edge = |s: i64| {
                if c.warp.is_none() {
                    return (c.start + s - c.offset).clamp(a, b);
                }
                let (mut l, mut r) = (a, b);
                while l < r {
                    let t = (l + r) / 2;
                    if if rev { c.local(t) > s } else { c.local(t) < s } {
                        l = t + 1
                    } else {
                        r = t
                    }
                }
                l
            };
            let (x, y) = (c.local(a), c.local(b - 1));
            let part = &hits[hits.partition_point(|h| f(h) < x.min(y))
                ..hits.partition_point(|h| f(h) <= x.max(y))];
            for i in 0..part.len() {
                let h = &part[if rev { part.len() - 1 - i } else { i }];
                let source = f(h);
                let (l, r) = (edge(source), edge(source + if rev { -1 } else { 1 }));
                if l >= r {
                    continue;
                }
                if next < l {
                    out.lost.push([next, l]);
                }
                if weak(h) {
                    if let Some(last) = out.review.last_mut()
                        && last[1] == l
                    {
                        last[1] = r
                    } else {
                        out.review.push([l, r]);
                    }
                }
                next = r;
                out.count += r - l;
                out.runs.push(([l, r], h));
            }
        }
    }
    if next < c.end() {
        out.lost.push([next, c.end()]);
    }
    out
}

impl Clip {
    pub fn linked(&self, base: &Clip) -> bool {
        if !self.parent.is_empty() {
            return self.parent == base.id;
        }
        if self.kind != "cutout" || self.asset != base.asset || base.kind != "video" {
            return false;
        }
        if let Some(b) = &self.binding {
            return b.video == base.id;
        }
        !self.origin.is_empty()
            && (self.origin == base.id || self.origin == base.origin)
            && base.start <= self.start
            && base.end() >= self.end()
            && self.local(self.start) == base.local(self.start)
    }
    /// An edit made *after* retiming needs the same clock as one projected
    /// from the original. On a return leg its local poses run below zero;
    /// unbound media clocks clamp negatives, which would freeze every pose.
    pub(crate) fn inherit_clock(&mut self, parent: &Clip) {
        let Some(w) = &parent.warp else { return };
        if self.warp.is_some() || self.len <= 0 {
            return;
        }
        let bias = (self.offset - parent.local(self.start)) as f64;
        let (lo, hi) = parent.source_window(self.start, self.end());
        let cuts = w.turning().then(|| {
            [
                (self.start > parent.start).then(|| w.fence(parent.raw(self.start), 0.)),
                (self.end() < parent.end()).then(|| w.fence(parent.raw(self.end()), 0.)),
            ]
        });
        self.binding = Some(Binding {
            video: parent.id.clone(),
            first: lo as f64,
            last: hi as f64,
            bias,
            cuts,
        });
        self.warp = Some(if bias == 0. {
            w.clone()
        } else {
            w.shifted(bias)
        });
        self.offset = parent.raw(self.start);
    }
    pub fn project_source(&mut self, old: &Clip, new: &Clip) {
        let bind = self.binding.clone().unwrap_or_else(|| {
            let (a, b) = old.extent(self.start, self.end());
            let (first, last) = if (a - b).abs() < 1e-7 {
                let f = old.local(self.start) as f64;
                (f, f + 1.)
            } else {
                (a.min(b), a.max(b))
            };
            Binding {
                video: old.id.clone(),
                first,
                last,
                bias: self.edge(self.start) - old.edge(self.start),
                cuts: None,
            }
        });
        let (mut l, mut r) = new.interval(bind.first, bind.last);
        if let Some([a, b]) = bind.cuts {
            let time = |cut: PassCut| {
                let raw = new.warp.as_ref().map_or_else(
                    || {
                        if cut.run == 0 {
                            cut.source.round() as i64
                        } else {
                            new.offset + new.len
                        }
                    },
                    |w| w.crossing(cut),
                );
                (new.start - new.offset)
                    .saturating_add(raw)
                    .clamp(new.start, new.end())
            };
            let lo = a.map_or(new.start, time);
            let hi = b.map_or(new.end(), time).max(lo);
            l = l.clamp(lo, hi);
            r = r.clamp(lo, hi);
            if l < r && new.warp.is_some() {
                let mut part = new.clone();
                part.offset = new.raw(l);
                part.start = l;
                part.len = r - l;
                (l, r) = part.interval(bind.first, bind.last);
            }
        }
        self.start = l;
        self.len = (r - l).max(0);
        self.warp = if let Some(w) = &new.warp {
            self.offset = new.raw(l);
            Some(if bind.bias.abs() < 1e-7 {
                w.clone()
            } else {
                w.shifted(bind.bias)
            })
        } else if bind.bias.fract().abs() > 1e-7 {
            self.offset = l - new.start;
            Some(new.curve().shifted(bind.bias))
        } else {
            self.offset = new.raw(l) + bind.bias.round() as i64;
            None
        };
        self.binding = Some(Binding {
            video: new.id.clone(),
            ..bind
        });
    }
    pub fn handle(&self, t: i64) -> i64 {
        t.clamp(self.start, self.start + (self.len - 1).max(0))
    }
}

impl Clip {
    pub fn raw(&self, t: i64) -> i64 {
        self.offset + t - self.start
    }
    pub fn edge(&self, t: i64) -> f64 {
        let x = self.raw(t) as f64;
        self.warp.as_ref().map_or(x, |w| w.sample(x).0)
    }
    pub(crate) fn sample_in(&mut self, t: i64, dt: f64, reverse: bool) {
        let at = self.read_at(t);
        let k = t + if dt < 0. { -1 } else { 1 };
        let mut pos = self.position(t);
        if dt.abs() < 1e-7 || !self.active(k) {
            // At an integer child tick use the exact picture the editor
            // would show there. Do not interpolate a future PTS merely
            // because the outer sequence is being decoded in reverse.
            self.subframe = Some((
                t,
                at.map_or(pos, |v| v.time),
                at.map_or(pos, |v| v.end),
                reverse ^ at.is_some_and(|v| v.reverse),
                at.map_or(Sampling::Nearest, |v| v.sampling),
            ));
            return;
        }
        let end = at.map_or((self.offset + self.len) as f64, |v| v.end);
        if self.active(k) {
            pos += (self.position(k) - pos) * dt.abs();
        }
        self.subframe = Some((
            t,
            pos,
            end,
            reverse ^ at.is_some_and(|v| v.reverse),
            at.map_or(Sampling::Flow, |v| v.sampling),
        ));
    }
    pub fn position(&self, t: i64) -> f64 {
        if let Some((f, pos, ..)) = self.subframe
            && t == f
        {
            return pos;
        }
        if let Some(c) = &self.warp {
            // Reverse the discrete sampling instants, not the continuous
            // clock minus one source frame (wrong for non-unit rates).
            let (x, max, _) = c.instant(self.raw(t));
            let value = x.min(max - 1.);
            // Before its visibility window a linked layer can have a
            // negative local time. Clamping it would expose key zero.
            return if self.binding.is_some() {
                value
            } else {
                value.max(0.)
            };
        }
        self.raw(t) as f64
    }
    pub(crate) fn read_at(&self, t: i64) -> Option<ReadAt> {
        if let Some((f, time, end, reverse, sampling)) = self.subframe
            && t == f
        {
            return Some(ReadAt {
                time,
                end,
                reverse,
                sampling,
                hold: false,
            });
        }
        let w = self.warp.as_ref()?;
        let (at, last, dir) = w.instant(self.raw(t));
        // Position() clamps to the last project frame for discrete tracking
        // data. The decoder can still have real pictures in that final frame.
        let time = if at >= last - 1e-8 {
            self.position(t)
        } else {
            at
        };
        Some(ReadAt {
            time: time.max(0.),
            end: last,
            reverse: dir < 0,
            sampling: w.sampling,
            hold: dir == 0 || t + 1 < self.end() && self.position(t + 1) == time,
        })
    }
    pub(crate) fn picture_key(&self, t: i64) -> (u64, u64, Option<Sampling>) {
        self.read_at(t).map_or((self.raw(t) as u64, 0, None), |r| {
            (r.time.to_bits(), r.end.to_bits(), Some(r.sampling))
        })
    }
    pub fn source_window(&self, l: i64, r: i64) -> (i64, i64) {
        if l >= r {
            let f = self.local(l);
            return (f, f);
        }
        if self.warp.is_none() {
            return (self.raw(l), self.raw(r));
        }
        let (a, b) = self.extent(l, r);
        let from = ((a.min(b) + 1e-7).floor() as i64)
            .min(self.local(l))
            .min(self.local(r - 1));
        (
            from,
            ((a.max(b) - 1e-7).ceil() as i64)
                .max(from + 1)
                .max(self.local(l) + 1)
                .max(self.local(r - 1) + 1),
        )
    }
    pub fn blend_at(&self, t: i64) -> Option<(i64, i64, f64)> {
        if self.warp.as_ref()?.sampling != Sampling::Flow {
            return None;
        }
        let n = self.position(t);
        let f = n.floor();
        let k = n - f;
        if !(0.001..0.999).contains(&k) {
            return None;
        }
        Some((f as i64, f as i64 + 1, k))
    }
    pub fn bounds(&self) -> (i64, i64) {
        self.source_window(self.start, self.end())
    }
    pub fn local(&self, t: i64) -> i64 {
        if self.warp.is_none() && self.subframe.is_none() {
            self.raw(t)
        } else {
            (self.position(t) + 0.5).floor() as i64
        }
    }
    pub fn time_edge(&self, source: f64) -> f64 {
        (self.start - self.offset) as f64
            + self.warp.as_ref().map_or(source, |w| {
                w.invert_window(source, self.offset, self.offset + self.len)
            })
    }
    pub fn timeline(&self, local: i64) -> i64 {
        if self.warp.is_none() {
            return self.start + local - self.offset;
        }
        let raw = self.time_edge(local as f64).round() as i64;
        let approx = raw - i64::from(raw > self.start && self.edge(raw) < self.edge(raw - 1));
        let first = self.handle(approx);
        if self.local(first) == local {
            first
        } else if self.active(first + 1) && self.local(first + 1) == local {
            first + 1
        } else {
            approx
        }
    }
    pub fn reversed(&self) -> bool {
        self.warp.as_ref().is_some_and(|w| w.backwards())
    }
    /// Time intervals are half-open, in the containing timeline. A visit
    /// includes contiguous held frames. Never span the gap between visits.
    pub fn visits(&self, l: f64, r: f64) -> Vec<[i64; 2]> {
        let mut hits: Vec<[i64; 2]> = Vec::new();
        if l >= r || self.len == 0 {
            return hits;
        }
        for (a, b, rev) in self.passes() {
            let edge = |f: f64| {
                let (mut lo, mut hi) = (a, b);
                while lo < hi {
                    let t = (lo + hi) / 2;
                    if (self.position(t) < f - 1e-7) != rev {
                        lo = t + 1
                    } else {
                        hi = t
                    }
                }
                lo
            };
            let (x, y) = if rev {
                (edge(r), edge(l))
            } else {
                (edge(l), edge(r))
            };
            if x < y {
                if let Some(prev) = hits.last_mut()
                    && prev[1] == x
                {
                    prev[1] = y
                } else {
                    hits.push([x, y])
                }
            }
        }
        hits
    }
    pub fn clock_sections(&self) -> Vec<(i64, i64, i8, f64)> {
        let Some(w) = &self.warp else { return vec![] };
        let start = self.start - self.offset;
        w.legs()
            .into_iter()
            .filter_map(|(x, y, d)| {
                let a = (start + x).max(self.start);
                let b = (start + y).min(self.end());
                (a < b).then(|| (a, b, d, w.instant(a - start).1))
            })
            .collect()
    }
    pub fn passes(&self) -> Vec<(i64, i64, bool)> {
        let start = self.start - self.offset;
        self.warp.as_ref().map_or_else(
            || vec![(self.start, self.end(), false)],
            |w| {
                w.legs()
                    .into_iter()
                    .filter_map(|(x, y, d)| {
                        let a = (start + x).max(self.start);
                        let b = (start + y).min(self.end());
                        (a < b).then_some((a, b, d < 0))
                    })
                    .collect()
            },
        )
    }
    // Neighbouring *presented* frames bracketing source controls on each
    // monotonic leg. Do not lose a corner to fast playback or reverse its
    // tangent, and do not expand a long hold to one knot per frame.
    pub(crate) fn control_times<T>(
        &self,
        x: i64,
        y: i64,
        src: &[(i64, T)],
    ) -> std::collections::BTreeSet<i64> {
        let mut samples = std::collections::BTreeSet::new();
        for (l, r, back) in self.passes() {
            let (l, r) = (l.max(x), r.min(y));
            if l >= r {
                continue;
            }
            samples.extend([l, r - 1]);
            let (aa, bb) = (self.local(l), self.local(r - 1));
            let lo = src.partition_point(|k| k.0 < aa.min(bb));
            let hi = src.partition_point(|k| k.0 <= aa.max(bb));
            for (t, _) in &src[lo..hi] {
                let (mut lo, mut hi) = (l, r);
                while lo < hi {
                    let mid = (lo + hi) / 2;
                    if (self.position(mid) < *t as f64) != back {
                        lo = mid + 1
                    } else {
                        hi = mid
                    }
                }
                if lo < r {
                    samples.insert(lo);
                }
                if l < lo {
                    samples.insert(lo - 1);
                }
            }
        }

        if let Some(w) = &self.warp {
            for &(a, ..) in &w.knots {
                let f = self.start - self.offset + a;
                if x < f && f < y {
                    samples.extend([f - 1, f]);
                }
            }
        }
        samples
    }
    pub fn visible_ranges(&self) -> Vec<[i64; 2]> {
        if let Some(b) = &self.binding
            && self.warp.is_some()
        {
            return self.visits(b.first + b.bias, b.last + b.bias);
        }
        if self.len > 0 {
            vec![[self.start, self.end()]]
        } else {
            vec![]
        }
    }
    /// Timeline runs with observations. A clip can be active on both
    /// sides of a tracking gap, including on repeated or reversed visits.
    pub fn observed_ranges(&self) -> Vec<[i64; 2]> {
        use crate::ranges::{intersect, push, union};
        fn tracked<T>(c: &Clip, hits: &[T], frame: impl Fn(&T) -> i64) -> Vec<[i64; 2]> {
            let mut out = vec![];
            if c.warp.is_none() {
                let first = hits.partition_point(|hit| frame(hit) < c.offset);
                for hit in &hits[first..] {
                    let t = c.start + (frame(hit) - c.offset);
                    if t >= c.end() {
                        break;
                    }
                    push(&mut out, [t, t + 1]);
                }
            } else {
                for (span, _) in exposure(c, hits, frame, |_| false).runs {
                    push(&mut out, span);
                }
            }
            out
        }
        if self.len <= 0 {
            return vec![];
        }
        if let Some(plane) = &self.plane {
            return tracked(self, &plane.frames, |hit| hit.f);
        }
        if let Some(words) = &self.type_track {
            return tracked(self, words, |hit| hit.f);
        }
        if let Some(rig) = &self.rig {
            return tracked(self, &rig.frames, |hit| hit.f);
        }
        let visible = self.visible_ranges();
        if self.coverage.is_empty() || !matches!(self.kind.as_str(), "patch" | "cutout") {
            return visible;
        }
        let runs = self
            .coverage
            .iter()
            .flat_map(|[a, b]| self.visits(*a as f64 - 0.5, *b as f64 - 0.5))
            .collect();
        intersect(&visible, &union(runs))
    }
    pub fn visit_at(&self, local: i64, near: i64) -> i64 {
        let f = local as f64;
        self.visits(f - 0.5, f + 0.5)
            .into_iter()
            .map(|[l, r]| near.clamp(l, r - 1))
            .min_by_key(|&t| t.abs_diff(near))
            .unwrap_or_else(|| self.timeline(local))
    }
    pub fn extent(&self, l: i64, r: i64) -> (f64, f64) {
        let (a, b) = (self.edge(l), self.edge(r));
        let (mut lo, mut hi) = (a.min(b), a.max(b));
        if let Some(w) = &self.warp {
            for &(k, s, _, _) in &w.knots[w.knots.partition_point(|k| k.0 <= self.raw(l))..] {
                if k >= self.raw(r) {
                    break;
                }
                lo = lo.min(s);
                hi = hi.max(s);
            }
        }
        (lo, hi)
    }
    pub fn interval(&self, l: f64, r: f64) -> (i64, i64) {
        if self.warp.is_none() {
            let at = |v: f64| {
                ((v - 1e-7).ceil() as i64 + self.start - self.offset).clamp(self.start, self.end())
            };
            return (at(l), at(r));
        }
        let a = self.visits(l, r);
        if let (Some(x), Some(y)) = (a.first(), a.last()) {
            (x[0], y[1])
        } else {
            let t = (self.time_edge(l).round() as i64).clamp(self.start, self.end());
            (t, t)
        }
    }
    pub fn time_key(&self) -> String {
        self.warp
            .as_deref()
            .and_then(|w| serde_json::to_string(w).ok())
            .unwrap_or_default()
    }
    pub fn curve(&self) -> Curve {
        if let Some(w) = &self.warp {
            return w.part(self.offset, self.offset + self.len);
        }
        Curve {
            knots: vec![
                (0, self.offset as f64, 1., 1.),
                (self.len, (self.offset + self.len) as f64, 1., 1.),
            ],
            smooth: true,
            sampling: Sampling::Flow,
        }
    }
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct Retime {
    speed: Option<f64>,
    duration: Option<i64>,
    reverse: Option<bool>,
    reset: bool,
    source_in: Option<f64>,
    source_out: Option<f64>,
    pins: Vec<(i64, f64)>,
    smooth: Option<bool>,
    sampling: Option<Sampling>,
    hold: Option<(i64, i64)>,
    ripple: bool,
    follow: bool,
    exclude_tracks: Vec<i64>,
}
pub const HELP: &str = "retime: id + change {speed:positive absolute rate or duration:output frames, sourceIn?,sourceOut? (ascending source edges in project frames),reverse?,sampling:nearest|flow, pins?:[[output offset,absolute source edge],...] includes both ends, smooth?, hold?:[absolute playhead,extra frames], reset?, follow?:also contained layers and captions, ripple?:shift subsequent clips, excludeTracks?:[]}. Output pins strictly increasing. Source edges can turn, repeat or hold. Follow wraps independent layers into one editable sequence for a return trip.";
impl Retime {
    fn build(&self, c: &Clip) -> Result<Option<Arc<Curve>>> {
        let mut old = c.curve();
        let sampler = self.sampling.unwrap_or(old.sampling);
        let smooth = self.smooth.unwrap_or(old.smooth);
        let (a, b) = old.range();
        let lo = self.source_in.unwrap_or(a.min(b));
        let hi = self.source_out.unwrap_or(a.max(b));
        let reverse = self.reverse.unwrap_or(old.backwards()) && !self.reset;
        ensure!(
            self.speed.is_none() || self.duration.is_none(),
            "选择速度或时长之一"
        );
        let explicit = self.speed.is_some()
            || self.duration.is_some()
            || self.source_in.is_some()
            || self.source_out.is_some()
            || self.reset;
        ensure!(
            explicit as u8 + (!self.pins.is_empty()) as u8 + self.hold.is_some() as u8 <= 1,
            "速度、曲线和插入定格请分步设置"
        );
        if !self.pins.is_empty() {
            old = Curve::fit(&self.pins, smooth, sampler)?;
        } else if let Some((t, len)) = self.hold {
            ensure!(
                c.active(t) && (1..=20_000_000).contains(&len),
                "请在片段内插入定格"
            );
            old.freeze(t - c.start + i64::from(c.edge(t + 1) < c.edge(t)), len)?
        } else if explicit {
            let v = if self.reset {
                1.
            } else {
                self.speed.unwrap_or(1.)
            };
            ensure!(
                (0.01..=64.).contains(&v) && hi >= lo && lo >= 0.,
                "无效速度或源入出点"
            );
            if !self.reset && old.knots.len() > 2 && hi > lo && b > a {
                // Scale the output clock and source range independently.
                // Speed edits must not erase a pause or a return journey.
                let travel = old.distance() * (hi - lo) / (b - a);
                let d = self
                    .duration
                    .unwrap_or_else(|| ((travel / v).round() as i64).max(1));
                let n = old.knots.len() as i64;
                ensure!(
                    d >= n - 1 && d <= 20_000_000,
                    "时长过短，无法保留全部时间锚点"
                );
                let mut points = Vec::with_capacity(n as usize);
                let mut last = -1;
                for (i, k) in old.knots.iter().enumerate() {
                    let at = (k.0 as f64 * d as f64 / old.end() as f64).round() as i64;
                    last = at.clamp(last + 1, d - (n - 1 - i as i64));
                    points.push((last, lo + (k.1 - a) * (hi - lo) / (b - a)));
                }
                if reverse != old.backwards() {
                    points.reverse();
                    for x in &mut points {
                        x.0 = d - x.0
                    }
                }
                old = Curve::fit(&points, smooth, sampler)?;
            } else {
                let d = self
                    .duration
                    .unwrap_or_else(|| (((hi - lo) / v).round() as i64).max(1));
                let (l, r) = if reverse { (hi, lo) } else { (lo, hi) };
                old = Curve::fit(&[(0, l), (d, r)], smooth, sampler)?;
            }
        } else {
            if reverse != old.backwards() {
                let end = old.end();
                old.knots.reverse();
                for k in &mut old.knots {
                    *k = (end - k.0, k.1, -k.3, -k.2)
                }
            }
            if smooth != old.smooth {
                old = Curve::fit(
                    &old.knots.iter().map(|k| (k.0, k.1)).collect::<Vec<_>>(),
                    smooth,
                    sampler,
                )?;
            }
        }
        old.sampling = sampler;
        old.check()?;
        if self.reset
            && (hi - lo - ((hi - lo).round())).abs() < 1e-8
            && (lo - lo.round()).abs() < 1e-8
            && hi > lo
        {
            return Ok(None);
        }
        Ok(Some(Arc::new(old)))
    }
    pub fn apply(self, p: &mut Project, id: &str) -> Result<()> {
        let rate = p.rate();
        let old = p.clip(id)?.clone();
        ensure!(
            matches!(old.kind.as_str(), "video" | "audio" | "compound"),
            "请选择一段原视频或音频"
        );
        let mut new = old.clone();
        // Switching preview quality must not shrink the handles of a slice,
        // move captions around a hold or change the WSOLA block clock.
        let preserve = self.pins.is_empty()
            && !self.reset
            && self.hold.is_none()
            && self.source_in.is_none()
            && self.source_out.is_none()
            && self.speed.is_none()
            && self.duration.is_none()
            && self
                .smooth
                .is_none_or(|s| old.warp.as_ref().is_none_or(|w| w.smooth == s));
        let quality_only = preserve && self.reverse.is_none_or(|r| r == old.reversed());
        let flip = preserve && !quality_only && old.warp.is_some();
        if flip {
            let w = Arc::make_mut(new.warp.as_mut().unwrap());
            let len = w.end();
            w.knots.reverse();
            for k in &mut w.knots {
                *k = (len - k.0, k.1, -k.3, -k.2);
            }
            w.sampling = self.sampling.unwrap_or(w.sampling);
            new.offset = len - old.offset - old.len;
        } else if !quality_only {
            new.warp = self.build(&old)?;
        }
        let (a, b) = (old.edge(old.start), old.edge(old.end()));
        if !quality_only && !flip {
            if let Some(w) = &new.warp {
                new.len = w.end();
                new.offset = 0
            } else {
                let (l, h) = old.extent(old.start, old.end());
                let lo = self.source_in.unwrap_or(l);
                let hi = self.source_out.unwrap_or(h);
                new.offset = lo.round() as i64;
                new.len = (hi - lo).round() as i64;
            }
        }
        let delta = new.len - old.len;
        p.check_clip(&new)?;
        let source_frames = p.source_len(&new)? as f64;
        let (first, last) = new.extent(new.start, new.end());
        ensure!(
            first.min(last) >= -1e-7
                && first.max(last) <= source_frames + 1e-7
                && first.min(last) < source_frames,
            "源入出点超出素材范围"
        );
        let (s0, s1) = (first, last);
        let (lo, hi) = (s0.min(s1), s0.max(s1));
        let in_window = |s: f64| s >= lo - 1e-7 && s <= hi + 1e-7;
        let shift = |x: i64| {
            if x == old.start && (a - if old.reversed() { hi } else { lo }).abs() < 1e-7 {
                if new.reversed() == old.reversed() {
                    new.start
                } else {
                    new.end()
                }
            } else if x == old.end() && (b - if old.reversed() { lo } else { hi }).abs() < 1e-7 {
                if new.reversed() == old.reversed() {
                    new.end()
                } else {
                    new.start
                }
            } else {
                new.time_edge(old.edge(x)).round() as i64
            }
        };
        let group = |c: &Clip| !old.group.is_empty() && old.group == c.group;
        let contains = |c: &Clip| c.start >= old.start && c.end() <= old.end();
        let following = |c: &Clip| {
            c.parent == id
                || (contains(c)
                    && !self.exclude_tracks.contains(&c.track)
                    && (c.linked(&old) || (self.follow || group(c)) && c.parent.is_empty()))
        };
        if quality_only {
            if let Some(sampling) = self.sampling {
                for x in &mut p.clips {
                    if (x.id == id || x.parent == id || (following(x) && x.kind == "cutout"))
                        && let Some(w) = &mut x.warp
                        && w.sampling != sampling
                    {
                        Arc::make_mut(w).sampling = sampling;
                    }
                }
            }
            return Ok(());
        }
        // An independent caption has one local word/take clock. When
        // that clock is visited repeatedly, nest the synchronized selection
        // once instead of duplicating text, audio or every animation key.
        if new.warp.as_ref().is_some_and(|w| w.turning()) {
            let mut companions = p
                .clips
                .iter()
                .filter(|x| x.id != id && following(x) && !x.linked(&old))
                .map(|x| x.id.clone())
                .collect::<Vec<_>>();
            if !companions.is_empty() {
                ensure!(
                    old.warp.is_none()
                        && first >= old.offset as f64
                        && last <= (old.offset + old.len) as f64,
                    "源片已经单独变速或扩大了源范围。请先将同行字幕与画面收成复合片段，再对整体设置往返，或取消同步独立层"
                );
                companions.push(id.into());
                let all = crate::compound::members(p, &companions)?;
                ensure!(
                    p.clips
                        .iter()
                        .filter(|x| all.contains(&x.id))
                        .all(|x| contains(x) && !self.exclude_tracks.contains(&x.track)),
                    "关联内容跨越变速边界，请先选成复合片段"
                );
                let outer = crate::compound::collect(p, &companions, "往返片段", None)?;
                for x in &mut p.clips {
                    if x.id == outer {
                        x.len = new.len;
                        x.warp = Some(new.warp.as_ref().unwrap().shifted(-(old.offset as f64)));
                    } else if self.ripple
                        && x.start >= old.end()
                        && !self.exclude_tracks.contains(&x.track)
                    {
                        x.start += delta
                    }
                }
                return Ok(());
            }
        }
        // A source trim can cut a sentence. Use the same word boundaries and
        // translation protections as a cut from the transcript editor.
        if !in_window(a) || !in_window(b) {
            let (left, right) = old.interval(lo, hi);
            for t in [right, left] {
                let captions = p
                    .clips
                    .iter()
                    .filter(|x| x.kind == "caption" && following(x) && x.start < t && t < x.end())
                    .map(|x| x.id.clone())
                    .collect::<Vec<_>>();
                for cid in captions {
                    crate::sequence::split(p, &cid, t, false)?;
                }
            }
        }
        // If an inset is linked, its own source-clock annotations must be
        // projected from the inset, never from the main camera.
        let secondary = p
            .clips
            .iter()
            .filter(|x| x.kind == "video" && x.id != id && following(x))
            .cloned()
            .collect::<Vec<_>>();
        let nested = p
            .clips
            .iter()
            .filter(|x| {
                !x.parent.is_empty()
                    || x.kind == "cutout" && !self.exclude_tracks.contains(&x.track)
            })
            .filter_map(|x| {
                secondary
                    .iter()
                    .position(|b| x.linked(b))
                    .map(|i| (x.id.clone(), i))
            })
            .collect::<std::collections::HashMap<_, _>>();
        let trailing: std::collections::HashSet<_> = p
            .clips
            .iter()
            .filter(|c| {
                c.parent.is_empty()
                    && c.start >= old.end()
                    && !self.exclude_tracks.contains(&c.track)
            })
            .map(|c| c.id.clone())
            .collect();
        let mut removed = std::collections::HashSet::new();
        for x in &mut p.clips {
            if x.id == id {
                *x = new.clone();
                continue;
            }
            if nested.contains_key(&x.id) {
                continue;
            }
            if following(x) {
                if x.linked(&old) {
                    if flip && let (Some(b), Some(w)) = (&mut x.binding, &old.warp) {
                        b.flip_cuts(w);
                    }
                    x.project_source(&old, &new);
                    continue;
                }
                let (u, v) = (shift(x.start), shift(x.end()));
                if u == v && (!in_window(old.edge(x.start)) || !in_window(old.edge(x.end()))) {
                    removed.insert(x.id.clone());
                    continue;
                }
                let l = u.min(v).clamp(new.start, new.end() - 1);
                let r = u.max(v).clamp(l + 1, new.end());
                let diff = x.edge(x.start) - old.edge(x.start);
                if x.kind == "caption" {
                    let mut w = ct::aligned(x, rate);
                    let warped_ms = |ms: i64| {
                        let t = ms as f64 * rate.hz() / 1000.;
                        let raw = t + (old.offset - old.start) as f64;
                        let s = old.warp.as_ref().map_or(raw, |c| c.sample(raw).0);
                        (new.time_edge(s) * 1000. / rate.hz()).round() as i64
                    };
                    for q in &mut w {
                        if new.reversed() == old.reversed() {
                            q.start = warped_ms(q.start);
                            q.end = warped_ms(q.end);
                        } else {
                            let rescale = |ms: i64| {
                                rate.ticks(l, 1000)
                                    + ((ms - rate.ticks(x.start, 1000)) as f64 * (r - l) as f64
                                        / x.len as f64)
                                        .round() as i64
                            };
                            q.start = rescale(q.start);
                            q.end = rescale(q.end);
                        }
                    }
                    x.start = l;
                    x.len = r - l;
                    ct::attach(x, rate, w);
                } else {
                    // Match the parent's segment, not the duration of the entire
                    // asset. Independent sources retain their own in/out handles.
                    let coupled = x.kind == "text";
                    if coupled {
                        // Do not clamp interpolation to a child visibility window.
                        if let Some(w) = &new.warp {
                            x.offset = new.raw(l);
                            x.warp = Some(if diff.abs() < 1e-8 {
                                w.clone()
                            } else {
                                w.shifted(diff)
                            });
                        } else {
                            x.offset = (new.edge(l) + diff).round() as i64;
                            x.warp = None;
                        }
                        x.start = l;
                        x.len = r - l;
                        continue;
                    }
                    let (src0, src1) = (x.edge(x.start), x.edge(x.end()));
                    let mut w = if let Some(w) = &new.warp {
                        w.part(new.raw(l), new.raw(r))
                    } else {
                        new.curve().part(l - new.start, r - new.start)
                    };
                    let (aa, bb) = (w.knots[0].1, w.knots.last().unwrap().1);
                    if (bb - aa).abs() > 1e-8 {
                        let ratio =
                            (src1 - src0) / (bb - aa).abs() * if old.reversed() { -1. } else { 1. };
                        let base = if old.reversed() { src1 } else { src0 };
                        for k in &mut w.knots {
                            k.1 = base + (k.1 - aa.min(bb)) * ratio;
                            k.2 *= ratio;
                            k.3 *= ratio
                        }
                    } else {
                        for k in &mut w.knots {
                            k.1 += diff
                        }
                    }
                    x.offset = 0;
                    x.warp = Some(Arc::new(w));
                    x.start = l;
                    x.len = r - l;
                }
            } else if self.ripple && (trailing.contains(&x.id) || trailing.contains(&x.parent)) {
                x.start += delta;
            }
        }
        if !nested.is_empty() {
            let parents = secondary
                .iter()
                .map(|x| p.clip(&x.id).cloned())
                .collect::<Result<Vec<_>>>()?;
            for x in &mut p.clips {
                if let Some(&i) = nested.get(&x.id) {
                    if removed.contains(&secondary[i].id) {
                        removed.insert(x.id.clone());
                    } else {
                        x.project_source(&secondary[i], &parents[i]);
                    }
                }
            }
        }
        if !removed.is_empty() {
            p.clips
                .retain(|x| !removed.contains(&x.id) && !removed.contains(&x.parent));
        }
        Ok(())
    }
}
