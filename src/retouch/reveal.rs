//! Recover background seen through gaps in stationary on-screen type.
//! Analysis is explicit. Playback samples only the accepted local correction.
use super::*;
use crate::cue::Matte;
use anyhow::Context;
use image::imageops;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

mod align;
mod blocks;
mod continuation;
mod fading;
mod refine;
pub(super) mod samples;
mod synthesis;
mod window;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Exposure {
    pub f: i64,
    reference: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    opposite: Option<i64>,
    pub sources: Vec<i64>,
    pub observed: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    footprint: Option<samples::Footprint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    still: Option<StillSample>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    through: Option<fading::Signal>,
    rect: [f64; 4],
    area: [u32; 4],
    rgba: Matte,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct StillSample {
    frame: i64,
    pixels: usize,
    #[serde(default)]
    aligned: usize,
}

struct Still {
    frame: i64,
    source: i64,
    local_limit: u64,
    signature: [u8; 384],
    image: RgbaImage,
}

fn extend_span(spans: &mut Vec<[i64; 3]>, t: i64, reference: i64) {
    if let Some(span) = spans.last_mut()
        && span[1] == t
        && span[2] == reference
    {
        span[1] += 1;
    } else {
        spans.push([t, t + 1, reference]);
    }
}

pub fn summary(c: &Clip) -> Option<Value> {
    let saved = &c.slot.as_ref()?.reveals;
    if saved.is_empty() {
        return None;
    }
    let mut spans = Vec::new();
    let mut opposites = Vec::new();
    let mut stills = Vec::new();
    let mut times = Vec::new();
    let mut maps = Vec::new();
    let mut observed = 0;
    let mut active = false;
    for item in saved {
        let t = c.start + item.f - c.offset;
        if !c.active(t) {
            continue;
        }
        extend_span(&mut spans, t, c.start + item.reference - c.offset);
        if let Some(second) = item.opposite {
            extend_span(&mut opposites, t, c.start + second - c.offset);
        }
        if let Some(s) = &item.still {
            extend_span(&mut stills, t, c.start + s.frame - c.offset);
        }
        times.push(t);
        let available = at(c, t).is_some();
        active |= available;
        if available && item.footprint.is_some() {
            maps.push(t);
        }
        observed += item.observed;
    }
    (!times.is_empty()).then(|| {
        json!({"ranges":crate::motion::ranges(times.into_iter()),
        "sampleMaps":crate::motion::ranges(maps.into_iter()),
        "opposites":opposites,
        "references":spans,"stills":stills,"observedPixels":observed,"active":active})
    })
}

impl Exposure {
    pub(crate) fn valid(&self) -> bool {
        let [_, _, w, h] = self.area;
        let pixels = w as u64 * h as u64;
        pixels <= 4_500_000
            && self.rgba.len() as u64 == pixels * 4
            && self.observed as u64 <= pixels
            && self.through.as_ref().is_none_or(|s| s.valid(pixels))
            && self.footprint.as_ref().is_none_or(|f| {
                f.map.len() as u64 == pixels.div_ceil(4)
                    && f.pixels as u64 <= pixels
                    && self.observed <= f.pixels
            })
            && self
                .still
                .as_ref()
                .is_none_or(|s| s.frame.unsigned_abs() < 100_000_000 && s.pixels <= self.observed)
            && self.f.unsigned_abs() < 100_000_000
            && self.reference.unsigned_abs() < 100_000_000
            && self.opposite.is_none_or(|s| s.unsigned_abs() < 100_000_000)
            && valid_rect(self.rect)
    }
    pub(crate) fn bytes(&self) -> usize {
        self.rgba.len() + self.footprint.as_ref().map_or(0, |f| f.map.len())
    }
    pub(super) fn footprint_pixels(&self) -> Option<usize> {
        self.footprint.as_ref().map(|f| f.pixels)
    }
    pub(super) fn report(&self, c: &Clip, pixels: usize) -> Value {
        let still = self.still.as_ref().map(|s| c.start + s.frame - c.offset);
        let count = self.still.as_ref().map_or(0, |s| s.pixels);
        json!({
            "method":"reveal","pixels":pixels,"estimatedPixels":pixels,
            "sourceFrames":self.sources,"observedPixels":self.observed,
            "sampledArea":self.footprint_pixels(),
            "reference": c.start + self.reference - c.offset,
            "opposite": self.opposite.map(|v| c.start + v - c.offset),
            "still":still,"stillPixels":count,
            "through":self.through,
            "alignedStillPixels":self.still.as_ref().map_or(0, |s| s.aligned),
            "localFlow":self.observed>count || self.still.as_ref().is_some_and(|s| s.aligned>0),
            "reason":"按局部匹配估算，请核对运动轮廓和静止背景的接缝"
        })
    }
    fn matches(&self, hole: &Hole) -> bool {
        self.area == [hole.x, hole.y, hole.w as u32, hole.h as u32]
            && self.rgba.len() == 4 * hole.data.len()
    }
    pub(super) fn restore(&self, hole: &Hole, fill: &mut [Color]) {
        for &i in &hole.pixels {
            let q = &self.rgba[4 * i..][..4];
            if q[3] > 0 {
                let src = [q[0] as f32, q[1] as f32, q[2] as f32];
                fill[i] = add(fill[i], scale(sub(src, fill[i]), q[3] as f32 / 255.));
            }
        }
    }
}

pub(crate) fn at(c: &Clip, t: i64) -> Option<&Arc<Exposure>> {
    let items = &c.slot.as_ref()?.reveals;
    if items.is_empty() || c.clean_frame.is_some() || c.clean_other.is_some() || !ink::supported(c)
    {
        return None;
    }
    let f = c.local(t);
    let item = items.get(items.binary_search_by_key(&f, |a| a.f).ok()?)?;
    (item.rect == c.rect).then_some(item)
}

pub(super) fn active<'a>(c: &'a Clip, t: i64, hole: &Hole) -> Option<&'a Exposure> {
    at(c, t).map(Arc::as_ref).filter(|e| e.matches(hole))
}

