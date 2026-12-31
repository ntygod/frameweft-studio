//! Cached glyph coverage, composited in premultiplied alpha. One bitmap
//! and its cluster geometry stay together through fitting and local repair.
use super::*;
use crate::model::rgb;
use image::{GrayImage, Luma, Rgba, RgbaImage, imageops};
use std::{collections::VecDeque, sync::Mutex};

pub struct Page {
    pub bitmap: RgbaImage,
    pub ink: [f32; 4],
    pub advance: f64,
    pub fitted: f64,
    pub clusters: Vec<Cluster>,
    pub(super) faces: Vec<write::FaceRun>,
    pub notes: Vec<String>,
    pub rows: usize,
    pub bands: Vec<[f32; 2]>,
    fit: (f32, f32, f32),
    // Bounds before resampling, so a plane can use the exact glyph grid.
    raster: ([i32; 2], [u32; 2]),
    // Changed text ranges and their origins on the 2x glyph grid. Kept
    // characters are always supplied by the original video.
    fragments: Vec<Fragment>,
    pub compression: f32,
}
struct Fragment {
    range: Range<u32>,
    origin: [i32; 2],
    stretch: f32,
    digit: Option<(i64, Option<u32>)>,
    tile: Option<Tile>,
}

/// Keep the ink before adjacent glyphs are flattened. The surface renderer
/// can then apply lens blur and exposure to each piece independently.
pub(crate) struct Tile {
    pub first: u32,
    pub limits: [f32; 2],
    pub center: [f32; 2],
    pub bitmap: RgbaImage,
    pub outline: Option<RgbaImage>,
}

// The plane is an aperture, not an infinite canvas. Fit visible ink (including
// shadows), rather than an em box or a character count. Use the reference pose
// once so an animated zoom/tilt cannot induce a second, inverse size animation.
#[derive(Clone, Copy, Default)]
pub struct Aperture {
    pub factor: f32,
    pub clipped: bool,
}
impl Page {
    pub(crate) fn tiles(&self) -> impl Iterator<Item = &Tile> {
        self.fragments.iter().filter_map(|f| f.tile.as_ref())
    }
    pub(super) fn changed_digits(&self) -> Option<impl Iterator<Item = u32> + '_> {
        (!self.fragments.is_empty() && self.fragments.iter().all(|v| v.digit.is_some()))
            .then(|| self.fragments.iter().map(|v| v.range.start))
    }

    pub(super) fn numerals(&self) -> Vec<Value> {
        self.fragments.iter().filter_map(|f| {
            let (reference, donor) = f.digit?;
            Some(json!({"start":f.range.start,"end":f.range.end,"reference":reference,"from":donor}))
        }).collect()
    }

    pub(crate) fn fonts(&self) -> Vec<Value> {
        self.faces.iter().map(write::FaceRun::describe).collect()
    }

    pub(super) fn redrawn(&self, cell: &Cluster) -> bool {
        self.fragments.iter().any(|f| f.range.contains(&cell.start))
    }

    pub fn aperture(&self, c: &Clip, dims: [f32; 2]) -> Aperture {
        let mut k = 1f32;
        let [left, top, right, bottom] = self.ink;
        let angle = if c.keys.contains_key("angle") {
            0.
        } else {
            c.angle as f32
        };
        let (s, b) = angle.to_radians().sin_cos();
        let align = match c.align.as_str() {
            "left" => -0.5f32,
            "right" => 0.5,
            _ => 0.,
        };
        let fixed = align * c.width as f32;
        let mut pos = [
            if c.keys.contains_key("x") {
                0.
            } else {
                c.x as f32
            },
            if c.keys.contains_key("y") {
                0.
            } else {
                c.y as f32
            },
        ];
        // The tracked quad can include the sky and the painted rim. Size the
        // new ink against the interior, leaving the user's transform intact.
        let mut room = dims.map(|v| v * 0.5);
        if let Some([l, t, r, b]) = c.plane.as_ref().and_then(|a| a.auto_paint_area()) {
            pos[0] -= (l + r - 1.) * room[0];
            pos[1] -= (t + b - 1.) * room[1];
            room[0] *= (r - l) * 0.94;
            room[1] *= (b - t) * 0.90;
        }
        for x in [left, right] {
            for y in [top, bottom] {
                let x = x - align * self.advance as f32;
                for (limit, start, step) in [
                    (room[0], pos[0] + b * fixed, b * x - s * y),
                    (room[1], pos[1] + s * fixed, s * x + b * y),
                ] {
                    if step.abs() > 0.01 {
                        let room = limit - 0.85 - step.signum() * start;
                        if room > 0. {
                            k = k.min(room / step.abs())
                        }
                    }
                }
            }
        }
        let forbid =
            c.typeset.as_ref().is_some_and(|s| s.adapt == Adapt::Locked) || !self.bands.is_empty();
        Aperture {
            factor: if forbid { 1. } else { k.max(0.02) },
            clipped: k < 0.995 && forbid,
        }
    }
}
fn visible(bitmap: &RgbaImage) -> [f32; 4] {
    let (w, h) = bitmap.dimensions();
    let mut bounds = [w, h, 0, 0];
    for (x, y, p) in bitmap.enumerate_pixels() {
        if p[3] < 7 {
            continue;
        }
        bounds[0] = bounds[0].min(x);
        bounds[1] = bounds[1].min(y);
        bounds[2] = bounds[2].max(x + 1);
        bounds[3] = bounds[3].max(y + 1);
    }
    if bounds[2] == 0 {
        return [0.; 4];
    }
    std::array::from_fn(|i| bounds[i] as f32 - if i % 2 == 0 { w as f32 } else { h as f32 } * 0.5)
}

