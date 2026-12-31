//! Source-independent checks on actual composed frames. Pixel rectangles are
//! in project space, half open. Callers decide which samples may be disclosed.
use crate::{model::*, render::Renderer};
use anyhow::Result;
use image::RgbaImage;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};

pub use frameweft_core::frames::sample_visits;
mod follow;
pub use follow::compare_follow;
mod text;
pub(crate) use text::ProofCache;
pub use text::{Inspection, TextProof, inspect_text, inspect_text as inspect_targets, inspect_text_pairs};

pub fn compare(
    before: &Project,
    after: &Project,
    t: i64,
    draw: &mut Renderer,
    allowed: Option<[f64; 4]>,
) -> Result<Value> {
    observed(before, after, t, draw, allowed).map(|r| r.0)
}
/// Scan the requested timeline once, before encoding. Keep just the aggregate
/// and the worst frame so long shots don't require a list or temporary PNGs.
pub fn compare_range(
    before: &Project,
    after: &Project,
    [start, end]: [i64; 2],
    area: Option<[f64; 4]>,
) -> Result<Value> {
    anyhow::ensure!(
        (before.width, before.height, before.rate()) == (after.width, after.height, after.rate()),
        "逐帧核对需要相同的画幅和帧率"
    );
    anyhow::ensure!(
        0 <= start && start < end && end <= before.duration().min(after.duration())
            && area.is_none_or(valid_rect),
        "请使用两份工程内的 [起点, 终点) 和可选的归一化区域 x y w h"
    );
    let mut draw = Renderer::default();
    let mut total = RangeChanges::default();
    let mut inside = RangeChanges::default();
    let mut outside = RangeChanges::default();
    let bounds = area.map(|r| pixel_bounds(r, before.width, before.height));
    for t in start..end {
        let a = draw.frame(&before.frame_view(t), t, false)?;
        let b = draw.frame(&after.frame_view(t), t, false)?;
        if a == b {
            continue;
        }
        let (mut all, mut within, mut beyond) = Default::default();
        changed_pixels(&a, &b, |x, y, diff| {
            Tally::add(&mut all, x, y, diff);
            if let Some([x0, y0, x1, y1]) = bounds {
                let hit = (x0..x1).contains(&x) && (y0..y1).contains(&y);
                Tally::add(if hit { &mut within } else { &mut beyond }, x, y, diff);
            }
        });
        total.add(t, &all);
        inside.add(t, &within);
        outside.add(t, &beyond);
    }
    let mut report = json!({
        "range":[start,end], "frames":end-start, "same":total.changed_frames == 0,
        "before":before.revision, "after":after.revision,
        "unchanged":crate::ranges::subtract(&[[start, end]], &total.spans), "total":total
    });
    if let Some(rect) = area {
        report["area"] = json!(rect);
        report["inside"] = json!(inside);
        report["outside"] = json!(outside);
    }
    Ok(report)
}

/// Positions kept per range, so a lone pixel in a protected area can be
/// reported where it happened instead of only counted.
const SAMPLES: usize = 8;

/// Changed pixels of one frame in one category.
#[derive(Default)]
struct Tally {
    pixels: u64,
    rect: Option<[u32; 4]>,
    peak: u8,
    samples: Vec<[u32; 3]>,
}

impl Tally {
    #[inline]
    fn add(&mut self, x: u32, y: u32, diff: u8) {
        self.pixels += 1;
        self.peak = self.peak.max(diff);
        grow(&mut self.rect, [x, y, x + 1, y + 1]);
        if self.samples.len() < SAMPLES {
            self.samples.push([x, y, u32::from(diff)]);
        }
    }
}

fn grow(rect: &mut Option<[u32; 4]>, [x0, y0, x1, y1]: [u32; 4]) {
    let r = rect.get_or_insert([x0, y0, x1, y1]);
    r[0] = r[0].min(x0);
    r[1] = r[1].min(y0);
    r[2] = r[2].max(x1);
    r[3] = r[3].max(y1);
}