struct View {
    source: i64,
    left: u32,
    top: u32,
    lettering: [u32; 4],
    subsampled: bool,
    image: RgbaImage,
    gray: Vec<u8>,
    block: Vec<u32>,
    corners: Vec<align::Feature>,
}

impl View {
    fn dims(&self) -> (usize, usize) {
        (self.image.width() as usize, self.image.height() as usize)
    }

    fn new(
        raw: &RgbaImage,
        c: &Clip,
        t: i64,
        source: i64,
        bounds: [u32; 4],
        subsampled: bool,
    ) -> Self {
        let [left, top, width, height] = bounds;
        let image = imageops::crop_imm(raw, left, top, width, height).to_image();
        let [x, y, rw, rh] = crate::coords::pixel_rect(raw.dimensions(), c.rect);
        let tone = rgb(&c.ink_color).map(f32::from);
        let strokes = crate::template::ink_at(c, t);
        let limit = (c.tolerance as f32 * 1.1).max(60.).powi(2);
        let (w, h) = (width as usize, height as usize);
        let mut gray = Vec::with_capacity(w * h);
        let mut block = vec![0; (w + 1) * (h + 1)];
        for (j, row) in image.rows().enumerate() {
            let mut sum = 0;
            for (i, pixel) in row.enumerate() {
                let p = color(pixel);
                let (u, v) = (i as u32 + left, j as u32 + top);
                gray.push(lum(p).round() as u8);
                if (x..x + rw).contains(&u)
                    && (y..y + rh).contains(&v)
                    // Fading glyphs can be well outside the colour key. A
                    // measured stroke is never a background observation.
                    && strokes.map_or_else(|| norm(sub(p, tone)) < limit, |s| {
                        s.has(((u - x) as f64 + 0.5) / rw as f64, ((v - y) as f64 + 0.5) / rh as f64)
                    })
                {
                    sum += 1
                }
                let k = (j + 1) * (w + 1) + i + 1;
                block[k] = block[k - w - 1] + sum;
            }
        }
        let mut view = Self {
            source,
            left,
            top,
            lettering: [x, y, rw, rh],
            subsampled,
            image,
            gray,
            block,
            corners: vec![],
        };
        view.corners = view.features();
        view
    }