// Fine validation in the font fitter uses the same shaped runs and
// unhinted natural advances as the editable print. No per-trial RGBA image.
pub(crate) fn proof(c: &Clip, f: &crate::letters::Finish) -> Result<GrayImage> {
    let sample = Clip {
        font: c.font.clone(),
        text: c.text.clone(),
        bold: c.bold,
        size: c.size,
        finish: Some(f.clone()),
        ..Default::default()
    };
    let l = write::layout(&sample, &[], 0., 1.)?;
    let stamps = l.stamps()?;
    let mut r = [i32::MAX, i32::MAX, i32::MIN, i32::MIN];
    for v in &stamps {
        let g = &v.glyph;
        if g.width == 0 {
            continue;
        }
        let (x, y) = (v.x + g.x, v.y + g.y);
        r[0] = r[0].min(x);
        r[1] = r[1].min(y);
        r[2] = r[2].max(x + g.width as i32);
        r[3] = r[3].max(y + (g.coverage.len() / g.width) as i32);
    }
    ensure!(r[2] > r[0] && r[3] > r[1], "候选字形为空");
    let (w, h) = ((r[2] - r[0]) as u32, (r[3] - r[1]) as u32);
    size(w, h)?;
    let mut mask = GrayImage::new(w, h);
    for v in stamps {
        let g = &v.glyph;
        if g.width == 0 {
            continue;
        }
        let (x, y) = ((v.x + g.x - r[0]) as usize, (v.y + g.y - r[1]) as usize);
        for (j, row) in g.coverage.chunks_exact(g.width).enumerate() {
            let pos = x + (y + j) * w as usize;
            for (d, a) in mask.as_mut()[pos..pos + g.width].iter_mut().zip(row) {
                *d = (*d).max(*a)
            }
        }
    }
    Ok(crate::letters::crop_ink(&mask))
}

// Desktop requests run on short-lived workers. Never keep shaped lines
// in WebView or attach a new unbounded atlas to each RPC.
static PAGES: Mutex<VecDeque<(String, Arc<Page>)>> = Mutex::new(VecDeque::new());
fn pages<T>(f: impl FnOnce(&mut VecDeque<(String, Arc<Page>)>) -> T) -> T {
    f(&mut PAGES.lock().unwrap_or_else(|e| e.into_inner()))
}

// Automatic partial repair leaves original pixels in place. Once a user
// moves or animates the replacement, those pixels cannot follow it. The
// source's own track still applies to both, so it is not a displacement.
fn registered(c: &Clip) -> [f64; 3] {
    c.finish
        .as_ref()
        .and_then(|f| f.registration)
        .unwrap_or([0., 0., 1.])
}
fn detached(c: &Clip) -> bool {
    c.kind == "patch"
        && ([c.x, c.y, c.scale] != registered(c)
            || c.angle != 0.
            || ["x", "y", "angle", "scale"]
                .iter()
                .any(|k| c.keys.contains_key(*k)))
}

pub fn key(c: &Clip) -> String {
    format!(
        "{:?} {:?}",
        (
            &c.text, &c.font, c.size, c.width, &c.color, c.bold, c.outline, c.shadow, c.backdrop,
            &c.align, &c.finish
        ),
        (
            &c.kind,
            &c.original,
            c.captured(),
            detached(c),
            c.plane.is_some(),
            (flow::translated_label(c), flow::translated_paint(c)),
            digits::sheet(c).map(digits::Sheet::key),
            &c.typeset,
            c.slot
                .as_ref()
                .map(|s| (s.wrap, s.dock.is_some(), s.suppressed))
        )
    )
}
// Limit subtitles by their actual ink, backdrop and outline. A single
// aperture applies for the life of the caption. Don't fight explicit motion,
// custom point sizes or manual positions near the edges.
pub(crate) fn room(c: &Clip, (w, h): (u32, u32)) -> Option<[u32; 2]> {
    let s = c.typeset.as_ref()?;
    if c.kind != "caption"
        || !matches!(s.adapt, Adapt::Auto | Adapt::Balance)
        || c.scale != 1.
        || c.angle != 0.
        || c.align != "center"
        || !c.keys.is_empty()
        || s.runs.iter().any(|r| r.style.size.is_some())
        || c.text.trim().is_empty()
    {
        return None;
    }
    let span = |u: f64, n: u32| (2. * (u.min(n as f64 - u) - 0.035 * n as f64)).floor() as u32;
    let (x, y) = (span(c.x, w), span(c.y, h));
    (x as f64 >= c.width * 0.38 && y as f64 >= c.size * 0.9).then_some([x, y])
}

pub fn compose(c: &Clip) -> Result<Arc<Page>> {
    canvas(c, None)
}
pub(crate) fn canvas_key(c: &Clip, area: Option<[u32; 2]>) -> String {
    let mut key = key(c);
    if let Some([w, h]) = area {
        key.push_str(&format!(" safe{w}/{h}"))
    }
    key
}
pub(crate) fn canvas(c: &Clip, area: Option<[u32; 2]>) -> Result<Arc<Page>> {
    let key = canvas_key(c, area);
    if let Some(page) = pages(|q| {
        let i = q.iter().position(|p| p.0 == key)?;
        let hit = q.remove(i)?;
        let page = hit.1.clone();
        q.push_front(hit);
        Some(page)
    }) {
        return Ok(page);
    }
    let mut warnings = vec![];
    let mut s = if let Some(p) = fragment(c, &mut warnings)? {
        p
    } else {
        ensure!(
            !c.typeset
                .as_ref()
                .is_some_and(|s| s.restore == Restoration::Glyph)
                || crate::template::original_word(c),
            "无法独立替换这些字位，请检查原字和样式，或选择按词、整行重排"
        );
        bake(c)?
    };
    if let Some([w, h]) = area {
        let original_size = c.size;
        let mut z = 1.;
        for _ in 0..2 {
            let [left, top, right, bottom] = s.ink;
            let x = 2. * right.max(-left) as f64;
            let y = 2. * bottom.max(-top) as f64;
            if x <= w as f64 && y <= h as f64 {
                break;
            }
            let next =
                (z * ((w as f64 - 2.) / x.max(1.)).min((h as f64 - 2.) / y.max(1.))).max(0.70_f64);
            if next >= z - 0.001 || original_size * next < 1. {
                break;
            }
            z = next;
            let mut reduced = c.clone();
            resize(&mut reduced, z);
            s = bake(&reduced)?;
        }
        if z < 0.94 {
            warnings.push(format!(
                "为保留字幕安全区缩至 {:.0}%，可锁定字号",
                s.fitted / original_size * 100.
            ))
        }
    }
    s.notes.extend(warnings);
    let s = Arc::new(s);
    pages(|q| {
        q.push_front((key, s.clone()));
        let mut total = 0;
        q.truncate(
            q.iter()
                .take(52)
                .take_while(|(_, v)| {
                    total += v.bitmap.as_raw().len() + v.clusters.len() * 48;
                    total += v.tiles().map(|t| {
                        t.bitmap.as_raw().len() + t.outline.as_ref().map_or(0, |v| v.as_raw().len())
                    }).sum::<usize>();
                    total <= 20 << 20
                })
                .count(),
        )
    });
    Ok(s)
}
pub fn shift(c: &Clip, width: f64) -> f64 {
    match c.align.as_str() {
        "left" => (width - c.width) * 0.5,
        "right" => (c.width - width) * 0.5,
        _ => 0.,
    }
}

