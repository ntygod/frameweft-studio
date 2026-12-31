//! Published inputs. The source clip owns timing and geometry. A replacement
//! is a second source cursor, never a destructive change to the original asset.
use crate::{media::Media, model::*};
#[path = "transfer.rs"]
mod transfer;
pub mod unmix;
mod reflow;
pub use reflow::Flow;
use anyhow::{Context, Result, ensure};
use image::RgbaImage;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{path::Path, sync::Arc};
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Slot {
    pub role: String,
    pub adapt: bool,
    pub suppressed: bool,
    /// Render the original pixels while both value and fitted style match.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raw_style: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dock: Option<Dock>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flow: Option<Flow>,
    pub group: String,
    pub label: String,
    pub replacement: String,
    pub fit: String,
    pub focus: [f64; 2],
    pub repeat: bool,
    pub tint: String,
    pub visible: String,
    pub wrap: bool,
    pub min_scale: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stamp: Option<Arc<Stamp>>,
    /// Local source frames. A dim title can borrow just the earlier/later
    /// stroke footprint without changing the rest of the repair.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ink: Vec<InkSpan>,
    /// Selected source-local frames with evidence under a stationary title.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) reveals: Vec<Arc<crate::retouch::reveal::Exposure>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) digits: Option<Arc<crate::compose::digits::Sheet>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transfer: Option<Arc<transfer::Transfer>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bottom: Option<crate::lift::Lift>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub border: Option<Border>,
}
// A short, stable cache key for non-text changes. Geometry and animation
// are included so a human can move the original title without retyping it.
// Exclude track, ID, labels and absolute frame; no second copy of stamp data.
pub(crate) fn text_style(c: &Clip) -> Option<String> {
    style_key(c, false, Appearance::Exact)
}

#[derive(Clone, Copy)]
enum Appearance {
    Exact,
    Lettering,
}

fn style_key(c: &Clip, source: bool, appearance: Appearance) -> Option<String> {
    let face = (
        &c.font, c.size, c.width, &c.color, c.bold, c.outline, c.shadow, &c.align, c.backdrop,
        &c.finish,
    );
    let mut fixed = crate::properties::Curves::new();
    let (opacity, fade_in, fade_out, keys) = match appearance {
        Appearance::Exact => (c.opacity, c.fade_in, c.fade_out, &c.keys),
        Appearance::Lettering => {
            for (name, points) in &c.keys {
                if name != "opacity" {
                    fixed.insert(name.clone(), points.clone());
                }
            }
            (1., 0, 0, &fixed)
        }
    };
    // Keep the serialized placement tuple identical for existing style keys.
    let placement = (c.x, c.y, c.angle, c.scale, opacity, fade_in, fade_out, keys);
    let data = if source {
        // Observations describe where the original is. Correcting a track
        // should not redraw the word. Do not walk a long track per frame.
        // Choosing the cell fit alone does not redraw a restored source line.
        let default_fit;
        let spec = match c.typeset.as_deref() {
            Some(s) if s.restore == crate::compose::Restoration::Glyph => {
                default_fit = crate::compose::Typeset {
                    restore: crate::compose::Restoration::Auto,
                    ..s.clone()
                };
                Some(&default_fit)
            }
            other => other,
        };
        serde_json::to_vec(&(face, placement, spec, c.tilt))
    } else {
        // Preserve the exact representation used by existing templates.
        serde_json::to_vec(&(
            face,
            placement,
            (
                c.rect,
                c.tilt,
                &c.motion,
                &c.type_track,
                &c.coverage,
                c.halo,
                &c.ink_color,
                &c.repair,
                &c.fill,
                c.tolerance,
                c.clean_frame,
                c.clean_other,
                c.clean_switch,
            ),
        ))
    }
    .ok()?;
    let sig = data.iter().fold(0xcbf29ce484222325u64, |s, &b| {
        (s ^ u64::from(b)).wrapping_mul(0x100000001b3)
    });
    let prefix = if source { "source/" } else { "" };
    Some(format!("{prefix}{sig:016x}"))
}

/// Capture only the style. The original pixels remain in the parent movie.
pub(crate) fn remember_text(c: &mut Clip) {
    c.slot = Some(Box::new(Slot {
        raw_style: style_key(c, true, Appearance::Exact),
        ..Slot::default()
    }));
}

pub(crate) fn keep_text(c: &mut Clip) -> Result<()> {
    remember_text(c);
    ensure!(
        uses_original(c),
        "这段文字暂不能保留原片建层，请核对原文和样式"
    );
    Ok(())
}

pub fn uses_original(c: &Clip) -> bool {
    c.plane.as_ref().is_none_or(|a| !a.artwork.iter().any(|i| i.visible()))
        && original_word(c)
}

/// Whether the original lettering is still sampled from the source,
/// independently of any extra art painted on the same plane.
pub fn original_word(c: &Clip) -> bool {
    c.text == c.original && original_style(c, Appearance::Exact)
}

// A changed word can still return to its original pixels. Only a plain
// source observation can be refit on another cut without a template dock.
pub(crate) fn observed_text(c: &Clip) -> bool {
    observed_style(c, Appearance::Exact)
}

// The renderer applies opacity after shaping. A fade must not reflow
// every other exposure. Keep source reuse and migration on the exact key.
pub(crate) fn observed_ink(c: &Clip) -> bool {
    observed_text(c)
        || (c.opacity != 1. || c.fade_in != 0 || c.fade_out != 0 || c.keys.contains_key("opacity"))
            && observed_style(c, Appearance::Lettering)
}

fn observed_style(c: &Clip, appearance: Appearance) -> bool {
    c.slot
        .as_ref()
        .and_then(|s| s.raw_style.as_deref())
        .is_some_and(|k| k.starts_with("source/"))
        && original_style(c, appearance)
}

