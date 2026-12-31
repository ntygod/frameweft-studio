//! Tracking for baked-in type. An observation lives in the source clip's
//! fitted pixel space, before any edit transforms. Only observed frames
//! apply. A missing hit never interpolates into a cut or an empty shot.
use crate::{flow::Tracker, media::*, model::*};
use anyhow::{Context, Result, ensure};
use image::{GrayImage, RgbaImage};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::Arc};

#[derive(Clone, Copy, Serialize, Deserialize, Debug)]
pub struct WordPose {
    pub f: i64,
    pub rect: [f64; 4],
    pub tilt: f64,
    pub zoom: f64,
    pub score: f32,
    pub support: u16,
    pub key: bool,
}
impl WordPose {
    pub fn center(self, w: u32, h: u32) -> [f64; 2] {
        let [x, y, a, b] = self.rect;
        [(x + a * 0.5) * w as f64, (y + b * 0.5) * h as f64]
    }
    pub fn axes(self, w: u32, h: u32) -> Axes {
        let [x, y] = self.center(w, h);
        let (s, c) = self.tilt.to_radians().sin_cos();
        Axes {
            x,
            y,
            a: self.rect[2] * w as f64 * 0.5,
            b: self.rect[3] * h as f64 * 0.5,
            s,
            c,
        }
    }
}
#[derive(Clone, Copy)]
pub struct Axes {
    pub x: f64,
    pub y: f64,
    pub a: f64,
    pub b: f64,
    pub s: f64,
    pub c: f64,
}
impl Axes {
    pub fn contains(&self, x: f64, y: f64) -> bool {
        let (u, v) = (x - self.x, y - self.y);
        (u * self.c + v * self.s).abs() <= self.a && (v * self.c - u * self.s).abs() <= self.b
    }
    pub fn bounds(&self, w: u32, h: u32, pad: f64) -> [u32; 4] {
        let r = self.a * self.c.abs() + self.b * self.s.abs() + pad;
        let d = self.b * self.c.abs() + self.a * self.s.abs() + pad;
        let l = ((self.x - r).floor() as u32).min(w - 1);
        let u = ((self.y - d).floor() as u32).min(h - 1);
        [
            l,
            u,
            ((self.x + r).ceil() as u32).clamp(l + 1, w) - l,
            ((self.y + d).ceil() as u32).clamp(u + 1, h) - u,
        ]
    }
}
impl Clip {
    pub fn valid_type(&self) -> bool {
        self.tilt.abs() <= 3600.
            && (0.0..=16.).contains(&self.halo)
            && self
                .ink_tail
                .is_none_or(|v| v[2] >= 0. && v.iter().all(|a| a.abs() <= 96.))
            && self.clean_switch.is_none_or(|t| {
                self.clean_frame.is_some_and(|l| l < t) && self.clean_other.is_some_and(|r| t < r)
            })
            && self
                .clean_other
                .is_none_or(|n| self.clean_frame.is_some() && (0..100_000_000).contains(&n))
            && self
                .clean_frame
                .is_none_or(|n| self.kind == "patch" && (0..100_000_000).contains(&n))
            && self.type_track.as_ref().is_none_or(|a| {
                self.kind == "patch"
                    && self.motion.is_empty()
                    && self.pins.is_empty()
                    && self.coverage.is_empty()
                    && !a.is_empty()
                    && crate::evidence::track_budget(a.len() as i64, size_of::<WordPose>()).is_ok()
                    && a.windows(2).all(|p| p[0].f < p[1].f)
                    && a.iter().all(|h| {
                        h.f.unsigned_abs() < 100_000_000
                            && valid_rect(h.rect)
                            && h.tilt.abs() <= 3600.
                            && (0.02..=40.).contains(&h.zoom)
                            && (0.0..=1.).contains(&h.score)
                    })
            })
    }
    pub fn word_hit(&self, t: i64) -> Option<WordPose> {
        let list = self.type_track.as_ref()?;
        list.binary_search_by_key(&self.local(t), |v| v.f)
            .ok()
            .map(|i| {
                let mut x = list[i];
                if let Some((a, b, k)) = self.blend_at(t) {
                    let j = list.partition_point(|v| v.f < a);
                    if list.get(j).is_some_and(|v| v.f == a)
                        && list.get(j + 1).is_some_and(|v| v.f == b)
                    {
                        let (l, r) = (list[j], list[j + 1]);
                        x.rect = std::array::from_fn(|n| mix(l.rect[n], r.rect[n], k));
                        x.zoom = mix(l.zoom, r.zoom, k);
                        x.tilt = mix(l.tilt, r.tilt, k);
                    }
                }
                x
            })
    }
    // The nearest pose is a handle for repairing gaps, never a substitute
    // for the render-time applies() check.
    pub fn word_pose(&self, t: i64) -> WordPose {
        if let Some(h) = self.word_hit(t) {
            return h;
        }
        let f = self.local(t);
        if let Some(ref list) = self.type_track {
            let i = list.partition_point(|r| r.f < f);
            if i > 0 && (i == list.len() || f - list[i - 1].f < list[i].f - f) {
                return list[i - 1];
            }
            if i < list.len() {
                return list[i];
            }
        }
        WordPose {
            f,
            rect: if self.type_track.is_none() {
                self.region(t)
            } else {
                self.rect
            },
            tilt: self.tilt,
            zoom: 1.,
            score: 1.,
            support: 0,
            key: true,
        }
    }
}
fn initial(c: &Clip, t: i64) -> Vec<WordPose> {
    if let Some(ref list) = c.type_track {
        return (**list).clone();
    }
    let mut a: Vec<_> = c
        .pins
        .iter()
        .map(|&(f, rect)| WordPose {
            rect,
            f,
            ..c.word_pose(t)
        })
        .collect();
    if a.is_empty() {
        a.push(c.word_pose(t))
    }
    a
}
pub fn edit(p: &mut Project, v: &Value) -> Result<String> {
    let id = text(v, "id")?;
    let t = num(v, "t", -1);
    let c = p.clip(&id)?;
    ensure!(c.kind == "patch", "请选择改字图层");
    if v["op"] == "plate" {
        let source = p.clip(&c.parent)?;
        let frame = if v["clear"] == true {
            None
        } else {
            ensure!(
                source.kind == "video" && source.active(t),
                "请选同一原片中的干净帧"
            );
            ensure!(
                !c.applies(t),
                "该帧仍在改字范围内。请选范围外或跟踪缺失的无字帧"
            );
            Some(source.local(t))
        };
        let dest = p.clips.iter_mut().find(|a| a.id == id).unwrap();
        dest.clean_frame = frame;
        dest.clean_other = None;
        dest.clean_switch = None;
        dest.repair = "detail".into();
        return Ok(id);
    }
    ensure!(c.active(t), "播放头需位于改字片段内");
    let mut list = initial(c, t);
    let f = c.local(t);
    let mut hit = c.word_pose(t);
    if v["op"] == "dropTypeKey" {
        ensure!(
            c.type_track.is_some() && list.iter().any(|a| a.key && a.f == f),
            "此帧没有参考"
        );
        ensure!(
            list.iter().any(|a| a.key && a.f != f),
            "最后一帧参考请用清除跟踪"
        );
        if let Some(x) = list.iter_mut().find(|a| a.f == f) {
            x.key = false;
            x.score = 0.5
        }
    } else {
        if v.get("rect").is_some() {
            hit.rect = serde_json::from_value(v["rect"].clone())?;
        }
        hit.tilt = v["tilt"].as_f64().unwrap_or(hit.tilt);
        hit.zoom = v["zoom"].as_f64().unwrap_or(hit.zoom);
        hit.f = f;
        hit.key = true;
        hit.score = 1.;
        hit.support = 0;
        list.retain(|a| a.f != f);
        list.push(hit);
    }
    install(p, &id, list)?;
    Ok(id)
}
fn install(p: &mut Project, id: &str, mut list: Vec<WordPose>) -> Result<()> {
    list.sort_by_key(|a| a.f);
    let dest = p.clips.iter_mut().find(|a| a.id == id).unwrap();
    dest.type_track = Some(Arc::new(list));
    dest.motion.clear();
    dest.pins.clear();
    dest.coverage.clear();
    ensure!(
        dest.valid_type(),
        "参考区域或缩放无效，请检查文字是否超出画面"
    );
    Ok(())
}
pub(crate) const MIN_SCORE: f32 = 0.68;
pub fn report(c: &Clip, verbose: bool) -> Result<Value> {
    let a = c.type_track.as_ref().context("请先跟踪文字")?;
    let shown = crate::retime::exposure(c, a, |h| h.f, |h| h.score < MIN_SCORE);
    let anchors = shown
        .runs
        .iter()
        .filter(|(_, h)| h.key)
        .map(|(span, _)| span[0])
        .collect::<Vec<_>>();
    let mut info = json!({"id":c.id,"start":c.start,"end":c.end(),"tracked":shown.count,"total":c.len,"lost":shown.lost,"review":shown.review,"anchors":anchors,"cleanSourceFrame":c.clean_frame,"alternateSourceFrame":c.clean_other,"switchSourceFrame":c.clean_switch});
    if verbose {
        info["frames"] = json!(
            shown
                .visible()
                .map(|(t, h)| WordPose {
                    f: t,
                    ..c.word_hit(t).unwrap_or(*h)
                })
                .collect::<Vec<_>>()
        );
    }
    Ok(info)
}
/// The bright core may stop several pixels short of the dark border.
/// Keep this extra room unless another line or character just outside
/// the user's selection has the same colour. A continuous stroke that
/// touches the selection edge is part of the selected character.
fn guarded_padding(im: &RgbaImage, selection: Axes, core: Axes, c: &Clip, pad: f64) -> (f64, f64) {
    let ink = rgb(&c.ink_color);
    let mut stripes = [[false; 48]; 4];
    let [x, y, w, h] = core.bounds(im.width(), im.height(), pad * 1.42);
    for j in y..y + h {
        for i in x..x + w {
            let (px, py) = (i as f64 + 0.5, j as f64 + 0.5);
            let u = (px - core.x) * core.c + (py - core.y) * core.s;
            let v = (py - core.y) * core.c - (px - core.x) * core.s;
            let du = u.abs() - core.a;
            let dv = v.abs() - core.b;
            if du > pad || dv > pad || (du < 0. && dv < 0.) || selection.contains(px, py) {
                continue;
            }
            let p = im[(i, j)].0;
            let d = (0..3)
                .map(|k| (ink[k] as f64 - p[k] as f64).powi(2))
                .sum::<f64>();
            if d > c.tolerance.powi(2) {
                continue;
            }
            if du >= 0. && dv <= 1. {
                stripes[usize::from(u > 0.)][du as usize] = true
            }
            if dv >= 0. && du <= 1. {
                stripes[2 + usize::from(v > 0.)][dv as usize] = true
            }
        }
    }
    let limit = |side: &[bool; 48]| {
        let mut gap = 0;
        for (offset, &seen) in side.iter().enumerate() {
            if seen {
                if gap >= 2 {
                    return (offset as f64 - 0.75).min(pad);
                }
                gap = 0;
            } else {
                gap += 1;
            }
        }
        pad
    };
    (
        limit(&stripes[0]).min(limit(&stripes[1])),
        limit(&stripes[2]).min(limit(&stripes[3])),
    )
}