#[derive(Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct RangeChanges {
    changed_frames: u64,
    pixels: u64,
    first: Option<i64>,
    last: Option<i64>,
    worst_frame: Option<i64>,
    worst_pixels: u64,
    /// Changed frames as half-open runs. A frame that kept the old picture
    /// is a gap between two runs.
    spans: Vec<[i64; 2]>,
    /// Union of the changed canvas pixels, [x0, y0, x1, y1).
    rect: Option<[u32; 4]>,
    /// Largest per-channel RGB difference, 0 to 255.
    peak: u8,
    /// The first changed pixels in frame and scan order: [frame, x, y, diff].
    samples: Vec<[i64; 4]>,
}

impl RangeChanges {
    /// Frames must arrive in increasing order.
    fn add(&mut self, t: i64, tally: &Tally) {
        if tally.pixels == 0 {
            return;
        }
        self.changed_frames += 1;
        self.pixels += tally.pixels;
        self.first.get_or_insert(t);
        self.last = Some(t);
        if tally.pixels > self.worst_pixels {
            self.worst_frame = Some(t);
            self.worst_pixels = tally.pixels;
        }
        crate::ranges::push(&mut self.spans, [t, t + 1]);
        if let Some(r) = tally.rect {
            grow(&mut self.rect, r);
        }
        self.peak = self.peak.max(tally.peak);
        let room = SAMPLES.saturating_sub(self.samples.len());
        for &[x, y, d] in tally.samples.iter().take(room) {
            self.samples.push([t, x.into(), y.into(), d.into()]);
        }
    }
}

/// Normalized [x, y, w, h] to half-open canvas pixels, rounding outwards.
fn pixel_bounds([x, y, u, v]: [f64; 4], w: u32, h: u32) -> [u32; 4] {
    [
        (x * w as f64).floor() as u32,
        (y * h as f64).floor() as u32,
        ((x + u) * w as f64).ceil() as u32,
        ((y + v) * h as f64).ceil() as u32,
    ]
}

/// The composed after-frame is also the authoritative evidence for
/// a subsequent visual check. Do not submit a second GPU pass for it.
pub(crate) fn observed(
    before: &Project,
    after: &Project,
    t: i64,
    draw: &mut Renderer,
    allowed: Option<[f64; 4]>,
) -> Result<(Value, image::RgbaImage)> {
    let (mut deltas, image) = compare_areas(before, after, t, draw, &[allowed])?;
    Ok((deltas.pop().unwrap(), image))
}

/// Multiple checks may expect different bounds on the same picture. Composite
/// once per project, then count the changed pixels for all regions in one pass.
pub(crate) fn compare_areas(
    before: &Project,
    after: &Project,
    t: i64,
    draw: &mut Renderer,
    areas: &[Option<[f64; 4]>],
) -> Result<(Vec<Value>, image::RgbaImage)> {
    if (before.width, before.height) != (after.width, after.height) {
        let image = draw.frame(&after.frame_view(t), t, false)?;
        let mismatch = json!({"before":[before.width,before.height],"after":image.dimensions(),"status":"画幅改变，请根据实际预览核对构图，无法逐像素直比"});
        return Ok((vec![mismatch; areas.len()], image));
    }
    let a = draw.frame(&before.frame_view(t), t, false)?;
    let b = draw.frame(&after.frame_view(t), t, false)?;
    Ok((compare_pixels(&a, &b, t, areas).0, b))
}

fn compare_pixels(
    a: &RgbaImage,
    b: &RgbaImage,
    t: i64,
    areas: &[Option<[f64; 4]>],
) -> (Vec<Value>, Vec<Difference>) {
    let (delta, mut within) = difference(a, b, areas);
    let legacy = areas.iter().zip(&mut within).map(|(allowed, part)| {
        if allowed.is_none() {
            *part = delta;
        }
        json!({"frame":t,"pixels":delta.pixels,"peak":delta.peak,"rect":delta.rect,"outside":allowed.map(|_|delta.pixels - part.pixels)})
    }).collect();
    (legacy, within)
}

