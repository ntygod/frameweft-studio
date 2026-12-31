//! Windows GDI does shaping, fallback and rasterization into a top-down 32-bit mask.
//! The editor and CLI use the same masks, including on machines without a GPU.
use crate::model::*;
use anyhow::{Result, ensure};
use image::{GrayImage, Rgba, RgbaImage, imageops};
use windows::{
    Win32::{
        Foundation::{COLORREF, RECT, SIZE},
        Graphics::Gdi::*,
    },
    core::HSTRING,
};

pub struct Label {
    pub bitmap: RgbaImage,
    pub fitted: f64,
    pub advance: f64,
}
impl Clip {
    pub fn font_weight(&self) -> i32 {
        let base = self.finish.as_ref().and_then(|fx| fx.weight).unwrap_or(400);
        if self.bold { base.max(700) } else { base }
    }
}
fn measure_or_paint(
    paint: bool,
    c: &Clip,
    tracking: i32,
    mut advances: Option<&mut Vec<i32>>,
) -> Result<(GrayImage, i32)> {
    let lines: Vec<Vec<u16>> = c
        .text
        .split('\n')
        .map(|s| s.trim_end().encode_utf16().collect())
        .collect();
    ensure!(lines.len() <= 150, "请拆分过长的文字");
    let pad = c.outline as i32
        + if c.backdrop {
            (c.size * 0.24).ceil() as i32
        } else {
            6
        };
    let name = HSTRING::from(&c.font);
    let mut px = c.size.round() as i32;
    let (w, h);
    let mut max_w;
    let mut line_height;
    let raw;
    // SAFETY: each selected GDI object is restored before deletion. The allocated
    // DIB's storage is copied while the bitmap is live and the DC is flushed.
    unsafe {
        let dc = CreateCompatibleDC(None);
        ensure!(!dc.is_invalid(), "无法创建字体上下文");
        let mut font;
        let mut orig;
        loop {
            font = CreateFontW(
                -px,
                0,
                0,
                0,
                c.font_weight(),
                c.finish.as_ref().is_some_and(|f| f.italic) as u32,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                ANTIALIASED_QUALITY,
                0,
                &name,
            );
            orig = SelectObject(dc, HGDIOBJ(font.0));
            max_w = 1;
            line_height = px;
            for line in &lines {
                let mut size = SIZE::default();
                let _ = GetTextExtentPoint32W(dc, line, &mut size);
                let extra = tracking * line.len().saturating_sub(1) as i32;
                max_w = max_w.max(size.cx + extra.max(0));
                line_height = line_height.max(size.cy)
            }
            if max_w as f64 <= c.width || px <= 4 {
                break;
            }
            SelectObject(dc, orig);
            let _ = DeleteObject(HGDIOBJ(font.0));
            px = ((px as f64 * c.width / max_w as f64).floor() as i32)
                .min(px - 1)
                .max(4);
        }
        w = max_w + 2 * pad;
        h = line_height * lines.len() as i32 + 2 * pad;
        if w as i64 * h as i64 > 16_777_216 || w > 32768 || h > 16384 {
            SelectObject(dc, orig);
            let _ = DeleteObject(HGDIOBJ(font.0));
            let _ = DeleteDC(dc);
            anyhow::bail!("文字位图过大，请缩小字号")
        }
        if !paint {
            SelectObject(dc, orig);
            let _ = DeleteObject(HGDIOBJ(font.0));
            let _ = DeleteDC(dc);
            return Ok((GrayImage::default(), px));
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut data = std::ptr::null_mut();
        let bm = match CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut data, None, 0) {
            Ok(b) => b,
            Err(e) => {
                SelectObject(dc, orig);
                let _ = DeleteObject(HGDIOBJ(font.0));
                let _ = DeleteDC(dc);
                return Err(e.into());
            }
        };
        let old = SelectObject(dc, HGDIOBJ(bm.0));
        std::ptr::write_bytes(data, 0, (w * h * 4) as usize);
        SetTextColor(dc, COLORREF(0xffffff));
        SetBkMode(dc, TRANSPARENT);
        for (i, mut line) in lines.into_iter().enumerate() {
            let top = pad + i as i32 * line_height;
            let mut r = RECT {
                left: pad,
                top,
                right: w - pad,
                bottom: top + line_height,
            };
            let align = match c.align.as_str() {
                "left" => DT_LEFT,
                "right" => DT_RIGHT,
                _ => DT_CENTER,
            };
            // Explicit cumulative glyph advances avoid DrawText's extra
            // spacing on blank runs and clipping at the final character.
            if tracking != 0
                && !line.is_empty()
                && line
                    .iter()
                    .all(|&v| v < 0x300 || (0x2e80..0xd800).contains(&v) || v > 0xf8ff)
            {
                let mut widths = vec![0i32; line.len()];
                let mut metric = SIZE::default();
                if GetTextExtentExPointW(
                    dc,
                    windows::core::PCWSTR(line.as_ptr()),
                    line.len() as i32,
                    i32::MAX,
                    None,
                    Some(widths.as_mut_ptr()),
                    &mut metric,
                )
                .as_bool()
                {
                    for i in (0..line.len()).rev() {
                        let before = if i == 0 { 0 } else { widths[i - 1] };
                        widths[i] = (widths[i] - before + tracking).max(1);
                    }
                    if let Some(a) = advances.as_mut() {
                        a.clone_from(&widths);
                    }
                    let measured = widths.iter().sum::<i32>() - tracking;
                    let left = pad
                        + match c.align.as_str() {
                            "right" => max_w - measured,
                            "left" => 0,
                            _ => (max_w - measured) / 2,
                        }
                        .max(0);
                    if ExtTextOutW(
                        dc,
                        left,
                        top,
                        ETO_OPTIONS(0),
                        None,
                        windows::core::PCWSTR(line.as_ptr()),
                        line.len() as u32,
                        Some(widths.as_ptr()),
                    )
                    .as_bool()
                    {
                        continue;
                    }
                }
            }
            DrawTextW(
                dc,
                &mut line,
                &mut r,
                align | DT_SINGLELINE | DT_NOPREFIX | DT_NOCLIP,
            );
        }
        let _ = GdiFlush();
        raw = std::slice::from_raw_parts(data as *const u8, (w * h * 4) as usize)
            .chunks_exact(4)
            .map(|a| a[1])
            .collect();
        SelectObject(dc, old);
        SelectObject(dc, orig);
        let _ = DeleteObject(HGDIOBJ(bm.0));
        let _ = DeleteObject(HGDIOBJ(font.0));
        let _ = DeleteDC(dc);
    }
    let mask = GrayImage::from_raw(w as u32, h as u32, raw).unwrap();
    Ok((mask, px))
}
fn coverage(c: &Clip, tracking: i32, advances: Option<&mut Vec<i32>>) -> Result<(GrayImage, i32)> {
    measure_or_paint(true, c, tracking, advances)
}
// Keep the same font fallback, shaping and fitting as export. Checking a
// caption needs no DIB, shadow convolution or per-pixel outline.
pub(crate) fn fitted(c: &Clip) -> Result<f64> {
    if let Some(f) = &c.finish {
        let (natural, k) = face(c, f)?;
        return Ok(c.size * face_size(c, f, &natural, k).2 as f64);
    }
    Ok(measure_or_paint(false, c, 0, None)?.1 as f64)
}
pub fn raster(c: &Clip) -> Result<Label> {
    on_canvas(c, None)
}
pub(crate) fn on_canvas(c: &Clip, area: Option<[u32; 2]>) -> Result<Label> {
    if crate::compose::enabled(c) {
        let p = crate::compose::canvas(c, area)?;
        return Ok(Label {
            bitmap: p.bitmap.clone(),
            advance: p.advance,
            fitted: p.fitted,
        });
    }
    if let Some(f) = &c.finish {
        return finish(c, f);
    }
    let (mask, px) = coverage(c, 0, None)?;
    let (w, h) = mask.dimensions();
    let shadow = c.shadow.then(|| imageops::blur(&mask, 2.2));
    let mut im = RgbaImage::new(w as u32, h as u32);
    let [r, g, b] = rgb(&c.color);
    for (x, y, d) in im.enumerate_pixels_mut() {
        let a = mask[(x, y)][0] as f32 / 255.;
        let mut base = if c.backdrop { 0.66f32 } else { 0. };
        if let Some(ref sh) = shadow {
            base = base.max(sh[(x.saturating_sub(1), y.saturating_sub(3))][0] as f32 / 340.)
        }
        if c.outline > 0 && a < 1. {
            let k = c.outline as u32;
            'edge: for j in y.saturating_sub(k)..=(y + k).min(mask.height() - 1) {
                for i in x.saturating_sub(k)..=(x + k).min(mask.width() - 1) {
                    if i.abs_diff(x).pow(2) + j.abs_diff(y).pow(2) <= k * k {
                        base = base.max(mask[(i, j)][0] as f32 / 255.);
                        if base >= 0.997 {
                            break 'edge;
                        }
                    }
                }
            }
        }
        let alpha = a + base * (1. - a);
        let f = a / alpha.max(0.001);
        *d = Rgba([
            (r as f32 * f) as u8,
            (g as f32 * f) as u8,
            (b as f32 * f) as u8,
            (alpha * 255.) as u8,
        ]);
    }
    Ok(Label {
        advance: im.width() as f64,
        bitmap: im,
        fitted: px as f64,
    })
}