/// Estimate an initial baseline from the trimmed projection of ink. Only
/// use this for a single line, on demand. Preserve size and font styling.
pub fn fit_line(p: &mut Project, v: &Value) -> Result<String> {
    let id = text(v, "id")?;
    let t = num(v, "t", -1);
    let c = p.clip(&id)?;
    let style = v["initialStyle"] == true && c.type_track.is_none();
    ensure!(
        c.kind == "patch" && c.active(t),
        "请选择当前帧上的画面改字层"
    );
    let im = Media::default().source(p, p.clip(&c.parent)?, t)?;
    let pose = c.word_pose(t);
    let (w, h) = im.dimensions();
    let g = pose.axes(w, h);
    let [x, y, a, b] = g.bounds(w, h, 0.);
    let mut dots = vec![];
    let ink = rgb(&c.ink_color);
    let step = (((a as f32 * b as f32) / 75000.).sqrt().ceil() as usize).max(1);
    for j in (y..y + b).step_by(step) {
        for i in (x..x + a).step_by(step) {
            let p = im[(i, j)].0;
            let d = (0..3)
                .map(|k| (ink[k] as f64 - p[k] as f64).powi(2))
                .sum::<f64>();
            if d < c.tolerance.powi(2) && g.contains(i as f64 + 0.5, j as f64 + 0.5) {
                dots.push((i as f64 + 0.5, j as f64 + 0.5));
            }
        }
    }
    ensure!(
        dots.len() >= 24 && ((dots.len() * step * step) as f64) < g.a * g.b * 2.5,
        "原字颜色不明确，请先设置原字色或缩小选区"
    );
    let mut values = Vec::with_capacity(dots.len());
    let mut span = |a: f64, trim: f64| {
        values.clear();
        let (s, c) = a.to_radians().sin_cos();
        values.extend(dots.iter().map(|&(x, y)| -x * s + y * c));
        let n = values.len();
        let k = (trim * n as f64) as usize;
        let low = *values.select_nth_unstable_by(k, f64::total_cmp).1;
        let high = *values.select_nth_unstable_by(n - k - 1, f64::total_cmp).1;
        (high - low, (high + low) / 2.)
    };
    let mut angle = pose.tilt;
    let mut height = f64::MAX;
    for (half, step) in [(50, 1.), (12, 0.1)] {
        let center = angle;
        for i in -half..=half {
            let test = center + step * i as f64;
            let diff = span(test, 0.01).0;
            if diff < height {
                height = diff;
                angle = test
            }
        }
    }
    let (dy, v) = span(angle, 0.001);
    let (dx, u) = span(angle - 90., 0.001);
    ensure!(
        dx > dy * 1.28 && dy >= 3.,
        "无法判断单行方向，请拖动旋转手柄"
    );
    let (s, co) = angle.to_radians().sin_cos();
    let pad = (c.halo * pose.zoom + (dy * 0.12).clamp(4., 8.) + 2.).clamp(6., 46.);
    let core = Axes {
        x: u * co - v * s,
        y: u * s + v * co,
        a: dx * 0.5,
        b: dy * 0.5,
        s,
        c: co,
    };
    let (px, py) = guarded_padding(&im, g, core, c, pad);
    let (rw, rh) = (dx + 2. * px, dy + 2. * py);
    let rect = [
        (u * co - v * s - rw / 2.) / w as f64,
        (u * s + v * co - rh / 2.) / h as f64,
        rw / w as f64,
        rh / h as f64,
    ];
    ensure!(valid_rect(rect), "文字接近边界，请手动旋转修复框");
    let result = p.edit(&json!({"op":"region","id":id,"t":t,"rect":rect,"tilt":angle}))?;
    if style {
        let c = p.clips.iter_mut().find(|a| a.id == id).unwrap();
        c.size = (dy * 1.18).round().clamp(4., 4096.);
        c.width = rw;
    }
    Ok(result)
}
fn word_pattern(im: &RgbaImage, hit: WordPose) -> Option<crate::reacquire::Pattern> {
    let (w, h) = im.dimensions();
    let axes = hit.axes(w, h);
    let [x, y, a, b] = axes.bounds(w, h, 0.);
    crate::reacquire::Pattern::new(im, [w, h], [x, y, x + a, y + b].map(|v| v as usize), |i| {
        axes.contains(
            (x + i as u32 % a) as f64 + 0.5,
            (y + i as u32 / a) as f64 + 0.5,
        )
    })
}