    fn clear(&self, x: f32, y: f32) -> bool {
        self.visible(x, y, 4)
    }

    fn clear_pixel(&self, x: f32, y: f32) -> bool {
        self.visible(x, y, 3)
    }

    fn visible(&self, x: f32, y: f32, side: usize) -> bool {
        let (w, h) = self.dims();
        if x < 2. || y < 2. || x >= w as f32 - 3. || y >= h as f32 - 3. {
            return false;
        }
        // Exclude the antialiased rim around every tap. An integer sample
        // needs a 3×3 square, a bilinear one 4×4. A second rim here loses
        // window posts and other narrow features between strokes.
        let i = (y as usize - 1) * (w + 1) + x as usize - 1;
        let j = i + side * (w + 1);
        self.block[j + side] - self.block[i + side] == self.block[j] - self.block[i]
    }
}

fn signature(im: &RgbaImage) -> [u8; 384] {
    std::array::from_fn(|i| {
        let x = (2 * (i % 24) as u32 + 1) * im.width() / 48;
        let y = (2 * (i / 24) as u32 + 1) * im.height() / 32;
        lum(color(&im[(x, y)])) as u8
    })
}

fn same_shot(a: &[u8; 384], b: &[u8; 384]) -> bool {
    a.iter()
        .zip(b)
        .map(|(&x, &y)| x.abs_diff(y) as usize)
        .sum::<usize>()
        <= 46 * a.len()
}

struct Search {
    anchor: i64,
    first: i64,
    last: i64,
    history: usize,
    ahead: usize,
    bounds: [u32; 4],
    axes: crate::inscription::Axes,
    zoom: f64,
}

impl Search {
    fn range(&self) -> [i64; 2] {
        [self.first.min(self.last), self.first.max(self.last) + 1]
    }

    fn new(
        p: &Project,
        c: &Clip,
        [start, end]: [i64; 2],
        change: &crate::solve::Change,
    ) -> Result<Self> {
        let (reference, opposite) = (change.reference, change.opposite);
        ensure!(ink::supported(c), "请选择使用细节修复的静止文字层");
        let parent = p.clip(&c.parent)?;
        ensure!(c.text != c.original, "请先完成静止原字的换写");
        ensure!(
            parent.kind == "video"
                && parent.warp.is_none()
                && c.clean_frame.is_none()
                && c.clean_other.is_none(),
            "请使用原速视频上的静止文字，先撤下手工底图"
        );
        let anchor = reference.context("请选择同镜头内的取样边界")?;
        ensure!(
            c.applies(anchor) && !(start..end).contains(&anchor),
            "请在同一字层的修复段之前或之后指定取样边界"
        );
        let (w, h) = fit(p, p.asset(&parent.asset)?);
        let pose = c.word_pose(start);
        let g = pose.axes(w, h);
        let bounds = g.bounds(w, h, 136.);
        let [_, _, rw, rh] = g.bounds(w, h, 24.);
        crate::evidence::track_budget(end - start, rw as usize * rh as usize * 4)?;
        let view_bytes = bounds[2] as usize * bounds[3] as usize * 9;
        let back = anchor < start;
        let queued_bytes = view_bytes + rw as usize * rh as usize * 32;
        let ahead = if let Some(bound) = opposite {
            ensure!(
                c.applies(bound)
                    && if back {
                        bound >= end - 1
                    } else {
                        bound <= start
                    },
                "另一侧的取样边界需在同一字层上，包含整个修复段"
            );
            let n = (p.rate().frames(1) as usize)
                .min(30)
                .min((96 << 20) / queued_bytes);
            ensure!(n > 0, "两侧取样区域过大，请缩小字区");
            n
        } else {
            0
        };
        let history = (p.rate().frames(1) as usize)
            .min(((192 << 20) - ahead * queued_bytes) / view_bytes.max(1))
            .max(1);
        let first = if back {
            anchor.max(start - history as i64)
        } else {
            anchor.min(end - 1 + history as i64)
        };
        let last = if back {
            opposite.unwrap_or(end - 1).min(end - 1 + ahead as i64)
        } else {
            opposite.unwrap_or(start).max(start - ahead as i64)
        };
        if let Some(t) = change.still {
            ensure!(
                parent.active(t) && !c.active(t),
                "请在同一段视频上选择字层范围外的无字帧"
            );
        }
        Ok(Self {
            anchor,
            first,
            last,
            history,
            ahead,
            bounds,
            axes: g,
            zoom: pose.zoom,
        })
    }
}

