//! Point selection on the composed frame. Proposals carry two geometries:
//! pixel quads for the viewer and source coordinates for deterministic edits.
//! A tap never recognises words, writes a layer, or follows another shot.
use crate::{
    coords::{CanvasPx, Placement, SourceUv},
    media::{Media, fit},
    model::{Clip, Project, valid_rect},
    plane::{self, Quad, corners},
    reading::ink,
};
use anyhow::{Context, Result, ensure};
use image::RgbaImage;
use serde_json::{Value, json};
use std::sync::Arc;

type Rect = [f64; 4];
type Point = [f64; 2];

fn canvas(place: &Placement, q: Quad) -> [Point; 4] {
    q.map(|v| place.canvas(SourceUv(v.map(f64::from))).0)
}
fn contains([x, y, w, h]: Rect, [u, v]: Point, allowance: f64) -> bool {
    x - allowance <= u && u <= x + w + allowance && y - allowance <= v && v <= y + h + allowance
}
fn iou([x, y, w, h]: Rect, [u, v, a, b]: Rect) -> f64 {
    let shared = ((x + w).min(u + a) - x.max(u)).max(0.) * ((y + h).min(v + b) - y.max(v)).max(0.);
    shared / (w * h + a * b - shared).max(1e-10)
}
fn padded([x, y, w, h]: Rect, dx: f64, dy: f64) -> Rect {
    let (l, t) = ((x - dx).max(0.), (y - dy).max(0.));
    [l, t, (x + w + dx).min(1.) - l, (y + h + dy).min(1.) - t]
}
struct Suggestion {
    role: &'static str,
    evidence: &'static str,
    q: Quad,
    data: Value,
}
impl Suggestion {
    fn new(role: &'static str, evidence: &'static str, q: Quad) -> Self {
        Self {
            role,
            evidence,
            q,
            data: json!({}),
        }
    }
    fn finish(mut self, placement: &Placement) -> Value {
        let mut output = json!({"role":self.role,"evidence":self.evidence,"quad":self.q,
            "rect":plane::rect(self.q),"canvas":canvas(placement,self.q)});
        output
            .as_object_mut()
            .unwrap()
            .append(self.data.as_object_mut().unwrap());
        output
    }
}

fn catalog(p: &Project, c: &Clip, t: i64, uv: Point, items: &mut Vec<Suggestion>) -> bool {
    if c.catalog.is_none() {
        return true;
    }
    let Ok(index) = crate::text_index::query(p, &c.id, "", Some(t)) else {
        return false;
    };
    for (key, pending) in [("ops", false), ("pendingRows", true)] {
        for row in index[key].as_array().into_iter().flatten() {
            let q = indexed_quad(row, t);
            let Some(q) = q else { continue };
            if !contains(plane::rect(q), uv, 0.003) {
                continue;
            }
            let mut choice = Suggestion::new("text", if pending { "unread" } else { "index" }, q);
            choice.data = json!({"text":row["original"].as_str().unwrap_or_default(),
                "param":row["param"],"linked":row["targetId"],"readId":row["readId"],
                "start":row["start"],"end":row["end"],"review":pending||row["needsReview"]==true||row["overlapIds"].is_array()});
            if let Some(layer) = row["targetId"].as_str().and_then(|id| p.clip(id).ok()) {
                choice.data["objectId"] = layer.object_id().into();
                choice.data["appearanceId"] = layer.id.as_str().into();
            }
            items.push(choice);
        }
    }
    true
}