pub struct Bands(Vec<[f32; 2]>);
impl Bands {
    pub fn cover(&self, along: f32, scale: f32) -> f32 {
        let i = self.0.partition_point(|b| b[1] * scale + 0.5 <= along);
        self.0.get(i).map_or(0., |[a, b]| {
            ((along - *a * scale).min(*b * scale - along) + 0.5).clamp(0., 1.)
        })
    }
    /// Nearest band limit in layout units, with its outward direction.
    pub(crate) fn nearest_edge(&self, along: f32) -> Option<(f32, f32)> {
        let i = self.0.partition_point(|b| b[1] + 0.5 <= along);
        let &[a, b] = self.0.get(i)?;
        (along >= a - 0.5).then_some(if along - a < b - along {
            (a, -1.)
        } else {
            (b, 1.)
        })
    }
    pub(crate) fn intervals(&mut self) -> &mut [[f32; 2]] {
        &mut self.0
    }
}
pub fn band(c: &Clip) -> Option<Bands> {
    if c.kind != "patch" || c.original.is_empty() || c.typeset.is_none() {
        return None;
    }
    let page = compose(c).ok()?;
    if page.bands.is_empty() {
        return None;
    }
    let dx = shift(c, page.advance) as f32;
    let [offset, _, scale] = registered(c);
    Some(Bands(
        page.bands
            .iter()
            .map(|a| a.map(|u| (u + dx) * scale as f32 + offset as f32))
            .collect(),
    ))
}
fn premul(c: [u8; 3], a: u8) -> Rgba<u8> {
    let [r, g, b] = c.map(|v| ((v as u32 * a as u32 + 127) / 255) as u8);
    Rgba([r, g, b, a])
}
fn straight(im: &mut RgbaImage) {
    for p in im.pixels_mut() {
        if p[3] > 0 && p[3] < 255 {
            for k in 0..3 {
                p[k] = (p[k] as f32 * 255. / p[3] as f32).round() as u8
            }
        }
    }
}
fn size(w: u32, h: u32) -> Result<()> {
    ensure!(
        w <= 32768 && h <= 16384 && w as u64 * h as u64 <= 16_777_216,
        "字面尺寸过大，请缩小字号或拆分图层"
    );
    Ok(())
}
pub(crate) fn bake(c: &Clip) -> Result<Page> {
    bake_at(c, None)
}

/// Use the shaped outline directly at twice the native resolution. The plane
/// then performs a single projection instead of filtering the same stem twice.
/// Layer metrics and hit testing remain on the normal display grid.
pub(crate) fn plane_ink(c: &Clip, page: &Page, measured: bool) -> Option<RgbaImage> {
    let ([left, top], [w, h]) = page.raster;
    if page.rows != 1
        || page.compression < 0.8
        || (!measured && c.outline > 0)
        || c.shadow
        || c.backdrop
        || c.finish
            .as_ref()
            .is_none_or(|f| !f.ink_box || !measured && f.softness > 0.3)
        || c.typeset.as_ref().is_some_and(|s| !s.runs.is_empty())
        || w * h > 512 * 1024
    {
        return None;
    }
    let mut image = RgbaImage::new(2 * w, 2 * h);
    if page.bands.is_empty() {
        stamp_line(c, page, &mut image, [-2 * left, -2 * top], 1.)?;
    } else {
        let mut part = c.clone();
        for span in &page.fragments {
            part.text = slice(&c.text, span.range.clone()).to_owned();
            stamp_line(&part, page, &mut image, span.origin, span.stretch)?;
        }
    }
    Some(image)
}

