//! Source-space tracking with immutable mask references. Each frame points at
//! one shape and holds only a similarity pose and optional small residual field.
//! Updating a key does not change the masks used outside the interval being solved.
use crate::{
    flow::{Estimate, Tracker},
    media::*,
    model::*,
    reacquire::{self, Pattern, Search},
    vision::pixels,
};
use anyhow::{Context, Result, ensure};
use image::{GrayImage, RgbaImage, imageops};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};
type Rect = [f64; 4];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Shape {
    pub id: u32,
    pub f: i64,
    pub rect: Rect,
    pub matte: Matte,
    /// Explicit local corrections [row, left, right, 0 = exclude or 1 = keep].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paint: Vec<[u32; 4]>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Hit {
    pub f: i64,
    pub key: u32,
    pub center: [f32; 2],
    pub scale: f32,
    pub angle: f32,
    pub rect: Rect,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<[f32; 4]>,
    pub score: f32,
    pub support: u16,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub grid: Vec<[f32; 2]>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub outline: Option<crate::edges::Outline>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub soft: Option<std::sync::Arc<crate::soft::Soft>>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Rig {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub roto: bool,
    pub shapes: Vec<Shape>,
    pub keys: Vec<u32>,
    pub frames: Vec<Hit>,
}
impl Rig {
    /// Interpolate geometry only between consecutive observations. The matte
    /// itself stays sharp and comes from the nearest verified crop.
    pub fn sample(&self, c: &Clip, t: i64) -> Option<std::borrow::Cow<'_, Hit>> {
        use std::borrow::Cow;
        let h = self.at(c.local(t))?;
        if let Some((l, r, f)) = c.blend_at(t)
            && let (Some(a), Some(b)) = (self.at(l), self.at(r))
        {
            let mut d = h.clone();
            let k = f as f32;
            d.rect = std::array::from_fn(|i| a.rect[i] + (b.rect[i] - a.rect[i]) * f);
            d.center = std::array::from_fn(|i| a.center[i] + (b.center[i] - a.center[i]) * k);
            if let (Some(p), Some(q)) = (a.subject, b.subject) {
                d.subject = Some(std::array::from_fn(|i| p[i] + (q[i] - p[i]) * k))
            }
            if a.key == b.key {
                d.angle = a.angle + ((b.angle - a.angle + 180.).rem_euclid(360.) - 180.) * k;
                d.scale = a.scale + (b.scale - a.scale) * k;
                if a.grid.len() == b.grid.len() {
                    for (i, g) in d.grid.iter_mut().enumerate() {
                        *g = std::array::from_fn(|j| {
                            a.grid[i][j] + (b.grid[i][j] - a.grid[i][j]) * k
                        })
                    }
                }
            }
            return Some(Cow::Owned(d));
        }
        Some(Cow::Borrowed(h))
    }
    pub fn at(&self, f: i64) -> Option<&Hit> {
        self.frames
            .binary_search_by_key(&f, |h| h.f)
            .ok()
            .map(|i| &self.frames[i])
    }
    pub fn valid(&self) -> bool {
        let mut ids = HashSet::new();
        let mut refs = HashSet::new();
        !self.keys.is_empty()
            && self.shapes.len() <= 768
            && crate::evidence::track_budget(self.frames.len() as i64, size_of::<Hit>()).is_ok()
            && self
                .frames
                .iter()
                .filter_map(|h| h.outline.as_ref())
                .map(|m| m.size())
                .sum::<usize>()
                <= 48 * 1024 * 1024
            && self.keys.len() <= 256
            && self.shapes.iter().all(|s| {
                s.f.unsigned_abs() <= 100_000_000
                    && valid_rect(s.rect)
                    && s.matte.valid()
                    && s.paint.len() <= 65000
                    && s.paint
                        .iter()
                        .all(|&[y, l, r, k]| y < s.matte.h && l < r && r <= s.matte.w && k <= 1)
                    && ids.insert(s.id)
            })
            && self.keys.iter().all(|k| {
                self.shapes
                    .iter()
                    .find(|s| s.id == *k)
                    .is_some_and(|s| refs.insert(s.f) && self.at(s.f).is_some_and(|h| h.key == *k))
            })
            && self.frames.windows(2).all(|p| p[0].f < p[1].f)
            && self.frames.iter().all(|h| {
                h.f.unsigned_abs() <= 100_000_000
                    && ids.contains(&h.key)
                    && h.center.iter().all(|v| (-1.0..=2.0).contains(v))
                    && (0.1..=5.).contains(&h.scale)
                    && h.angle.abs() <= 181.
                    && valid_rect(h.rect)
                    && h.subject.is_none_or(|r| valid_rect(r.map(f64::from)))
                    && h.outline.as_ref().is_none_or(|v| v.valid())
                    && h.soft.as_ref().is_none_or(|v| v.valid())
                    && (0.0..=1.).contains(&h.score)
                    && (h.grid.is_empty() || h.grid.len() == 9)
                    && h.grid.iter().flatten().all(|v| v.abs() <= 0.2)
            })
    }
    fn add(&mut self, f: i64, rect: Rect, matte: Matte) -> Result<()> {
        ensure!(valid_rect(rect) && matte.valid(), "无效的取样范围或轮廓");
        let id = self
            .shapes
            .iter()
            .map(|s| s.id)
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .context("参考编号超出范围")?;
        self.keys
            .retain(|k| !self.shapes.iter().any(|s| s.id == *k && s.f == f));
        self.shapes.push(Shape {
            id,
            f,
            rect,
            matte,
            paint: vec![],
        });
        self.keys.push(id);
        let hit = Hit::reference(self.shapes.last().unwrap());
        match self.frames.binary_search_by_key(&f, |s| s.f) {
            Ok(i) => self.frames[i] = hit,
            Err(i) => self.frames.insert(i, hit),
        }
        Ok(())
    }
    fn retain_used(&mut self) {
        let mut refs: HashSet<u32> = self.keys.iter().copied().collect();
        refs.extend(self.frames.iter().map(|h| h.key));
        self.shapes.retain(|s| refs.contains(&s.id));
    }
    pub(crate) fn from_clip(c: &Clip, t: i64) -> Result<Self> {
        if let Some(r) = &c.rig {
            return Ok((**r).clone());
        }
        let mut rig = Rig::default();
        let matte = c.matte.as_ref().context("需要主体轮廓")?;
        for &(f, r) in &c.pins {
            rig.add(f, r, matte.clone())?
        }
        if !rig
            .shapes
            .iter()
            .any(|s| s.f >= c.bounds().0 && s.f < c.bounds().1)
        {
            rig.add(c.local(t), c.region(t), matte.clone())?;
        }
        Ok(rig)
    }
    pub(crate) fn install(mut self, c: &mut Clip) {
        self.retain_used();
        let mut ranges: Vec<[i64; 2]> = vec![];
        for h in &self.frames {
            if let Some(v) = ranges.last_mut()
                && v[1] == h.f
            {
                v[1] += 1
            } else {
                ranges.push([h.f, h.f + 1])
            }
        }
        c.coverage = ranges;
        c.motion.clear();
        c.pins.clear();
        c.rig = Some(std::sync::Arc::new(self))
    }
}
impl Hit {
    /// Keep the on-canvas transform handles close to the visible silhouette.
    /// The original crop remains independent, leaving room for brush edits.
    pub fn selection(&self, raw: bool) -> Rect {
        if raw && self.outline.is_some() {
            return self.rect;
        }
        self.subject.map_or(self.rect, |v| v.map(f64::from))
    }
    fn locate_subject(&mut self, src: &RgbaImage, s: &Shape) {
        let im = self
            .outline
            .as_ref()
            .and_then(|a| a.render(src, self.rect))
            .unwrap_or_else(|| project(src, s, self));
        let (w, h) = im.dimensions();
        let (mut l, mut u, mut r, mut d) = (w, h, 0u32, 0u32);
        for (j, line) in im.as_raw().chunks_exact(w as usize * 4).enumerate() {
            if let Some(i) = line.chunks_exact(4).position(|c| c[3] >= 96) {
                l = l.min(i as u32);
                u = u.min(j as u32);
                d = j as u32 + 1;
                r = r.max(
                    w - line
                        .chunks_exact(4)
                        .rev()
                        .position(|c| c[3] >= 96)
                        .unwrap_or(0) as u32,
                )
            }
        }
        if r <= l || d <= u {
            return;
        }
        let [x, y, _, _] = pixels(src, self.rect);
        let iw = src.width() as f32;
        let ih = src.height() as f32;
        let a = (x + l).saturating_sub(3);
        let b = (y + u).saturating_sub(3);
        self.subject = Some([
            a as f32 / iw,
            b as f32 / ih,
            ((x + r + 3).min(src.width()) - a) as f32 / iw,
            ((y + d + 3).min(src.height()) - b) as f32 / ih,
        ]);
    }
    fn reference(s: &Shape) -> Self {
        let [x, y, w, h] = s.rect;
        Self {
            f: s.f,
            key: s.id,
            center: [(x + w * 0.5) as f32, (y + h * 0.5) as f32],
            scale: 1.,
            angle: 0.,
            rect: s.rect,
            subject: None,
            score: 1.,
            support: 0,
            grid: vec![],
            outline: None,
            soft: None,
        }
    }
    fn estimate(s: &Shape, f: i64, e: Estimate, w: u32, h: u32) -> Option<Self> {
        let [x, y] = e.pose.center;
        let (width, height) = (w as f32, h as f32);
        let [a, b] = e.pose.z.map(f32::abs);
        let (mw, mh) = (s.rect[2] as f32 * width, s.rect[3] as f32 * height);
        let pad = if e.grid.is_empty() { 1.5 } else { 7. };
        let (dx, dy) = ((a * mw + b * mh) * 0.5 + pad, (a * mh + b * mw) * 0.5 + pad);
        let (l, r) = ((x - dx).floor().max(0.), (x + dx).ceil().min(width));
        let (u, d) = ((y - dy).floor().max(0.), (y + dy).ceil().min(height));
        if r - l < 2. || d - u < 2. || x < 0. || y < 0. || x > width || y > height {
            return None;
        }
        Some(Self {
            f,
            key: s.id,
            center: [x / width, y / height],
            scale: e.pose.scale(),
            angle: e.pose.angle(),
            rect: [l / width, u / height, (r - l) / width, (d - u) / height].map(f64::from),
            subject: None,
            score: e.quality,
            support: e.support,
            grid: e.grid,
            outline: None,
            soft: None,
        })
    }
}

