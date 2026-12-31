//! One DirectWrite layout drives fallback, line/cluster metrics and rendering.
//! The callback consumes individual glyphs in the native shaped order. It
//! never asks GDI or the web view to shape a substring a second time.
use super::*;
use std::{
    collections::HashMap,
    ffi::c_void,
    sync::{LazyLock, Mutex},
};
use windows::Win32::Graphics::DirectWrite::*;
use windows_core::{BOOL, HSTRING, IUnknown, Interface, Ref, Result as Com, implement};

static FACTORY: LazyLock<Com<IDWriteFactory2>> =
    LazyLock::new(|| unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) });
static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(|| Mutex::new(Cache::default()));
fn factory() -> Com<IDWriteFactory2> {
    FACTORY.clone()
}

// This private collection lives as long as our shared factory. Only a
// specifically requested, missing face uses it. System fallback, automatic
// matching and the set of installed families stay unchanged.
static CINZEL: LazyLock<Option<IDWriteFontCollection>> =
    LazyLock::new(|| bundled_collection(include_bytes!("fonts/Cinzel.ttf")).ok());

fn bundled_collection(data: &'static [u8]) -> Com<IDWriteFontCollection> {
    let base: IDWriteFactory = factory()?.cast()?;
    let f: IDWriteFactory5 = base.cast()?;
    // SAFETY: memory belongs to the executable for the entire process.
    // The registered loader and the font set are owned by DirectWrite.
    unsafe {
        let loader = f.CreateInMemoryFontFileLoader()?;
        base.RegisterFontFileLoader(&loader)?;
        let file = loader.CreateInMemoryFontFileReference(
            &base,
            data.as_ptr().cast(),
            data.len() as u32,
            None,
        )?;
        let builder = f.CreateFontSetBuilder()?;
        builder.AddFontFile(&file)?;
        let set = builder.CreateFontSet()?;
        if let Ok(axes) = f.cast::<IDWriteFactory6>() {
            axes.CreateFontCollectionFromFontSet(&set, DWRITE_FONT_FAMILY_MODEL_TYPOGRAPHIC)?
                .cast()
        } else {
            f.CreateFontCollectionFromFontSet(&set)?.cast()
        }
    }
}

pub(crate) fn bundled_font(name: &str) -> bool {
    name.eq_ignore_ascii_case("Cinzel") && CINZEL.is_some()
}

// Keep family references, not a bitmap atlas or a live face for every
// installed font. Opening the system collection is deferred until a title
// actually fails the inexpensive shortlist.
static FAMILIES: LazyLock<Vec<(String, IDWriteFontFamily)>> = LazyLock::new(|| {
    let mut found = vec![];
    // SAFETY: COM owns the family objects and the UTF-16 output buffer
    // includes the terminator reported by DirectWrite.
    unsafe {
        let mut all = None;
        let Ok(f) = factory().and_then(|f| f.cast::<IDWriteFactory>()) else {
            return found;
        };
        if f.GetSystemFontCollection(&mut all, false).is_err() {
            return found;
        }
        let Some(all) = all else { return found };
        for i in 0..all.GetFontFamilyCount() {
            let Ok(family) = all.GetFontFamily(i) else {
                continue;
            };
            let Ok(names) = family.GetFamilyNames() else {
                continue;
            };
            let (mut at, mut exists) = (0, BOOL(0));
            let _ = names.FindLocaleName(windows::core::w!("en-us"), &mut at, &mut exists);
            if !exists.as_bool() {
                at = 0;
            }
            let Ok(n) = names.GetStringLength(at) else {
                continue;
            };
            // The coarse GDI measurement path has a 32 unit face-name limit.
            if !(1..32).contains(&n) {
                continue;
            }
            let mut buf = [0u16; 32];
            if names.GetString(at, &mut buf).is_ok() {
                let name = String::from_utf16_lossy(&buf[..n as usize]);
                if !name.starts_with('@') {
                    found.push((name, family));
                }
            }
        }
    }
    found.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    found
});

