//! Offline text recognition, style estimation and local motion search.
use crate::{media::*, model::*};
use anyhow::{Context, Result, ensure};
use image::{RgbaImage, imageops};
use serde_json::{Value, json};
use windows::{
    Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
    Media::Ocr::OcrEngine,
    Storage::Streams::DataWriter,
    Win32::System::WinRT::*,
};

pub mod line;

struct WinOcr(bool);
impl Drop for WinOcr {
    fn drop(&mut self) {
        if self.0 {
            unsafe { RoUninitialize() }
        }
    }
}
impl WinOcr {
    fn open() -> Result<(Self, OcrEngine)> {
        let guard = Self(unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok());
        let engine = OcrEngine::TryCreateFromUserProfileLanguages()
            .context("Windows 未安装可用 OCR 语言包，可改用框选")?;
        Ok((guard, engine))
    }

    fn bitmap(data: &[u8], width: u32, height: u32) -> Result<SoftwareBitmap> {
        let buf = DataWriter::new()?;
        buf.WriteBytes(data)?;
        Ok(SoftwareBitmap::CreateCopyFromBuffer(
            &buf.DetachBuffer()?,
            BitmapPixelFormat::Gray8,
            width as i32,
            height as i32,
        )?)
    }
}

pub fn pixels(img: &RgbaImage, r: [f64; 4]) -> [u32; 4] {
    crate::coords::pixel_rect(img.dimensions(), r)
}
pub fn scan(img: &RgbaImage, roi: [f64; 4]) -> Result<Vec<Value>> {
    ensure!(valid_rect(roi), "请在片段内框选");
    let [left, top, w, h] = pixels(img, roi);

    if crate::ocr::available() {
        return crate::ocr::scan(img, [left, top, w, h])?
            .into_iter()
            .map(|s| Ok(serde_json::to_value(s)?))
            .collect();
    }
    windows_scan(img, roi)
}
pub fn windows_scan(img: &RgbaImage, roi: [f64; 4]) -> Result<Vec<Value>> {
    let [left, top, w, h] = pixels(img, roi);
    let cut = imageops::crop_imm(img, left, top, w, h).to_image();

    let (_guard, ocr) = WinOcr::open()?;
    let mut lines = vec![];
    for (target, invert) in [(780., true), (1280., false), (590., false), (1000., true)] {
        let scale = (target / w.max(h) as f64).clamp(0.01, if h > 340 { 1. } else { 2. });
        let gray = imageops::grayscale(&imageops::resize(
            &cut,
            (w as f64 * scale).round().max(1.) as u32,
            (h as f64 * scale).round().max(1.) as u32,
            imageops::FilterType::Triangle,
        ));
        let (width, height) = gray.dimensions();
        let data = gray
            .iter()
            .map(|a| if invert { 255 - *a } else { *a })
            .collect::<Vec<_>>();
        let bitmap = WinOcr::bitmap(&data, width, height)?;
        let result = ocr.RecognizeAsync(&bitmap)?.get()?;
        for line in result.Lines()? {
            let mut x = width as f64;
            let mut y = height as f64;
            let mut u = 0f64;
            let mut v = 0f64;
            for word in line.Words()? {
                let r = word.BoundingRect()?;
                x = x.min(r.X as f64);
                y = y.min(r.Y as f64);
                u = u.max((r.X + r.Width) as f64);
                v = v.max((r.Y + r.Height) as f64);
            }
            let mut text = line.Text()?.to_string();
            if text.chars().any(|c| c >= '\u{4e00}' && c <= '\u{9fff}') {
                text = text.replace(' ', "")
            }
            if u <= x || v <= y || text.trim().is_empty() {
                continue;
            }
            let pad = ((v - y) * 0.105).max(4.);
            let x = (x - pad).max(0.);
            let y = (y - pad).max(0.);
            let rect = [
                (left as f64 + x / scale) / img.width() as f64,
                (top as f64 + y / scale) / img.height() as f64,
                ((u + pad).min(w as f64 * scale) - x) / scale / img.width() as f64,
                ((v + pad).min(h as f64 * scale) - y) / scale / img.height() as f64,
            ];
            let rect = if valid_rect(rect) {
                refine(img, rect)
            } else {
                rect
            };
            if valid_rect(rect)
                && !lines.iter().any(|line: &Value| {
                    let old: [f64; 4] = serde_json::from_value(line["rect"].clone()).unwrap();
                    (old[0] + old[2] / 2. - rect[0] - rect[2] / 2.).abs()
                        < old[2].max(rect[2]) * 0.35
                        && (old[1] + old[3] / 2. - rect[1] - rect[3] / 2.).abs()
                            < old[3].max(rect[3]) * 0.91
                })
            {
                lines.push(json!({"text":text,"rect":rect}))
            }
        }
    }
    Ok(lines)
}
/// Tighten loose OCR boxes by the foreground projection nearest the supplied
/// baseline. Keep the OCR candidate if local contrast isn't distinctive enough.
fn refine(im: &RgbaImage, r: [f64; 4]) -> [f64; 4] {
    let [x, y, w, h] = pixels(im, r);
    let (_, bg) = estimate(im, r);
    let bg = rgb(&bg);
    let (iw, ih) = im.dimensions();
    let fg = |i, j| -> bool {
        (0..3)
            .map(|k| (im[(i, j)][k] as i32 - bg[k] as i32).pow(2))
            .sum::<i32>()
            > 10500
    };
    let (mut start, mut end) = (0u32, 0u32);
    let mut best = 0.;
    let mut row = None;
    for j in y.saturating_sub(h / 2)..=(y + h + h / 2).min(ih) {
        let enough = j < ih && (x..x + w).filter(|&i| fg(i, j)).count() >= (w / 32).max(2) as usize;
        if enough && row.is_none() {
            row = Some(j)
        }
        if !enough && let Some(begin) = row.take() {
            let overlap = j.min(y + h).saturating_sub(begin.max(y));
            let score = overlap as f64 + (j - begin) as f64 * 0.15;
            if score > best {
                best = score;
                start = begin;
                end = j
            }
        }
    }
    if end - start < h / 3 || end - start > h * 3 / 2 {
        return r;
    }
    let mut a = iw;
    let mut b = 0;
    for i in x.saturating_sub(h / 4)..(x + w + h / 4).min(iw) {
        if (start..end).filter(|&j| fg(i, j)).count() > (end - start).max(10) as usize / 15 {
            a = a.min(i);
            b = b.max(i)
        }
    }
    if b.saturating_sub(a) < w / 2 {
        return r;
    }
    let pad = ((end - start) / 9).max(5);
    let l = a.saturating_sub(pad);
    let u = start.saturating_sub(pad);
    [
        l as f64 / iw as f64,
        u as f64 / ih as f64,
        ((b + pad + 1).min(iw) - l) as f64 / iw as f64,
        ((end + pad).min(ih) - u) as f64 / ih as f64,
    ]
}
fn estimate(im: &RgbaImage, r: [f64; 4]) -> (String, String) {
    let [x, y, w, h] = pixels(im, r);
    let mut samples = vec![];
    let mut avg = [0u64; 3];
    let mut n = 0;
    let step = ((w as u64 * h as u64 / 100000) as f64).sqrt().max(1.) as usize;
    for j in (0..h).step_by(step) {
        for i in (0..w).step_by(step) {
            let p = im[(x + i, y + j)].0;
            if i < step as u32 || j < step as u32 || i + step as u32 >= w || j + step as u32 >= h {
                for k in 0..3 {
                    avg[k] += p[k] as u64
                }
                n += 1;
            }
            samples.push(p);
        }
    }
    let bg = avg.map(|v| (v / n.max(1)) as u8);
    samples.sort_unstable_by_key(|a| {
        (0..3)
            .map(|k| (a[k] as i32 - bg[k] as i32).pow(2))
            .sum::<i32>()
    });
    let fg = samples[samples.len() * 97 / 100];
    (
        format!("#{:02x}{:02x}{:02x}", fg[0], fg[1], fg[2]),
        format!("#{:02x}{:02x}{:02x}", bg[0], bg[1], bg[2]),
    )
}
pub fn extract(p: &mut Project, cmd: &Value) -> Result<String> {
    let parent = p.clip(&text(cmd, "id")?)?.clone();
    let r: [f64; 4] = serde_json::from_value(cmd["rect"].clone())?;
    ensure!(
        valid_rect(r) && matches!(parent.kind.as_str(), "video" | "image"),
        "请在视频或图片上选区"
    );
    let t = num(cmd, "t", parent.start);
    ensure!(parent.active(t), "播放头不在选中片段");
    let l = num(cmd, "start", parent.start).max(parent.start);
    let b = num(cmd, "end", parent.end()).min(parent.end());
    // A cutout already carries its segmentation. Its anchor only needs the
    // source raster geometry, never a second decode of the same GOP.
    let dims = fit(p, p.asset(&parent.asset)?);
    let [x, y, w, h] = crate::coords::pixel_rect(dims, r);
    ensure!(w >= 3 && h >= 3 && l < b, "框选区域或区间过小");
    if cmd["op"] == "cutout" {
        let mut c = parent;
        if c.origin.is_empty() {
            c.origin = c.id.clone();
        }
        c.id = uid();
        c.object_id.clear();
        c.exclusions.clear();
        c.slot = None;
        c.param.clear();
        c.catalog = None;
        c.touch = None;
        c.kind = "cutout".into();
        c.strip = None;
        c.alignment = None;
        c.track = p.free_track((c.track + 1).max(2), l, b);
        c.muted = true;
        c.rect = r;
        let placement = crate::coords::Placement::authored(p, &c, t)?;
        c.scale = c.authored_val("scale", t);
        c.angle = c.authored_val("angle", t);
        c.opacity = c.authored_val("opacity", t);
        [c.x, c.y] = placement
            .canvas(crate::coords::SourceUv([
                (x as f64 + w as f64 / 2.) / dims.0 as f64,
                (y as f64 + h as f64 / 2.) / dims.1 as f64,
            ]))
            .0;
        c.keys.clear();
        c.offset = c.raw(l);
        c.len = b - l;
        c.start = l;
        c.mask = cmd["mask"].as_str().unwrap_or("rect").into();
        if c.mask == "subject" {
            c.matte = Some(serde_json::from_value(cmd["matte"].clone()).context("缺少智能蒙版")?);
            c.pins.push((c.local(t), r));
        }
        return Ok(p.push(c));
    }
    let frame = Media::default().source(p, &parent, t)?;
    let (fg, bg) = estimate(&frame, r);
    let mut c = p.title("patch", cmd["text"].as_str().unwrap_or("新文字"), l, b - l);
    c.parent = parent.id;
    c.track = p.free_track((parent.track + 1).max(2), l, b);
    c.rect = r;
    c.tilt = cmd["tilt"].as_f64().unwrap_or(0.);
    c.original = cmd["original"].as_str().unwrap_or("").into();
    c.width = w as f64;
    c.size = (h as f64 * 0.9).round();
    c.x = 0.;
    c.y = 0.;
    c.ink_color = fg.clone();
    c.color = fg;
    c.fill = bg;
    c.shadow = false;
    c.param = cmd["param"].as_str().unwrap_or("").into();
    if let Some(mode) = cmd["repair"].as_str() {
        c.repair = mode.into()
    }
    Ok(p.push(c))
}
/// Block matcher. Reject a match if the mean luma error is high or the
/// template has lost normalized correlation (e.g. an empty wall after a cut).
#[derive(Clone)]
struct Matcher {
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    pts: Vec<(u32, u32, f64)>,
    mean: f64,
    variance: f64,
}
impl Matcher {
    fn new(first: &RgbaImage, r: [f64; 4]) -> Self {
        let [x, y, w, h] = pixels(first, r);
        let gray = imageops::grayscale(first);
        let mut pts = vec![];
        for j in (0..h).step_by((h / 22).max(1) as usize) {
            for i in (0..w).step_by((w / 42).max(1) as usize) {
                pts.push((i, j, gray[(x + i, y + j)][0] as f64));
            }
        }
        let mean = pts.iter().map(|p| p.2).sum::<f64>() / pts.len() as f64;
        let variance = pts.iter().map(|p| (p.2 - mean).powi(2)).sum::<f64>();
        Self {
            x: x as i32,
            y: y as i32,
            w,
            h,
            pts,
            mean,
            variance,
        }
    }
    fn advance(&mut self, im: &image::GrayImage, recovering: bool) -> Option<[i32; 2]> {
        let (w, h) = im.dimensions();
        let n = self.pts.len() as f64;
        if self.variance < n * 16. {
            return None;
        }
        let (prev_x, prev_y) = (self.x, self.y);
        let mut best = f64::INFINITY;
        for (radius, step) in [(12, 3), (2, 1)] {
            let (sx, sy) = (self.x, self.y);
            for dy in (-radius..=radius).step_by(step) {
                for dx in (-radius..=radius).step_by(step) {
                    let (i, j) = (sx + dx, sy + dy);
                    if i < 0
                        || j < 0
                        || i + self.w as i32 > w as i32
                        || j + self.h as i32 > h as i32
                    {
                        continue;
                    }
                    let diff = self
                        .pts
                        .iter()
                        .map(|(a, b, k)| (im[(i as u32 + a, j as u32 + b)][0] as f64 - k).abs())
                        .sum::<f64>()
                        / n
                        + 0.055 * (((i - prev_x).pow(2) + (j - prev_y).pow(2)) as f64).sqrt();
                    if diff < best {
                        best = diff;
                        self.x = i;
                        self.y = j
                    }
                }
            }
        }
        let (mut total, mut squared, mut cov) = (0., 0., 0.);
        for (a, b, value) in &self.pts {
            let l = im[(self.x as u32 + a, self.y as u32 + b)][0] as f64;
            total += l;
            squared += l * l;
            cov += l * (value - self.mean)
        }
        let corr = cov / (self.variance * (squared - total * total / n).max(1.)).sqrt();
        if best > 42. || corr < 0.59 || recovering && (corr < 0.78 || best > 29.) {
            return None;
        }
        Some([self.x, self.y])
    }
}
#[derive(Clone, Copy, serde::Serialize)]
struct Cursor {
    x: i32,
    y: i32,
    dx: i32,
    dy: i32,
    gap: i32,
}
impl Cursor {
    fn accept(&mut self, hit: Option<[i32; 2]>) {
        if let Some([x, y]) = hit {
            self.dx = (x - self.x) / (self.gap + 1);
            self.dy = (y - self.y) / (self.gap + 1);
            self.x = x;
            self.y = y;
            self.gap = 0;
        } else {
            self.gap += 1;
        }
    }
}
/// Track in both directions, bounded by the clip and neighbouring hand pins.
/// A pin is stored separately, so rebuilding automatic keys cannot delete it.
/// Decode reverse intervals in short forward blocks instead of seeking every frame.
pub fn track(
    p: &mut Project,
    id: &str,
    t: i64,
    mut progress: impl FnMut(f64) -> Result<()>,
) -> Result<String> {
    use std::collections::BTreeMap;
    let c = p.clip(id)?.clone();
    ensure!(
        c.rig.is_none() && c.type_track.is_none(),
        "如需改用平移，请先清除当前跟踪"
    );
    ensure!(
        matches!(c.kind.as_str(), "patch" | "cutout") && c.active(t),
        "请选择播放头处的改字或抠像层"
    );
    let parent = if c.kind == "cutout" {
        &c
    } else {
        p.clip(&c.parent)?
    };
    let a = p.asset(&parent.asset)?;
    let (w, h) = fit(p, a);
    let s = (800. / w.max(h) as f64).min(1.);
    let (w, h) = (
        ((w as f64 * s).round() as u32).max(1),
        ((h as f64 * s).round() as u32).max(1),
    );
    let mut points = BTreeMap::new();
    let (lo, hi) = c.bounds();
    crate::evidence::track_budget(hi - lo, std::mem::size_of::<(i64, [f64; 4])>() * 2)?;
    let source = crate::memo::visual(p, parent, || progress(0.))?;
    points.insert(c.local(t), c.region(t));
    for &(f, r) in &c.pins {
        if (lo..hi).contains(&f) {
            points.insert(f, r);
        }
    }
    let mut result = BTreeMap::new();
    let anchors: Vec<_> = points.into_iter().collect();
    let mut media = Media::default();
    let bias = parent.local(c.start) - c.local(c.start);
    let mut read = |f, back| media.measured(a, bias + f, p.rate(), w, h, back);
    let mut seen = 0;
    for (index, &(origin, r)) in anchors.iter().enumerate() {
        let first = read(origin, false)?;
        result.insert(origin, r);
        seen += 1;
        let left = if index == 0 {
            lo
        } else {
            (origin + anchors[index - 1].0) / 2 + 1
        };
        let right = if index + 1 == anchors.len() {
            hi - 1
        } else {
            (origin + anchors[index + 1].0) / 2
        };
        for direction in [1i64, -1] {
            let template = Matcher::new(&first, r);
            // Carry integer matches across pages and deliberately leave short
            // occlusions empty. Recover only against the original pinned crop.
            let mut cursor = Cursor {
                x: template.x,
                y: template.y,
                dx: 0,
                dy: 0,
                gap: 0,
            };
            let limit = (p.rate().frames(1) / 3).clamp(3, 15) as i32;
            let mut f = origin + direction;
            while f >= left && f <= right && cursor.gap < limit {
                let n = if direction > 0 {
                    right - f + 1
                } else {
                    f - left + 1
                }
                .min(512);
                let key = crate::review::object_hash(&(
                    "translate-run-1",
                    &source,
                    w,
                    h,
                    origin + bias,
                    r,
                    direction,
                    f + bias,
                    n,
                    cursor,
                ))?;
                let hits = crate::evidence::track_cache(&key, || {
                    let mut probe = template.clone();
                    let mut pos = cursor;
                    let mut page = Vec::with_capacity(n as usize);
                    for j in 0..n {
                        progress((seen + j) as f64 / (hi - lo) as f64)?;
                        let im = imageops::grayscale(&*read(f + j * direction, direction < 0)?);
                        probe.x =
                            (pos.x + pos.dx * (pos.gap + 1)).clamp(0, (w - template.w) as i32);
                        probe.y =
                            (pos.y + pos.dy * (pos.gap + 1)).clamp(0, (h - template.h) as i32);
                        let hit = probe.advance(&im, pos.gap > 0);
                        page.push(hit);
                        pos.accept(hit);
                        if pos.gap >= limit {
                            break;
                        }
                    }
                    Ok(page)
                })?;
                if hits.is_empty() {
                    break;
                }
                for hit in hits {
                    cursor.accept(hit);
                    if let Some([x, y]) = hit {
                        result.insert(
                            f,
                            [
                                x as f64 / w as f64,
                                y as f64 / h as f64,
                                template.w as f64 / w as f64,
                                template.h as f64 / h as f64,
                            ],
                        );
                    }
                    seen += 1;
                    f += direction;
                }
                progress(seen as f64 / (hi - lo) as f64)?;
                std::thread::yield_now();
            }
            if f >= left && f <= right {
                seen += if direction > 0 {
                    right - f + 1
                } else {
                    f - left + 1
                }
            }
        }
    }
    let mut spans: Vec<[i64; 2]> = vec![];
    for &f in result.keys() {
        if let Some(b) = spans.last_mut()
            && b[1] == f
        {
            b[1] += 1
        } else {
            spans.push([f, f + 1])
        }
    }
    let dst = p.clips.iter_mut().find(|x| x.id == id).unwrap();
    dst.motion = result.into_iter().collect();
    let shown = crate::retime::exposure(&c, &dst.motion, |h| h.0, |_| false);
    let count = shown.count;
    let lost = shown.lost.len();
    let gaps = shown
        .lost
        .into_iter()
        .take(12)
        .map(|[l, r]| format!("{}–{}", l, r - 1))
        .collect::<Vec<_>>();
    dst.coverage = spans;
    Ok(if gaps.is_empty() {
        format!("已跟踪 {count} 帧，保留 {} 个校正点", dst.pins.len())
    } else {
        format!(
            "匹配 {count} / {} 帧 · 第 {} 帧未匹配，已在这些帧停用图层。可移至目标并校正后重试。",
            c.len,
            if lost > gaps.len() {
                format!("{} 等 {lost} 处", gaps.join("、"))
            } else {
                gaps.join("、")
            }
        )
    })
}
