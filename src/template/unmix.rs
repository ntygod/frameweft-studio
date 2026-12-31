//! A fixed, multi-colour overlay observed over independent backgrounds.
//! Only the original exposures are used. Moving a recovered layer or changing
//! its opacity must never change the inverse operation on the baked pixels.
use super::{Media, Piece, Slot, transfer::Transfer};
use crate::{cue::Matte, model::*};
use anyhow::{Context, Result, ensure};
use image::RgbaImage;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;

mod fit;
mod register;
mod restore;
mod space;
pub(crate) use space::Curve;
mod span;
mod trim;
pub(crate) use span::locate;
pub use span::suggest;

pub const ARGS: &str = "id t rect start end pairs param trim blend";
const MAX_PAIRS: usize = 8;
type Rgb = [f32; 3];
fn luma(v: Rgb) -> f32 {
    v[0] * 0.299 + v[1] * 0.587 + v[2] * 0.114
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Reference {
    // Source exposures survive a trim or a new timeline position.
    source: [i64; 2],
    shift: [f32; 2],
    border_error: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    evidence: Option<space::Evidence>,
}
struct Pair {
    info: Reference,
    marked: RgbaImage,
    clean: RgbaImage,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Layer {
    w: u32,
    h: u32,
    rgba: Arc<Matte>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    trim: Option<Arc<trim::Trim>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    blend: Option<space::Basis>,
    // Unclipped premultiplied luma, two chroma offsets and their
    // independently measured coverage. Linear-light layers instead store
    // three signed premultiplication residuals and alpha. No source frames.
    inverse: Arc<Matte>,
    // 255 = unsupported (leave the source untouched), 128 = local fit.
    uncertain: Arc<Matte>,
    references: Vec<Reference>,
    pub(super) peak: f32,
    visible: usize,
    unresolved: usize,
    #[serde(default, skip_serializing_if = "zero")]
    inferred: usize,
    opaque: usize,
    residual_p95: f32,
}

fn zero(n: &usize) -> bool {
    *n == 0
}

impl Layer {
    pub(crate) fn curve(&self) -> Option<&'static Curve> {
        self.blend.as_ref()?.linear()
    }
    pub(crate) fn blend_request(&self) -> Option<Value> {
        self.blend.as_ref().map(|v| json!(v.request))
    }
    pub(crate) fn untrimmed_pairs(&self) -> Option<Vec<[i64; 2]>> {
        self.trim
            .is_none()
            .then(|| self.references.iter().map(|r| r.source).collect())
    }

    pub(super) fn bytes(&self) -> usize {
        self.rgba.len()
            + self.trim.as_ref().map_or(0, |v| v.mask.len() * 10)
            + self.inverse.len()
            + self.uncertain.len()
            + size_of::<Reference>() * self.references.len()
    }

    pub(super) fn valid(&self) -> bool {
        self.w > 0
            && self.h > 0
            && self.w <= 4096
            && self.h <= 4096
            && self.w * self.h <= 1_500_000
            && 4 * (self.w * self.h) as usize == self.rgba.len()
            && self.inverse.len() == self.rgba.len()
            && self
                .trim
                .as_ref()
                .is_none_or(|t| t.mask.len() == self.uncertain.len())
            && (self.w * self.h) as usize == self.uncertain.len()
            && (2..=MAX_PAIRS).contains(&self.references.len())
            && self.peak > 0.
            && self.peak <= 1.
            && self
                .blend
                .as_ref()
                .is_none_or(|b| b.selected != space::Blend::Auto)
    }

    pub(crate) fn needs_review(&self) -> bool {
        let active = self.display();
        active.unresolved > 0
            || active.inferred > 0
            || active.opaque > 0
            || active.residual_p95 > 6.
            || active.blend.as_ref().is_some_and(|b| b.review)
    }
    pub fn report(&self) -> Value {
        let active = self.display();
        json!({
            "method": "paired-backgrounds", "trimmed":self.trim.is_some(), "size": [active.w,active.h],
            "basis": "source", "references":active.references, "peak":active.peak,
            "blend":active.blend,
            "recoveredPixels":active.visible,"unknownPixels":active.unresolved,
            "inferredPixels":active.inferred, "densePixels":active.opaque, "residualP95":active.residual_p95,
            "needsReview":active.needs_review()
        })
    }

    /// The local artwork, without a canvas transform, a replacement or the
    /// original backing RGB. Useful independently of the parent timeline.
    pub fn artwork(&self) -> RgbaImage {
        RgbaImage::from_raw(self.w, self.h, self.display().rgba.to_vec()).unwrap()
    }

    pub(crate) fn piece(&self, size: (u32, u32), c: &Clip, t: i64) -> Piece {
        let [_, _, w, h] = crate::coords::pixel_rect(size, c.region(t));
        let tile = if (w, h) == (self.w, self.h) {
            self.artwork()
        } else {
            self.display().scaled(w, h)
        };
        Piece { tile, native: None }
    }
}

/// Inspect just the local source patch, with exactly the same inverse as
/// the compositor. The extraction itself is independent of preview zoom.
pub fn view(p: &Project, id: &str, t: i64, mode: &str, trim: Option<&Value>) -> Result<RgbaImage> {
    let c = p.clip(id)?;
    let layer = c
        .slot
        .as_ref()
        .and_then(|s| s.recovered())
        .context("请先分离图形")?;
    let mut temporary;
    let layer = if let Some(edits) = trim {
        temporary = layer.clone();
        temporary.paint(&serde_json::from_value::<Vec<trim::Stroke>>(edits.clone())?)?;
        &temporary
    } else {
        layer
    };
    if mode == "art" {
        return Ok(layer.artwork());
    }
    if matches!(mode, "black" | "white") {
        let tone = if mode == "white" { 255 } else { 0 };
        let mut ground =
            RgbaImage::from_pixel(layer.w, layer.h, image::Rgba([tone, tone, tone, 255]));
        if let Some(curve) = layer.curve() {
            for (dst, fg) in ground.pixels_mut().zip(layer.artwork().pixels()) {
                let a = fg[3] as f32 / 255.;
                for k in 0..3 {
                    dst[k] = curve
                        .code(curve.light(tone) * (1. - a) + curve.light(fg[k]) * a)
                        .round() as u8;
                }
            }
        } else {
            image::imageops::overlay(&mut ground, &layer.artwork(), 0, 0);
        }
        return Ok(ground);
    }
    if mode == "risk" {
        let layer = layer.display();
        let mut tile = layer.artwork();
        for (i, px) in tile.pixels_mut().enumerate() {
            if layer.uncertain[i] == 255 {
                *px = image::Rgba([255, 155, 51, 255]);
            } else if px[3].max(layer.inverse[i * 4 + 3]) >= 227 {
                *px = image::Rgba([187, 148, 250, 255]);
            } else if layer.uncertain[i] == 128 {
                *px = image::Rgba([65, 196, 226, 255]);
            } else {
                *px = image::Rgba([138, 161, 174, px[3] / 2]);
            }
        }
        return Ok(tile);
    }
    ensure!(c.applies(t), "请在图形出现的时段内查看底图");
    let parent = p.clip(&c.parent)?;
    let src = Media::default().source(p, parent, t)?;
    let [x, y, w, h] = crate::vision::pixels(&src, c.region(t));
    let mut tile = image::imageops::crop_imm(src.as_ref(), x, y, w, h).to_image();
    if mode == "clean" {
        let local = Clip {
            rect: [0., 0., 1., 1.],
            ..Default::default()
        };
        layer.undo(&mut tile, &local, 0, None);
    }
    Ok(tile)
}

#[derive(Deserialize)]
struct Request {
    id: String,
    t: Option<i64>,
    rect: Option<[f64; 4]>,
    start: Option<i64>,
    end: Option<i64>,
    pairs: Option<Vec<[i64; 2]>>,
    blend: Option<space::Blend>,
    trim: Option<Vec<trim::Stroke>>,
    #[serde(default)]
    param: String,
}

/// A region on a video creates a new mark. A mark ID refines one existing
/// occurrence without changing its layout, associations or replacements.
pub fn apply(
    p: &mut Project,
    v: &Value,
    progress: impl FnMut(f64, &str) -> Result<()>,
) -> Result<String> {
    solve_visits(p, v, &[], progress)
}

/// Reordered shots can leave clean background exposures *between* two
/// visits. The same gaps must constrain the fit, the saved layer and retries.
pub(crate) fn solve_visits(
    p: &mut Project,
    v: &Value,
    visits: &[[i64; 2]],
    mut progress: impl FnMut(f64, &str) -> Result<()>,
) -> Result<String> {
    let request: Request = serde_json::from_value(v.clone())?;
    let target = p.clip(&request.id)?;
    let create = target.kind == "video";
    if !create
        && request.pairs.is_none()
        && let Some(brushes) = &request.trim
    {
        ensure!(
            request.blend.is_none(),
            "仅调整边缘不会重新拟合，请提供混合方式与参考帧共同求解"
        );
        let mut layer = target
            .slot
            .as_deref()
            .and_then(Slot::recovered)
            .context("请先提取透明图形")?
            .clone();
        layer.paint(brushes)?;
        let c = p.clips.iter_mut().find(|c| c.id == request.id).unwrap();
        c.slot.as_mut().unwrap().transfer = Some(Arc::new(Transfer::Color(layer)));
        return Ok(request.id);
    }
    let parent = if create {
        target
    } else {
        p.clip(&target.parent)?
    };
    ensure!(parent.kind == "video", "请选择原视频或其中的图形层");
    let (start, end, rect) = if create {
        let rect = request.rect.context("请框选完整图形并留出少量空白")?;
        let (start, end) = match (request.start, request.end) {
            (Some(l), Some(r)) => (l, r),
            (None, None) => {
                let t = request.t.context("请选择图形清晰可见的一帧")?;
                let [l, r] = locate(
                    p,
                    parent,
                    t,
                    rect,
                    [parent.start, parent.end()],
                    |f, msg| progress(f * 0.25, msg),
                )?
                .0
                .context("没有找到可靠的出入点，请手动指定图形首帧和结束位置")?;
                (l, r)
            }
            _ => anyhow::bail!("请同时指定图形首帧和消失后的第一帧"),
        };
        (start, end, rect)
    } else {
        ensure!(
            target
                .slot
                .as_ref()
                .is_some_and(|s| s.role == "mark" && s.bottom.is_none())
                && !target.captured()
                && target.motion.len() <= 1
                && target.tilt.abs() < 0.01,
            "请选择位置固定、未提取动效的图形层"
        );
        (target.start, target.end(), target.region(target.start))
    };
    ensure!(
        start >= parent.start && end <= parent.end() && end - start >= 2 && valid_rect(rect),
        "请将图形范围限制在视频内，至少保留两帧"
    );
    let observed = if !create && !target.coverage.is_empty() {
        target.observed_ranges()
    } else {
        vec![]
    };
    let windows = if create { visits } else { &observed };
    let active = |t: i64| {
        (start..end).contains(&t)
            && (windows.is_empty() || windows.iter().any(|&[a, b]| (a..b).contains(&t)))
    };
    let pairs = request
        .pairs
        .unwrap_or_else(|| vec![[start, start - 1], [end - 1, end]]);
    ensure!(
        (2..=MAX_PAIRS).contains(&pairs.len()) && pairs.iter().any(|[on, _]| active(*on)),
        "请提供 2 至 8 组参考，至少一组来自当前出现时段"
    );
    let (lo, hi) = parent.source_window(start, end);
    let mut seen = std::collections::BTreeSet::new();
    let mut refs = Vec::with_capacity(pairs.len());
    for [on, off] in pairs {
        ensure!(
            parent.active(on) && parent.active(off),
            "缺少消失前后的画面，请手动指定同一视频内的参考帧"
        );
        let source = [parent.local(on), parent.local(off)];
        let occupied = if windows.is_empty() || parent.warp.is_some() {
            (lo..hi).contains(&source[1])
        } else {
            active(off)
        };
        ensure!(
            !occupied && seen.insert(source[0]),
            "背景帧需在图形时段外，重复播放同一帧不能作为独立证据"
        );
        refs.push(source);
    }
    ensure!(
        refs.iter().all(|r| !seen.contains(&r[1])),
        "同一源帧不能同时作为图形和背景"
    );
    let film = crate::evidence::Window::new(parent, parent.start, parent.end())?.film;
    let mut media = Media::default();
    let mut samples = Vec::with_capacity(refs.len());
    for &source in &refs {
        progress(
            0.25 + 0.53 * samples.len() as f64 / refs.len() as f64,
            "对齐原片与露出的背景",
        )?;
        let marked = media.source(p, &film, source[0])?;
        let clean = media.source(p, &film, source[1])?;
        samples.push(register::align(source, &marked, &clean, rect)?);
    }
    progress(0.8, "求解图形颜色与透明度")?;
    let subsampled = p
        .asset(&parent.asset)?
        .signal
        .as_ref()
        .is_some_and(|s| s.chroma_subsampled());
    let previous = target.slot.as_deref().and_then(Slot::recovered);
    let hdr = p
        .asset(&parent.asset)?
        .signal
        .as_ref()
        .is_some_and(|s| s.hdr());
    let blend = request
        .blend
        .or_else(|| previous.map(|v| v.blend.as_ref().map_or(space::Blend::Signal, |b| b.request)))
        .or_else(|| (!hdr).then_some(space::Blend::Auto));
    ensure!(
        !hdr || blend.is_none_or(|v| v == space::Blend::Signal),
        "线性图形分离暂限 SDR 原片"
    );
    let mut layer = fit::solve(
        &samples,
        subsampled,
        blend.map(|v| space::select(&samples, v)),
    )?;
    if let Some(previous) = previous {
        layer.reapply(previous);
    }
    if let Some(brushes) = &request.trim {
        layer.paint(brushes)?;
    }
    progress(0.97, "核对独立背景与未解区域")?;
    let transfer = Arc::new(Transfer::Color(layer));
    let mut c = if create {
        Clip {
            kind: "patch".into(),
            start,
            len: end - start,
            parent: parent.id.clone(),
            track: p.free_track(parent.track + 1, start, end),
            coverage: if visits.len() > 1 {
                visits
                    .iter()
                    .map(|&[a, b]| [a - start, b - start])
                    .collect()
            } else {
                vec![]
            },
            rect,
            repair: "detail".into(),
            slot: Some(Box::new(Slot {
                role: "mark".into(),
                label: "透明图形".into(),
                ..Default::default()
            })),
            param: request.param,
            ..Default::default()
        }
    } else {
        target.clone()
    };
    let slot = c.slot.as_mut().unwrap();
    slot.stamp = None;
    slot.transfer = Some(transfer);
    let id = if create {
        p.push(c)
    } else {
        *p.clips.iter_mut().find(|c| c.id == request.id).unwrap() = c;
        request.id
    };
    p.check()?;
    Ok(id)
}