// After a gap, check both added and removed strokes within each part of
// the line. High whole-word correlation alone can miss a changed digit.
fn same_strokes(
    reference: &GrayImage,
    now: &GrayImage,
    key: WordPose,
    delta: [f32; 2],
    pose: crate::flow::Pose,
) -> bool {
    let (w, h) = reference.dimensions();
    let g = key.axes(w, h);
    let cols = (1.8 * g.a / g.b).ceil().clamp(1., 48.) as usize;
    let sample = |im: &GrayImage, [x, y]: [f32; 2]| {
        crate::flow::sample(
            im,
            (x - 0.5).clamp(0., w as f32 - 1.001),
            (y - 0.5).clamp(0., h as f32 - 1.001),
        )
    };
    for block in 0..cols {
        let (mut norm, mut diff) = (0., 0.);
        for j in 0..24 {
            let b = g.b * ((j as f64 + 0.5) / 12. - 1.);
            for i in 0..14 {
                let a = g.a * (2. * (block as f64 + (i as f64 + 0.5) / 14.) / cols as f64 - 1.);
                let [x, y] = [(g.c * a - g.s * b) as f32, (g.s * a + g.c * b) as f32];
                let old = sample(reference, [g.x as f32 + x, g.y as f32 + y]);
                let new = sample(
                    now,
                    offset(pose.z, [delta[0] + x, delta[1] + y], pose.center),
                );
                norm += old * old + new * new;
                diff += (old - new) * (old - new);
            }
        }
        if norm > 8. * 255. * 255. && diff > norm * 0.18 {
            return false;
        }
    }
    true
}