/// Use installed cuts only. Asking for arbitrary weights maps most of them
/// back to the same face and can misidentify a regular font as semibold.
pub(crate) fn other_weights(name: &str) -> Vec<i32> {
    let Some((_, family)) = FAMILIES.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    // SAFETY: DirectWrite owns the collection and font objects. Indices come
    // from this family, and the properties are read from the retained font.
    unsafe {
        for i in 0..family.GetFontCount() {
            let Ok(face) = family.GetFont(i) else {
                continue;
            };
            if face.GetStyle() == DWRITE_FONT_STYLE_NORMAL
                && face.GetStretch() == DWRITE_FONT_STRETCH_NORMAL
            {
                let weight = face.GetWeight().0;
                if (1..=999).contains(&weight) && !matches!(weight, 400 | 700) {
                    out.push(weight);
                }
            }
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// Reject missing glyphs before ranking by unscaled design metrics. The
/// final decision still compares pixels with the actual layout renderer.
pub(crate) fn matching_families(text: &str, ratio: f32, tried: &[&str]) -> Vec<&'static str> {
    let codes = text.chars().map(u32::from).collect::<Vec<_>>();
    if codes.is_empty() || codes.len() > 96 {
        return vec![];
    }
    let n = codes.len() as u32;
    let mut ranked = vec![];
    let mut glyphs = vec![0u16; codes.len()];
    let mut metrics = vec![DWRITE_GLYPH_METRICS::default(); codes.len()];
    for (name, family) in FAMILIES.iter() {
        if tried.iter().any(|f| name.eq_ignore_ascii_case(f)) {
            continue;
        }
        // SAFETY: input and both output arrays contain exactly n entries.
        unsafe {
            let Ok(font) = family.GetFirstMatchingFont(
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
            ) else {
                continue;
            };
            // Symbol cmaps can return valid glyph indices for Latin letters
            // while drawing icons. They are never an automatic text match.
            if font.IsSymbolFont().as_bool() {
                continue;
            }
            let Ok(face) = font.CreateFontFace() else {
                continue;
            };
            if face
                .GetGlyphIndices(codes.as_ptr(), n, glyphs.as_mut_ptr())
                .is_err()
                || glyphs.contains(&0)
                || face
                    .GetDesignGlyphMetrics(glyphs.as_ptr(), n, metrics.as_mut_ptr(), false)
                    .is_err()
            {
                continue;
            }
        }
        let width = metrics.iter().map(|m| m.advanceWidth as f32).sum::<f32>()
            - metrics[0].leftSideBearing as f32
            - metrics[metrics.len() - 1].rightSideBearing as f32;
        let top = metrics
            .iter()
            .map(|m| m.verticalOriginY - m.topSideBearing)
            .max()
            .unwrap();
        let bottom = metrics
            .iter()
            .map(|m| m.advanceHeight as i32 - m.verticalOriginY - m.bottomSideBearing)
            .max()
            .unwrap();
        if width > 0. && top + bottom > 0 {
            let distance = (width / (top + bottom) as f32 / ratio).ln().abs();
            ranked.push((distance, name.as_str()));
        }
    }
    ranked.sort_by(|a, b| a.0.total_cmp(&b.0));
    ranked.into_iter().take(14).map(|(_, name)| name).collect()
}

#[derive(Default, Clone, Debug, Serialize)]
pub struct Cluster {
    pub start: u32,
    pub end: u32,
    pub line: usize,
    pub rtl: bool,
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
    pub baseline: f32,
    #[serde(skip)]
    pub can_break: bool,
}
impl Cluster {
    pub fn width(&self) -> f32 {
        self.right - self.left
    }
    pub fn shift(&mut self, dx: f32, dy: f32) {
        self.left += dx;
        self.right += dx;
        self.top += dy;
        self.bottom += dy;
        self.baseline += dy
    }
}
pub(super) struct Layout {
    native: IDWriteTextLayout,
    pub clusters: Vec<Cluster>,
    pub width: f32,
    pub height: f32,
    pub rows: usize,
    pub warnings: Vec<String>,
    pub scale: f32,
    pub stretch: f32,
    pub track: f32,
    positions: Vec<u32>,
}
fn rtl_base(s: &str) -> bool {
    s.chars()
        .find(|c| c.is_alphabetic())
        .is_some_and(|v| matches!(v as u32, 0x590..=0x8ff))
}
fn direction(v: bool) -> DWRITE_READING_DIRECTION {
    if v {
        DWRITE_READING_DIRECTION_RIGHT_TO_LEFT
    } else {
        DWRITE_READING_DIRECTION_LEFT_TO_RIGHT
    }
}
fn font_style(v: bool) -> DWRITE_FONT_STYLE {
    if v {
        DWRITE_FONT_STYLE_ITALIC
    } else {
        DWRITE_FONT_STYLE_NORMAL
    }
}
fn check_font<'a>(
    collection: &'a IDWriteFontCollection,
    name: &str,
    warnings: &mut Vec<String>,
) -> (&'a IDWriteFontCollection, HSTRING) {
    let family = HSTRING::from(name);
    let (mut i, mut exists) = (0, BOOL(0));
    if unsafe { collection.FindFamilyName(&family, &mut i, &mut exists) }.is_ok()
        && exists.as_bool()
    {
        (collection, family)
    } else if name.eq_ignore_ascii_case("Cinzel")
        && let Some(private) = CINZEL.as_ref()
    {
        (private, family)
    } else {
        let msg = format!("缺少 {}，使用系统回退字体", name);
        if !warnings.contains(&msg) {
            warnings.push(msg)
        }
        (collection, HSTRING::from("Segoe UI"))
    }
}
pub(super) fn layout(c: &Clip, breaks: &[u32], track: f32, scale: f32) -> Result<Layout> {
    let text = &c.text;
    let f = factory()?;
    let face: IDWriteFactory = f.cast()?;
    let default = Typeset::default();
    let spec = c.typeset.as_deref().unwrap_or(&default);
    let (italic, stretch, spacing) = c
        .finish
        .as_ref()
        .map_or((false, 1., 0.), |q| (q.italic, q.stretch, q.tracking));
    // A condensed Latin face describes the photographed Latin capitals.
    // Keep a translated ideograph close to square. The final ink fit
    // still limits the entire row to the recovered print bounds.
    let (stretch, spacing, weight) = if flow::translated_paint(c) {
        // Ink weight measured on capitals fills counters on denser
        // ideographs. Start at the normal cut with a visible gap.
        (
            stretch.clamp(0.90, 1.06),
            c.size as f32 * flow::PAINT_GAP,
            400,
        )
    } else {
        (stretch, spacing, c.font_weight())
    };
    let mut data = vec![];
    let mut positions = vec![0];
    let mut inserted = breaks.iter().copied().peekable();
    for (i, v) in text.encode_utf16().enumerate() {
        if inserted.peek() == Some(&(i as u32)) {
            data.push(10);
            positions.push(i as u32);
            inserted.next();
        }
        data.push(v);
        positions.push(i as u32 + 1)
    }
    let at = |off: u32| off + breaks.partition_point(|&b| b <= off) as u32;
    let mut warnings = vec![];
    let locale = HSTRING::from(if spec.locale.is_empty() {
        "zh-CN"
    } else {
        &spec.locale
    });
    let (mut metric, mut n) = (DWRITE_TEXT_METRICS::default(), 0);
    let rtl = rtl_base(text);
    let mut clusters: Vec<Cluster> = vec![];
    let boundaries = stops(text);
    unsafe {
        let mut collection = None;
        face.GetSystemFontCollection(&mut collection, false)?;
        let collection = collection.context("无法读取系统字体")?;
        let (base, family) = check_font(&collection, &c.font, &mut warnings);
        let fmt = face.CreateTextFormat(
            &family,
            base,
            DWRITE_FONT_WEIGHT(weight),
            font_style(italic),
            DWRITE_FONT_STRETCH_NORMAL,
            (c.size as f32 * scale).max(0.1),
            &locale,
        )?;
        fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        fmt.SetReadingDirection(direction(rtl))?;
        let l = face.CreateTextLayout(&data, &fmt, 65536., 65536.)?;
        let l1: IDWriteTextLayout1 = l.cast()?;
        let all = DWRITE_TEXT_RANGE {
            startPosition: 0,
            length: data.len() as u32,
        };
        l1.SetPairKerning(true, all)?;
        // SetFontWeight alone rounds to named cuts (e.g. 500 becomes 400).
        // Use the variable axis for the bundled face only.
        let axis = |private: bool, weight: i32, range| -> Com<()> {
            if let Ok(layout) = l.cast::<IDWriteTextLayout4>() {
                let values = [DWRITE_FONT_AXIS_VALUE {
                    axisTag: DWRITE_FONT_AXIS_TAG_WEIGHT,
                    value: weight as f32,
                }];
                layout.SetFontAxisValues(if private { &values } else { &[] }, range)?;
            }
            Ok(())
        };
        if base != &collection {
            axis(true, weight, all)?;
        }
        let space = |v: f32, size: f32, range| -> Com<()> {
            let dx = (v + track * size) * scale;
            l1.SetCharacterSpacing(dx * 0.5, dx * 0.5, 0., range)
        };
        if spacing != 0. || track != 0. {
            space(spacing, c.size as f32, all)?
        }
        if (spec.leading - 1.).abs() > 0.001 {
            let h = (c.size as f32 * 1.32 * scale * spec.leading).max(1.);
            l.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, h, h * 0.79)?;
        }
        for run in &spec.runs {
            let pos = at(run.start);
            let limit = at(run.end).min(data.len() as u32);
            if pos >= limit {
                continue;
            }
            let r = DWRITE_TEXT_RANGE {
                startPosition: pos,
                length: limit - pos,
            };
            let v = &run.style;
            let mut private = base != &collection;
            if let Some(name) = &v.font {
                let (set, family) = check_font(&collection, name, &mut warnings);
                private = set != &collection;
                if set != base {
                    l.SetFontCollection(set, r)?;
                }
                l.SetFontFamilyName(&family, r)?
            }
            if let Some(em) = v.size {
                l.SetFontSize((em * scale).max(0.1), r)?
            }
            if let Some(b) = v.italic {
                l.SetFontStyle(font_style(b), r)?
            }
            if let Some(w) = v.weight {
                l.SetFontWeight(DWRITE_FONT_WEIGHT(w), r)?
            }
            if private || base != &collection {
                axis(private, v.weight.unwrap_or_else(|| c.font_weight()), r)?;
            }
            if v.spacing.is_some() || track != 0. {
                space(
                    v.spacing.unwrap_or(spacing),
                    v.size.unwrap_or(c.size as f32),
                    r,
                )?
            }
        }
        l.GetMetrics(&mut metric)?;
        ensure!(
            metric.lineCount <= 150 && metric.height < 65535.,
            "请拆分文字或降低字号"
        );
        let width = metric.width.max(0.5);
        l.SetMaxWidth(width.max(1.))?;
        l.SetTextAlignment(match c.align.as_str() {
            "left" | "right" => {
                if (c.align == "left") ^ rtl {
                    DWRITE_TEXT_ALIGNMENT_LEADING
                } else {
                    DWRITE_TEXT_ALIGNMENT_TRAILING
                }
            }
            _ => DWRITE_TEXT_ALIGNMENT_CENTER,
        })?;
        l.GetMetrics(&mut metric)?;
        let mut lines = vec![DWRITE_LINE_METRICS::default(); metric.lineCount as usize + 1];
        l.GetLineMetrics(Some(&mut lines), &mut n)?;
        let rows = n as usize;
        let mut m = vec![DWRITE_CLUSTER_METRICS::default(); data.len() + 1];
        l.GetClusterMetrics(Some(&mut m), &mut n)?;
        let (mut pos, mut line, mut at_line) = (0usize, 0usize, 0usize);
        for a in &m[..n as usize] {
            while line + 1 < rows && pos >= at_line + lines[line].length as usize {
                at_line += lines[line].length as usize;
                line += 1
            }
            let next = pos + a.length as usize;
            let (start, end) = (positions[pos], positions[next]);
            if end > start {
                let (mut x, mut y, mut hit) = (0., 0., DWRITE_HIT_TEST_METRICS::default());
                l.HitTestTextPosition(pos as u32, false, &mut x, &mut y, &mut hit)?;
                let rise = lookup(&spec.runs, start).and_then(|s| s.rise).unwrap_or(0.) * scale;
                let mut k = Cluster {
                    start,
                    end,
                    line,
                    rtl: hit.bidiLevel % 2 != 0,
                    left: hit.left * stretch,
                    right: (hit.left + hit.width) * stretch,
                    top: hit.top - rise,
                    bottom: hit.top + hit.height - rise,
                    baseline: hit.top + lines[line].baseline - rise,
                    can_break: a._bitfield & 1 != 0,
                };
                if let Some(last) = clusters
                    .last_mut()
                    .filter(|_: &&mut Cluster| boundaries.binary_search(&start).is_err())
                {
                    last.end = end;
                    last.left = last.left.min(k.left);
                    last.right = last.right.max(k.right);
                    last.can_break = k.can_break;
                } else {
                    if hit.width == 0. && a.width > 0. {
                        k.right = k.left + a.width * stretch
                    }
                    clusters.push(k);
                }
            }
            pos = next;
        }
        if text.ends_with('\n') && rows > 0 {
            let mut x = 0.;
            let mut y = 0.;
            let mut hit = DWRITE_HIT_TEST_METRICS::default();
            let stop = *positions.last().unwrap();
            l.HitTestTextPosition(data.len() as u32, false, &mut x, &mut y, &mut hit)?;
            clusters.push(Cluster {
                start: stop,
                end: stop,
                line: rows - 1,
                rtl,
                left: x * stretch,
                right: x * stretch,
                top: y,
                bottom: y + lines[rows - 1].height,
                baseline: y + lines[rows - 1].baseline,
                can_break: false,
            })
        }
        Ok(Layout {
            native: l,
            clusters,
            width: width * stretch,
            height: metric.height,
            rows,
            warnings,
            positions,
            stretch,
            track,
            scale,
        })
    }
}