fn original_style(c: &Clip, appearance: Appearance) -> bool {
    let Some(s) = &c.slot else { return false };
    let Some(key) = &s.raw_style else {
        return false;
    };
    let source = key.starts_with("source/");
    s.role == "text"
        && !s.suppressed
        && s.dock.is_none()
        && !s.adapt
        && c.cue.as_ref().is_none_or(|q| !q.touched)
        && c.typeset.as_ref().is_none_or(|v| v.runs.is_empty())
        && (c.plane.is_none() || source && c.decal().is_none())
        && style_key(c, source, appearance).as_ref() == Some(key)
}
impl Default for Slot {
    fn default() -> Self {
        Self {
            role: "text".into(),
            adapt: false,
            suppressed: false,
            raw_style: None,
            dock: None,
            flow: None,
            group: String::new(),
            label: String::new(),
            replacement: String::new(),
            fit: "contain".into(),
            focus: [0.5; 2],
            repeat: false,
            tint: String::new(),
            visible: String::new(),
            wrap: false,
            min_scale: 0.72,
            stamp: None,
            ink: Vec::new(),
            reveals: Vec::new(),
            digits: None,
            transfer: None,
            bottom: None,
            border: None,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InkSpan {
    pub start: i64,
    pub end: i64,
    pub reference: i64,
    pub mask: Arc<Stamp>,
}
pub(crate) fn ink_at(c: &Clip, t: i64) -> Option<&Arc<Stamp>> {
    let s = c.slot.as_ref()?;
    if !s.ink.is_empty() {
        let f = c.local(t);
        if let Some(span) = s.ink.iter().find(|r| r.start <= f && f < r.end) {
            return Some(&span.mask);
        }
    }
    s.stamp.as_ref()
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Stamp {
    w: usize,
    h: usize,
    rows: Vec<(usize, usize)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) fade: Option<crate::retouch::ink::Fade>,
}
impl Stamp {
    pub(crate) fn strokes(w: usize, fade: crate::retouch::ink::Fade) -> Arc<Self> {
        Arc::new(Self { w, h: fade.alpha.len()/w, rows: vec![], fade: Some(fade) })
    }
    fn rectangle() -> Arc<Self> {
        Arc::new(Self {
            w: 1,
            h: 1,
            rows: vec![(0, 1)],
            fade: None,
        })
    }
    pub(crate) fn solid(&self) -> bool {
        self.w == 1 && self.h == 1 && self.rows == [(0, 1)]
    }
    pub fn bytes(&self) -> usize {
        self.rows.capacity() * std::mem::size_of::<(usize, usize)>()
            + self.fade.as_ref().map_or(0, |v| {
                v.alpha.len() + v.levels.len() * 4 + v.edge.as_ref().map_or(0, |r| {
                    r.alpha.len() + r.luma.as_ref().map_or(0, |l| l.uncertainty.len())
                })
            })
    }
    pub fn has(&self, u: f64, v: f64) -> bool {
        if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
            return false;
        }
        let i = (v * self.h as f64) as usize * self.w + (u * self.w as f64) as usize;
        if let Some(fade) = &self.fade {
            return fade.alpha.get(i).is_some_and(|&a| a >= 128);
        }
        let j = self.rows.partition_point(|p| p.1 <= i);
        self.rows.get(j).is_some_and(|p| p.0 <= i)
    }
    fn capture(im: &RgbaImage, c: &Clip, t: i64) -> Option<Arc<Self>> {
        let [x, y, w, h] = c.region(t);
        let (iw, ih) = im.dimensions();
        let (w, h) = (
            (w * iw as f64).round() as usize,
            (h * ih as f64).round() as usize,
        );
        if w * h > 1500000 || w * h < 10 || c.tilt.abs() > 2. {
            return None;
        }
        let ink = rgb(&c.ink_color);
        let mark = c.slot.as_ref().is_some_and(|s| s.role == "mark");
        let mut rows: Vec<(usize, usize)> = vec![];
        let mut n = 0;
        for i in 0..w * h {
            let px = im.get_pixel(
                ((x * iw as f64).round() as u32 + (i % w) as u32).min(iw - 1),
                ((y * ih as f64).round() as u32 + (i / w) as u32).min(ih - 1),
            );
            let delta: [i16; 3] = std::array::from_fn(|i| px[i] as i16 - ink[i] as i16);
            let neutral = *delta.iter().max().unwrap() - *delta.iter().min().unwrap();
            if if mark {
                neutral < 26 && delta.iter().all(|q| q.abs() < 74)
            } else {
                delta.iter().map(|k| (*k as f64).powi(2)).sum::<f64>() < c.tolerance.powi(2)
            } {
                n += 1;
                if let Some(last) = rows.last_mut()
                    && last.1 == i
                {
                    last.1 += 1
                } else {
                    rows.push((i, i + 1))
                }
            }
        }
        (n * 100 > w * h && n * 2 < w * h).then(|| Arc::new(Self { w, h, rows, fade:None }))
    }
}
impl Slot {
    /// Lightweight copy for the editor inspector. The renderer retains the
    /// original slot, including its sampled coverage and temporal layers.
    pub fn omit_pixels(&mut self) {
        self.stamp = None;
        self.ink.clear();
        self.reveals.clear();
        self.digits = None;
        self.transfer = None;
        self.bottom = None;
    }

    /// Captured mattes carry measured opacity and must survive slot edits.
    pub fn rectangular(&self) -> Option<bool> {
        if self.role != "mark" || self.transfer.is_some() {
            return None;
        }
        match &self.stamp {
            None => Some(false),
            Some(s) if s.solid() => Some(true),
            _ => None,
        }
    }
    pub fn recovered(&self) -> Option<&unmix::Layer> {
        match self.transfer.as_deref()? {
            transfer::Transfer::Color(layer) => Some(layer),
            _ => None,
        }
    }
    pub(crate) fn undo_ink(
        &self,
        im: &mut RgbaImage,
        c: &Clip,
        t: i64,
        film: Option<&mut crate::linear::Film>,
    ) -> bool {
        if let Some(v) = &self.transfer {
            v.undo(im, c, t, film);
            true
        } else {
            false
        }
    }
    pub fn window(&self) -> bool {
        matches!(self.role.as_str(), "mark" | "inset" | "shot")
    }
    pub fn validate(&self, p: &Project, c: &Clip) -> Result<()> {
        ensure!(
            self.transfer.as_ref().is_none_or(|s| s.valid())
                && self.recovered().is_none_or(|_| self.role == "mark" && !c.captured())
                && self.flow.is_none_or(|f| f.valid())
                && self
                    .dock
                    .is_none_or(|d| (0.1..=5.).contains(&d.zoom)
                        && d.size.iter().all(|v| *v > 0 && *v <= 8192)),
            "模板重排或图形透明度无效"
        );
        if let Some(l) = &self.bottom {
            ensure!(
                self.role == "inset" || self.rectangular() == Some(true) && !c.captured(),
                "借帧补底适用于画中画和不透明矩形图形"
            );
            l.check(p, &removal(p.clip(&c.parent)?, c, None))?
        }
        ensure!(
            (self.replacement.is_empty()
                || matches!(p.asset(&self.replacement)?.kind.as_str(), "image" | "video"))
                && match self.role.as_str() {
                    "mark" | "inset" | "shot" => c.kind == "patch" && c.plane.is_none(),
                    "media" => matches!(c.kind.as_str(), "image" | "video"),
                    "subject" => c.lift.is_some(),
                    "audio" => c.kind == "audio",
                    "text" => c.lettering(),
                    _ => false,
                }
                && matches!(self.fit.as_str(), "cover" | "contain" | "inside")
                && self.focus.iter().all(|x| (0.0..=1.).contains(x))
                && (0.1..=1.).contains(&self.min_scale)
                && self.ink.iter().all(|r| {
                    self.role == "text" && r.start < r.end && r.mask.w <= 16384 && r.mask.h <= 16384
                })
                && self.reveals.iter().all(|r| self.role == "text" && r.valid())
                && self.reveals.windows(2).all(|pair| pair[0].f < pair[1].f)
                && self
                    .stamp
                    .as_ref()
                    .is_none_or(|s| s.w <= 16384 && s.h <= 16384),
            "槽位类型、布局或素材无效"
        );
        Ok(())
    }
}
pub fn input(c: &Clip) -> &'static str {
    if c.nested() {
        "compound"
    } else if c.decal().is_some() || c.lift.is_some() {
        "image"
    } else if c.kind == "audio" {
        "audio"
    } else if c
        .slot
        .as_ref()
        .is_some_and(|s| s.window() || s.role == "media")
    {
        "media"
    } else if c.lettering() {
        "text"
    } else {
        ""
    }
}
/// Extra version-grid addresses are projected only when the grid is
/// opened. Each button jumps to the correct visible occurrence in the
/// parent, including where a retime crosses the same source repeatedly.
pub fn nested_fields(p: &Project) -> Value {
    fn walk<'a>(p: &'a Project, path: &mut Vec<&'a Clip>, out: &mut Vec<Value>) {
        let parent = *path.last().unwrap();
        let Ok(reel) = p.content(parent) else { return };
        for c in &reel.clips {
            if out.len() >= 20000 {
                return;
            }
            let props = parent.swaps.get(&c.id);
            let (tint, visible, label) = c
                .slot
                .as_ref()
                .map(|s| (s.tint.as_str(), s.visible.as_str(), s.label.as_str()))
                .unwrap_or_default();
            if !c.param.is_empty() || !tint.is_empty() || !visible.is_empty() {
                for [a, b] in c.outer_ranges(path, 256) {
                    let role = if !label.is_empty() {
                        label.to_string()
                    } else {
                        c.text.chars().take(14).collect()
                    };
                    let name = if role.is_empty() {
                        reel.name.clone()
                    } else {
                        format!("{} · {role}", reel.name)
                    };
                    out.push(json!({"start":a,"len":b-a,"kind":c.kind,"param":c.param,"slot":{"tint":tint,"visible":visible,"label":name},
                      "locked":props.is_some_and(|s|s.text.is_some()||s.asset.is_some()),"input":input(c),"content":c.reel,"asset":c.asset}));
                }
            }
            if c.nested() && path.len() < 12 {
                path.push(c);
                walk(p, path, out);
                path.pop();
            }
        }
    }
    let mut fields = vec![];
    for c in p.clips.iter().filter(|x| x.nested()) {
        walk(p, &mut vec![c], &mut fields)
    }
    json!({"fields":fields,"designs":p.reels.iter().map(|(id,r)|json!([id,format!("{} · {} 帧",r.name,r.duration())])).collect::<Vec<_>>()})
}
pub fn fields(p: &Project) -> Map {
    let mut m = Map::new();
    for c in p
        .clips
        .iter()
        .chain(p.reels.values().flat_map(|v| &v.clips))
    {
        if let Some(s) = &c.slot {
            if !s.tint.is_empty() {
                m.insert(s.tint.clone(), c.color.clone());
            }
            if !s.visible.is_empty() {
                m.insert(s.visible.clone(), (!c.hidden && !s.suppressed).to_string());
            }
        }
        if c.param.is_empty() {
            continue;
        }
        let v = match input(c) {
            "compound" => c.reel.clone(),
            "media" => c.slot.as_ref().unwrap().replacement.clone(),
            "image" => c
                .decal()
                .map(str::to_owned)
                .or_else(|| c.lift.as_ref().map(|l| l.replace.clone()))
                .unwrap_or_default(),
            "audio" => c.asset.clone(),
            "text" => c.text.clone(),
            _ => continue,
        };
        m.entry(c.param.clone()).or_insert(v);
    }
    m
}
pub fn bind(p: &mut Project, v: &Value) -> Result<String> {
    let id = text(v, "id")?;
    let c = p
        .clips
        .iter_mut()
        .find(|c| c.id == id)
        .context("请选择一个图层")?;
    let role = if c.lift.is_some() {
        "subject"
    } else if c.lettering() {
        "text"
    } else if c.kind == "audio" {
        "audio"
    } else {
        "media"
    };
    ensure!(
        c.kind != "cutout" || c.lift.is_some(),
        "请先将主体切出并补底"
    );
    let slot = c.slot.get_or_insert_with(|| {
        Box::new(Slot {
            role: role.into(),
            ..Default::default()
        })
    });
    let stamp = slot.stamp.take();
    let reveals = std::mem::take(&mut slot.reveals);
    let bottom = slot.bottom.take();
    let transfer = slot.transfer.take();
    let mut obj = serde_json::to_value(&slot)?;
    for k in [
        "label",
        "group",
        "fit",
        "focus",
        "repeat",
        "replacement",
        "tint",
        "visible",
        "wrap",
        "min_scale",
    ] {
        if let Some(s) = v.get(k) {
            obj[k] = s.clone()
        }
    }
    if obj["group"] != slot.group {
        obj["flow"] = Value::Null;
    }
    **slot = serde_json::from_value(obj)?;
    slot.stamp = stamp;
    slot.reveals = reveals;
    slot.bottom = bottom;
    slot.transfer = transfer;
    if let Some(solid) = v["solid"].as_bool() {
        let was = slot.rectangular().context("请保留已提取的透明度蒙版")?;
        if was != solid {
            ensure!(slot.bottom.is_none(), "请先移除借帧底图");
            slot.stamp = solid.then(Stamp::rectangle);
            c.halo = if solid { 1.25 } else { 3.5 };
        }
    }
    if slot.visible.is_empty() {
        slot.suppressed = false
    }
    if let Some(edge) = &mut slot.border
        && let Some(keep) = v["keepBorder"].as_bool()
    {
        edge.keep = keep
    }
    if let Some(k) = v["param"].as_str() {
        c.param = k.trim().into()
    }
    ensure!(
        c.param != "name"
            && ![&slot.visible, &slot.tint]
                .iter()
                .any(|q| q.as_str() == "name"),
        "name 已用作版本名"
    );
    Ok(id)
}
// Only expose the breakpoints of the measured envelope in the editor.
// Keep the end points and a strict absolute error in timeline coordinates.
pub(crate) fn simplify(points: Vec<(i64, f64)>, limit: f64) -> Vec<(i64, f64)> {
    if points.len() < 3 {
        return points;
    }
    let mut keep = vec![false; points.len()];
    let mut work = vec![(0, points.len() - 1)];
    while let Some((a, b)) = work.pop() {
        keep[a] = true;
        keep[b] = true;
        let mut peak = limit;
        let mut split = a;
        let (t, v) = points[a];
        let delta = (points[b].1 - v) / (points[b].0 - t).max(1) as f64;
        for i in a + 1..b {
            let err = (points[i].1 - (v + (points[i].0 - t) as f64 * delta)).abs();
            if err > peak {
                peak = err;
                split = i
            }
        }
        if split != a {
            work.push((a, split));
            work.push((split, b))
        }
    }
    points
        .into_iter()
        .zip(keep)
        .filter_map(|(v, k)| k.then_some(v))
        .collect()
}
pub(crate) fn publish_text(c: &mut Clip, v: &Value, media: &mut Media, p: &Project) -> Result<()> {
    if c.plane.is_some() {
        return Ok(());
    }
    let animation: Vec<(i64, [f64; 4])> =
        serde_json::from_value(v.get("anim").cloned().unwrap_or_else(|| json!([])))?;
    if animation.is_empty() {
        return Ok(());
    }
    ensure!(
        animation.windows(2).all(|z| z[0].0 < z[1].0),
        "动画帧序错误"
    );
    let t = c.handle(num(v, "t", c.start));
    let mut poses = vec![];
    let mut keys = vec![];
    for f in c.start..c.end() {
        let (l, r, k) = bracket(&animation, f).unwrap();
        let [dx, dy, scale, a] = std::array::from_fn(|i| mix(l[i], r[i], k));
        let [x, y, w, h] = c.rect;
        let rect = [
            x + dx + w * (1. - scale) * 0.5,
            y + dy + h * (1. - scale) * 0.5,
            w * scale,
            h * scale,
        ];
        if !valid_rect(rect) {
            continue;
        }
        poses.push(crate::inscription::WordPose {
            f: c.local(f),
            rect,
            zoom: scale,
            tilt: c.tilt,
            score: 1.,
            support: 0,
            key: f == t,
        });
        keys.push((c.local(f), a));
    }
    poses.sort_by_key(|z| (z.f, !z.key));
    poses.dedup_by_key(|z| z.f);
    keys.sort_by_key(|z| z.0);
    keys.dedup_by_key(|z| z.0);
    if !poses.is_empty() {
        c.type_track = Some(Arc::new(poses));
    }
    if keys.iter().any(|p| p.1 < 0.98) {
        c.keys.insert("opacity".into(), simplify(keys, 0.012));
        let im = media.source(p, p.clip(&c.parent)?, t)?;
        let stamp = Stamp::capture(&im, c, t);
        c.slot.as_mut().unwrap().stamp = stamp;
    }
    Ok(())
}
pub fn reconstruct(
    p: &mut Project,
    plan: &Value,
    mut progress: impl FnMut(f64) -> Result<()>,
) -> Result<String> {
    let id = text(plan, "id")?;
    let parent = p.clip(&id)?.clone();
    ensure!(
        plan.get("base").is_none_or(|r| *r == p.revision),
        "分析后工程已修改，请重新分析"
    );
    if plan["index"].is_object() {
        crate::text_index::attach(p, &id, &plan["index"])?
    }
    let mut items: Vec<_> = plan["layers"]
        .as_array()
        .context("缺少 layers")?
        .iter()
        .filter(|x| x["enabled"] != false)
        .cloned()
        .collect();
    // Stable paint order: replacement shots under inserts, marks and text.
    items.sort_by_key(|v| match v["role"].as_str() {
        Some("shot") => 0,
        Some("inset") => 1,
        Some("mark") => 2,
        _ => 3,
    });
    let first = items.partition_point(|v| v["role"] != "text");
    let strips = crate::typography::prepare(p, &items[first..], |s| progress(s * 0.24))?;
    let mut media = Media::default();
    let mut last = id.clone();
    let begin = p.clips.len();
    for (i, v) in items.iter().enumerate() {
        let role = text(v, "role")?;
        let (a, b) = (num(v, "start", parent.start), num(v, "end", parent.end()));
        ensure!(
            a >= parent.start && a < b && b <= parent.end(),
            "请把槽位限制在源视频内"
        );
        let mut report = |s: f64| progress(0.24 + 0.68 * (i as f64 + s) / items.len() as f64);
        report(0.)?;
        let param = text(v, "param")?;
        let slot = Slot {
            role: role.clone(),
            group: v["group"].as_str().unwrap_or("").to_owned(),
            label: v["label"]
                .as_str()
                .or_else(|| v["original"].as_str())
                .unwrap_or("")
                .to_owned(),
            fit: v["fit"].as_str().unwrap_or("contain").into(),
            replacement: if role == "text" {
                String::new()
            } else {
                v["replacement"].as_str().unwrap_or_default().to_owned()
            },
            ..Default::default()
        };
        if role == "text" {
            ensure!(v["id"] == id, "文字必须属于当前片段");
            last = crate::typography::materialize_prepared(
                p,
                v,
                &mut media,
                &strips[i - first],
                &mut report,
            )?;
            let mut c = p.clip(&last)?.clone();
            c.slot = Some(Box::new(slot));
            publish_text(&mut c, v, &mut media, p)?;
            if c.plane.is_none() && !c.original.is_empty() && c.text == c.original {
                let raw = text_style(&c);
                c.slot.as_mut().unwrap().raw_style = raw;
            }
            *p.clips.iter_mut().find(|c| c.id == last).unwrap() = c;
        } else {
            ensure!(slot.window(), "未知模板元素");
            let mut c = Clip {
                kind: "patch".into(),
                start: a,
                len: b - a,
                parent: id.clone(),
                track: p.free_track(parent.track + 1, a, b),
                rect: serde_json::from_value(v["rect"].clone())?,
                param,
                slot: Some(Box::new(slot)),
                ..Default::default()
            };
            c.inherit_clock(&parent);
            if let Some(path) = v.get("motion") {
                c.motion = serde_json::from_value(path.clone())?;
                let mut points = std::mem::take(&mut c.motion);
                for q in &mut points {
                    q.0 = c.local(q.0)
                }
                points.sort_by_key(|v| v.0);
                points.dedup_by_key(|v| v.0);
                if points
                    .first()
                    .is_some_and(|x| points.iter().all(|v| v.1 == x.1))
                {
                    points.truncate(1);
                }
                c.motion = points
            }
            if let Some(f) = v.get("fade") {
                [c.fade_in, c.fade_out] = serde_json::from_value(f.clone())?;
            }
            if role == "inset" {
                let t = num(v, "t", a).clamp(a, b - 1);
                let im = media.source(p, &parent, t)?;
                let frame = border(&im, c.region(t));
                c.slot.as_mut().unwrap().border = frame;
            }
            if role == "mark" {
                let [r, g, blue] = serde_json::from_value::<[u8; 3]>(v["ink"].clone())?;
                c.ink_color = format!("#{r:02x}{g:02x}{blue:02x}");
                c.tolerance = 78.;
                c.halo = 3.5;
                if v["solid"] == true && v["motionFit"] != true {
                    c.halo = 1.25;
                    c.slot.as_mut().unwrap().stamp = Some(Stamp::rectangle());
                }
                if let Some(values) = v.get("opacity") {
                    let mut keys: Vec<(i64, f64)> = serde_json::from_value(values.clone())?;
                    for q in &mut keys {
                        q.0 = c.local(q.0)
                    }
                    keys.sort_by_key(|v| v.0);
                    keys.dedup_by_key(|v| v.0);
                    c.keys.insert("opacity".into(), simplify(keys, 0.012));
                    if c.slot.as_ref().unwrap().stamp.is_none() {
                        let t = num(v, "t", a).clamp(a, b - 1);
                        let im = media.source(p, &parent, t)?;
                        c.tolerance = 44.;
                        c.slot.as_mut().unwrap().stamp = Stamp::capture(&im, &c, t);
                    }
                }
                c.repair = "detail".into()
            }
            last = p.push(c)
        }
        bind(p, &json!({"id":last,"param":v["param"]}))?;
        if v["motionFit"] == true && matches!(role.as_str(), "text" | "mark") {
            let t = num(v, "t", (a + b) / 2).clamp(a, b - 1);
            let op = crate::cue::Change {
                mode: "trace".into(),
                ..Default::default()
            };
            crate::cue::recover(p, &last, t, &op, &mut media, |s, _| report(0.6 + s * 0.4))
                .with_context(|| format!("{} 帧动效提取失败，请改参考帧或取消此项的动效提取", t))?;
        }
        report(1.)?;
    }
    transfer::recover(p, &parent, begin, &mut media, || progress(0.94))?;
    p.check()?;
    Ok(last)
}
// A table may add a file that isn't in the saved project's library. Give
// it a stable id on the next invocation so unchanged rows can resume.
fn table_asset(p: &mut Project, path: &Path, cell: &str) -> Result<String> {
    let mut asset = crate::relink::identify(path, || Ok(()))?;
    let id = crate::memo::key(&format!("table-1|{}|{cell}", asset.digest));
    if !p.assets.iter().any(|a| a.id == id) {
        asset.id = id;
    }
    crate::media::attach_media(p, asset, false)
}