fn stamp_line(
    c: &Clip,
    page: &Page,
    image: &mut RgbaImage,
    origin: [i32; 2],
    stretch: f32,
) -> Option<()> {
    let layout = write::layout(c, &[], page.fit.1, page.fit.0).ok()?;
    let stamps = layout.stamps_at(2.).ok()?;
    let [r, g, b] = rgb(&c.color);
    let stride = image.width() as usize;
    for st in &stamps {
        let mask = &st.glyph;
        if mask.width == 0 {
            continue;
        }
        let x = ((st.x + mask.x) as f32 * stretch).round() as i32 + origin[0];
        let y = st.y + mask.y + origin[1];
        let width = (mask.width as f32 * stretch).round().max(1.) as usize;
        let start = (-x).max(0) as usize;
        let end = width.min((stride as i32 - x).max(0) as usize);
        if start >= end {
            continue;
        }
        // A local fit can narrow one word while leaving the baseline and
        // the other runs untouched. Filter its coverage, never the backdrop.
        let scaled;
        let coverage = if width == mask.width {
            mask.coverage.as_slice()
        } else {
            let h = (mask.coverage.len() / mask.width) as u32;
            let src = image::ImageBuffer::<Luma<u8>, _>::from_raw(
                mask.width as u32,
                h,
                mask.coverage.as_slice(),
            )?;
            scaled = imageops::resize(&src, width as u32, h, imageops::FilterType::CatmullRom);
            scaled.as_raw()
        };
        for (j, row) in coverage.chunks_exact(width).enumerate() {
            let yy = (y + j as i32) as usize;
            if yy >= image.height() as usize {
                continue;
            }
            let from = (yy * stride + (x + start as i32) as usize) * 4;
            let pixels = &mut image.as_mut()[from..from + (end - start) * 4];
            for (dst, &a) in pixels.chunks_exact_mut(4).zip(&row[start..end]) {
                if a > dst[3] {
                    dst.copy_from_slice(&[r, g, b, a]);
                }
            }
        }
    }
    Some(())
}
struct Prepared {
    fitted: f64,
    layout: write::Layout,
    stamps: Vec<write::Stamp>,
    origin: [i32; 2],
    pad: u32,
    radius: f32,
    input: [u32; 2],
    output: [u32; 2],
}

fn stamp_origin(v: &write::Stamp, style: &Style, scale: f32) -> (i32, i32) {
    (
        v.x + v.glyph.x,
        v.y + v.glyph.y - (style.rise.unwrap_or(0.) * scale).round() as i32,
    )
}
fn prepare(c: &Clip, match_line: Option<(f32, f32, f32)>) -> Result<Prepared> {
    let mut l = if let Some((scale, track, _)) = match_line {
        write::layout(c, &[], track, scale)?
    } else {
        flow::choose(c)?.0
    };
    let stamps = l.stamps()?;
    let def = crate::letters::Finish::default();
    let f = c.finish.as_ref().unwrap_or(&def);
    let style = Style::default();
    let spec = Typeset::default();
    let runs = &c.typeset.as_deref().unwrap_or(&spec).runs;
    let attr = |i| lookup(runs, i).unwrap_or(&style);
    let mut bound = [i32::MAX, i32::MAX, i32::MIN, i32::MIN];
    let mut radius = 0f32;
    for st in &stamps {
        if st.missing && l.warnings.len() < 6 {
            let s = slice(&c.text, st.start..st.start + 1);
            let msg = format!("缺少字形「{}」，请为选字换字体", s);
            if !l.warnings.contains(&msg) {
                l.warnings.push(msg)
            }
        }
        let g = &st.glyph;
        if g.width == 0 {
            continue;
        }
        let (x, y) = stamp_origin(st, attr(st.start), l.scale);
        bound[0] = bound[0].min(x);
        bound[1] = bound[1].min(y);
        bound[2] = bound[2].max(x + g.width as i32);
        bound[3] = bound[3].max(y + (g.coverage.len() / g.width) as i32);
        radius = radius.max(attr(st.start).outline.unwrap_or(c.outline as f32));
    }
    let snug = c.finish.is_some() && bound[0] < bound[2] && l.rows == 1;
    if !snug {
        bound[0] = bound[0].min(0);
        bound[1] = bound[1].min(0);
        bound[2] = bound[2].max((l.width / l.stretch).ceil() as i32);
        bound[3] = bound[3].max(l.height.ceil() as i32);
    }
    let [x0, y0, x1, y1] = bound;
    let (w, h) = ((x1 - x0).max(1) as u32, (y1 - y0).max(1) as u32);
    let mut sy = if snug
        && f.height_ratio > 0.
        && runs
            .iter()
            .all(|v| v.style.size.is_none() && v.style.rise.is_none())
    {
        (f.height_ratio * c.size as f32 * l.scale / h as f32).clamp(0.72, 1.34)
    } else {
        1.
    };
    let locked = c.typeset.as_ref().is_some_and(|v| v.adapt == Adapt::Locked);
    let mut fitted = c.size * l.scale as f64;
    if let Some((_, _, k)) = match_line {
        sy = k
    } else if !locked && snug {
        let limit = c.width as f32 / (w as f32 * l.stretch);
        if f.ink_box && limit < sy {
            fitted *= (limit / sy) as f64;
        }
        sy = sy.min(limit)
    }
    let pad = (4.
        + radius
        + 2.5 * f.softness
        + if c.shadow {
            f.shadow_x.abs().max(f.shadow_y.abs()) + 2.5 * f.shadow_blur
        } else {
            0.
        })
    .max(if c.backdrop { c.size as f32 * 0.24 } else { 0. })
    .ceil() as u32;
    let (nx, ny) = (w + 2 * pad, h + 2 * pad);
    size(nx, ny)?;
    let cols = (nx as f32 * l.stretch * sy).round().max(1.) as u32;
    let rows = (ny as f32 * sy).round().max(1.) as u32;
    size(cols, rows)?;
    Ok(Prepared {
        fitted,
        layout: l,
        stamps,
        origin: [x0, y0],
        pad,
        radius,
        input: [nx, ny],
        output: [cols, rows],
    })
}