/// Distance to the old ink suppresses false locks on unrelated texture.
fn ink_field(im: &RgbaImage, c: &Clip) -> GrayImage {
    let ink = rgb(&c.ink_color).map(i32::from);
    let k = 255. / (c.tolerance as f32 * 2.15).clamp(112., 290.);
    let mut map = GrayImage::new(im.width(), im.height());
    for (p, out) in im.as_raw().chunks_exact(4).zip(map.as_mut()) {
        let d = (p[0] as i32 - ink[0]).pow(2)
            + (p[1] as i32 - ink[1]).pow(2)
            + (p[2] as i32 - ink[2]).pow(2);
        *out = (255. - k * (d as f32).sqrt()) as u8;
    }
    map
}
fn seed(im: &GrayImage, h: WordPose) -> Result<(Tracker, Vec<[f32; 2]>, [f32; 2])> {
    let (iw, ih) = im.dimensions();
    let g = h.axes(iw, ih);
    let [x, y, w, height] = g.bounds(iw, ih, 1.);
    let mut runs = vec![];
    let mut dots = vec![];
    let center = [x as f32 + w as f32 * 0.5, y as f32 + height as f32 * 0.5];
    for j in 0..height {
        let mut start = None;
        for i in 0..=w {
            let (u, v) = (x + i, y + j);
            if i < w && g.contains(u as f64 + 0.5, v as f64 + 0.5) && im[(u, v)][0] > 105 {
                start.get_or_insert(i);
                if im[(u, v)][0] > 150 {
                    dots.push([u as f32 + 0.5 - center[0], v as f32 + 0.5 - center[1]])
                }
            } else if let Some(l) = start.take() {
                runs.push([j, l, i]);
            }
        }
    }
    ensure!(
        dots.len() >= 10,
        "第 {} 帧缺少可匹配的笔画，请校准原字颜色和范围",
        h.f
    );
    ensure!(
        dots.len() * 5 < (g.a * g.b * 16.) as usize,
        "原字色覆盖过多背景，请重新取色或降低色差"
    );
    let step = (dots.len() / 800).max(1);
    let dots = dots.into_iter().step_by(step).collect();
    let r = [
        x as f64 / iw as f64,
        y as f64 / ih as f64,
        w as f64 / iw as f64,
        height as f64 / ih as f64,
    ];
    let delta = [g.x as f32 - center[0], g.y as f32 - center[1]];
    Ok((
        Tracker::lettering(im.clone(), r, &Matte { w, h: height, runs }),
        dots,
        delta,
    ))
}
fn offset(z: [f32; 2], v: [f32; 2], q: [f32; 2]) -> [f32; 2] {
    [
        q[0] + v[0] * z[0] - v[1] * z[1],
        q[1] + v[0] * z[1] + v[1] * z[0],
    ]
}
pub fn follow(
    p: &mut Project,
    id: &str,
    t: i64,
    between: bool,
    mut progress: impl FnMut(f64) -> Result<()>,
) -> Result<Value> {
    let c = p.clip(id)?;
    ensure!(
        c.kind == "patch" && c.active(t),
        "请选择当前帧的画面改字图层"
    );
    let parent = p.clip(&c.parent)?;
    let a = p.asset(&parent.asset)?;
    ensure!(a.kind == "video", "文字跟踪需要视频片段");
    let mut list = initial(c, t);
    let mut keys: Vec<_> = list
        .iter()
        .copied()
        .filter(|h| h.key && h.f >= c.bounds().0 && h.f < c.bounds().1)
        .collect();
    keys.sort_by_key(|a| a.f);
    ensure!(!keys.is_empty(), "请先在本片段设置文字参考帧");
    let (mut lo, mut hi) = c.bounds();
    if between {
        let i = keys
            .windows(2)
            .position(|x| x[0].f <= c.local(t) && c.local(t) <= x[1].f)
            .context("请将播放头移到两个参考帧之间")?;
        lo = keys[i].f;
        hi = keys[i + 1].f + 1;
        keys = keys[i..=i + 1].to_vec();
    }
    crate::evidence::track_budget(hi - lo, size_of::<WordPose>())?;
    let (w, h) = fit(p, a);
    let s = (1280. / w.max(h) as f64).min(1.);
    let (w, h) = (
        ((w as f64 * s).round() as u32).max(1),
        ((h as f64 * s).round() as u32).max(1),
    );
    let origin = parent.local(c.start) - c.local(c.start);
    let source = crate::memo::visual(p, parent, || progress(0.))?;
    let key = crate::review::object_hash(&(
        "glyph-path-v2",
        source,
        w,
        h,
        origin,
        lo,
        hi,
        &c.ink_color,
        c.tolerance,
        &keys,
    ))?;
    let out = crate::evidence::track_cache(&key, || {
        let mut reader = Media::default();
        let mut read = |n, back| reader.measured(a, origin + n, p.rate(), w, h, back);
        let mut out: BTreeMap<i64, (WordPose, i64)> = BTreeMap::new();
        let total = hi - lo + keys.last().unwrap().f - keys[0].f;
        let mut done = 0;
        for (i, &k) in keys.iter().enumerate() {
            let anchor = read(k.f, false)?;
            let orig = ink_field(&anchor, c);
            out.insert(k.f, (k, 0));
            done += 1;
            let left = if i > 0 { keys[i - 1].f + 1 } else { lo };
            let right = keys.get(i + 1).map_or(hi - 1, |r| r.f - 1);
            for dir in [1, -1] {
                let mut f = k.f + dir;
                if f < left || f > right {
                    continue;
                }
                let mut search = crate::reacquire::Search::new(p.rate());
                let mut last = k;
                let mut clear = anchor.clone();
                let (mut tr, dots, delta) = seed(&orig, k)
                    .with_context(|| format!("请复核时间线第 {} 帧的原字", c.timeline(k.f)))?;
                while f >= left && f <= right {
                    progress(done as f64 / total as f64)?;
                    let n = f;
                    f += dir;
                    done += 1;
                    let frame = read(n, dir < 0)?;
                    let resumed = search.misses > 0;
                    let jump = crate::reacquire::change(&clear, &frame);
                    if jump > if resumed { 35. } else { 45. } {
                        break;
                    }
                    let dt = n.abs_diff(last.f);
                    let mut ratio = 0.;
                    let est = search
                        .offset(&frame, &clear, dt, [0.; 2])
                        .and_then(|shift| {
                            tr.advance_verified(
                                ink_field(&frame, c),
                                resumed.then_some((shift, dt as usize)),
                                |pose, im| {
                                    let count = dots
                                        .iter()
                                        .filter(|&&u| {
                                            let [x, y] = offset(pose.z, u, pose.center);
                                            x >= 0.
                                                && y >= 0.
                                                && x < w as f32
                                                && y < h as f32
                                                && im[(x as u32, y as u32)][0] > 100
                                        })
                                        .count();
                                    ratio = count as f32 / dots.len() as f32;
                                    if resumed {
                                        ratio >= 0.72 && same_strokes(&orig, im, k, delta, pose)
                                    } else {
                                        ratio >= 0.59
                                    }
                                },
                            )
                        });
                    let Some(est) = est else {
                        if !search.miss(|| word_pattern(&clear, last), || word_pattern(&anchor, k))
                        {
                            break;
                        }
                        continue;
                    };
                    let pose = est.pose;
                    let [x, y] = offset(pose.z, delta, pose.center);
                    let z = pose.scale() as f64;
                    let (a, b) = (k.rect[2] * z, k.rect[3] * z);
                    let rect = [
                        x as f64 / w as f64 - a / 2.,
                        y as f64 / h as f64 - b / 2.,
                        a,
                        b,
                    ];
                    if !valid_rect(rect) || !(0.02..=40.).contains(&(k.zoom * z)) {
                        break;
                    }
                    let hit = WordPose {
                        f: n,
                        rect,
                        tilt: k.tilt + pose.angle() as f64,
                        zoom: k.zoom * z,
                        score: est.quality.min(ratio).min(if resumed { 0.53 } else { 1. }),
                        support: est.support,
                        key: false,
                    };
                    let prev = last.center(w, h);
                    search.accept([
                        (x - prev[0] as f32) / dt as f32,
                        (y - prev[1] as f32) / dt as f32,
                    ]);
                    last = hit;
                    clear = frame;
                    let d = (k.f - n).abs();
                    if out.get(&n).is_none_or(|(old, dist)| {
                        hit.score + 0.45 * (*dist - d) as f32 / (*dist + d) as f32 > old.score
                    }) {
                        out.insert(n, (hit, d));
                    }
                }
            }
        }
        Ok(out.into_values().map(|(a, _)| a).collect())
    })?;
    progress(1.)?;
    list.retain(|h| h.f < lo || h.f >= hi);
    list.extend(out);
    install(p, id, list)?;
    p.check()?;
    let out = p.clip(id)?;
    crate::evidence::tracked(out, p.clip(&out.parent)?, lo, hi, report(out, false)?)
}