pub fn load_table(p: &mut Project, path: &Path) -> Result<()> {
    let file = canonical(path)?;
    let mut rows: Vec<Map> = if ext(path) == "json" {
        let data: Value = serde_json::from_slice(&std::fs::read(&file)?)?;
        data.as_array()
            .context("需要 JSON 行数组")?
            .iter()
            .map(|row| -> Result<Map> {
                row.as_object()
                    .context("每行需为对象")?
                    .iter()
                    .map(|(k, v)| {
                        ensure!(!v.is_object() && !v.is_array(), "单元格需要标量");
                        Ok((
                            k.clone(),
                            v.as_str().map(str::to_string).unwrap_or_else(|| {
                                if v.is_null() {
                                    String::new()
                                } else {
                                    v.to_string()
                                }
                            }),
                        ))
                    })
                    .collect()
            })
            .collect::<Result<_>>()?
    } else {
        crate::localize::csv_in(&file)?
    };
    ensure!(!rows.is_empty(), "版本表为空");
    let root = file.parent().context("需要版本表目录")?;
    let mut files = Map::new();
    // Only an explicitly chosen table can import adjacent media. Preview,
    // proposal and MCP values are always resolved against the asset library.
    for row in &mut rows {
        for (k, s) in row.iter_mut() {
            if !s.starts_with("./")
                || !p
                    .clips
                    .iter()
                    .chain(p.reels.values().flat_map(|r| &r.clips))
                    .any(|c| &c.param == k && matches!(input(c), "audio" | "image" | "media"))
            {
                continue;
            }
            if let Some(id) = files.get(s) {
                *s = id.clone();
                continue;
            }
            let candidate = root.join(&s[2..]);
            if let Ok(asset) = candidate.canonicalize()
                && asset.starts_with(root.canonicalize()?)
                && let Ok(id) = table_asset(p, &candidate, s)
            {
                files.insert(s.clone(), id.clone());
                *s = id;
            }
        }
    }
    p.variants = rows;
    Ok(())
}
pub fn portable(p: &Project, path: &Path) -> Vec<Map> {
    let mut rows = p.variants.clone();
    if rows.is_empty() {
        let mut r = fields(p);
        r.insert("name".into(), "原版".into());
        rows.push(r)
    }
    for r in &mut rows {
        for (k, v) in r.iter_mut() {
            if !p
                .clips
                .iter()
                .chain(p.reels.values().flat_map(|r| &r.clips))
                .any(|c| &c.param == k && matches!(input(c), "audio" | "image" | "media"))
            {
                continue;
            }
            if let Ok(a) = p.asset(v) {
                *v = path
                    .parent()
                    .and_then(|d| a.path.strip_prefix(d).ok())
                    .map(|t| format!("./{}", t.to_string_lossy().replace('\\', "/")))
                    .unwrap_or_else(|| a.name.clone());
            }
        }
    }
    rows
}
/// Operates on a cloned export snapshot. Index by position, not language
/// label, so two equally named columns cannot accidentally be retried.
pub fn retry_rows(p: &mut Project, base: &Value, indexes: &[usize]) -> Result<()> {
    ensure!(*base == p.revision && !indexes.is_empty()
        && indexes.windows(2).all(|w| w[0] < w[1])
        && indexes.last().is_some_and(|&i| i < p.variants.len()),
        "待重试版本已变化，请重新检查版本表");
    let mut row = 0;
    p.variants.retain(|_| {
        let keep = indexes.binary_search(&row).is_ok();
        row += 1;
        keep
    });
    Ok(())
}