// The entire padded image is an upper bound on visible ink. When it fits
// in the safe area, the exact shaping result is sufficient for QC. Keep
// the full raster path for borderline cases, animated labels and patches.
pub(crate) fn safe_layout(c: &Clip, dims: (u32, u32)) -> Option<(f64, Vec<String>)> {
    if !matches!(c.kind.as_str(), "text" | "caption")
        || !c.keys.is_empty()
        || c.cue.is_some()
        || c.slot.as_ref().is_some_and(|s| s.dock.is_some())
        || c.align != "center"
        || c.angle != 0.
        || c.camera.is_some()
    {
        return None;
    }
    let prep = prepare(c, None).ok()?;
    let [cols, rows] = prep.output;
    let (w, h) = (dims.0 as f64, dims.1 as f64);
    let margin = if c.kind == "caption" { 0.035 } else { 0. };
    let (dx, dy) = (cols as f64 * c.scale * 0.5, rows as f64 * c.scale * 0.5);
    if c.x - dx < margin * w
        || c.x + dx > (1. - margin) * w
        || c.y - dy < margin * h
        || c.y + dy > (1. - margin) * h
    {
        return None;
    }
    Some((prep.fitted, prep.layout.warnings))
}
fn bake_at(c: &Clip, match_line: Option<(f32, f32, f32)>) -> Result<Page> {
    let Prepared {
        fitted,
        layout: mut l,
        stamps,
        origin: [x0, y0],
        pad,
        radius,
        input: [nx, ny],
        output: [cols, rows],
    } = prepare(c, match_line)?;
    let w = nx - 2 * pad;
    let def = crate::letters::Finish::default();
    let f = c.finish.as_ref().unwrap_or(&def);
    let style = Style::default();
    let spec = Typeset::default();
    let runs = &c.typeset.as_deref().unwrap_or(&spec).runs;
    let attr = |i| lookup(runs, i).unwrap_or(&style);
    let mut fill = RgbaImage::new(nx, ny);
    let mut edge = (radius > 0.).then(|| RgbaImage::new(nx, ny));
    for st in &stamps {
        let g = &st.glyph;
        if g.width == 0 {
            continue;
        }
        let v = attr(st.start);
        let color = rgb(v.color.as_ref().unwrap_or(&c.color));
        let stroke = rgb(v.stroke.as_ref().unwrap_or(&f.stroke_color));
        let op = v.opacity.unwrap_or(1.);
        let r = v.outline.unwrap_or(c.outline as f32);
        let (x, y) = stamp_origin(st, attr(st.start), l.scale);
        let ox = (x - x0) as usize + pad as usize;
        let oy = (y - y0) as usize + pad as usize;
        for (j, row) in g.coverage.chunks_exact(g.width).enumerate() {
            let dest = fill.as_mut();
            for (i, &a) in row.iter().enumerate() {
                if a == 0 {
                    continue;
                }
                let a = (a as f32 * op).round() as u8;
                let at = ((oy + j) * nx as usize + ox + i) * 4;
                if a > dest[at + 3] {
                    dest[at..at + 4].copy_from_slice(&premul(color, a).0)
                }
            }
        }
        if let Some(out) = edge.as_mut()
            && r > 0.
        {
            // Disk dilation by horizontal spans. O(perimeter*r²) instead
            // of painting the same interior disk for every covered pixel.
            let dest = out.as_mut();
            let n = r.ceil() as i32;
            for (j, row) in g.coverage.chunks_exact(g.width).enumerate() {
                for (i, &a) in row.iter().enumerate() {
                    if a == 0 {
                        continue;
                    }
                    let k = j * g.width + i;
                    if i > 0
                        && i + 1 < g.width
                        && j > 0
                        && k + g.width < g.coverage.len()
                        && a == 255
                        && row[i - 1] == 255
                        && row[i + 1] == 255
                        && g.coverage[k - g.width] == 255
                        && g.coverage[k + g.width] == 255
                    {
                        continue;
                    }
                    for dy in -n..=n {
                        let width = ((r + 0.4).powi(2) - (dy * dy) as f32).max(0.).sqrt();
                        let d = width.floor() as usize;
                        let at = (((oy + j) as i32 + dy) as usize * nx as usize + ox + i) * 4;
                        let value = (a as f32 * op * (r + 1. - dy.abs() as f32).clamp(0., 1.))
                            .round() as u8;
                        let rgba = premul(stroke, value);
                        for px in dest[at - 4 * d..at + 4 * d + 4].chunks_exact_mut(4) {
                            if px[3] < value {
                                px.copy_from_slice(&rgba.0)
                            }
                        }
                    }
                }
            }
        }
    }
    if let Some(edge) = edge {
        for (dst, src) in fill.pixels_mut().zip(edge.pixels()) {
            if src[3] > dst[3] {
                let delta = src[3] - dst[3];
                for i in 0..3 {
                    dst[i] = dst[i]
                        .saturating_add(((src[i] as u32 * delta as u32) / src[3] as u32) as u8)
                }
                dst[3] = src[3];
            }
        }
    }
    if c.shadow || c.backdrop {
        let shade = rgb(&f.shadow_color);
        let mask = c.shadow.then(|| {
            let gray = GrayImage::from_fn(nx, ny, |x, y| Luma([fill[(x, y)][3]]));
            if f.shadow_blur > 0.35 {
                imageops::blur(&gray, f.shadow_blur)
            } else {
                gray
            }
        });
        for (x, y, px) in fill.enumerate_pixels_mut() {
            let cover = mask
                .as_ref()
                .and_then(|g| {
                    g.get_pixel_checked(
                        x.wrapping_sub_signed(f.shadow_x.round() as i32),
                        y.wrapping_sub_signed(f.shadow_y.round() as i32),
                    )
                })
                .map_or(0., |p| p[0] as f32 / 255. * f.shadow_opacity);
            let mut back = premul(shade, (cover * (255 - px[3]) as f32).round() as u8);
            if c.backdrop {
                back[3] += ((255 - px[3] - back[3]) as f32 * 0.66) as u8
            }
            for i in 0..4 {
                px[i] = px[i].saturating_add(back[i])
            }
        }
    }
    if (cols, rows) != (nx, ny) {
        fill = imageops::resize(&fill, cols, rows, imageops::FilterType::CatmullRom)
    }
    // The lens pass still applies the measured camera blur. Avoid
    // pre-blurring fine replacement strokes a second time.
    if f.softness > 0.3 && !flow::translated_paint(c) {
        fill = imageops::blur(&fill, f.softness)
    }
    straight(&mut fill);
    let sx = cols as f32 / nx as f32;
    let sy = rows as f32 / ny as f32;
    for k in &mut l.clusters {
        k.left = k.left / l.stretch * sx;
        k.right = k.right / l.stretch * sx;
        k.top *= sy;
        k.bottom *= sy;
        k.baseline *= sy;
        k.shift((pad as i32 - x0) as f32 * sx, (pad as i32 - y0) as f32 * sy);
    }
    Ok(Page {
        ink: visible(&fill),
        bitmap: fill,
        advance: (w as f32 * sx) as f64,
        fitted,
        faces: write::faces(&stamps, &l.clusters),
        clusters: l.clusters,
        notes: l.warnings,
        rows: l.rows,
        bands: vec![],
        fit: (l.scale, l.track, sy),
        raster: ([x0 - pad as i32, y0 - pad as i32], [nx, ny]),
        fragments: Vec::new(),
        compression: 1.,
    })
}