/// These fields only exist on opt-in layers. Unstyled legacy text is
/// rasterized with its original metrics, line box and shadow.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Finish {
    /// A measured line occupies its visible ink bounds, excluding bearings.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub ink_box: bool,
    /// Source-space alignment of an automatically fitted inscription.
    /// A later manual transform detaches it from the original lettering.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub registration: Option<[f64; 3]>,
    /// Measured character cells relative to the plane centre. Retain
    /// the original key so digit-only projects still round trip.
    #[serde(rename = "digitCells", skip_serializing_if = "Vec::is_empty")]
    pub print_cells: Vec<[f32; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weight: Option<i32>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub italic: bool,
    pub tracking: f32,
    pub stretch: f32,
    pub height_ratio: f32,
    pub stroke_color: String,
    pub shadow_color: String,
    pub shadow_x: f32,
    pub shadow_y: f32,
    pub shadow_blur: f32,
    pub shadow_opacity: f32,
    pub softness: f32,
    pub similarity: f32,
    pub samples: u32,
}
impl Default for Finish {
    fn default() -> Self {
        Self {
            ink_box: false,
            registration: None,
            print_cells: Vec::new(),
            weight: None,
            italic: false,
            tracking: 0.,
            stretch: 1.,
            height_ratio: 0.,
            stroke_color: "#101010".into(),
            shadow_color: "#000000".into(),
            shadow_x: 1.,
            shadow_y: 3.,
            shadow_blur: 2.2,
            shadow_opacity: 0.75,
            softness: 0.,
            similarity: 0.,
            samples: 0,
        }
    }
}
impl Finish {
    pub fn valid(&self) -> bool {
        self.weight.is_none_or(|w| (1..=999).contains(&w))
            && self.registration.is_none_or(|[x, y, s]| {
                x.abs() <= 32768. && y.abs() <= 32768. && (0.9..=1.1).contains(&s)
            })
            && self.print_cells.len() <= 120
            && self
                .print_cells
                .iter()
                .all(|&[l, r]| -32768. <= l && l < r && r <= 32768.)
            && self.print_cells.windows(2).all(|v| v[0][1] <= v[1][0])
            && self.tracking.abs() <= 256.
            && (0.25..=4.).contains(&self.stretch)
            && (0.0..=2.).contains(&self.height_ratio)
            && (0.0..=64.).contains(&self.shadow_blur)
            && (0.0..=12.).contains(&self.softness)
            && self.shadow_x.abs() <= 512.
            && self.shadow_y.abs() <= 512.
            && (0.0..=1.).contains(&self.shadow_opacity)
            && [&self.stroke_color, &self.shadow_color].iter().all(|s| {
                s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit())
            })
    }
    pub fn scale(&mut self, f: f64) {
        if let Some([x, y, _]) = &mut self.registration {
            *x *= f;
            *y *= f;
        }
        let k = f as f32;
        for edge in self.print_cells.iter_mut().flatten() {
            *edge *= k;
        }
        self.tracking = (self.tracking * k).clamp(-256., 256.);
        self.shadow_blur = (self.shadow_blur * k).min(64.);
        self.shadow_x = (self.shadow_x * k).clamp(-512., 512.);
        self.shadow_y = (self.shadow_y * k).clamp(-512., 512.);
        self.softness = (self.softness * k).min(12.);
    }
}