// A verified track is sparse at occlusions. Falling back to its reference
// rectangle in that gap would select lettering that is no longer visible.
fn indexed_quad(row: &Value, t: i64) -> Option<Quad> {
    let read = |q: &Value| {
        serde_json::from_value::<Quad>(q.clone())
            .ok()
            .filter(|q| plane::valid(*q))
    };
    if let Some(hits) = row["verified"].as_array().filter(|a| !a.is_empty()) {
        let i = hits
            .binary_search_by_key(&t, |h| h["f"].as_i64().unwrap_or(-1))
            .ok()?;
        return read(&hits[i]["q"]);
    }
    if let Some(path) = row["path"].as_array().filter(|a| !a.is_empty()) {
        let i = path.partition_point(|hit| hit[0].as_i64().unwrap_or(-1) < t);
        if i == 0 || i == path.len() {
            return read(&path[i.min(path.len() - 1)][1]);
        }
        let (a, b) = (&path[i - 1], &path[i]);
        let (l, r) = (a[0].as_i64()?, b[0].as_i64()?);
        let k = (t - l) as f32 / (r - l) as f32;
        let (u, v) = (read(&a[1])?, read(&b[1])?);
        let q = std::array::from_fn(|j| std::array::from_fn(|d| u[j][d] + k * (v[j][d] - u[j][d])));
        return plane::valid(q).then_some(q);
    }
    read(&row["quad"]).or_else(|| {
        serde_json::from_value::<Rect>(row["rect"].clone())
            .ok()
            .filter(|r| valid_rect(*r))
            .map(corners)
    })
}

// Grow the connected flat region under the tap. A gradient limit stops
// neighbouring islands of a similar colour from joining across a stroke.
fn island(im: &RgbaImage, uv: Point) -> Option<Rect> {
    let (w, h) = (im.width() as usize, im.height() as usize);
    let x = ((uv[0] * w as f64) as usize).min(w - 1);
    let y = ((uv[1] * h as f64) as usize).min(h - 1);
    let stride = w;
    let pixels = im.as_raw();
    let start = y * w + x;
    let mut used = vec![false; w * h];
    let mut q = vec![start];
    used[start] = true;
    let (mut l, mut r, mut t, mut b) = (x, x, y, y);
    let distance = |i: usize, j: usize| -> u8 {
        (0..3)
            .map(|k| pixels[4 * i + k].abs_diff(pixels[4 * j + k]))
            .max()
            .unwrap()
    };
    let mut head = 0;
    while head < q.len() {
        let i = q[head];
        head += 1;
        let (x, y) = (i % w, i / w);
        l = l.min(x);
        r = r.max(x);
        t = t.min(y);
        b = b.max(y);
        if (r - l + 1) * (b - t + 1) > w * h / 3 {
            return None;
        }
        if x == 0 || x + 1 == w || y == 0 || y + 1 == h {
            continue;
        }
        for j in [i - 1, i + 1, i - stride, i + stride] {
            if !used[j] && distance(j, start) <= 32 && distance(j, i) <= 21 {
                used[j] = true;
                q.push(j);
            }
        }
    }
    if r - l < 6 || b - t < 6 || q.len() < 36 || q.len() * 6 < (r - l + 1) * (b - t + 1) {
        return None;
    }
    let (w, h) = (w as f64, h as f64);
    Some(padded(
        [
            l as f64 / w,
            t as f64 / h,
            (r - l + 1) as f64 / w,
            (b - t + 1) as f64 / h,
        ],
        2. / w,
        2. / h,
    ))
}

struct Guide {
    source: Arc<RgbaImage>,
    media: Arc<RgbaImage>,
    lines: Vec<Quad>,
    shapes: Vec<(Rect, bool, [u8; 3])>,
}

fn bands(image: &RgbaImage) -> Vec<ink::Band> {
    let gray = image
        .as_raw()
        .chunks_exact(4)
        .map(|s| ((77 * s[0] as u32 + 150 * s[1] as u32 + 29 * s[2] as u32) >> 8) as u8)
        .collect::<Vec<_>>();
    ink::detect(&gray, image.width() as usize, image.height() as usize)
}

impl Guide {
    fn new((media, source): (Arc<RgbaImage>, Arc<RgbaImage>)) -> Self {
        let (w, h) = media.dimensions();
        let (lines, shapes) = rayon::join(
            || {
                bands(&media)
                    .into_iter()
                    .map(|b| b.corners(w as f32, h as f32, (b.h * 0.14).clamp(1.8, 12.)))
                    .collect()
            },
            || crate::blueprint::layout_shapes(&media),
        );
        Self {
            source,
            media,
            lines,
            shapes,
        }
    }