// Keep an unchanged prefix/suffix photometrically identical. Bounds are in
// the reference print, independent of the moving target's style and pose.
fn fragment(c: &Clip, notes: &mut Vec<String>) -> Result<Option<Page>> {
    let Some(spec) = c.typeset.as_deref() else {
        return Ok(None);
    };
    if c.kind != "patch"
        || c.captured()
        || c.original.trim().is_empty()
        || spec.restore == Restoration::Line
        || spec.restore == Restoration::Auto && detached(c)
        || c.backdrop
        || c.slot
            .as_ref()
            .is_some_and(|s| s.dock.is_some() || s.suppressed)
        || c.text.is_empty()
    {
        return Ok(None);
    }
    let glyph = spec.restore == Restoration::Glyph;
    let force = glyph || spec.restore == Restoration::Word;
    let a = c.original.graphemes(true).collect::<Vec<_>>();
    let b = c.text.graphemes(true).collect::<Vec<_>>();

    ensure!(
        !glyph || a.len() == b.len(),
        "按原字位替换需保持字数相同。增删文字请选择按词或整行重排"
    );
    let dst = stops(&c.text);
    let src = stops(&c.original);
    // Only split disjoint edits at unambiguous, equal graphemes. When
    // lengths change, shape the whole changed word once, not its letters.
    let same = |i: usize, j: usize| a[i] == b[j] && lookup(&spec.runs, dst[j]).is_none();
    let mut l = 0;
    while l < a.len().min(b.len()) && same(l, l) {
        l += 1
    }
    let mut tail = 0;
    while tail < a.len().min(b.len()) - l && same(a.len() - tail - 1, b.len() - tail - 1) {
        tail += 1
    }
    if l + tail == a.len() || l + tail == 0 && a.len() != b.len() {
        if force {
            notes.push("未找到可独立保留的原字区间，已整行排版".into())
        }
        return Ok(None);
    }
    let mut parts = Vec::new();
    if a.len() == b.len() {
        let mut k = l;
        while k < a.len() - tail {
            let start = k;
            while k < a.len() - tail && !same(k, k) {
                k += 1;
                if glyph {
                    break;
                }
            }
            parts.push((src[start], src[k], dst[start], dst[k]));
            while k < a.len() && same(k, k) {
                k += 1
            }
        }
    } else {
        parts.push((src[l], src[a.len() - tail], dst[l], dst[b.len() - tail]))
    }
    if parts.len() > 24 || parts.is_empty() || !glyph && l + tail == 0 && parts.len() == 1 {
        return Ok(None);
    }
    if !force {
        // Keeping a matching first and last letter inside a shortened
        // word strands the new letters between two fixed gaps.
        if a.len() != b.len()
            && l > 0
            && tail > 0
            && c.original.bytes().chain(c.text.bytes()).all(|v| v.is_ascii_alphabetic())
        {
            return Ok(None);
        }
        // A short coincidental prefix in a translated title is not enough
        // evidence to retain part of the original print. Compare graphemes,
        // not UTF-16 length, and do not count spaces as retained ink.
        let ink = |part: &[&str]| part.iter().filter(|g| !g.trim().is_empty()).count();
        let keep = if a.len() == b.len() {
            a.iter()
                .enumerate()
                .filter(|(i, g)| !g.trim().is_empty() && same(*i, *i))
                .count()
        } else {
            ink(&a[..l]) + ink(&a[a.len() - tail..])
        };
        if keep * 3 < ink(&a).max(ink(&b)) {
            return Ok(None);
        }
    }
    if c.text.contains('\n')
        || c.original.contains('\n')
        || c.text
            .chars()
            .chain(c.original.chars())
            .any(|v| matches!(v as u32, 0x590..=0xaff))
    {
        if force {
            notes.push("连写或多行按整行排版".into())
        }
        return Ok(None);
    }
    let mut old = c.clone();
    old.text = c.original.clone();
    old.typeset = Some(Arc::new(Typeset {
        runs: vec![],
        adapt: Adapt::One,
        restore: Restoration::Line,
        ..spec.clone()
    }));

    // The reference metrics and their glyph phase are stable during typing.
    let prior = compose(&old)?;
    let mut reference = Page {
        bitmap: RgbaImage::new(1, 1),
        ink: [0.; 4],
        advance: prior.advance,
        fitted: prior.fitted,
        clusters: prior.clusters.clone(),
        faces: Vec::new(),
        notes: prior.notes.clone(),
        rows: prior.rows,
        bands: Vec::new(),
        fit: prior.fit,
        raster: prior.raster,
        fragments: Vec::new(),
        compression: 1.,
    };
    let (w, h) = prior.bitmap.dimensions();
    reference.bitmap = RgbaImage::new(w, h);
    // With large measured gaps a typeface's advances put the seam
    // through ink. Keep shaping the replacement as a run, but anchor its
    // ends in those gaps when the line retains its original positions.
    let spaced = spec.restore == Restoration::Auto
        && a.len() == b.len()
        && c.original.bytes().all(|b| b.is_ascii_uppercase());
    let cells = c
        .finish
        .as_ref()
        .map(|f| &f.print_cells)
        .filter(|g| (glyph || spaced) && c.plane.is_some() && g.len() == a.len());
    let [offset, _, scale] = registered(c);
    if let Some(cells) = cells {
        let mid = w as f32 * 0.5 - shift(c, prior.advance) as f32;
        let local = |x: f32| mid + (x - offset as f32) / scale as f32;
        for cell in &mut reference.clusters {
            // Shaping reports UTF-16 offsets. The measured gaps index
            // graphemes, including supplementary ideographs.
            let (Ok(left), Ok(right)) =
                (src.binary_search(&cell.start), src.binary_search(&cell.end))
            else {
                return Ok(None);
            };
            cell.left = local(cells[left][0]);
            cell.right = local(cells[right - 1][1]);
        }
    }
    let mut bands: Vec<[f32; 2]> = Vec::new();
    let sheet = digits::sheet(c);
    let mut added = vec![];
    let mut kept = Vec::new();
    for mut k in std::mem::take(&mut reference.clusters) {
        if let Some(&(from, to, _, _)) =
            parts.iter().find(|&&(x, y, _, _)| x < k.end && y > k.start)
        {
            if k.start < from || k.end > to {
                return Ok(None);
            }
            // Retain the original metrics until the corresponding substitution.
            reference.clusters.push(k);
        } else {
            if let Some(&(_, to, _, end)) = parts.iter().rev().find(|&&(_, y, _, _)| y <= k.start) {
                k.start = k.start - to + end;
                k.end = k.end - to + end
            }
            kept.push(k);
        }
    }
    for (from, to, first, end) in parts {
        let mut lo = f32::MAX;
        let mut hi = f32::MIN;
        let mut base = 0.;
        for cell in &reference.clusters {
            if cell.start < to && cell.end > from {
                lo = lo.min(cell.left);
                hi = hi.max(cell.right);
                base = cell.baseline;
            }
        }
        if hi - lo < 1. {
            return Ok(None);
        }
        let width = hi - lo;
        let mid = w as f32 * 0.5;
        let digit = sheet.and_then(|sheet| {
            let value = slice(&c.text, first..end).chars().next()?;
            (value.is_ascii_digit() && end == first + 1).then_some((
                sheet,
                sheet.cell([w, h], from)?,
                value,
            ))
        });
        let (left, right) = if let Some((_, target, _)) = digit {
            let [x, _, width, _] = target.rect;
            let edge = x as f32 - mid + (c.x - registered(c)[0]) as f32;
            (edge - 2., edge + width as f32 + 2.)
        } else if cells.is_some() {
            // Keep the half-pixel coverage ramp inside its own gutter.
            // Consecutive edits must not re-feather an earlier digit.
            let inset = 0.5 / scale as f32;
            (
                if from == 0 { -1e6 } else { lo - mid + inset },
                if to == *src.last().unwrap() { 1e6 } else { hi - mid - inset },
            )
        } else {
            (
                if from == 0 { -1e6 } else { lo - mid },
                if to == *src.last().unwrap() {
                    1e6
                } else {
                    hi - mid
                },
            )
        };
        // Adjacent replacements share a repair mask, but never a shaping run.
        if glyph
            && let Some([_, edge]) = bands.last_mut()
            && left <= *edge
        {
            *edge = right;
        } else {
            bands.push([left, right]);
        }
        if let Some((sheet, target, value)) = digit {
            let sample = sheet.donor(target, value);
            let [x, y, width, height] = target.rect;
            let (bitmap, donor) = if let Some(d) = sample
                && let Some(im) = d.raster(rgb(&c.color))
                && im.width() <= width as u32 + 4
            {
                notes.push(format!("「{value}」沿用原片同一行的笔画"));
                (im, Some(d.at))
            } else {
                let mut single = c.clone();
                single.text = value.to_string();
                let mut shape = bake_at(&single, Some(reference.fit))?;
                for f in &mut shape.faces {
                    f.start += first;
                    f.end += first;
                }
                reference.faces.extend(shape.faces);
                let (sw, sh) = shape.bitmap.dimensions();
                let [l, t, r, b] = shape.ink;
                let ink = imageops::crop_imm(
                    &shape.bitmap,
                    (l + sw as f32 * 0.5) as u32,
                    (t + sh as f32 * 0.5) as u32,
                    (r - l) as u32,
                    (b - t) as u32,
                );
                let fitted = ((r - l) * height as f32 / (b - t)).round().max(1.) as u32;
                let target_width = fitted.min(width as u32);
                ensure!(
                    target_width as f32 / fitted as f32 >= 0.68,
                    "原数字太窄，放不下「{value}」。请选择按词或整行重排"
                );
                notes.push(format!("「{value}」无合适片内字样，按原笔画范围拟合字体"));
                let mut tile = imageops::resize(
                    &ink.to_image(),
                    target_width,
                    height as u32,
                    imageops::FilterType::CatmullRom,
                );
                let [r, g, b] = rgb(&c.color);
                for p in tile.pixels_mut() {
                    *p = Rgba([r, g, b, p[3]]);
                }
                (tile, None)
            };
            let dx = x + (width - bitmap.width() as i32).div_euclid(2);
            let dy = y - i32::from(donor.is_some());
            ensure!(
                dx >= 0
                    && dy >= 0
                    && dx as u32 + bitmap.width() <= w
                    && dy as u32 + bitmap.height() <= h,
                "片内字样超出可用空间，请改用按词或整行重排"
            );
            imageops::overlay(&mut reference.bitmap, &bitmap, dx.into(), dy.into());
            let mut cell = reference
                .clusters
                .iter()
                .find(|v| v.start == from)
                .context("未找到原字位")?
                .clone();
            cell.start = first;
            cell.end = end;
            added.push(cell);
            reference.fragments.push(Fragment {
                range: first..end,
                origin: [dx * 2, dy * 2],
                stretch: 1.,
                digit: Some((sheet.reference, donor)),
                tile: None,
            });
            continue;
        }
        let from = first;
        let mut part = c.clone();
        part.text = slice(&c.text, from..end).to_owned();
        let mut runs = vec![];
        for v in &spec.runs {
            if v.start < end && v.end > from {
                add(
                    &mut runs,
                    v.start.max(from) - from,
                    v.end.min(end) - from,
                    &v.style,
                )
            }
        }
        part.typeset = Some(Arc::new(Typeset {
            runs,
            adapt: Adapt::One,
            ..spec.clone()
        }));
        if !part.text.trim().is_empty() {
            let mut snippet = bake_at(&part, Some(reference.fit))?;
            let start = snippet.clusters.first().context("无法定位字形")?.left;
            let length = (snippet.clusters.last().unwrap().right - start).max(0.5);
            let ratio = (width / length).min(1.);
            if (ratio < 0.8 || spec.adapt == Adapt::Locked && ratio < 0.99) && !force {
                notes.push(format!(
                    "原字区宽 {:.0} px，新字需 {:.0} px，已整行重排",
                    width, length
                ));
                return Ok(None);
            }
            if ratio < 0.8 {
                notes.push(format!("局部字宽压至 {:.0}%，可切换整行重排", ratio * 100.))
            }
            let snap = |u: f32| u.round() as i64;
            let sw = snippet.bitmap.width();
            let sh = snippet.bitmap.height();
            let nw = (sw as f32 * ratio).round().max(1.) as u32;
            let sx = nw as f32 / sw as f32;
            // When a photographed word changes length, preserve the
            // shaped space next to the still-visible word at the other
            // end. Centring a short prefix leaves two word gaps.
            let join = !glyph
                && a.len() != b.len()
                && c.plane.is_some()
                && c.align == "center"
                && !detached(c)
                && spec.runs.is_empty()
                && c.finish.as_ref().is_some_and(|s| s.registration.is_some());
            let anchor = if join
                && first == 0
                && tail > 0
                && (part.text.ends_with(' ') || b[b.len() - tail] == " ")
            {
                hi - sx * length
            } else if join
                && end == *dst.last().unwrap()
                && l > 0
                && (part.text.starts_with(' ') || b[l - 1] == " ")
            {
                lo
            } else {
                (lo + hi - sx * length) * 0.5
            };
            let x = anchor - start * sx;
            let rise = lookup(&spec.runs, first).and_then(|v| v.rise);
            let mut y = base - snippet.clusters[0].baseline - rise.unwrap_or(0.);
            if glyph && rise.is_none() {
                // Separate hinting can put a replacement one row above or
                // below a tight original page. Move only its own ink, never
                // the baseline of adjacent letters or an explicit offset.
                let top = -snippet.ink[1] - sh as f32 * 0.5;
                let bottom = h as f32 - snippet.ink[3] - sh as f32 * 0.5;
                if top <= bottom {
                    y = y.clamp(top, bottom);
                }
            }
            let (dx, dy) = (snap(x), snap(y));
            let [left, top] = snippet.raster.0;
            let [nx, ny] = reference.raster.1;
            let mut fragment = Fragment {
                range: from..end,
                origin: [
                    (2. * (x * nx as f32 / w as f32 - left as f32 * sx)).round() as i32,
                    (2. * y * ny as f32 / h as f32).round() as i32 - 2 * top,
                ],
                stretch: sx,
                digit: None,
                tile: None,
            };
            if nw != sw {
                for p in snippet.bitmap.pixels_mut() {
                    *p = premul([p[0], p[1], p[2]], p[3])
                }
                snippet.bitmap =
                    imageops::resize(&snippet.bitmap, nw, sh, imageops::FilterType::CatmullRom);
                straight(&mut snippet.bitmap)
            }
            if dy < 0 || dy + sh as i64 > h as i64 {
                let clipped = snippet
                    .bitmap
                    .enumerate_pixels()
                    .any(|(_, y, p)| p[3] > 12 && (y as i64 + dy < 0 || y as i64 + dy >= h as i64));
                if clipped {
                    notes.push("局部样式超出原行，已整行重排".into());
                    return Ok(None);
                }
            }
            imageops::overlay(&mut reference.bitmap, &snippet.bitmap, dx, dy);
            if glyph && c.plane.is_some() {
                fragment.tile = Some(Tile {
                    first: from,
                    outline: (end == from + 1
                        && c.size <= 80.
                        && c.finish.as_ref().is_some_and(|s| s.registration.is_some()))
                    .then(|| plane_ink(&part, &snippet, true))
                    .flatten(),
                    limits: [lo - mid, hi - mid],
                    center: [
                        dx as f32 + (nw as f32 - w as f32) * 0.5,
                        dy as f32 + (sh as f32 - h as f32) * 0.5,
                    ],
                    bitmap: snippet.bitmap,
                });
            }
            reference.fragments.push(fragment);
            for mut face in snippet.faces {
                face.start += from;
                face.end += from;
                reference.faces.push(face);
            }
            for mut v in snippet.clusters {
                v.start += from;
                v.end += from;
                v.left *= sx;
                v.right *= sx;
                v.shift(dx as f32, dy as f32);
                added.push(v)
            }
            reference.compression = reference.compression.min(sx);
            reference.notes.extend(snippet.notes);
        }
    }
    kept.append(&mut added);
    kept.sort_by_key(|v| v.start);
    reference.clusters = kept;
    reference.bands = bands;
    reference.ink = visible(&reference.bitmap);
    Ok(Some(reference))
}