pub(crate) fn row_asset<'a>(p: &'a Project, kind: &str, value: &str) -> Option<&'a Asset> {
    p.assets.iter().find(|a| {
        (a.id == value || a.name == value)
            && if kind == "media" {
                a.kind != "audio"
            } else {
                a.kind == kind
            }
    })
}

pub fn variant(p: &Project, row: &Map) -> (Project, Vec<String>) {
    variant_inner(p, row, true)
}
pub fn variant_inner(p: &Project, row: &Map, qc: bool) -> (Project, Vec<String>) {
    let (draft, mut notes) = project_version(p, row, qc);
    if qc {
        notes.extend(crate::encode::issues(&draft));
    }
    (draft, notes)
}
pub(crate) fn project_version(p: &Project, row: &Map, qc: bool) -> (Project, Vec<String>) {
    let (mut draft, mut notes) = project_row(p, row, qc, p);
    // One visit per shared definition, independent of instance count.
    for (key, sequence) in &p.reels {
        let Ok(mut q) = p.inside(key, None) else {
            continue;
        };
        q.reels.clear();
        let keys = fields(&q);
        let values = row
            .iter()
            .filter(|(k, _)| k.as_str() == "name" || keys.contains_key(*k))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect::<Map>();
        if !values.keys().any(|k| k != "name") && !q.clips.iter().any(|v| v.script.is_some()) {
            continue;
        }
        let (adjusted, issues) = project_row(&q, &values, qc, p);
        let dst = std::sync::Arc::make_mut(draft.reels.get_mut(key).unwrap());
        dst.clips = adjusted.clips;
        if !adjusted.dub_locale.is_empty() {
            draft.dub_locale = adjusted.dub_locale
        }
        notes.extend(
            issues
                .into_iter()
                .map(|s| format!("{} · {s}", sequence.name)),
        )
    }
    if !p.reels.is_empty()
        && row.values().any(|s| p.reels.contains_key(s))
        && let Err(e) = draft.check_reels()
    {
        notes.push(format!("本行复合内容关联冲突，保留原工程 · {e}"));
        return (p.clone(), notes);
    }
    (draft, notes)
}
fn project_row(p: &Project, row: &Map, qc: bool, library: &Project) -> (Project, Vec<String>) {
    let mut draft = p.clone();
    if p.clips
        .iter()
        .any(|c| c.script.as_ref().is_some_and(|s| !s.takes.is_empty()))
    {
        draft.dub_locale = row.get("name").cloned().unwrap_or_default();
    }
    let mut notes = vec![];
    let locale = row
        .get("name")
        .and_then(|s| crate::multilingual::locale(s).ok())
        .unwrap_or_default();
    let fields = fields(p);
    for k in row.keys() {
        if k != "name" && !fields.contains_key(k) {
            notes.push(format!("未使用的列 {k}"))
        }
    }
    for c in &mut draft.clips {
        if let Some(s) = &mut c.slot {
            if !s.tint.is_empty()
                && let Some(v) = row.get(&s.tint)
                && !v.is_empty()
            {
                if v.len() == 7
                    && v.starts_with('#')
                    && v.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
                {
                    c.color.clone_from(v)
                } else {
                    notes.push(format!("{} 需要 #RRGGBB", s.tint))
                }
            }
            if !s.visible.is_empty()
                && let Some(v) = row.get(&s.visible)
            {
                let visible = match v.to_lowercase().as_str() {
                    "0" | "false" | "否" | "隐藏" => Some(false),
                    "1" | "true" | "是" | "显示" => Some(true),
                    "" => None,
                    _ => {
                        notes.push(format!("{} 需要显示或隐藏", s.visible));
                        None
                    }
                };
                if let Some(show) = visible {
                    if c.kind == "patch"
                        && c.plane.is_none()
                        && (matches!(s.role.as_str(), "text" | "mark") || s.bottom.is_some())
                    {
                        s.suppressed = !show;
                        c.hidden = false;
                    } else {
                        c.hidden = !show;
                        if !show && s.role == "inset" {
                            notes.push(format!(
                                "{} 仅停用替换。要隐藏原画中画，请先分离补底",
                                s.visible
                            ))
                        }
                    }
                }
            }
        }
        if c.param.is_empty() {
            continue;
        }
        let Some(s) = row.get(&c.param) else { continue };
        let kind = input(c);
        if kind == "compound" {
            if s.is_empty() || s == &c.reel {
                continue;
            }
            if let Some(r) = library.reels.get(s) {
                if r.duration() >= c.bounds().1 {
                    c.reel.clone_from(s);
                    c.swaps.clear();
                } else {
                    notes.push(format!("{} · 复合内容不够长，保留原片段", c.param))
                }
            } else {
                notes.push(format!("{} · 找不到复合内容", c.param))
            }
            continue;
        }
        if kind == "text" {
            if c.hidden
                && c.script.as_ref().is_some_and(|u| u.version_only)
                && !s.is_empty()
                && *s != c.text
            {
                c.hidden = false;
            }
            if &c.text != s {
                c.typeset.get_or_insert_with(Default::default);
                crate::compose::replace(c, s.clone());
                crate::compose::language(c, &locale)
            }
            if s.is_empty() {
                notes.push(format!("{} 为空", c.param))
            }
            continue;
        }
        if s.is_empty() {
            if kind == "media" {
                c.slot.as_mut().unwrap().replacement.clear()
            }
            continue;
        }
        let Some(a) = row_asset(p, kind, s) else {
            notes.push(format!("素材不可用 · {} · {s}", c.param));
            continue;
        };
        match kind {
            "audio" => {
                c.asset = a.id.clone();
                c.offset = 0;
                c.warp = None;
                c.len = c.len.min(p.frames(a));
            }
            "image" => {
                if let Some(l) = &mut c.lift {
                    l.mode = "replace".into();
                    l.replace = a.id.clone()
                } else if let Some(x) = &mut c.plane {
                    Arc::make_mut(x).decal = a.id.clone()
                }
            }
            "media" => {
                let slot = c.slot.as_mut().unwrap();
                slot.replacement = a.id.clone();
                if a.kind == "video" && p.frames(a) < c.len {
                    notes.push(format!(
                        "{} · 第 {} 帧起{}，保留原片声音",
                        c.param,
                        c.start + p.frames(a),
                        if slot.repeat {
                            "循环"
                        } else {
                            "定格尾帧"
                        }
                    ))
                }
                if slot.fit == "cover" {
                    let (_, _, w, h) = (c.rect[0], c.rect[1], c.rect[2], c.rect[3]);
                    let ratio =
                        (a.w as f64 / a.h as f64) / (w / h * p.width as f64 / p.height as f64);
                    if ratio.min(1. / ratio) < 0.68 {
                        notes.push(format!(
                            "{} · 填满会裁掉 {:.0}%，可改为完整显示",
                            c.param,
                            (1. - ratio.min(1. / ratio)) * 100.
                        ))
                    }
                }
            }
            _ => {}
        }
    }
    crate::compose::balance(&mut draft, &locale, row, &mut notes, qc);
    reflow::variants(p, &mut draft, &mut notes);
    (draft, notes)
}
pub(crate) fn paint(
    p: &Project,
    c: &Clip,
    t: i64,
    dst: &mut RgbaImage,
    media: &mut Media,
    mut film: Option<&mut crate::linear::Film>,
    inserts: &mut crate::linear::Sources,
) -> Result<bool> {
    let Some(s) = c.slot.as_ref() else {
        return Ok(false);
    };
    if s.replacement.is_empty() {
        return Ok(false);
    }
    let a = p.asset(&s.replacement)?;
    let frames = p.frames(a).max(1);
    let time = if a.kind == "image" {
        0
    } else if s.repeat {
        c.local(t).rem_euclid(frames)
    } else {
        c.local(t).clamp(0, frames - 1)
    };
    let (iw, ih) = s.dock.map_or(dst.dimensions(), |d| (d.size[0], d.size[1]));
    let z = s.dock.map_or(1., |d| d.zoom);
    let main = s.role == "media";
    let [x, y, w, h] = if main { [0., 0., 1., 1.] } else { c.region(t) };
    let (cx, cy) = ((x + w * 0.5) * iw as f64, (y + h * 0.5) * ih as f64);
    let (bw, bh) = (
        (w * iw as f64 * z).round().max(1.),
        (h * ih as f64 * z).round().max(1.),
    );
    let aspect = |w: f64, h: f64| {
        let (sx, sy) = (w / a.w as f64, h / a.h as f64);
        if s.fit == "cover" {
            sx.max(sy)
        } else {
            sx.min(sy)
        }
    };
    // Keep the decode dimensions fixed during a size animation. Generate
    // the moving aperture from that cursor, not another seek for each key.
    let scale = aspect(bw, bh);
    let decode = if main {
        scale
    } else {
        aspect(c.rect[2] * iw as f64 * z, c.rect[3] * ih as f64 * z)
    };
    let decode = decode.min(4096. / a.w.max(a.h) as f64);
    let (rw, rh) = (
        (a.w as f64 * decode).round().max(1.) as u32,
        (a.h as f64 * decode).round().max(1.) as u32,
    );

    let mut pose = Clip::default();
    if !main {
        pose.angle = c.val("angle", t);
        pose.scale = c.val("scale", t);
        // With two replacement shots the incoming fade should blend into
        // the outgoing replacement. Fading both would leak the flattened movie.
        let under = s.role == "shot"
            && c.fade_out > 0
            && t >= c.end() - c.fade_out
            && p.clips.iter().any(|q| {
                q.parent == c.parent
                    && q.start > c.start
                    && q.active(t)
                    && q.fade_in > 0
                    && !q.hidden
                    && q.slot
                        .as_ref()
                        .is_some_and(|v| v.role == "shot" && !v.replacement.is_empty())
            });
        pose.opacity = c.val("opacity", t) * if under { 1. } else { c.fade(t) };
        pose.x = c.val("x", t);
        pose.y = c.val("y", t);
    }

    if c.captured() {
        pose.kind = "cutout".into();
        let (si, co) = c.tilt.to_radians().sin_cos();
        (pose.x, pose.y) = (co * pose.x - si * pose.y, si * pose.x + co * pose.y);
        pose.angle += c.tilt;
    }
    let animated = c.captured() && crate::cue::effect_key(c, t).is_some();
    let (tx, ty) = (cx + pose.x, cy + pose.y);
    let (tx, ty) = s.dock.map_or((tx, ty), |d| (d.x + tx * z, d.y + ty * z));
    rim(
        dst,
        s,
        &pose,
        t,
        tx,
        ty,
        bw as u32,
        bh as u32,
        film.as_deref_mut(),
    );
    if let Some(f) = film.as_deref_mut() {
        use crate::linear::{Space, local};
        let insert = Clip {
            kind: a.kind.clone(),
            asset: a.id.clone(),
            offset: time,
            ..Default::default()
        };
        let (image, input) = inserts.get(p, &insert, 0, true)?;
        let frame = Space::new(input).frame(&image);
        let size = frame.im.dimensions();
        if main
            && !animated
            && size == dst.dimensions()
            && input == f.space.input
            && a.kind == "video"
        {
            *dst = crate::linear::proxy(frame.im);
            *f = crate::linear::Film::new(image, input);
            return Ok(true);
        }
        // Sample the native image directly through both the aperture and
        // instance transforms; never resize and then re-warp an 8-bit tile.
        let visible = [a.w as f64 * scale, a.h as f64 * scale];
        let inside = s.fit == "inside";
        let extent = if inside {
            (
                visible[0].round().max(1.) as u32,
                visible[1].round().max(1.) as u32,
            )
        } else {
            (bw as u32, bh as u32)
        };
        let margin = if inside {
            [0., 0.]
        } else {
            [
                (bw - visible[0]) * s.focus[0],
                (bh - visible[1]) * s.focus[1],
            ]
        };
        let dim = if inside {
            [extent.0 as f64, extent.1 as f64]
        } else {
            visible
        };
        let background = (s.fit == "contain").then(|| {
            let mut raw = Vec::with_capacity(16 * 12);
            for j in 0..12 {
                for i in 0..16 {
                    let mut avg = [0.; 3];
                    for n in 0..16 {
                        let x =
                            (i as f32 + (n % 4) as f32 * 0.25 + 0.125) * size.0 as f32 / 16. - 0.5;
                        let y =
                            (j as f32 + (n / 4) as f32 * 0.25 + 0.125) * size.1 as f32 / 12. - 0.5;
                        let p = frame.sample(x, y);
                        for k in 0..3 {
                            avg[k] += p[k] * (0.16 / 16.)
                        }
                    }
                    raw.push(avg)
                }
            }
            local::Chart { raw, w: 16, h: 12 }
        });
        let sample = |u: f32, v: f32| {
            let x = (u as f64 + 0.5 - margin[0]) / dim[0];
            let y = (v as f64 + 0.5 - margin[1]) / dim[1];
            let tex = frame.sample(
                (x * size.0 as f64 - 0.5) as f32,
                (y * size.1 as f64 - 0.5) as f32,
            );
            if let Some(bg) = &background {
                let a = if (0.0..1.).contains(&x) && (0.0..1.).contains(&y) {
                    tex[3]
                } else {
                    0.
                };
                if a < 1. {
                    let b = bg.sample(
                        (u + 0.5) * 16. / bw as f32 - 0.5,
                        (v + 0.5) * 12. / bh as f32 - 0.5,
                    );
                    return local::rgba(std::array::from_fn(|k| b[k] + a * (tex[k] - b[k])), 1.);
                }
            }
            tex
        };
        let motion = animated.then(|| crate::cue::Motion::new(c, t, None, 1. / z, extent));
        let expose = |u, v| {
            motion
                .as_ref()
                .map_or_else(|| sample(u, v), |m| m.insert(u, v, frame.space, &sample))
        };
        let size = motion.as_ref().map_or(extent, |m| m.extent());
        crate::render::draw_sampled(
            dst,
            &RgbaImage::default(),
            &pose,
            t,
            tx,
            ty,
            false,
            Some(f),
            Some(crate::render::Sampler::Native(size, &expose)),
        );
        return Ok(true);
    }
    let img = media.get(&a.id, a, time, p.rate(), rw, rh)?;
    if s.fit == "inside" {
        pose.scale *= scale / decode;
        if animated {
            let mut tile = (*img).clone();
            crate::cue::animate_bitmap(&mut tile, c, t, None, scale / decode / z);
            crate::render::draw_to(dst, &tile, &pose, t, tx, ty, false, film);
        } else {
            crate::render::draw(dst, &img, &pose, t, tx, ty, false);
        }
    } else {
        let (w, h) = (bw as u32, bh as u32);
        let opaque = a.kind == "video";
        if w == rw && h == rh && !animated {
            crate::render::draw(dst, &img, &pose, t, tx, ty, opaque);
        } else {
            let mut tile = if s.fit == "contain" {
                // The entire inserted picture remains visible. Fill only the unused
                // margins with a dark, soft extension derived from the incoming frame.
                let mut small =
                    image::imageops::resize(&*img, 16, 12, image::imageops::FilterType::Triangle);
                for p in small.pixels_mut() {
                    for i in 0..3 {
                        p[i] = (p[i] as u16 * 9 / 20) as u8
                    }
                    p[3] = 255
                }
                expand_grid(&small, w, h)
            } else {
                RgbaImage::new(w, h)
            };
            let magnify = scale / decode;
            let mut fit = Clip::default();
            fit.scale = magnify;
            let center = |space: f64, d: u32, axis: usize| {
                space * 0.5 + (space - d as f64 * magnify) * (s.focus[axis] - 0.5)
            };
            crate::render::draw(
                &mut tile,
                &img,
                &fit,
                t,
                center(bw, rw, 0),
                center(bh, rh, 1),
                opaque,
            );
            if animated {
                crate::cue::animate_bitmap(&mut tile, c, t, None, 1. / z)
            }
            crate::render::draw_to(dst, &tile, &pose, t, tx, ty, false, film);
        }
    }
    Ok(true)
}
// The mask passed to the plate solver has the parent's *source* clock.
// User transforms never change the area that needs to be reconstructed.
fn removal(parent: &Clip, c: &Clip, at: Option<i64>) -> Clip {
    let source = parent.local(c.start);
    Clip {
        kind: "cutout".into(),
        id: c.id.clone(),
        asset: parent.asset.clone(),
        origin: if parent.origin.is_empty() {
            parent.id.clone()
        } else {
            parent.origin.clone()
        },
        start: c.start,
        len: c.len,
        offset: parent.raw(c.start),
        warp: parent.warp.clone(),
        binding: c.binding.clone().map(|mut b| {
            b.bias = 0.;
            b
        }),
        rect: at.map_or(c.rect, |t| c.region(t)),
        track: c.track,
        muted: true,
        // Rendering a single exposure should not copy the full trajectory.
        motion: if at.is_some() {
            vec![]
        } else {
            let delta = source - c.local(c.start);
            c.motion.iter().map(|(k, r)| (k + delta, *r)).collect()
        },
        lift: c.slot.as_ref().and_then(|s| s.bottom.clone()),
        ..Default::default()
    }
}
pub fn plate_layer<'a>(p: &Project, c: &'a Clip) -> Result<std::borrow::Cow<'a, Clip>> {
    if c.slot.as_ref().is_some_and(|s| s.bottom.is_some()) {
        Ok(std::borrow::Cow::Owned(removal(
            p.clip(&c.parent)?,
            c,
            None,
        )))
    } else {
        Ok(std::borrow::Cow::Borrowed(c))
    }
}