    // Small lettering can fall below the baseline detector's resolution in
    // the overview. Read just the neighbourhood in the original decode.
    fn fine_line(&self, uv: Point) -> Option<Quad> {
        let (w, h) = self.source.dimensions();
        if Arc::ptr_eq(&self.media, &self.source) {
            return None;
        }
        let (x, y) = ((uv[0] * w as f64) as u32, (uv[1] * h as f64) as u32);
        let (l, t) = (x.saturating_sub(256), y.saturating_sub(80));
        let (cw, ch) = ((x + 256).min(w) - l, (y + 80).min(h) - t);
        let tile = image::imageops::crop_imm(&*self.source, l, t, cw, ch).to_image();
        let scale = self.media.height() as f32 / h as f32;
        bands(&tile).into_iter().find_map(|b| {
            if b.h * scale >= 12. {
                return None;
            }
            let q = b.corners(cw as f32, ch as f32, (b.h * 0.14).max(2.5));
            // A line cut by the tile is not an independent word.
            if q.iter().flatten().any(|&p| p <= 0. || p >= 1.) {
                return None;
            }
            let q = q.map(|[u, v]| {
                [
                    (l as f32 + u * cw as f32) / w as f32,
                    (t as f32 + v * ch as f32) / h as f32,
                ]
            });
            contains(plane::rect(q), uv, 0.).then_some(q)
        })
    }