pub(crate) fn plan(
    p: &Project,
    c: &Clip,
    range: [i64; 2],
    allowed: &[[i64; 2]],
    change: &crate::solve::Change,
) -> Result<Value> {
    let existing = crate::motion::ranges(
        c.slot
            .as_ref()
            .context("请选择已有文字层")?
            .reveals
            .iter()
            .map(|e| c.start + e.f - c.offset)
            .filter(|&t| range[0] <= t && t < range[1]),
    );
    let selected = crate::ranges::intersect(&existing, allowed);
    if change.remove {
        ensure!(!selected.is_empty(), "这段没有可撤下的邻帧补底");
        return Ok(json!({"mayChange":selected, "remove":true, "rect":c.rect}));
    }
    let search = Search::new(p, c, range, change)?;
    Ok(json!({
        "mayChange":allowed, "replace":selected,"rect":c.rect,
        "sampleRange":search.range(), "reference":search.anchor, "opposite":change.opposite,
        "still":change.still,"stopOn":["cut","noObservation"]
    }))
}

pub(crate) fn correct(
    p: &mut Project,
    id: &str,
    [start, end]: [i64; 2],
    change: &crate::solve::Change,
    mut progress: impl FnMut(f64) -> Result<()>,
) -> Result<Value> {
    let c = p.clip(id)?;
    let (opposite, still, remove) = (change.opposite, change.still, change.remove);
    ensure!(
        c.start <= start && start < end && end <= c.end(),
        "请在画面文字层内选择局部修复时段"
    );
    let write = change.writable(c, [start, end])?;
    let selected = |t: i64| {
        let i = write.partition_point(|s| s[1] <= t);
        write.get(i).is_some_and(|s| s[0] <= t)
    };
    let (lo, hi) = (c.local(start), c.local(end));
    let mut frames = Vec::new();
    let mut changed = Vec::new();
    let mut sources = std::collections::BTreeSet::new();
    let mut observed = 0;
    let mut still_pixels = 0;
    let mut aligned = 0;
    let mut pixels = 0;
    let mut source_range = [start, end];
    if remove {
        changed.extend(
            c.slot
                .as_ref()
                .context("这段没有已采纳的邻帧补底")?
                .reveals
                .iter()
                .filter(|e| (lo..hi).contains(&e.f))
                .map(|e| start + e.f - lo)
                .filter(|&t| selected(t)),
        );
        ensure!(!changed.is_empty(), "这段没有已采纳的邻帧补底");
    } else {
        let parent = p.clip(&c.parent)?;
        let search = Search::new(p, c, [start, end], change)?;
        source_range = search.range();
        let Search {
            anchor,
            first,
            last,
            history,
            ahead,
            bounds,
            axes: g,
            zoom,
        } = search;
        let back = first <= last;
        let subsampled = p
            .asset(&parent.asset)?
            .signal
            .as_ref()
            .is_some_and(|s| s.chroma_subsampled());
        let mut media = Media::default();
        let clean = if let Some(t) = still {
            let raw = media.take_source(p, parent, t)?;
            let [x, y, w, h] = bounds;
            Some(Still {
                frame: c.local(t),
                source: parent.local(t),
                local_limit: p.rate().frames(1) as u64,
                signature: signature(&raw),
                image: imageops::crop_imm(&raw, x, y, w, h).to_image(),
            })
        } else {
            None
        };
        let mut window = window::Window::new(history);
        let count = first.abs_diff(last) as usize + 1;
        for i in 0..count + ahead {
            progress(i as f64 / (count + ahead) as f64)?;
            if i < count {
                let t = first + if back { i as i64 } else { -(i as i64) };
                ensure!(
                    c.applies(t) && parent.active(t),
                    "第 {t} 帧不在连续可见范围内"
                );
                let raw = media.take_source(p, parent, t)?;
                let view = View::new(&raw, c, t, parent.local(t), bounds, subsampled);
                let hole = if selected(t) {
                    Hole::new(&raw, g, c, t, zoom).map(|mut hole| {
                        hole.protect(&foreground::detect(&raw, c, t).pixels);
                        if let Some(gate) = ink_gate(&raw, c, t) {
                            hole.pixels.retain(|&k| {
                                gate(hole.x + (k % hole.w) as u32, hole.y + (k / hole.w) as u32)
                                    > 0.
                            });
                        }
                        hole
                    })
                } else {
                    None
                };
                window.push(t, view, signature(&raw), hole);
            }
            if i < ahead {
                continue;
            }
            let mut frame = window.current();
            let t = frame.t;
            if let Some(mut hole) = frame.hole.take() {
                pixels += hole.pixels.len();
                let background = clean
                    .as_ref()
                    .filter(|b| same_shot(&frame.signature, &b.signature));
                if let Some(e) = synthesis::recover(
                    &frame.view,
                    &window.donors(opposite.is_some()),
                    background,
                    &mut hole,
                    c,
                    t,
                    (anchor, opposite),
                ) {
                    changed.push(t);
                    sources.extend(e.sources.iter().copied());
                    observed += e.observed;
                    if let Some(sample) = &e.still {
                        still_pixels += sample.pixels;
                        aligned += sample.aligned;
                    }
                    frames.push(Arc::new(e));
                }
            }
            window.finish(frame);
        }
        ensure!(
            !frames.is_empty(),
            "没有在同镜头找到可靠露出的背景，请换一段取样或保留原稿"
        );
    }
    changed.sort_unstable();
    let old = &c.slot.as_ref().unwrap().reveals;
    // A hole in this attempt does not revoke a previously accepted frame.
    let retained = crate::motion::ranges(
        old.iter()
            .filter(|e| (lo..hi).contains(&e.f))
            .map(|e| start + e.f - lo)
            .filter(|t| changed.binary_search(t).is_err()),
    );
    let mut next: Vec<_> = old
        .iter()
        .filter(|e| changed.binary_search(&(start + e.f - lo)).is_err())
        .cloned()
        .collect();
    next.extend(frames);
    next.sort_by_key(|e| e.f);
    crate::evidence::track_budget(1, next.iter().map(|e| e.bytes()).sum())?;
    p.clips
        .iter_mut()
        .find(|c| c.id == id)
        .unwrap()
        .slot
        .as_mut()
        .unwrap()
        .reveals = next;
    let visits = crate::motion::ranges(changed.iter().copied());
    let skipped = crate::motion::ranges(
        (start..end).filter(|t| selected(*t) && changed.binary_search(t).is_err()),
    );
    Ok(
        json!({"method":"reveal","visits":visits,"lost":skipped,"tracked":changed.len(),"total":end-start,
        "review":changed.len(),"retained":retained,"preserved":crate::ranges::subtract(&[[start,end]],&write),"sampleRange":source_range,"sourceFrames":sources,
        "opposite":opposite,
        "observedPixels":observed,"still":still,"stillPixels":still_pixels,"alignedStillPixels":aligned,
        "strokePixels":pixels,"removed":remove}),
    )
}