pub(crate) fn crop_ink(a: &GrayImage) -> GrayImage {
    let (w, h) = a.dimensions();
    let (mut x, mut y, mut r, mut b) = (w, h, 0, 0);
    for (i, j, v) in a.enumerate_pixels() {
        if v[0] > 36 {
            x = x.min(i);
            y = y.min(j);
            r = r.max(i);
            b = b.max(j)
        }
    }
    if r < x || b < y {
        return GrayImage::new(1, 1);
    }
    imageops::crop_imm(a, x, y, r + 1 - x, b + 1 - y).to_image()
}
// Build a spaced-out mask and collect advances from the same shaping
// call. During coarse matching we can try many letter spacings in memory.
// Only used for scripts whose final layout also uses explicit advances.
// The shortlist is always re-rendered at actual size through face().
pub(crate) struct Specimen {
    mask: GrayImage,
    runs: Vec<(i32, i32, i32)>,
    pub k: f32,
    half_gap: i32,
}
impl Specimen {
    pub fn build(c: &Clip) -> Option<Self> {
        if c.text.contains('\n') || c.text.chars().count() > 96 {
            return None;
        }
        let k = 2.;
        let mut label = Clip {
            font: c.font.clone(),
            text: c.text.clone(),
            bold: c.bold,
            finish: c.finish.clone(),
            width: 32000.,
            size: c.size * k,
            ..Clip::default()
        };
        label.align = "left".into();
        let gap = (label.size * 0.36).ceil() as i32;
        let mut widths = vec![];
        let (mask, px) = coverage(&label, gap, Some(&mut widths)).ok()?;
        if widths.is_empty() || px != label.size.round() as i32 {
            return None;
        }
        let mut cursor = 6;
        let last = widths.len() - 1;
        let mut runs = vec![];
        for (i, dx) in widths.into_iter().enumerate() {
            let lo = if i == 0 { 0 } else { cursor - gap / 2 };
            cursor += dx;
            let hi = if i == last {
                mask.width() as i32
            } else {
                cursor - gap / 2
            };
            if hi <= lo || hi > mask.width() as i32 {
                return None;
            }
            runs.push((lo, hi, dx - gap));
        }
        Some(Self {
            mask,
            runs,
            k: k as f32,
            half_gap: gap / 2,
        })
    }
    pub fn spaced(&self, tracking: f32) -> GrayImage {
        let add = (self.k * tracking).round() as i32;
        let mut dst = Vec::with_capacity(self.runs.len());
        let mut x = 6;
        let mut len = 1;

        for (i, &(l, r, advance)) in self.runs.iter().enumerate() {
            let left = if i == 0 { 0 } else { x - self.half_gap };
            let start = left.max(0) as usize;
            let from = (l + (-left).max(0)).min(r) as usize;
            dst.push((from, r as usize, start));
            len = len.max(start + (r as usize - from));
            x += (advance + add).max(1);
        }
        let sw = self.mask.width() as usize;
        let mut im = GrayImage::new(len as u32, self.mask.height());
        for (src, out) in self
            .mask
            .as_raw()
            .chunks_exact(sw)
            .zip(im.as_mut().chunks_exact_mut(len))
        {
            for &(l, r, x) in &dst {
                for (v, &a) in out[x..x + r - l].iter_mut().zip(&src[l..r]) {
                    *v = (*v).max(a);
                }
            }
        }
        crop_ink(&im)
    }
}
/// The optimizer and the renderer measure the same hinted glyphs and advances.
/// Two samples/pixel also permit fractional spacing without splitting UTF-16 runs.
pub(crate) fn face(c: &Clip, f: &Finish) -> Result<(GrayImage, f32)> {
    let k = if c.size <= 200. && c.text.len() < 320 {
        2.
    } else {
        1.
    };
    let mut label = Clip::default();
    label.text = c.text.clone();
    label.font = c.font.clone();
    label.size = c.size * k;
    label.bold = c.bold;
    label.finish = Some(f.clone());
    label.align = c.align.clone();
    label.width = 32000.;
    let (mask, _) = coverage(&label, (f.tracking * k as f32).round() as i32, None)?;
    Ok((crop_ink(&mask), k as f32))
}
fn face_size(c: &Clip, f: &Finish, natural: &GrayImage, k: f32) -> (f32, f32, f32) {
    let mut height = natural.height() as f32 / k;
    if f.height_ratio > 0. && !c.text.contains('\n') && c.text.chars().any(char::is_alphanumeric) {
        height = (f.height_ratio * c.size as f32).clamp(height * 0.72, height * 1.34);
    }
    let width = height * natural.width() as f32 / natural.height() as f32 * f.stretch;
    (width, height, (c.width as f32 / width).min(1.))
}
fn finish(c: &Clip, f: &Finish) -> Result<Label> {
    let (natural, k) = face(c, f)?;
    let (width, height, fit) = face_size(c, f, &natural, k);
    let (w, h) = (
        (width * fit).round().max(1.) as u32,
        (height * fit).round().max(1.) as u32,
    );
    let pad = (4.
        + c.outline as f32
        + 2.5 * f.softness
        + if c.shadow {
            f.shadow_x.abs().max(f.shadow_y.abs()) + f.shadow_blur * 2.5
        } else {
            0.
        })
    .ceil() as u32;
    let (nx, ny) = (w + 2 * pad, h + 2 * pad);
    ensure!(
        nx as u64 * ny as u64 <= 16_777_216 && nx <= 32768 && ny <= 16384,
        "字面尺寸过大"
    );
    let mut mask = GrayImage::new(nx, ny);
    let content = imageops::resize(&natural, w, h, imageops::FilterType::CatmullRom);
    imageops::replace(&mut mask, &content, pad as i64, pad as i64);
    let mut edge = mask.clone();
    if c.outline > 0 {
        // Run two sliding maxima for broad outlines, disk for small strokes.
        let r = c.outline as u32;
        if r <= 7 {
            for (x, y, p) in mask.enumerate_pixels() {
                if p[0] == 0 {
                    continue;
                }
                for j in y - r..=y + r {
                    let span = ((r * r - j.abs_diff(y).pow(2)) as f32).sqrt().round() as u32;
                    for i in x - span..=x + span {
                        let v = &mut edge[(i, j)][0];
                        *v = (*v).max(p[0])
                    }
                }
            }
        } else {
            for (x, y, p) in edge.enumerate_pixels_mut() {
                p[0] = (x.saturating_sub(r)..=(x + r).min(nx - 1))
                    .map(|u| mask[(u, y)][0])
                    .max()
                    .unwrap()
            }
            let mid = edge.clone();
            for (x, y, p) in edge.enumerate_pixels_mut() {
                p[0] = (y.saturating_sub(r)..=(y + r).min(ny - 1))
                    .map(|v| mid[(x, v)][0])
                    .max()
                    .unwrap()
            }
        }
    }
    let shadow = c.shadow.then(|| {
        if f.shadow_blur > 0.35 {
            imageops::blur(&edge, f.shadow_blur)
        } else {
            edge.clone()
        }
    });
    let stroke = rgb(&f.stroke_color).map(f32::from);
    let shade = rgb(&f.shadow_color).map(f32::from);
    let ink = rgb(&c.color).map(f32::from);
    let mut bitmap = RgbaImage::from_fn(nx, ny, |x, y| {
        let a = mask[(x, y)][0] as f32 / 255.;
        let b = if c.outline > 0 {
            edge[(x, y)][0] as f32 / 255. - a
        } else {
            0.
        };
        let s = shadow.as_ref().map_or(0., |im| {
            let (i, j) = (
                x as i32 - f.shadow_x.round() as i32,
                y as i32 - f.shadow_y.round() as i32,
            );
            if i < 0 || j < 0 || i >= nx as i32 || j >= ny as i32 {
                0.
            } else {
                im[(i as u32, j as u32)][0] as f32 / 255. * f.shadow_opacity * (1. - a - b)
            }
        });
        let alpha = a + b + s;
        Rgba(std::array::from_fn(|i| {
            if i == 3 {
                ((alpha + if c.backdrop { 0.66 * (1. - alpha) } else { 0. }) * 255.).round() as u8
            } else {
                (a * ink[i] + b * stroke[i] + s * shade[i]).round() as u8
            }
        }))
    });
    // Blur premultiplied colour and alpha together. A black fringe otherwise
    // appears on pale type when the photographed lettering is slightly soft.
    if f.softness > 0.32 {
        bitmap = imageops::blur(&bitmap, f.softness)
    }
    for v in bitmap.pixels_mut() {
        if v[3] > 0 {
            for k in 0..3 {
                v[k] = ((v[k] as f32 * 255.) / v[3] as f32).round() as u8
            }
        }
    }
    Ok(Label {
        bitmap,
        advance: w as f64,
        fitted: c.size * fit as f64,
    })
}