    fn choices(&self, uv: Point, items: &mut Vec<Suggestion>) {
        let (w, h) = (self.media.width() as f64, self.media.height() as f64);
        let mut add = |item: Suggestion, framed: bool| {
            let r = plane::rect(item.q);
            // A brightly coloured letter can also look like a flat
            // logo. Suppress interior fragments and huge regions of
            // background when an actual baseline crosses the pointer.
            if item.role != "text"
                && items.iter().any(|other| {
                    if other.role != "text" {
                        return false;
                    }
                    let line = plane::rect(other.q);
                    let ratio = (r[2] * r[3]) / (line[2] * line[3]);
                    ratio < 0.22
                        || item.evidence == "color" && ratio > 3.0
                        || item.role == "inset"
                            && r[3] > 2. * line[3]
                            && !contains(r, [line[0] + line[2] * 0.5, line[1] + line[3] * 0.5], 0.)
                })
            {
                return;
            }
            if plane::valid(item.q)
                && contains(r, uv, 2. / w.min(h))
                && items.len() < 7
                && !items.iter().any(|s| {
                    let overlap = iou(plane::rect(s.q), r);
                    if s.role == item.role {
                        overlap > 0.61
                            && !(s.data["grouping"] == "line" && item.data["grouping"] == "word")
                    } else {
                        s.role != "text" && item.role != "text" && overlap > 0.8
                    }
                })
            {
                // Strokes enclosed by a compact, continuous four-sided rim
                // often belong to the artwork. Keep indexed words ahead of
                // any inference and leave the inner strokes selectable.
                if framed
                    && r[2] * r[3] <= 0.07
                    && (0.58..=1.72).contains(&(r[2] * w / (r[3] * h)))
                    && items.first().is_some_and(|line| {
                        line.evidence == "strokes"
                            && line
                                .q
                                .iter()
                                .all(|p| contains(r, p.map(f64::from), 2. / w.min(h)))
                    })
                {
                    items.insert(0, item)
                } else {
                    items.push(item)
                }
            }
        };
        let found = ink::oblique::find(&self.media, uv).or_else(|| {
            if Arc::ptr_eq(&self.source, &self.media) {
                return None;
            }
            ink::oblique::find(&self.source, uv)
        });
        let tilted = found.map(|v| v.0);
        if let Some((q, word)) = found {
            let word =
                word.or_else(|| crate::typography::word_at(&self.source, q, uv).map(|v| v.0));
            let mut item = Suggestion::new("text", "strokes", q);
            item.data = json!({"projected":true});
            if word.is_some() {
                item.data["grouping"] = "line".into();
            }
            add(item, false);
            if let Some(q) = word {
                let mut part = Suggestion::new("text", "strokes", q);
                part.data = json!({"projected":true,"grouping":"word"});
                add(part, false)
            }
        }
        let fine = if tilted.is_none() {
            self.fine_line(uv)
        } else {
            None
        };
        for line in fine.into_iter().chain(self.lines.iter().copied()) {
            if tilted.is_some_and(|q| {
                let r = plane::rect(line);
                contains(plane::rect(q), [r[0] + 0.5 * r[2], r[1] + 0.5 * r[3]], 0.)
            }) {
                continue;
            }
            if !contains(plane::rect(line), uv, 2. / w.min(h)) {
                continue;
            }
            let mut item = Suggestion::new("text", "strokes", line);
            if plane::valid(line)
                && let Some((q, panel)) = crate::typography::word_at(&self.source, line, uv)
            {
                let mut word = Suggestion::new("text", "strokes", q);
                item.data = json!({"grouping":"line","projected":panel});
                word.data = json!({"grouping":"word","projected":panel});
                add(item, false);
                add(word, false)
            } else {
                add(item, false)
            }
        }
        let mut shapes = self
            .shapes
            .iter()
            .filter(|(r, ..)| contains(*r, uv, 0.003))
            .collect::<Vec<_>>();
        // The separate coloured strokes of a compact logo can all surround
        // the pointer. Offer its complete outline before the smaller pieces.
        // Large video insets stay available behind these compact marks.
        shapes.sort_by(|a, b| {
            a.1.cmp(&b.1).then_with(|| {
                let order = (a.0[2] * a.0[3]).total_cmp(&(b.0[2] * b.0[3]));
                if a.1 { order } else { order.reverse() }
            })
        });
        for &(r, frame, ink) in shapes {
            let rim = if frame {
                None
            } else {
                crate::blueprint::framed(&self.media, r)
            };
            let r = rim.unwrap_or(r);
            let mut shape =
                Suggestion::new(if frame { "inset" } else { "mark" }, "layout", corners(r));
            shape.data = json!({"ink":ink});
            add(shape, rim.is_some());
        }
        if let Some(r) = island(&self.media, uv) {
            add(Suggestion::new("mark", "color", corners(r)), false)
        }
        // An explicit editable fallback for photographic regions with no
        // separable stroke or solid-colour boundary.
        let rad = w.min(h) * 0.10;
        items.push(Suggestion::new(
            "region",
            "point",
            corners(padded([uv[0], uv[1], 0., 0.], rad * 1.35 / w, rad / h)),
        ));
    }
}

pub(crate) fn visible(p: &Project, t: i64, xy: Point) -> Vec<&Clip> {
    let mut layers: Vec<_> = p
        .clips
        .iter()
        .filter(|c| {
            !c.hidden
                && c.kind != "audio"
                && c.applies(t)
                && c.val("opacity", t) * c.fade(t) > 0.
                && (c.parent.is_empty()
                    || p.clip(&c.parent).is_ok_and(|v| {
                        !v.hidden && v.active(t) && v.fade(t) * v.val("opacity", t) > 0.
                    }))
                && crate::compound::member_hit(p, c, t, xy)
        })
        .collect();
    layers.sort_by_key(|c| {
        (
            p.clip(&c.parent).map_or(c.track, |v| v.track),
            !c.parent.is_empty(),
            c.track,
        )
    });
    layers.reverse();
    layers
}