pub fn anchor(p: &mut Project, v: &Value) -> Result<String> {
    let id = text(v, "id")?;
    let c = p
        .clips
        .iter_mut()
        .find(|c| c.id == id)
        .context("找不到图层")?;
    let t = num(v, "t", -1);
    ensure!(
        c.active(t) && c.kind == "cutout" && c.mask == "subject",
        "请选择播放头处的主体层"
    );
    let f = c.local(t);
    let mut rig = Rig::from_clip(c, t)?;
    if v["op"] == "dropAnchor" {
        let count = rig.keys.len();
        rig.keys
            .retain(|k| !rig.shapes.iter().any(|s| s.id == *k && s.f == f));
        ensure!(
            !rig.keys.is_empty() && rig.keys.len() < count,
            "至少保留一个参考帧，或清除整段跟踪"
        );
    } else {
        let r = serde_json::from_value(v["rect"].clone())?;
        let mask = serde_json::from_value(v["matte"].clone())?;
        let prev = rig.at(f).cloned();
        rig.add(f, r, mask)?;
        if let Some(v) = v.get("paint").filter(|z| !z.is_null()) {
            let paint: Vec<[u32; 4]> = serde_json::from_value(v.clone())?;
            let shape = rig.shapes.last().unwrap();
            let (w, h) = (shape.matte.w, shape.matte.h);
            ensure!(
                paint.len() <= 65000
                    && paint
                        .iter()
                        .all(|&[y, l, r, k]| y < h && l < r && r <= w && k <= 1),
                "画笔范围无效"
            );
            // A second stroke at the same key augments the earlier marks,
            // even if re-analysis changed the crop around it.
            let mut merged = vec![2u8; (w * h) as usize];
            if let Some(old) = rig
                .shapes
                .iter()
                .rev()
                .skip(1)
                .find(|s| s.f == f && prev.as_ref().is_some_and(|a| a.key == s.id))
            {
                let project = |p: u32, axis: usize, desired: u32, source: u32| {
                    let position = old.rect[axis] + old.rect[axis + 2] * p as f64 / source as f64;
                    (((position - r[axis]) / r[axis + 2] * desired as f64).round() as u32)
                        .min(desired)
                };
                for &[y, l, end, k] in &old.paint {
                    let x = |col| project(col, 0, w, old.matte.w);
                    for row in project(y, 1, h, old.matte.h)..project(y + 1, 1, h, old.matte.h) {
                        merged[(row * w + x(l)) as usize..(row * w + x(end)) as usize].fill(k as u8)
                    }
                }
            }
            for &[y, l, end, k] in &paint {
                merged[(y * w + l) as usize..(y * w + end) as usize].fill(k as u8);
            }
            let marks = &mut rig.shapes.last_mut().unwrap().paint;
            for (y, row) in merged.chunks_exact(w as usize).enumerate() {
                let mut l = 0;
                while l < row.len() {
                    let k = row[l];
                    let mut end = l + 1;
                    while end < row.len() && row[end] == k {
                        end += 1
                    }
                    if k <= 1 {
                        marks.push([y as u32, l as u32, end as u32, k as u32]);
                    }
                    l = end
                }
            }
            if let Some(had) = prev
                && had.rect.iter().zip(r).all(|(a, b)| (a - b).abs() < 1e-6)
                && let Some(old) = had.soft
            {
                let index = rig.frames.binary_search_by_key(&f, |a| a.f).unwrap();
                let next = &mut rig.frames[index];
                next.soft = Some(std::sync::Arc::new(old.repaint(w, h, &paint)?));
                next.subject = had.subject;
            }
        }
    }
    rig.install(c);
    Ok(id)
}
pub(crate) fn ranges(it: impl Iterator<Item = i64>) -> Vec<[i64; 2]> {
    let mut out: Vec<[i64; 2]> = vec![];
    for f in it {
        if let Some(last) = out.last_mut()
            && last[1] == f
        {
            last[1] += 1
        } else {
            out.push([f, f + 1])
        }
    }
    out
}
pub(crate) const MIN_SCORE: f32 = 0.64;
pub fn report(c: &Clip, verbose: bool) -> Result<Value> {
    let r = c.rig.as_ref().context("此图层尚未分析缩放与旋转")?;
    let time = |f: i64| c.timeline(f);
    let shown = crate::retime::exposure(c, &r.frames, |h| h.f, |h| h.score < MIN_SCORE);
    let anchors: HashSet<_> = r.keys.iter().copied().collect();
    let frames: HashSet<_> = r
        .shapes
        .iter()
        .filter(|s| anchors.contains(&s.id))
        .map(|s| s.f)
        .collect();
    let keys = shown
        .runs
        .iter()
        .filter(|(_, h)| frames.contains(&h.f))
        .map(|(span, _)| span[0])
        .collect::<Vec<_>>();
    let mut out = json!({"id":c.id,"anchors":keys,"tracked":shown.count,"total":c.len,"start":c.start,"end":c.end(),"lost":shown.lost,"review":shown.review});
    out["adaptive"] = json!(r.roto);
    out["videoMatte"] = json!(
        shown
            .runs
            .iter()
            .filter(|(_, h)| h.soft.is_some())
            .map(|([l, r], _)| r - l)
            .sum::<i64>()
    );
    out["softBytes"] = json!(
        shown
            .runs
            .iter()
            .filter_map(|(_, h)| h.soft.as_ref())
            .map(|x| x.bytes())
            .sum::<usize>()
    );
    if verbose {
        out["frames"]=json!(shown.visible().map(|(t,_)|{let h=r.sample(c,t).unwrap();json!({"t":t,"reference":time(r.shapes.iter().find(|s|s.id==h.key).unwrap().f),
         "center":h.center,"scale":h.scale,"angle":h.angle,"score":h.score,"support":h.support,"bounds":h.rect,"subject":h.selection(c.raw_motion),"local":!h.grid.is_empty(),"refined":(h.outline.is_some()||h.soft.is_some())&&!c.raw_motion,"matte":h.soft.as_ref().map(|m|json!({"edge":m.edge,"guided":m.guided,"paired":m.paired,"iou":m.iou,"object":m.object,"identity":m.identity}))})}).collect::<Vec<_>>())
    }
    Ok(out)
}
/// A new result is committed only after both passes finish. The interval
/// option keeps all samples outside the two enclosing references byte-stable.
pub fn follow(
    p: &mut Project,
    id: &str,
    t: i64,
    between: bool,
    mut progress: impl FnMut(f64) -> Result<()>,
) -> Result<Value> {
    let c = p.clip(id)?;
    let a = p.asset(&c.asset)?;
    ensure!(
        c.kind == "cutout" && c.mask == "subject" && c.active(t) && a.kind == "video",
        "请选择视频主体层并把播放头移到该层"
    );
    let mut rig = Rig::from_clip(c, t)?;
    let mut keys: Vec<_> = rig
        .shapes
        .iter()
        .filter(|s| rig.keys.contains(&s.id) && s.f >= c.bounds().0 && s.f < c.bounds().1)
        .collect();
    keys.sort_by_key(|s| s.f);
    ensure!(
        !keys.is_empty(),
        "本片段中缺少参考帧，请在清晰位置重新选取主体"
    );
    let (mut lo, mut hi) = c.bounds();
    if between {
        let index = keys
            .windows(2)
            .position(|v| v[0].f <= c.local(t) && v[1].f >= c.local(t))
            .context("请把播放头移至两个参考帧之间")?;
        lo = keys[index].f;
        hi = keys[index + 1].f + 1;
        keys = keys[index..=index + 1].to_vec();
    }
    crate::evidence::track_budget(hi - lo, size_of::<Hit>())?;
    let (w, h) = fit(p, a);
    let factor = (960. / w.max(h) as f64).min(1.);
    let (w, h) = (
        ((w as f64 * factor).round() as u32).max(1),
        ((h as f64 * factor).round() as u32).max(1),
    );
    let source = crate::memo::visual(p, c, || progress(0.))?;
    let key = crate::review::object_hash(&("rig-v6", source, w, h, lo, hi, &keys))?;
    let out = crate::evidence::track_cache(&key, || {
        let mut media = Media::default();
        let mut read = |f, back| media.measured(a, f, p.rate(), w, h, back);
        let mut out: BTreeMap<i64, Hit> = BTreeMap::new();
        let mut done = 0;
        let total = hi - lo + keys.last().unwrap().f - keys[0].f;
        for (i, s) in keys.iter().enumerate() {
            let src = read(s.f, false)?;
            let palette = crate::edges::Palette::train(&src, s);
            let refer = imageops::grayscale(&*src);
            out.insert(s.f, Hit::reference(s));
            done += 1;
            let left = if i > 0 { keys[i - 1].f + 1 } else { lo };
            let right = keys.get(i + 1).map_or(hi - 1, |s| s.f - 1);
            for dir in [1, -1] {
                if (dir == 1 && s.f >= right) || (dir == -1 && s.f <= left) {
                    continue;
                }
                let mut tracker = Tracker::new(refer.clone(), s.rect, &s.matte);
                let mut search = Search::new(p.rate());
                let mut last = Hit::reference(s);
                let mut old = src.clone();
                let mut clear = (last.clone(), src.clone());
                let pattern = |pose: &Hit, im: &RgbaImage| {
                    let mask = project(im, s, pose);
                    let [x, y, mw, mh] = pixels(im, pose.rect);
                    Pattern::new(
                        im,
                        [w, h],
                        [x, y, x + mw, y + mh].map(|v| v as usize),
                        |i| mask.as_raw()[4 * i + 3] >= 180,
                    )
                };
                let mut support = 0.;
                let mut f = s.f + dir;
                while f >= left && f <= right {
                    let n = f;
                    let next = read(n, dir < 0)?;
                    progress(done as f64 / total as f64)?;
                    done += 1;
                    f += dir;
                    let resumed = search.misses > 0;
                    if resumed && reacquire::change(&old, &next) > 35. {
                        break;
                    }
                    let moved = std::array::from_fn(|i| {
                        (last.center[i] - clear.0.center[i]) * [w, h][i] as f32
                    });
                    let estimate = search
                        .offset(&next, &clear.1, n.abs_diff(clear.0.f), moved)
                        .and_then(|delta| {
                            let recovery = resumed.then_some((delta, search.misses + 1));
                            tracker.advance_from(imageops::grayscale(&*next), recovery)
                        });
                    let Some(mut hit) = estimate.and_then(|e| Hit::estimate(s, n, e, w, h)) else {
                        if (!resumed && reacquire::change(&old, &next) > 35.)
                            || !search.miss(
                                || pattern(&clear.0, &clear.1),
                                || pattern(&Hit::reference(s), &src),
                            )
                        {
                            break;
                        }
                        continue;
                    };
                    let elapsed = n.abs_diff(last.f) as f32;
                    search.accept(std::array::from_fn(|i| {
                        (hit.center[i] - last.center[i]) * [w, h][i] as f32 / elapsed
                    }));
                    support = (hit.support as f32).max(support * 0.985);
                    if hit.support as f32 >= support * 0.93 && hit.score >= 0.68
                        || n.abs_diff(clear.0.f) > 10
                    {
                        clear = (hit.clone(), next.clone());
                    }
                    last = hit.clone();
                    if let Some(pal) = &palette {
                        pal.apply(&next, s, &mut hit)
                    }
                    if resumed {
                        hit.score = hit.score.min(0.53);
                    }
                    // In overlapping passes prefer the nearer key. An unreliable
                    // observation cannot replace a stronger observation.
                    let better = out.get(&n).is_none_or(|prev| {
                        let dist = (s.f - n).abs() as f32;
                        let prior = rig.shapes.iter().find(|a| a.id == prev.key).unwrap();
                        let other = (prior.f - n).abs() as f32;
                        hit.score + 0.42 * other / (other + dist)
                            > prev.score + 0.42 * dist / (other + dist)
                    });
                    if better {
                        hit.locate_subject(&next, s);
                        out.insert(n, hit);
                    }
                    old = next;
                }
            }
        }
        Ok(out.into_values().collect())
    })?;
    progress(1.)?;
    rig.frames.retain(|v| v.f < lo || v.f >= hi);
    rig.frames.extend(out);
    rig.frames.sort_by_key(|h| h.f);
    let c = p.clips.iter_mut().find(|v| v.id == id).unwrap();
    rig.roto = false;
    rig.install(c);
    let result = crate::evidence::tracked(c, c, lo, hi, report(c, false)?)?;
    p.check()?;
    Ok(result)
}