pub fn detach(
    p: &mut Project,
    v: &Value,
    progress: impl FnMut(f64, &str) -> Result<()>,
) -> Result<String> {
    let id = text(v, "id")?;
    let c = p.clip(&id)?;
    let mark = c
        .slot
        .as_ref()
        .is_some_and(|s| s.rectangular() == Some(true));
    ensure!(
        c.slot.as_ref().is_some_and(|s| s.role == "inset") || mark && !c.captured(),
        "请选择画中画或不透明矩形图形"
    );
    let result = if v["clear"] == true {
        None
    } else {
        let mut temp = p.clone();
        let mut layer = removal(p.clip(&c.parent)?, c, None);
        layer.id = uid();
        layer.lift = None;
        let key = temp.push(layer);
        let mut opts = json!({
            "mode":"remove",
            "expand":v["expand"].as_f64().unwrap_or(if mark {3.} else {7.}),
            "method":v["method"].as_str().unwrap_or("texture"),
            "overlay":mark,
            "localAlign":v["localAlign"].as_bool().unwrap_or(true)
        });
        if let Some(f) = v["reference"].as_i64() {
            opts["reference"] = f.into()
        }
        crate::lift::bake(&mut temp, &key, &opts, progress)?;
        temp.clip(&key)?.lift.clone()
    };
    p.clips
        .iter_mut()
        .find(|q| q.id == id)
        .unwrap()
        .slot
        .as_mut()
        .unwrap()
        .bottom = result;
    Ok(id)
}
pub(crate) struct Piece {
    tile: RgbaImage,
    native: Option<Vec<crate::linear::local::Pixel>>,
}
impl Piece {
    fn take(im: &RgbaImage, [x, y, w, h]: [u32; 4], film: Option<&crate::linear::Film>) -> Self {
        Self {
            tile: image::imageops::crop_imm(im, x, y, w, h).to_image(),
            native: film.map(|f| {
                (y..y + h)
                    .flat_map(|j| (x..x + w).map(move |i| f.at(i, j)))
                    .collect()
            }),
        }
    }
}
pub(crate) fn recover(
    p: &Project,
    parent: &Clip,
    c: &Clip,
    t: i64,
    im: &mut RgbaImage,
    cache: Option<&mut crate::lift::Cache>,
    mut film: Option<&mut crate::linear::Film>,
) -> Result<Option<Piece>> {
    let slot = c.slot.as_ref().unwrap();
    let Some(_) = slot.bottom else {
        return Ok(None);
    };
    let original = if slot.replacement.is_empty() && !slot.suppressed {
        if slot.dock.is_none()
            && c.val("x", t) == 0.
            && c.val("y", t) == 0.
            && c.val("scale", t) == 1.
            && c.val("angle", t) == 0.
            && c.val("opacity", t) * c.fade(t) >= 1.
        {
            return Ok(None);
        }
        let [x, y, w, h] = crate::vision::pixels(im, c.region(t));
        Some(Piece::take(im, [x, y, w, h], film.as_deref()))
    } else {
        None
    };
    let layer = removal(parent, c, Some(t));
    if slot.role == "mark" && !layer.lift.as_ref().unwrap().valid_for(&layer, t) {
        crate::retouch::spatial(im, c, t, film);
        return Ok(original);
    }
    crate::lift::apply(
        p,
        &layer,
        t,
        im,
        "clean",
        cache,
        film.as_deref_mut().map(|f| (parent, f)),
    )?;
    harmonize(
        im,
        c.region(t),
        slot.bottom
            .as_ref()
            .unwrap()
            .display_expand(im.width(), layer.local(t)),
        film,
    );
    Ok(original)
}
// Restore continuous illumination across a rectangular seam. Work on the
// tangential mean, leaving detail in the original high-frequency residual.
// Derivatives are measured on the real outside and on the aligned donor.
// Do not extrapolate through a second, stronger edge.
fn harmonize(
    im: &mut RgbaImage,
    r: [f64; 4],
    pad: u32,
    mut film: Option<&mut crate::linear::Film>,
) {
    let [x, y, w, h] = crate::vision::pixels(im, r);
    let (iw, ih) = im.dimensions();
    let radius = (w.min(h) / 12).clamp(7, 18) as i32;
    if w.min(h) < 36 {
        return;
    }
    let pad = pad as i32 + 2;
    for side in 0..4 {
        let vertical = side % 2 == 0;
        let (off, lim, a, b) = if vertical {
            (
                if side == 0 {
                    x as i32 - pad
                } else {
                    (x + w) as i32 + pad - 1
                },
                iw,
                y.saturating_sub(pad as u32),
                (y + h + pad as u32).min(ih),
            )
        } else {
            (
                if side == 1 {
                    y as i32 - pad
                } else {
                    (y + h) as i32 + pad - 1
                },
                ih,
                x.saturating_sub(pad as u32),
                (x + w + pad as u32).min(iw),
            )
        };
        if off < 10 || off + 10 >= lim as i32 {
            continue;
        }
        let pos = |i: u32, j: i32| {
            let d = if side < 2 { off + j } else { off - j } as u32;
            if vertical { (d, a + i) } else { (a + i, d) }
        };
        let n = (b - a) as usize;
        // Reuse a sliding sum across all normal samples.
        let read = |i: usize, d: i32| {
            let q = im[pos(i as u32, d)];
            [q[0] as i32, q[1] as i32, q[2] as i32]
        };
        let lines: Vec<Vec<[f32; 3]>> = (-8..=radius + 4)
            .map(|d| {
                let mut s = [0i32; 3];
                let mut a = 0;
                let mut b = 0;
                (0..n)
                    .map(|i| {
                        while b < (i + 8).min(n) {
                            let q = read(b, d);
                            for k in 0..3 {
                                s[k] += q[k]
                            }
                            b += 1
                        }
                        while a + 7 < i {
                            let q = read(a, d);
                            for k in 0..3 {
                                s[k] -= q[k]
                            }
                            a += 1
                        }
                        s.map(|x| x as f32 / (b - a) as f32)
                    })
                    .collect()
            })
            .collect();
        for i in 0..n {
            let mut corr = vec![[0.; 3]; radius as usize + 1];
            for k in 0..3 {
                let q = |d: i32| lines[(d + 8) as usize][i][k];
                let near = q(-1);
                let far = q(radius);
                let len = (radius + 1) as f32;
                let gradient = (far - near) / len;
                let limit = gradient.abs().max(0.35) * 1.8;
                let v0 = ((q(-1) + q(-2) - q(-7) - q(-8)) / 12.).clamp(-limit, limit);
                let v1 = ((q(radius + 4) + q(radius + 3) - q(radius) - q(radius - 1)) / 8.)
                    .clamp(-limit, limit);
                for d in 0..radius {
                    let u = (d + 1) as f32 / len;
                    let target = near
                        + (far - near) * u * u * (3. - 2. * u)
                        + len * u * (1. - u) * ((1. - u) * v0 - u * v1);
                    let jump = ((q(2) - q(-1)) - 3. * v0).abs();
                    let strength = (0.95 - 0.74 * u) * (jump * 0.30).clamp(0.14, 1.);
                    corr[d as usize][k] = (target - q(d)).clamp(-26., 26.) * strength;
                }
            }
            for d in 0..radius {
                let val = corr[d as usize];
                let avg = (val[0] + val[1] + val[2]) / 3.;
                let (u, v) = pos(i as u32, d);
                let px = &mut im[(u, v)];
                if let Some(f) = film.as_deref_mut() {
                    let old = f.code(u, v);
                    let target = std::array::from_fn(|k| old[k] + 0.68 * val[k] + 0.32 * avg);
                    f.tint(u, v, px, f.space.light(target), 1.);
                    continue;
                }
                for k in 0..3 {
                    px[k] = (px[k] as f32 + 0.68 * val[k] + 0.32 * avg).round() as u8
                }
            }
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Border {
    pub thickness: f64,
    pub color: String,
    pub keep: bool,
}
// Look outward from the inside of the insert along 4 perpendicular normals.
// Natural edges rarely return a uniform band around the entire perimeter.
pub(crate) fn border(im: &RgbaImage, r: [f64; 4]) -> Option<Border> {
    let [x, y, w, h] = crate::vision::pixels(im, r);
    let mut core = None;
    let mut start = 0;
    let mut end = 0;
    for d in 0..=(h.min(w) / 9).min(32) as i32 {
        let mut samples = vec![];
        for n in 0..4 {
            for k in 1..=19 {
                let (a, b) = match n {
                    0 => (x as i32 - d - 1, (y + h * k / 20) as i32),
                    1 => ((x + w) as i32 + d, (y + h * k / 20) as i32),
                    2 => ((x + w * k / 20) as i32, y as i32 - d - 1),
                    _ => ((x + w * k / 20) as i32, (y + h) as i32 + d),
                };
                if a >= 0 && b >= 0 && a < im.width() as i32 && b < im.height() as i32 {
                    samples.push(im[(a as u32, b as u32)])
                }
            }
        }
        if samples.len() < 51 {
            break;
        }
        let q: [u8; 3] = std::array::from_fn(|k| {
            samples.sort_by_key(|v| v[k]);
            samples[samples.len() / 2][k]
        });
        let refc = core.unwrap_or(q);
        let count = samples
            .iter()
            .filter(|p| (0..3).all(|k| p[k].abs_diff(refc[k]) < 23))
            .count();
        if count * 4 >= samples.len() * 3 {
            if core.is_none() {
                core = Some(q);
                start = d
            }
            end = d + 1;
        } else if core.is_some() || d > 1 {
            break;
        }
    }
    let [r, g, b] = core?;
    if end - start < 2 {
        return None;
    }
    Some(Border {
        thickness: (end - start) as f64 / h as f64,
        color: format!("#{r:02x}{g:02x}{b:02x}"),
        keep: true,
    })
}
fn rim(
    dst: &mut RgbaImage,
    s: &Slot,
    pose: &Clip,
    t: i64,
    cx: f64,
    cy: f64,
    w: u32,
    h: u32,
    film: Option<&mut crate::linear::Film>,
) {
    if s.bottom.is_none() {
        return;
    }
    if let Some(b) = &s.border
        && b.keep
    {
        let pad = (h as f64 * b.thickness).round().clamp(1., 128.) as u32;
        let [r, g, b] = rgb(&b.color);
        let mut panel =
            RgbaImage::from_pixel(w + 2 * pad, h + 2 * pad, image::Rgba([r, g, b, 255]));
        for y in pad..pad + h {
            let idx = (y * panel.width() + pad) as usize * 4;
            panel.as_mut()[idx..idx + w as usize * 4].fill(0)
        }
        crate::render::draw_to(dst, &panel, pose, t, cx, cy, false, film);
    }
}
pub fn layout(p: &mut Project, op: &Value) -> Result<String> {
    Ok(layout_effect(p, op)?.id)
}
pub(crate) fn layout_effect(p: &mut Project, op: &Value) -> Result<crate::action::Effect> {
    reflow::edit(p, op)
}
fn transform(p: &mut Project, op: &Value) -> Result<String> {
    let id = text(op, "id")?;
    let refc = p.clip(&id)?;
    let s = refc.slot.as_ref().context("该对象没有分组")?;
    let parent = refc.parent.clone();
    let group = s.group.clone();
    let (iw, ih) = crate::media::fit(p, p.asset(&p.clip(&parent)?.asset)?);
    let mut left = 1f64;
    let mut top = 1f64;
    let mut right = 0f64;
    let mut bottom = 0f64;
    let same = |c: &Clip| {
        c.parent == parent && !group.is_empty() && c.slot.as_ref().is_some_and(|s| s.group == group)
    };
    for a in p.clips.iter().filter(|q| same(q)) {
        ensure!(
            a.plane.is_none() && matches!(a.slot.as_ref().unwrap().role.as_str(), "text" | "mark"),
            "成组重排适合平面标题与图形"
        );
        let [x, y, w, h] = a.rect;
        left = left.min(x);
        top = top.min(y);
        right = right.max(x + w);
        bottom = bottom.max(y + h)
    }
    ensure!(left < right, "请先设置标题分组");
    let pivot = [(left + right) * 0.5, (top + bottom) * 0.5];
    let zoom = op["scale"].as_f64().unwrap_or(1.);
    let delta = [
        op["dx"].as_f64().unwrap_or(0.),
        op["dy"].as_f64().unwrap_or(0.),
    ];
    for c in p.clips.iter_mut().filter(|c| same(c)) {
        let adjust = |c: &Clip, t: i64| {
            let pose = c.word_pose(t);
            let r = pose.rect;
            let gain = pose.zoom;
            let f = |i: usize, dim: u32| {
                (delta[i] + (r[i] + r[i + 2] * 0.5 - pivot[i]) * dim as f64 * (zoom - 1.)) / gain
            };
            // The cue runs on top of base keys at render time. Baking it
            // into x/y here would play the entrance twice.
            let (si, co) = pose.tilt.to_radians().sin_cos();
            let (x, y) = (f(0, iw), f(1, ih));
            [
                x * co + y * si + c.base_val("x", t) * zoom,
                y * co - x * si + c.base_val("y", t) * zoom,
            ]
        };
        let f = adjust(c, c.start);
        if c.type_track.is_some() || (!c.motion.is_empty() && zoom != 1.) {
            let mut path = std::collections::BTreeMap::new();
            for t in c.start..c.end() {
                path.entry(c.local(t)).or_insert_with(|| adjust(c, t));
            }
            for (axis, name) in ["x", "y"].into_iter().enumerate() {
                let points = path.iter().map(|(&t, v)| (t, v[axis])).collect();
                c.keys.insert(name.into(), simplify(points, 0.12));
            }
            c.x = f[0];
            c.y = f[1];
        } else {
            let tx = f[0] - c.base_val("x", c.start) * zoom;
            let ty = f[1] - c.base_val("y", c.start) * zoom;
            for (name, shift) in [("x", tx), ("y", ty)] {
                if let Some(points) = c.keys.get_mut(name) {
                    for (_, v) in points { *v = *v * zoom + shift; }
                }
            }
            c.x = tx + c.x * zoom;
            c.y = ty + c.y * zoom;
        }
        c.scale *= zoom;
        if let Some(curve) = c.keys.get_mut("scale") {
            for (_, v) in curve {
                *v *= zoom
            }
        }
    }
    Ok(id)
}
// Move an unreplaced mark from the actual frame, estimating coverage from
// its change against the clean plate. Never carry the entire source rectangle.
pub(crate) fn extract_mark(
    dst: &mut RgbaImage,
    c: &Clip,
    t: i64,
    mut film: Option<&mut crate::linear::Film>,
) -> Piece {
    let [x, y, w, h] = crate::vision::pixels(dst, c.region(t));
    let mut piece = Piece::take(dst, [x, y, w, h], film.as_deref());
    let tile = &mut piece.tile;
    if !c
        .slot
        .as_ref()
        .is_some_and(|s| s.undo_ink(dst, c, t, film.as_deref_mut()))
    {
        crate::retouch::spatial(dst, c, t, film.as_deref_mut())
    }
    if c.slot
        .as_ref()
        .and_then(|s| s.stamp.as_ref())
        .is_some_and(|m| m.solid())
    {
        return piece;
    }
    let ink = rgb(&c.ink_color);
    for (i, j, px) in tile.enumerate_pixels_mut() {
        let bg = dst[(x + i, y + j)];
        let mut dot = 0.;
        let mut n = 0.;
        for k in 0..3 {
            let d = ink[k] as f32 - bg[k] as f32;
            dot += d * (px[k] as f32 - bg[k] as f32);
            n += d * d
        }
        let a = (dot / (n + 1.)).clamp(0., 1.);
        for k in 0..3 {
            px[k] = (bg[k] as f32 + (px[k] as f32 - bg[k] as f32) / a.max(0.1)).round() as u8
        }
        px[3] = (a * 255.) as u8;
        if let (Some(f), Some(hi)) = (&film, &mut piece.native) {
            let edge = &mut hi[(j * w + i) as usize];
            let input = f.space.code(crate::linear::local::rgb(*edge));
            let b = f.code(x + i, y + j);
            let recovered = std::array::from_fn(|k| b[k] + (input[k] - b[k]) / a.max(0.1));
            *edge = crate::linear::local::rgba(f.space.light(recovered), a);
        }
    }
    piece
}

// Frozen per-group map in fitted source pixels. Its bounds include *all*
// group members, even before the second line fades in. Storing it also keeps
// the lightweight, active-slice preview independent of inactive clips.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Dock {
    pub x: f64,
    pub y: f64,
    pub zoom: f64,
    pub size: [u32; 2],
}

pub(crate) fn swept_bounds(
    p: &Project,
    ids: &[usize],
    sw: f64,
    sh: f64,
) -> (f64, f64, f64, f64, i64, i64) {
    let (mut l, mut u, mut r, mut b) = (sw, sh, 0f64, 0f64);
    let (mut start, mut end) = (i64::MAX, 0);
    for &i in ids {
        let c = &p.clips[i];
        // Fit the swept bounds, including the entrance and the
        // frame on a detached insert. A settled rectangle alone
        // can put the first few frames back over the main subject.
        let mut times = vec![c.start, c.end() - 1];
        times.extend(c.motion.iter().map(|q| c.timeline(q.0)));
        if let Some(ref track) = c.type_track {
            times.extend(track.iter().map(|q| c.timeline(q.f)))
        }
        for points in c.keys.values() {
            times.extend(points.iter().map(|q| c.timeline(q.0)))
        }
        if let Some(a) = &c.cue {
            times.extend(a.keys.iter().map(|q| c.timeline(q.f)));
        }
        times.sort_unstable();
        times.dedup();
        for t in times.into_iter().filter(|&t| c.active(t)) {
            let pose = c.word_pose(t);
            let [x, y, bw, bh] = pose.rect;
            let pad = c
                .slot
                .as_ref()
                .and_then(|s| s.border.as_ref())
                .filter(|s| s.keep)
                .map_or(0., |b| b.thickness * bh * sh);
            let (a, d) = (c.val("angle", t) + pose.tilt).to_radians().sin_cos();
            let (cw, ch) = (bw * sw * 0.5 + pad, bh * sh * 0.5 + pad);
            let k = c.val("scale", t);
            let dx = (cw * d.abs() + ch * a.abs()) * k;
            let dy = (cw * a.abs() + ch * d.abs()) * k;
            let (si, co) = pose.tilt.to_radians().sin_cos();
            let (ox, oy) = (c.val("x", t) * pose.zoom, c.val("y", t) * pose.zoom);
            let cx = (x + bw / 2.) * sw + ox * co - oy * si;
            let cy = (y + bh / 2.) * sh + oy * co + ox * si;
            l = l.min(cx - dx);
            r = r.max(cx + dx);
            u = u.min(cy - dy);
            b = b.max(cy + dy);
        }
        start = start.min(c.start);
        end = end.max(c.end())
    }

    (l, u, r, b, start, end)
}

pub fn arrange(p: &mut Project, enable: bool) -> Result<()> {
    let (w, h) = (p.width as f64, p.height as f64);
    for c in &mut p.clips {
        if let Some(s) = c.slot.as_mut() {
            s.adapt = false;
            s.dock = None
        }
    }
    if !enable {
        return Ok(());
    }
    let parents: Vec<_> = p
        .clips
        .iter()
        .filter(|c| matches!(c.kind.as_str(), "image" | "video"))
        .map(|c| c.id.clone())
        .collect();
    for id in parents {
        let parent = p.clip(&id)?;
        let (iw, ih) = crate::media::fit(p, p.asset(&parent.asset)?);
        let (sw, sh) = (iw as f64, ih as f64);
        let (mx, my) = ((w - sw) * 0.5, (h - sh) * 0.5);
        if mx.max(my) < 1. {
            continue;
        }
        let base = p.clips.iter_mut().find(|c| c.id == id).unwrap();
        base.slot
            .get_or_insert_with(|| {
                Box::new(Slot {
                    role: "media".into(),
                    ..Default::default()
                })
            })
            .adapt = true;
        if mx.max(my) < 80.
            || base.scale != 1.
            || base.angle != 0.
            || (base.x - w / 2.).abs() > 1.
            || (base.y - h / 2.).abs() > 1.
            || ["scale", "angle", "x", "y"]
                .iter()
                .any(|k| base.keys.contains_key(*k))
        {
            continue;
        }
        let mut lane: Vec<(i64, i64, bool)> = vec![];
        let mut groups: Vec<(String, bool, Vec<usize>)> = vec![];
        for (i, c) in p
            .clips
            .iter()
            .enumerate()
            .filter(|(_, c)| c.parent == id && c.plane.is_none())
        {
            let Some(s) = &c.slot else { continue };
            if s.role == "inset" && s.bottom.is_some() {
                groups.push((c.id.clone(), true, vec![i]))
            } else if !s.group.is_empty() && matches!(s.role.as_str(), "text" | "mark") {
                if let Some(q) = groups.iter_mut().find(|q| !q.1 && q.0 == s.group) {
                    q.2.push(i)
                } else {
                    groups.push((s.group.clone(), false, vec![i]))
                }
            }
        }
        groups.sort_by_key(|q| std::cmp::Reverse(q.2.len()));
        for (_, inset, ids) in groups {
            if !inset
                && (ids.len() < 2
                    || !ids
                        .iter()
                        .any(|&i| p.clips[i].slot.as_ref().unwrap().role == "text"))
            {
                continue;
            }
            let (l, u, r, b, start, end) = swept_bounds(p, &ids, sw, sh);
            if lane
                .iter()
                .any(|&(a, b, win)| win == inset && a < end && start < b)
            {
                continue;
            }
            let pos = if inset { 0.49 } else { 0.59 };
            let (cx, cy, ww, hh) = if my > mx {
                (
                    w * 0.5,
                    if inset { sh + my + my * pos } else { my * pos },
                    w * 0.78,
                    my * if inset { 0.78 } else { 0.70 },
                )
            } else {
                (
                    if inset { sw + mx + mx * pos } else { mx * pos },
                    h * 0.5,
                    mx * 0.8,
                    h * 0.8,
                )
            };
            let zoom = (ww / (r - l).max(1.)).min(hh / (b - u).max(1.)).min(3.25);
            if zoom < 0.76 {
                continue;
            }
            lane.push((start, end, inset));
            let dock = Dock {
                x: cx - (l + r) * 0.5 * zoom,
                y: cy - (u + b) * 0.5 * zoom,
                zoom,
                size: [iw, ih],
            };
            for i in ids {
                p.clips[i].slot.as_mut().unwrap().dock = Some(dock)
            }
        }
    }
    Ok(())
}

// Upsample a tiny illumination grid with the same pixel-centred triangle
// kernel in both directions. Expand 12 rows horizontally once. Integer
// coefficients and contiguous vertical blends avoid per-pixel allocations.
fn expand_grid(im: &RgbaImage, w: u32, h: u32) -> RgbaImage {
    use image::imageops;
    let (iw, ih) = im.dimensions();
    if w < iw || h < ih {
        return imageops::resize(im, w, h, imageops::FilterType::Triangle);
    }
    const ONE: u32 = 1 << 11;
    let weights = |i: u32, len: u32, out: u32| {
        let pos = (((2 * i + 1) as i64 * len as i64 * ONE as i64 + out as i64) / (2 * out as i64)
            - ONE as i64 / 2)
            .clamp(0, ((len - 1) * ONE) as i64) as u32;
        let j = pos / ONE;
        (j as usize, (j + 1).min(len - 1) as usize, pos % ONE)
    };
    let mut dest = RgbaImage::new(w, h);
    let stride = w as usize * 4;
    let mut rows = vec![0u32; stride * ih as usize];
    for i in 0..w {
        let (a, b, g) = weights(i, iw, w);
        for y in 0..ih as usize {
            let samples = &im.as_raw()[y * iw as usize * 4..];
            for k in 0..4 {
                rows[y * stride + i as usize * 4 + k] =
                    samples[a * 4 + k] as u32 * (ONE - g) + samples[b * 4 + k] as u32 * g;
            }
        }
    }
    for (j, line) in dest.as_mut().chunks_exact_mut(stride).enumerate() {
        let (a, b, g) = weights(j as u32, ih, h);
        let top = &rows[a * stride..(a + 1) * stride];
        let bottom = &rows[b * stride..(b + 1) * stride];
        for (dst, (u, v)) in line.iter_mut().zip(top.iter().zip(bottom)) {
            *dst = ((u * (ONE - g) + v * g + (1 << 21)) >> 22) as u8
        }
    }
    dest
}
// A low frequency field, sampled from the actual composited frame. Interpolate
// the small grid only where it is needed, rather than blurring at canvas size.
pub fn backdrop(im: &RgbaImage, w: u32, h: u32) -> RgbaImage {
    use image::imageops;
    let mut tile = imageops::thumbnail(im, 12, 12);
    for q in tile.pixels_mut() {
        for k in 0..3 {
            q[k] = (q[k] as u32 * 2 / 5 + 5) as u8
        }
        q[3] = 255
    }
    expand_grid(&tile, w, h)
}
pub(crate) fn draw_original(
    im: &mut RgbaImage,
    c: &Clip,
    t: i64,
    piece: &Piece,
    mut film: Option<&mut crate::linear::Film>,
) {
    let tile = &piece.tile;
    let s = c.slot.as_ref().unwrap();
    let mut pose = c.clone();
    let (w, h) = im.dimensions();
    let d = s.dock.unwrap_or(Dock {
        x: 0.,
        y: 0.,
        zoom: 1.,
        size: [w, h],
    });
    let [x, y, r, b] = c.region(t);
    let cx = d.x + ((x + r / 2.) * d.size[0] as f64 + c.val("x", t)) * d.zoom;
    let cy = d.y + ((y + b / 2.) * d.size[1] as f64 + c.val("y", t)) * d.zoom;
    pose.scale = c.val("scale", t) * d.zoom;
    pose.keys.remove("scale");
    if s.recovered().is_some() {
        pose.kind = "cutout".into();
    } else if s.role == "mark" {
        pose.opacity = 1.;
        pose.keys.remove("opacity");
    }
    rim(
        im,
        s,
        &pose,
        t,
        cx,
        cy,
        tile.width(),
        tile.height(),
        film.as_deref_mut(),
    );
    if let Some(curve) = s.recovered().and_then(unmix::Layer::curve) {
        crate::render::draw_sampled(
            im,
            tile,
            &pose,
            t,
            cx,
            cy,
            false,
            film,
            Some(crate::render::Sampler::Recovered(curve)),
        );
    } else if let (Some(dst), Some(buf)) = (film.as_deref_mut(), &piece.native) {
        let dim = tile.dimensions();
        let read =
            |u, v| crate::linear::local::sample(dim, u, v, |x, y| buf[(x + y * dim.0) as usize]);
        crate::render::draw_sampled(
            im,
            tile,
            &pose,
            t,
            cx,
            cy,
            false,
            Some(dst),
            Some(crate::render::Sampler::Native(dim, &read)),
        )
    } else {
        crate::render::draw_to(im, tile, &pose, t, cx, cy, s.role == "inset", film)
    }
}