// The online assistant receives only boxes on the authorised composited
// crop. Never inspect a raw source, other frames or a saved transcript here.
pub(crate) fn shared(tile: RgbaImage, uv: Point) -> Vec<Value> {
    if tile.width() < 16 || tile.height() < 16 {
        return vec![];
    }
    let mut items = vec![];
    let tile = Arc::new(tile);
    Guide::new((tile.clone(), tile)).choices(uv, &mut items);
    let unit = |x: f64| (1000. * x).round().clamp(0., 1000.) as i32;
    items.into_iter().map(|item|{
        let [x,y,w,h]=plane::rect(item.q);
        json!({"role":item.role,"basis":item.evidence,"box":[unit(x),unit(y),unit(x+w),unit(y+h)],
            "corners":item.q.map(|xy|xy.map(|v|unit(v as f64)))})
    }).collect()
}
#[derive(Default)]
pub struct Picker {
    guide: Option<(String, Guide)>,
}
fn guide_key(p: &Project, c: &Clip, t: i64, a: &crate::model::Asset) -> String {
    format!(
        "{}|{}|{t}|{:?}|{:?}",
        p.revision,
        c.id,
        a.path,
        a.path.metadata().and_then(|m| m.modified()).ok()
    )
}

impl Picker {
    /// Read only the exact original on which the local selection was made.
    pub fn cached_source(&self, p: &Project, id: &str, t: i64) -> Option<Arc<RgbaImage>> {
        let (key, guide) = self.guide.as_ref()?;
        let c = p.clip(id).ok()?;
        let a = p.asset(&c.asset).ok()?;
        (guide.source.dimensions() == fit(p, a) && *key == guide_key(p, c, t, a))
            .then(|| guide.source.clone())
    }
    /// If `source` is omitted, use the topmost picture under the tap.
    /// Existing overlays stay selectable separately from raw-source guesses.
    pub fn pick(&mut self, p: &Project, t: i64, xy: Point, source: Option<&str>) -> Result<Value> {
        ensure!(
            (0..p.duration()).contains(&t)
                && (0.0..p.width as f64).contains(&xy[0])
                && (0.0..p.height as f64).contains(&xy[1]),
            "请在画面内点选"
        );
        let layers = visible(p, t, xy);
        let selected = layers.iter().copied().find(|c| {
            matches!(c.kind.as_str(), "image" | "video") && source.is_none_or(|id| id == c.id)
        });
        ensure!(
            source.is_none() || selected.is_some(),
            "所选原片不在点击位置"
        );
        let stack=layers.into_iter().map(|c|{
            let mut data=json!({"id":c.id,"kind":c.kind,"track":c.track,"param":c.param,"text":c.text.chars().take(180).collect::<String>(),
                "objectId":c.object_id(),"appearanceId":c.id});
            if c.nested()&&let Ok(v)=p.inspect_reel(&c.id,t,Some(xy)){data["member"]=v["hit"].clone()}
            data
        }).collect::<Vec<_>>();
        let mut out = json!({"base":p.revision,"frame":t,"point":xy,"layers":stack,"source":null,"candidates":[]});
        let Some(c) = selected else { return Ok(out) };
        let placement = Placement::displayed(p, c, t)?;
        let uv = placement.source(CanvasPx(xy)).0;
        let a = p.asset(&c.asset)?;
        let mut items = vec![];
        let current = catalog(p, c, t, uv, &mut items);
        out["source"] = json!({"id":c.id,"uv":uv,"start":c.start,"end":c.end(),"catalogCurrent":current,
            "canvas":canvas(&placement,corners([0.,0.,1.,1.]))});
        let key = guide_key(p, c, t, a);
        if self.guide.as_ref().is_none_or(|g| g.0 != key) {
            let im = Media::default()
                .overview(p, c, t, 1152)
                .context("无法读取该帧原片")?;
            self.guide = Some((key, Guide::new(im)));
        }
        self.guide.as_ref().unwrap().1.choices(uv, &mut items);
        out["candidates"] = Value::Array(
            items
                .into_iter()
                .map(|item| item.finish(&placement))
                .collect(),
        );
        Ok(out)
    }
}
pub fn pick(p: &Project, t: i64, point: Point, source: Option<&str>) -> Result<Value> {
    Picker::default().pick(p, t, point, source)
}