#[cfg(test)]
mod edge_tests {
    use super::*;
    use image::Rgba;
    #[test]
    fn fitting_keeps_connected_edges_and_avoids_nearby_ink() {
        let mut im = RgbaImage::from_pixel(180, 90, Rgba([22, 39, 50, 255]));
        let glyph = Rgba([253, 250, 244, 255]);
        let c = Clip {
            ink_color: "#fefefc".into(),
            ..Default::default()
        };
        let core = Axes {
            x: 90.,
            y: 45.,
            a: 60.,
            b: 15.,
            s: 0.,
            c: 1.,
        };
        let selection = Axes {
            a: 61.,
            b: 16.,
            ..core
        };
        // The user's left edge cuts through the first stroke.
        for x in 26..34 {
            for y in 33..58 {
                im[(x, y)] = glyph
            }
        }
        assert_eq!(guarded_padding(&im, selection, core, &c, 9.), (9., 9.));
        // A different word starts 6px to the right. Another line is 5px lower.
        for x in 156..164 {
            for y in 34..56 {
                im[(x, y)] = glyph
            }
        }
        for x in 64..113 {
            for y in 65..74 {
                im[(x, y)] = glyph
            }
        }
        let (u, v) = guarded_padding(&im, selection, core, &c, 9.);
        let r = Axes {
            a: core.a + u,
            b: core.b + v,
            ..core
        };
        assert!(r.contains(26., 36.));
        assert!(!r.contains(156., 40.) && !r.contains(71., 65.));
    }
}