/// Changed RGB pixels and their half-open canvas bounds. The same counters
/// serve a protected interior and a legacy allowed area (via subtraction).
#[derive(Default, Debug, Clone, Copy, serde::Serialize)]
pub struct Difference {
    pub pixels: u64,
    pub rect: Option<[u32; 4]>,
    pub peak: u8,
}

impl Difference {
    #[inline]
    fn add(&mut self, x: u32, y: u32, diff: u8) {
        self.pixels += 1;
        self.peak = self.peak.max(diff);
        let r = self.rect.get_or_insert([x, y, x + 1, y + 1]);
        r[0] = r[0].min(x);
        r[1] = r[1].min(y);
        r[2] = r[2].max(x + 1);
        r[3] = r[3].max(y + 1);
    }
}

fn difference(
    a: &RgbaImage,
    b: &RgbaImage,
    areas: &[Option<[f64; 4]>],
) -> (Difference, Vec<Difference>) {
    debug_assert_eq!(a.dimensions(), b.dimensions());
    let (w, h) = a.dimensions();
    let mut delta = Difference::default();
    let mut within = vec![Difference::default(); areas.len()];
    let bounds: Vec<_> = areas
        .iter()
        .enumerate()
        .filter_map(|(i, area)| Some((i, pixel_bounds((*area)?, w, h))))
        .collect();
    changed_pixels(a, b, |j, k, diff| {
        delta.add(j, k, diff);
        for &(i, [x0, y0, x1, y1]) in &bounds {
            if j >= x0 && k >= y0 && j < x1 && k < y1 {
                within[i].add(j, k, diff);
            }
        }
    });
    (delta, within)
}

fn changed_pixels(a: &RgbaImage, b: &RgbaImage, mut visit: impl FnMut(u32, u32, u8)) {
    let pitch = a.width() as usize * 4;
    for (k, (ra, rb)) in a
        .as_raw()
        .chunks_exact(pitch)
        .zip(b.as_raw().chunks_exact(pitch))
        .enumerate()
    {
        if ra == rb {
            continue;
        }
        let k = k as u32;
        for (j, (a, b)) in ra.chunks_exact(4).zip(rb.chunks_exact(4)).enumerate() {
            if a == b {
                continue;
            }
            let j = j as u32;
            let diff = (0..3).map(|c| a[c].abs_diff(b[c])).max().unwrap();
            if diff == 0 {
                continue;
            }
            visit(j, k, diff);
        }
    }
}
pub fn layout(p: &Project, c: &Clip, t: i64) -> Result<Value> {
    let label = crate::letters::raster(c)?;
    let scale = c.val("scale", t);
    let (s, k) = c.val("angle", t).to_radians().sin_cos();
    let (w, h) = label.bitmap.dimensions();
    let (x, y) = (c.val("x", t), c.val("y", t));
    let mut off = 0;
    if c.kind != "patch" {
        for (i, j, px) in label
            .bitmap
            .enumerate_pixels()
            .filter(|(_, _, px)| px[3] >= 80)
        {
            let _ = px;
            let u = (i as f64 + 0.5 - w as f64 / 2.) * scale;
            let v = (j as f64 + 0.5 - h as f64 / 2.) * scale;
            let (a, b) = (x + k * u - s * v, y + s * u + k * v);
            if a < 0. || b < 0. || a >= p.width as f64 || b >= p.height as f64 {
                off += 1;
            }
        }
    }
    Ok(
        json!({"fit_px":label.fitted.round(),"size":c.size.round(),"offscreen_ink":(c.kind!="patch").then_some(off),"tight":label.fitted<c.size*0.8}),
    )
}