pub fn text_span(
    p: &Project,
    id: &str,
    t: i64,
    rect: Rect,
    check: impl FnMut() -> Result<()>,
) -> Result<Value> {
    picked_span(p, id, t, rect, None, false, check)
}

/// Bounded first look for a canvas gesture. If an edge is open, finish with
/// text_span before applying the range. A prior layer or index is definitive.
pub fn text_hint(
    p: &Project,
    id: &str,
    t: i64,
    rect: Rect,
    check: impl FnMut() -> Result<()>,
) -> Result<Value> {
    picked_span(p, id, t, rect, None, true, check)
}

pub(crate) fn tilted_at(im: &RgbaImage, rect: Rect) -> Option<Quad> {
    let [x, y, w, h] = rect;
    let (line, word) = ink::oblique::find(im, [x + w * 0.5, y + h * 0.5])?;
    let score = |q| iou(plane::rect(q), rect);
    let q = word.filter(|&q| score(q) > score(line)).unwrap_or(line);
    (score(q) > 0.68).then_some(q)
}

/// The canvas already has the corners from this gesture. Reuse them on both
/// the bounded and full search without seeking through the source again.
pub fn picked_span(
    p: &Project,
    id: &str,
    t: i64,
    rect: Rect,
    picked: Option<Quad>,
    preview: bool,
    mut check: impl FnMut() -> Result<()>,
) -> Result<Value> {
    let c = p.clip(id)?;
    ensure!(
        c.active(t) && matches!(c.kind.as_str(), "video" | "image") && valid_rect(rect),
        "请在当前原片中选择一行字"
    );
    check()?;
    // A confirmed layer is more authoritative than a new scan. Return its
    // own interval, not the full lifetime of an overlapping raw title.
    let mut existing = p.clips.iter().filter(|layer| {
        layer.parent == id
            && layer.kind == "patch"
            && layer.object_kind() == "text"
            && layer.applies(t)
            && iou(layer.region(t), rect) >= 0.55
    });
    let hit = existing.next();
    let ambiguous = existing.next().is_some();
    if let Some(layer) = hit
        && !ambiguous
    {
        let blocked =
            layer.hidden || p.protected(layer) || layer.slot.as_ref().is_some_and(|s| s.suppressed);
        return Ok(json!({"base":p.revision,"id":id,"frame":t,"rect":rect,
            "start":layer.start,"end":layer.end(),"needsReview":blocked,"reason":"layer",
            "original":layer.original,"currentText":layer.text,"linked":layer.id,
            "objectId":layer.object_id(),"appearanceId":layer.id}));
    }
    let mut choices = Vec::new();
    let center = [rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5];
    let current = catalog(p, c, t, center, &mut choices);
    choices.retain(|s| iou(plane::rect(s.q), rect) >= 0.55);
    if hit.is_none() && choices.len() == 1 {
        let s = &choices[0];
        let v = &s.data;
        let original = v["text"].as_str().unwrap_or_default();
        return Ok(
            json!({"base":p.revision,"id":id,"frame":t,"rect":rect,"quad":s.q,
            "start":v["start"],"end":v["end"],"reason":s.evidence,
            "original":original,"readId":v["readId"],"param":v["param"],"linked":v["linked"],
            "needsReview":v["review"]==true || original.trim().is_empty()}),
        );
    }
    let win = crate::locate::Window::scan_near(p, c, t, preview, &mut check)?;
    let ([start, end], open) = if preview {
        win.estimate(rect)
    } else {
        (win.resolve(p, c, Some(rect), &mut check)?, false)
    };
    let search_print = !ambiguous && choices.is_empty() && c.kind == "video";
    let tilted = if search_print
        && (picked.is_some() || (end - start <= 2 && (start > win.span[0] || end < win.span[1])))
    {
        if let Some(q) = picked {
            (plane::valid(q) && iou(plane::rect(q), rect) > 0.68).then_some(q)
        } else {
            let (small, source) = Media::default().overview(p, c, t, 1152)?;
            tilted_at(&small, rect).or_else(|| {
                if Arc::ptr_eq(&small, &source) {
                    return None;
                }
                tilted_at(&source, rect)
            })
        }
    } else {
        None
    };
    let angled = match tilted {
        Some(q) if ink::oblique::angled(q, fit(p, p.asset(&c.asset)?)) => Some(q),
        _ => None,
    };
    let mut trace = if let Some(q) = angled {
        win.faded_line(q, &mut check)?.map(|path| (path, Some(q)))
    } else {
        None
    };
    if trace.is_none()
        && !ambiguous
        && choices.len() <= 1
        && (start > win.span[0] || end < win.span[1])
        && let Some(path) = win.moving_line(rect, &mut check)?
        && path.range[1] - path.range[0] > end - start
    {
        trace = Some((path, None));
    }
    // A short translation-only match can cover the centre of a
    // receding sign while missing both ends. Compare the actual picked
    // strokes before returning the axis-aligned path.
    let compare = !preview && trace.as_ref().is_none_or(|(_, quad)| quad.is_none());
    let candidate = if trace.is_none() && end - start <= 2 {
        tilted
    } else if compare {
        angled
    } else {
        None
    };
    if let Some(q) = candidate
        && let Some(path) =
            win.oblique_line(q, (!preview && angled.is_some()).then_some(p), &mut check)?
    {
        let [lo, hi] = trace.as_ref().map_or([start, end], |(old, _)| old.range);
        if hi - lo <= 2 || path.range[0] <= lo && path.range[1] >= hi {
            trace = Some((path, Some(q)));
        }
    }
    if let Some((motion, quad)) = trace {
        let mut result = json!({"base":p.revision,"id":id,"frame":t,"rect":rect,
            "start":motion.range[0],"end":motion.range[1],"needsReview":true,"reason":"motion",
            "moving":motion.path.len()>1,"path":motion.path,"motionScore":motion.score,"openEdge":motion.open});
        if let Some(q) = quad {
            result["quad"] = json!(q);
            result["projected"] = true.into();
        }
        return Ok(result);
    }
    let reason = if ambiguous || choices.len() > 1 {
        "ambiguous"
    } else if !current {
        "staleIndex"
    } else {
        "pixels"
    };
    let mut hint = json!({"base":p.revision,"id":id,"frame":t,"rect":rect,
        "start":start,"end":end,"needsReview":true,"reason":reason});
    if preview {
        hint["openEdge"] = open.into();
    }
    Ok(hint)
}