#[derive(Debug, Hash, PartialEq, Eq)]
struct GlyphKey {
    face: usize,
    em: u32,
    idx: u16,
    rtl: bool,
    x: i32,
    y: i32,
    advance: u32,
    offset: [u32; 2],
}
pub(super) struct Mask {
    pub x: i32,
    pub y: i32,
    pub width: usize,
    pub coverage: Vec<u8>,
    // Keeps the identity in the cache key valid until eviction.
    _face: IDWriteFontFace,
}
#[derive(Default)]
struct Cache {
    bytes: usize,
    items: HashMap<GlyphKey, Arc<Mask>>,
}
pub(super) struct Stamp {
    pub glyph: Arc<Mask>,
    pub x: i32,
    pub y: i32,
    pub start: u32,
    pub missing: bool,
}

// Keep the face chosen by DirectWrite after shaping and fallback. Ask for
// its localized name only when a user inspects this line.
pub(super) struct FaceRun {
    pub start: u32,
    pub end: u32,
    face: IDWriteFontFace,
    missing: bool,
}
impl FaceRun {
    fn family(&self) -> Option<String> {
        let face = self.face.cast::<IDWriteFontFace3>().ok()?;
        // SAFETY: the face owns the COM references. The string buffer has
        // room for the terminating unit required by GetString.
        unsafe {
            let names = face.GetFamilyNames().ok()?;
            let (mut i, mut exists) = (0, BOOL(0));
            let _ = names.FindLocaleName(windows::core::w!("en-us"), &mut i, &mut exists);
            if !exists.as_bool() {
                i = 0;
            }
            let n = names.GetStringLength(i).ok()? as usize;
            let mut buf = vec![0; n + 1];
            names.GetString(i, &mut buf).ok()?;
            Some(String::from_utf16_lossy(&buf[..n]))
        }
    }
    pub fn describe(&self) -> Value {
        json!({"start":self.start, "end":self.end, "family":self.family(), "missing":self.missing})
    }
}
pub(super) fn faces(stamps: &[Stamp], clusters: &[Cluster]) -> Vec<FaceRun> {
    let mut out: Vec<FaceRun> = Vec::new();
    for stamp in stamps {
        let pos = clusters.partition_point(|c| c.end <= stamp.start);
        let Some(cell) = clusters.get(pos) else {
            continue;
        };
        let face = &stamp.glyph._face;
        if let Some(prev) = out.last_mut()
            && prev.face == *face
            && prev.missing == stamp.missing
            && prev.end >= cell.start
            && prev.start <= cell.end
        {
            prev.start = prev.start.min(cell.start);
            prev.end = prev.end.max(cell.end);
        } else {
            out.push(FaceRun {
                start: cell.start,
                end: cell.end,
                face: face.clone(),
                missing: stamp.missing,
            });
        }
    }
    out
}
#[implement(IDWriteTextRenderer)]
struct Collector;
#[allow(non_snake_case)]
impl IDWritePixelSnapping_Impl for Collector_Impl {
    fn IsPixelSnappingDisabled(&self, _: *const c_void) -> Com<BOOL> {
        Ok(BOOL(1))
    }
    fn GetCurrentTransform(&self, _: *const c_void, m: *mut DWRITE_MATRIX) -> Com<()> {
        unsafe {
            *m = DWRITE_MATRIX {
                m11: 1.,
                m22: 1.,
                ..Default::default()
            }
        };
        Ok(())
    }
    fn GetPixelsPerDip(&self, _: *const c_void) -> Com<f32> {
        Ok(1.)
    }
}
struct Drawing<'a> {
    factory: IDWriteFactory2,
    mapping: &'a [u32],
    density: f32,
    stamps: Vec<Stamp>,
}
#[allow(non_snake_case)]
impl IDWriteTextRenderer_Impl for Collector_Impl {
    fn DrawGlyphRun(
        &self,
        ctx: *const c_void,
        x: f32,
        y: f32,
        measure: DWRITE_MEASURING_MODE,
        ptr: *const DWRITE_GLYPH_RUN,
        desc: *const DWRITE_GLYPH_RUN_DESCRIPTION,
        _: Ref<'_, IUnknown>,
    ) -> Com<()> {
        // SAFETY: Draw runs synchronously on this thread. The layout owns the
        // glyph/cluster slices for the duration of this call. No pointers escape.
        unsafe {
            let draw = &mut *(ctx as *mut Drawing<'_>);
            let run = &*ptr;
            let Some(face) = run.fontFace.as_ref() else {
                return Ok(());
            };
            let rtl = run.bidiLevel % 2 != 0;
            let offsets = desc
                .as_ref()
                .filter(|d| !d.clusterMap.is_null())
                .map(|d| std::slice::from_raw_parts(d.clusterMap, d.stringLength as usize))
                .unwrap_or_default();
            let pos = desc.as_ref().map_or(0, |d| d.textPosition as usize);
            let mut j = 0;
            let mut x = x * draw.density;
            let y = y * draw.density;
            let em = run.fontEmSize * draw.density;
            let quant = |u: f32| {
                let n = (u * 8.).round() as i32;
                (n.div_euclid(8), n.rem_euclid(8))
            };
            let (iy, ry) = quant(y);
            for i in 0..run.glyphCount as usize {
                while j + 1 < offsets.len() && offsets[j + 1] as usize <= i {
                    j += 1
                }
                let mut start = j;
                while start > 0 && offsets[start - 1] == offsets[start] {
                    start -= 1
                }
                let text = draw.mapping.get(pos + start).copied().unwrap_or_default();
                let gid = *run.glyphIndices.add(i);
                let dx = *run.glyphAdvances.add(i) * draw.density;
                let mut off = if run.glyphOffsets.is_null() {
                    DWRITE_GLYPH_OFFSET::default()
                } else {
                    *run.glyphOffsets.add(i)
                };
                off.advanceOffset *= draw.density;
                off.ascenderOffset *= draw.density;
                let (ix, rx) = quant(x);
                let key = GlyphKey {
                    face: face.as_raw() as usize,
                    em: em.to_bits(),
                    idx: gid,
                    rtl,
                    x: rx,
                    y: ry,
                    advance: if rtl { dx.to_bits() } else { 0 },
                    offset: [off.advanceOffset.to_bits(), off.ascenderOffset.to_bits()],
                };
                let result = CACHE
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .items
                    .get(&key)
                    .cloned();
                let glyph = if let Some(g) = result {
                    g
                } else {
                    let single = DWRITE_GLYPH_RUN {
                        glyphCount: 1,
                        glyphIndices: &gid,
                        glyphAdvances: &dx,
                        glyphOffsets: &off,
                        fontFace: std::ptr::read(&run.fontFace),
                        fontEmSize: em,
                        isSideways: run.isSideways,
                        bidiLevel: run.bidiLevel,
                    };
                    let analysis = draw.factory.CreateGlyphRunAnalysis(
                        &single,
                        None,
                        DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC,
                        measure,
                        DWRITE_GRID_FIT_MODE_DISABLED,
                        DWRITE_TEXT_ANTIALIAS_MODE_GRAYSCALE,
                        rx as f32 / 8.,
                        ry as f32 / 8.,
                    )?;
                    let b = analysis.GetAlphaTextureBounds(DWRITE_TEXTURE_ALIASED_1x1)?;
                    let w = (b.right - b.left).max(0) as usize;
                    let h = (b.bottom - b.top).max(0) as usize;
                    if w * h > 16777216 {
                        return Err(windows_core::Error::from_hresult(
                            windows::Win32::Foundation::E_OUTOFMEMORY,
                        ));
                    }
                    let mut cov = vec![0u8; w * h];
                    if !cov.is_empty() {
                        analysis.CreateAlphaTexture(DWRITE_TEXTURE_ALIASED_1x1, &b, &mut cov)?
                    }
                    let g = Arc::new(Mask {
                        x: b.left,
                        y: b.top,
                        width: w,
                        coverage: cov,
                        _face: face.clone(),
                    });
                    {
                        let mut t = CACHE.lock().unwrap_or_else(|e| e.into_inner());
                        if t.bytes + g.coverage.len() > 12 << 20 || t.items.len() >= 3072 {
                            t.bytes = 0;
                            t.items.clear()
                        }
                        t.bytes += g.coverage.len();
                        t.items.insert(key, g.clone());
                    }
                    g
                };
                if !glyph.coverage.is_empty() || gid == 0 {
                    draw.stamps.push(Stamp {
                        glyph,
                        x: ix,
                        y: iy,
                        start: text,
                        missing: gid == 0,
                    })
                }
                x += if rtl { -dx } else { dx };
            }
        }
        Ok(())
    }
    fn DrawUnderline(
        &self,
        _: *const c_void,
        _: f32,
        _: f32,
        _: *const DWRITE_UNDERLINE,
        _: Ref<'_, IUnknown>,
    ) -> Com<()> {
        Ok(())
    }
    fn DrawStrikethrough(
        &self,
        _: *const c_void,
        _: f32,
        _: f32,
        _: *const DWRITE_STRIKETHROUGH,
        _: Ref<'_, IUnknown>,
    ) -> Com<()> {
        Ok(())
    }
    fn DrawInlineObject(
        &self,
        _: *const c_void,
        _: f32,
        _: f32,
        _: Ref<'_, IDWriteInlineObject>,
        _: BOOL,
        _: BOOL,
        _: Ref<'_, IUnknown>,
    ) -> Com<()> {
        Ok(())
    }
}
impl Layout {
    pub fn stamps(&self) -> Result<Vec<Stamp>> {
        self.stamps_at(1.)
    }
    pub fn stamps_at(&self, density: f32) -> Result<Vec<Stamp>> {
        let mut draw = Drawing {
            factory: factory()?,
            mapping: &self.positions,
            density,
            stamps: Vec::new(),
        };
        let renderer: IDWriteTextRenderer = Collector.into();
        unsafe {
            self.native.Draw(
                Some((&mut draw as *mut Drawing<'_>).cast()),
                &renderer,
                0.,
                0.,
            )?
        }
        Ok(draw.stamps)
    }
}