// Inverse-map alpha only. The colour plane always comes from the requested
// frame of the video, even when a key supplies the shape from another time.
pub(crate) fn residual(g: &[[f32; 2]], u: f32, v: f32) -> [f32; 2] {
    let x = u.clamp(0., 1.) * 2.;
    let y = v.clamp(0., 1.) * 2.;
    let a = (x as usize).min(1);
    let b = (y as usize).min(1);
    let i = b * 3 + a;
    let t = x - a as f32;
    let s = y - b as f32;
    std::array::from_fn(|k| {
        let l = g[i][k] * (1. - t) + g[i + 1][k] * t;
        let r = g[i + 3][k] * (1. - t) + g[i + 4][k] * t;
        l + (r - l) * s
    })
}
pub fn warp(src: &RgbaImage, c: &Clip, t: i64) -> Option<RgbaImage> {
    let r = c.rig.as_ref()?;
    let sample = r.sample(c, t)?;
    let h = sample.as_ref();
    if let Some(m) = &h.soft {
        return m.render(
            src,
            h.rect,
            c.raw_motion,
            c.spill as f32,
            c.alpha_bias as f32,
        );
    }
    let s = r.shapes.iter().find(|s| s.id == h.key)?;
    if !c.raw_motion
        && let Some(o) = &h.outline
    {
        return o.render(src, h.rect);
    }
    Some(project(src, s, h))
}
pub(crate) fn project(src: &RgbaImage, s: &Shape, h: &Hit) -> RgbaImage {
    use rayon::prelude::*;
    let m = &s.matte;
    let mask = m.raster(m.w, m.h);
    let [x, y, width, height] = pixels(src, h.rect);
    let (w, b) = (src.width() as f32, src.height() as f32);
    let cx = h.center[0] * w;
    let cy = h.center[1] * b;
    let (si, co) = h.angle.to_radians().sin_cos();
    let fx = 1. / (s.rect[2] as f32 * w * h.scale);
    let fy = 1. / (s.rect[3] as f32 * b * h.scale);
    let mut im = imageops::crop_imm(src, x, y, width, height).to_image();
    im.as_mut()
        .par_chunks_mut(width as usize * 4)
        .enumerate()
        .with_min_len(32)
        .for_each(|(j, line)| {
            let dy = (y + j as u32) as f32 + 0.5 - cy;
            for (i, pix) in line.chunks_exact_mut(4).enumerate() {
                let dx = (x + i as u32) as f32 + 0.5 - cx;
                let mut u = (co * dx + si * dy) * fx + 0.5;
                let mut v = (co * dy - si * dx) * fy + 0.5;
                if !h.grid.is_empty() {
                    let offset = residual(&h.grid, u, v);
                    u -= offset[0];
                    v -= offset[1];
                }
                let x = u * m.w as f32 - 0.5;
                let y = v * m.h as f32 - 0.5;
                if x <= -1. || x >= m.w as f32 || y <= -1. || y >= m.h as f32 {
                    pix[3] = 0;
                    continue;
                }
                let a = x.floor() as i32;
                let b = y.floor() as i32;
                let value = |x: i32, y: i32| {
                    if (x as u32) < m.w && (y as u32) < m.h {
                        mask[(x as u32, y as u32)][0] as f32
                    } else {
                        0.
                    }
                };
                let u = x - a as f32;
                let v = y - b as f32;
                let high = value(a, b) * (1. - u) + value(a + 1, b) * u;
                let low = value(a, b + 1) * (1. - u) + value(a + 1, b + 1) * u;
                pix[3] = ((high + (low - high) * v) * pix[3] as f32 / 255.).round() as u8;
            }
        });
    im
}
/// Bake the *current* source-space outline into a new, editable mask.
pub fn mask_at(p: &Project, id: &str, t: i64) -> Result<Value> {
    let c = p.clip(id)?;
    ensure!(
        c.applies(t) && c.mask == "subject",
        "此帧缺少轮廓，请重新选取主体"
    );
    if c.rig.is_none() {
        return Ok(json!({"rect":c.region(t),"matte":c.matte}));
    }
    let src = Media::default().source(p, c, t)?;
    let im = warp(&src, c, t).context("没有轮廓")?;
    let (w, h) = im.dimensions();
    let ratio = (1024. / w.max(h) as f64).min(1.);
    let [l, u, _, _] = pixels(&src, c.region(t));
    let rect = [
        l as f64 / src.width() as f64,
        u as f64 / src.height() as f64,
        w as f64 / src.width() as f64,
        h as f64 / src.height() as f64,
    ];
    let mut a = GrayImage::from_fn(w, h, |x, y| image::Luma([im[(x, y)][3]]));
    if ratio < 1. {
        a = imageops::resize(
            &a,
            ((w as f64 * ratio).round() as u32).max(1),
            ((h as f64 * ratio).round() as u32).max(1),
            imageops::FilterType::Triangle,
        )
    }
    let (w, h) = a.dimensions();
    let mut runs = vec![];
    for y in 0..h {
        let mut x = 0;
        while x < w {
            if a[(x, y)][0] < 128 {
                x += 1;
                continue;
            }
            let left = x;
            while x < w && a[(x, y)][0] >= 128 {
                x += 1
            }
            runs.push([y, left, x])
        }
    }
    let m = Matte { w, h, runs };
    ensure!(m.valid(), "轮廓过于复杂或已为空，请重新选择");
    Ok(json!({"rect":rect,"matte":m}))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn matte() -> Matte {
        Matte {
            w: 8,
            h: 6,
            runs: (0..6).map(|y| [y, 0, 8]).collect(),
        }
    }
    #[test]
    fn gaps_are_transparent_and_reference_updates_are_local() {
        let mut c = Clip {
            kind: "cutout".into(),
            mask: "subject".into(),
            start: 15,
            len: 20,
            offset: 100,
            matte: Some(matte()),
            ..Default::default()
        };
        let mut rig = Rig::default();
        rig.add(102, [0.1, 0.1, 0.5, 0.5], matte()).unwrap();
        let mut old = rig.frames[0].clone();
        old.f += 1;
        rig.frames.push(old);
        rig.add(102, [0.3, 0.3, 0.5, 0.5], matte()).unwrap();
        assert!(rig.valid());
        rig.install(&mut c);
        assert!(c.applies(17) && c.applies(18) && !c.applies(19));
        assert_eq!(c.region(17)[0], 0.3);
        assert_eq!(c.rig.as_ref().unwrap().shapes.len(), 2);
        assert_eq!(
            report(&c, false).unwrap()["lost"],
            json!([[15, 17], [19, 35]])
        );
        let mut a = serde_json::to_value(&c).unwrap();
        a["rig"]["frames"][0]["scale"] = json!(0.);
        let broken: Clip = serde_json::from_value(a).unwrap();
        assert!(!broken.rig.unwrap().valid());
    }
    #[test]
    fn alpha_is_transformed_but_pixels_are_from_each_requested_frame() {
        let mut c = Clip {
            kind: "cutout".into(),
            mask: "subject".into(),
            matte: Some(matte()),
            ..Default::default()
        };
        let mut r = Rig::default();
        r.add(0, [0.25, 0.375, 0.5, 0.25], matte()).unwrap();
        let mut second = r.frames[0].clone();
        second.f = 1;
        second.angle = 90.;
        second.rect = [0.375, 0.25, 0.25, 0.5];
        r.frames.push(second);
        r.install(&mut c);
        let first = warp(
            &RgbaImage::from_pixel(80, 80, image::Rgba([130, 40, 0, 255])),
            &c,
            0,
        )
        .unwrap();
        let next = warp(
            &RgbaImage::from_pixel(80, 80, image::Rgba([4, 105, 0, 255])),
            &c,
            1,
        )
        .unwrap();
        assert_eq!(first.dimensions(), (40, 20));
        assert_eq!(next.dimensions(), (20, 40));
        assert_eq!(next[(9, 19)].0, [4, 105, 0, 255]);
        assert!(warp(&next, &c, 2).is_none());
    }
}