/// Native canvas pixels around the current observation, shared by both
/// sides of a comparison, including a moving or transformed source.
pub fn detail(p: &Project, id: &str, t: i64) -> Result<[u32; 4]> {
    let layer = p.clip(id)?;
    detail_region(p, &layer.parent, t, layer.region(t))
}

/// A proposed source box has no layer yet. Use precisely the same framing
/// as the committed observation, including a transformed or nested camera.
pub fn detail_region(p: &Project, source: &str, t: i64, rect: Rect) -> Result<[u32; 4]> {
    let placement = Placement::displayed(p, p.clip(source)?, t)?;
    let q = canvas(&placement, corners(rect));
    let extent = |i: usize, bound: u32, scale: f64| {
        let lo = q.iter().map(|a| a[i]).fold(f64::INFINITY, f64::min);
        let hi = q.iter().map(|a| a[i]).fold(f64::NEG_INFINITY, f64::max);
        let size = ((hi - lo) * scale).round().clamp(1., bound as f64) as u32;
        let start = ((lo + hi - size as f64) * 0.5).round() as u32;
        (start.min(bound - size), size)
    };
    let (x, w) = extent(0, p.width, 1.55);
    let (y, h) = extent(1, p.height, 2.4);
    Ok([x, y, w, h])
}
