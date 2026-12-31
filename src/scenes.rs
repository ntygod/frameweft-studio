//! Local shot evidence, shared by the editor, CLI and constrained MCP sessions.
//! Thumbnails are derived from composition, not exported from a media library.
use crate::{
    blueprint::{Signature, Stencil, shots},
    media::Media,
    model::*,
    render::Renderer,
};
use anyhow::{Result, ensure};
use image::{RgbaImage, imageops};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    hash::{DefaultHasher, Hash, Hasher},
    sync::{Arc, Mutex, OnceLock},
    time::Instant,
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Shot {
    pub n: usize,
    pub start: i64,
    pub end: i64,
    pub t: i64,
    pub movement: f32,
    pub split: bool,
}
// A timeline revision also changes on a note, a gain adjustment or an
// inactive title. The image depends only on this frame's visual inputs.
// Weak identity tokens compare immutable heavy data without retaining it.
struct PictureKey {
    digest: u64,
    pointers: Vec<std::sync::Weak<dyn std::any::Any + Send + Sync>>,
}
impl PartialEq for PictureKey {
    fn eq(&self, b: &Self) -> bool {
        self.digest == b.digest
            && self.pointers.len() == b.pointers.len()
            && self
                .pointers
                .iter()
                .zip(&b.pointers)
                .all(|(x, y)| x.ptr_eq(y))
    }
}
impl PictureKey {
    fn of(frame: &Project, t: i64) -> Result<Self> {
        let mut h = DefaultHasher::new();
        let mut pointers = vec![];
        (t, frame.width, frame.height, frame.rate().to_string()).hash(&mut h);
        for asset in &frame.assets {
            (
                &asset.id,
                &asset.path,
                &asset.kind,
                asset.w,
                asset.h,
                asset.display_rotation,
                asset.seconds.to_bits(),
                crate::media::signature(asset),
            )
                .hash(&mut h);
        }
        let mut bytes = Vec::new();
        for layer in &frame.clips {
            let mut c = layer.clone();
            c.muted = false;
            c.volume = 1.;
            c.keys.remove("volume");
            c.catalog = None;
            c.script = None;
            macro_rules! token {
                ($item:expr) => {{
                    let shared: Arc<dyn std::any::Any + Send + Sync> = $item;
                    pointers.push(Arc::downgrade(&shared));
                }};
            }
            macro_rules! detach{($($field:ident),*)=>{$(
          if let Some(arc)=c.$field.take(){stringify!($field).hash(&mut h);token!(arc);}
       )*}}
            detach!(rig, plane, type_track);
            if let Some(slot) = c.slot.as_mut() {
                if let Some(stamp) = slot.stamp.take() {
                    "stamp".hash(&mut h);
                    token!(stamp)
                }
                if let Some(tx) = slot.transfer.take() {
                    "transfer".hash(&mut h);
                    token!(tx)
                }
            }
            for (n, lift) in [c.lift.take(), c.slot.as_mut().and_then(|s| s.bottom.take())]
                .into_iter()
                .enumerate()
            {
                if let Some(l) = lift {
                    n.hash(&mut h);
                    l.options().to_string().hash(&mut h);
                    token!(l.book)
                }
            }
            bytes.clear();
            serde_json::to_writer(&mut bytes, &c)?;
            bytes.hash(&mut h)
        }
        Ok(Self {
            digest: h.finish(),
            pointers,
        })
    }
}
pub(crate) fn clear() {
    *cache().lock().unwrap() = Cache::default()
}
#[derive(Default)]
struct Cache {
    spans: VecDeque<(u64, Arc<Vec<Shot>>)>,
    thumbs: VecDeque<(PictureKey, Arc<RgbaImage>)>,
}
fn cache() -> &'static Mutex<Cache> {
    static STORE: OnceLock<Mutex<Cache>> = OnceLock::new();
    STORE.get_or_init(Default::default)
}
fn signature(p: &Project, l: i64, r: i64) -> u64 {
    let mut h = DefaultHasher::new();
    (p.width, p.height, p.fps, p.rate().to_string(), l, r).hash(&mut h);
    for c in p.clips.iter().filter(|c| {
        !c.hidden && matches!(c.kind.as_str(), "video" | "image") && c.start < r && c.end() > l
    }) {
        (
            &c.id,
            &c.asset,
            c.start,
            c.len,
            (c.offset, c.time_key()),
            c.track,
            c.hidden,
            c.scale.to_bits(),
        )
            .hash(&mut h);
    }
    for a in &p.assets {
        if p.clips.iter().any(|c| {
            !c.hidden
                && c.asset == a.id
                && c.start < r
                && c.end() > l
                && matches!(c.kind.as_str(), "image" | "video")
        }) {
            (
                a.w,
                a.h,
                &a.path,
                a.display_rotation,
                crate::media::signature(a),
            )
                .hash(&mut h);
        }
    }
    h.finish()
}
/// Use one ordered low resolution decode per span; never cost a full composite
/// per timeline frame. All displayed or transmitted evidence is re-composited.
pub fn index(
    p: &Project,
    l: i64,
    r: i64,
    mut tick: impl FnMut(f64) -> Result<()>,
) -> Result<(Arc<Vec<Shot>>, bool)> {
    ensure!(
        l >= 0 && r > l && r <= p.duration(),
        "请在时间线内选择有效区间"
    );
    let key = signature(p, l, r);
    if let Some((_, s)) = cache().lock().unwrap().spans.iter().find(|v| v.0 == key) {
        return Ok((s.clone(), true));
    }
    let mut boundaries = vec![l, r];
    let mut visual = p
        .clips
        .iter()
        .filter(|c| {
            !c.hidden && matches!(c.kind.as_str(), "video" | "image") && c.end() > l && c.start < r
        })
        .collect::<Vec<_>>();
    visual.sort_by_key(|c| c.start);
    for c in &visual {
        boundaries.extend([c.start.max(l), c.end().min(r)])
    }
    boundaries.sort_unstable();
    boundaries.dedup();
    let mut out: Vec<Shot> = vec![];
    let mut media = Media::linear();
    let mut lanes = vec![];
    let mut upcoming = 0;
    let mut pieces: Vec<(i64, i64, Option<&Clip>)> = vec![];
    for span in boundaries.windows(2) {
        let (a, b) = (span[0], span[1]);
        while upcoming < visual.len() && visual[upcoming].start <= a {
            lanes.push(visual[upcoming]);
            upcoming += 1;
        }
        lanes.retain(|c| c.end() > a);
        let chosen = lanes
            .iter()
            .copied()
            .max_by_key(|c| ((c.scale.min(1.) * 100.) as u32, c.track));
        if let Some(piece) = pieces.last_mut()
            && piece.2.map(|c| &c.id) == chosen.map(|c| &c.id)
        {
            piece.1 = b
        } else {
            pieces.push((a, b, chosen))
        }
    }
    for (a, b, layer) in pieces {
        tick((a - l) as f64 / (r - l) as f64)?;
        let Some(c) = layer.filter(|c| c.kind == "video") else {
            out.push(Shot {
                n: out.len() + 1,
                start: a,
                end: b,
                t: (a + b - 1) / 2,
                movement: 0.,
                split: false,
            });
            continue;
        };
        let asset = p.asset(&c.asset)?;
        // Keep the detector's temporal context on both sides of a chunk.
        // A dissolve uses up to 36 neighbouring samples. Decode each frame once.
        let mut origin = a;
        let mut frames = Vec::with_capacity(4096 + 96);
        let mut sharp = Vec::with_capacity(4096 + 96);
        let mut from = a;
        while from < b {
            let to = b.min(from + 4096);
            for t in origin + frames.len() as i64..b.min(to + 48) {
                if (t - from) % 12 == 0 {
                    tick((t - l) as f64 / (r - l) as f64)?;
                }
                let im = media.observation(c, asset, t, p.rate(), 192, 112)?;
                let sig = Signature::new(&im);
                sharp.push(sig.texture());
                frames.push(sig);
            }
            let (mut cuts, _) = shots(&frames, origin);
            Signature::layout_cuts(&frames, origin, &mut cuts);
            let continuation = from > a && !cuts.contains(&from);
            cuts.retain(|&v| v > from && v < to);
            cuts.insert(0, from);
            cuts.push(to);
            for pair in cuts.windows(2) {
                let (mut first, end) = (pair[0], pair[1]);
                let min = p.rate().frames(2);
                let mut split = false;
                // On long moving takes, propose an additional angle at a
                // substantial change. Do not split static slides by timer.
                while first < end {
                    let anchor = &frames[(first - origin) as usize];
                    let last = if end - first > min * 2 {
                        (first + min..end - min / 2)
                            .step_by((min / 8).max(1) as usize)
                            .find(|f| {
                                anchor.distance(&frames[(*f - origin) as usize]) > 41.
                                    && anchor.distance(&frames[(*f + min / 4 - origin) as usize])
                                        > 39.
                            })
                            .unwrap_or(end)
                    } else {
                        end
                    };
                    let k = (first - origin) as usize;
                    let j = (last - origin) as usize;
                    let len = j - k;
                    let margin = if len > 9 { (len / 6).min(8) } else { 0 };
                    let mut motion = 0f32;
                    let mut best = (f32::MIN, k);
                    for i in k + margin..j - margin {
                        let d = if i > k {
                            frames[i - 1].distance(&frames[i])
                        } else {
                            0.
                        };
                        motion += d;
                        let center = ((i - k) as f32 - (len as f32 - 1.) * 0.5).abs() / len as f32;
                        let q = sharp[i].ln_1p() - 0.48 * center - 0.035 * d;
                        if q > best.0 {
                            best = (q, i)
                        }
                    }
                    let candidate = origin + best.1 as i64;
                    let movement = (motion / (len - 2 * margin) as f32 * 10.).round() / 10.;
                    if continuation && first == from {
                        let prev = out.last_mut().unwrap();
                        let old_len = (prev.end - prev.start) as f32;
                        prev.movement = (prev.movement * old_len + movement * len as f32)
                            / (old_len + len as f32);
                        let center = (prev.start + last - 1) / 2;
                        if candidate.abs_diff(center) < prev.t.abs_diff(center) {
                            prev.t = candidate;
                        }
                        prev.end = last;
                        prev.split |= last < end;
                    } else {
                        out.push(Shot {
                            n: out.len() + 1,
                            start: first,
                            end: last,
                            t: candidate,
                            movement,
                            split: split || last < end,
                        });
                    }
                    split = true;
                    first = last;
                }
            }
            let keep = (to - 48).max(origin);
            frames.drain(..(keep - origin) as usize);
            sharp.drain(..(keep - origin) as usize);
            origin = keep;
            from = to;
        }
    }
    let res = Arc::new(out);
    let mut store = cache().lock().unwrap();
    store.spans.push_front((key, res.clone()));
    store.spans.truncate(8);
    Ok((res, false))
}
pub fn shrink(im: &RgbaImage, limit: u32) -> RgbaImage {
    let k = (limit as f64 / im.width().max(im.height()) as f64).min(1.);
    imageops::resize(
        im,
        (im.width() as f64 * k).round().max(1.) as u32,
        (im.height() as f64 * k).round().max(1.) as u32,
        imageops::FilterType::Triangle,
    )
}
fn tile(p: &Project, t: i64, draw: &mut Renderer) -> Result<Arc<RgbaImage>> {
    let view = p.frame_view(t);
    let key = PictureKey::of(&view, t)?;
    if let Some((_, img)) = cache().lock().unwrap().thumbs.iter().find(|a| a.0 == key) {
        return Ok(img.clone());
    }
    let im = Arc::new(shrink(&draw.frame(&view, t, false)?, 448));
    let mut store = cache().lock().unwrap();
    store.thumbs.push_front((key, im.clone()));
    store.thumbs.truncate(64);
    Ok(im)
}
pub(crate) fn label(im: &mut RgbaImage, n: usize, x: u32, y: u32) {
    const DIGITS: [[u8; 5]; 10] = [
        [7, 5, 5, 5, 7],
        [2, 6, 2, 2, 7],
        [7, 1, 7, 4, 7],
        [7, 1, 7, 1, 7],
        [5, 5, 7, 1, 1],
        [7, 4, 7, 1, 7],
        [7, 4, 7, 5, 7],
        [7, 1, 2, 2, 2],
        [7, 5, 7, 5, 7],
        [7, 5, 7, 1, 7],
    ];
    for (i, b) in n.to_string().bytes().enumerate() {
        for j in 0..15u32 {
            for k in 0..9u32 {
                if DIGITS[(b - b'0') as usize][(j / 3) as usize] & (4 >> (k / 3)) > 0 {
                    im.put_pixel(
                        x + i as u32 * 12 + k,
                        y + j,
                        image::Rgba([162, 247, 216, 255]),
                    );
                }
            }
        }
    }
}
/// Labels sit outside the image. A reported rectangle always refers to
/// one full tile without padding, never to sheet pixels.
pub fn board(p: &Project, list: &[Shot]) -> Result<RgbaImage> {
    ensure!(
        !list.is_empty() && list.len() <= 12,
        "单页可分享 1 至 12 个镜头"
    );
    let cols = if list.len() < 3 {
        list.len()
    } else if list.len() == 4 {
        2
    } else {
        3
    };
    let mut draw = Renderer::default();
    let side = if cols <= 2 { 420 } else { 352 };
    let (w, h) = if p.width >= p.height {
        (side, side * p.height / p.width)
    } else {
        (side * p.width / p.height, side)
    };
    let (w, h) = (w.max(64), h.max(32));
    let mut im = RgbaImage::from_pixel(
        (w + 6) * cols as u32,
        (h + 29) * list.len().div_ceil(cols) as u32,
        image::Rgba([17, 22, 29, 255]),
    );
    for (i, shot) in list.iter().enumerate() {
        let (x, y) = ((i % cols) as u32 * (w + 6), (i / cols) as u32 * (h + 29));
        label(&mut im, shot.n, x + 5, y + 4);
        let raw = tile(p, shot.t, &mut draw)?;
        let sub = shrink(&raw, side);
        imageops::replace(&mut im, &sub, x as i64 + 3, y as i64 + 24);
    }
    Ok(im)
}
pub fn send_image(im: &RgbaImage) -> Result<String> {
    Ok(format!(
        "data:image/jpeg;base64,{}",
        crate::mcp::base64(&crate::media::jpeg(im, 89)?)?
    ))
}
pub fn scan(p: &Project, v: &Value, mut tick: impl FnMut(f64) -> Result<()>) -> Result<Value> {
    let clock = Instant::now();
    let (start, end) = (num(v, "start", 0), num(v, "end", p.duration()));
    let (list, cached) = index(p, start, end, |s| tick(0.78 * s))?;
    let limit = num(v, "limit", 8).clamp(1, 40) as usize;
    let offset = num(v, "offset", 0).max(0) as usize;
    let mut draw = Renderer::default();
    let anchor = num(v, "t", start);
    let rectangle = serde_json::from_value::<[f64; 4]>(v["similar"].clone()).ok();
    let filters = if let Some(q) = rectangle {
        ensure!(
            valid_rect(q) && q[2] * q[3] < 0.48 && anchor >= 0 && anchor < p.duration(),
            "请框住较小的对象，再查找相似区域"
        );
        let im = tile(p, anchor, &mut draw)?;
        Some([1., 0.8, 1.25, 0.65, 1.5].map(|f| Stencil::sample(&im, q, f)))
    } else {
        None
    };
    let mut rows = vec![];
    for (i, s) in list
        .iter()
        .enumerate()
        .skip(offset)
        .take(if filters.is_some() { 120 } else { limit })
    {
        tick(
            0.78 + 0.22
                * ((i - offset) as f64
                    / if filters.is_some() {
                        120.
                    } else {
                        limit as f64
                    }),
        )?;
        let raw = tile(p, s.t, &mut draw)?;
        let mut row = json!(s);
        if let Some(stencils) = &filters {
            let mut best = (0., [0.; 4]);
            for filter in stencils {
                filter.search(&raw, None, &mut best)
            }
            for filter in stencils {
                filter.search(&raw, Some(best.1), &mut best)
            }
            row["score"] = best.0.into();
            if best.0 >= 0.38 {
                row["region"] = json!(best.1);
            }
        }
        row["src"] = send_image(&shrink(&raw, 232))?.into();
        rows.push(row)
    }
    if filters.is_some() {
        rows.sort_by(|a, b| {
            b["score"]
                .as_f64()
                .unwrap()
                .total_cmp(&a["score"].as_f64().unwrap())
        });
        rows.truncate(limit);
    }
    Ok(
        json!({"shots":rows,"total":list.len(),"cached":cached,"ms":clock.elapsed().as_millis(),"revision":p.revision}),
    )
}
