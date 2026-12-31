//! Convert a model reading on the shared image into source coordinates. The
//! detector starts *after* the reading: no OCR weights or annotated boxes.
use crate::{
    blueprint::{Signature, shots},
    media::{Media, fit},
    model::*,
};
use anyhow::{Result, ensure};
use image::{RgbaImage, imageops};
use serde_json::Value;
pub(crate) type Rect = [f64; 4];
mod line;

pub(super) fn shared(im: &RgbaImage, r: Rect) -> RgbaImage {
    crop(im, r).0
}

// Return the actual source support as well. Registration needs the pixel
// centres after both edges have been rounded inwards.
pub(super) fn crop(im: &RgbaImage, r: Rect) -> (RgbaImage, Rect) {
    let (w, h) = (im.width() as f64, im.height() as f64);
    let (x, y) = ((r[0] * w).ceil() as u32, (r[1] * h).ceil() as u32);
    let width = (((r[0] + r[2]) * w).floor() as u32)
        .min(im.width())
        .saturating_sub(x);
    let height = (((r[1] + r[3]) * h).floor() as u32)
        .min(im.height())
        .saturating_sub(y);
    let image = if width.max(height) > 1024 {
        let k = 1024. / width.max(height) as f64;
        crate::preview::region(
            im,
            [x, y, width, height],
            (k * width as f64).round().max(1.) as u32,
            (k * height as f64).round().max(1.) as u32,
        )
    } else {
        imageops::crop_imm(im, x, y, width, height).to_image()
    };
    (
        image,
        [
            x as f64 / w,
            y as f64 / h,
            width as f64 / w,
            height as f64 / h,
        ],
    )
}
pub(super) fn into_source(p: &Project, c: &Clip, t: i64, view: Rect, bbox: &Value) -> Result<Rect> {
    let rect = object_box(p, c, t, view, bbox)?;
    ensure!(rect[2] * rect[3] < 0.47, "字框过大，请框选一行");
    Ok(rect)
}
pub(super) fn object_box(p: &Project, c: &Clip, t: i64, view: Rect, bbox: &Value) -> Result<Rect> {
    let [l, u, r, b]: Rect = serde_json::from_value(bbox.clone())?;
    ensure!(
        l >= 0. && u >= 0. && r > l && b > u && r <= 1000. && b <= 1000.,
        "请用所见图像左上右下 0–1000 坐标"
    );
    let (w, h) = fit(p, p.asset(&c.asset)?);
    let placement = crate::coords::Placement::displayed(p, c, t)?;
    let mut rect = [1f64, 1., 0., 0.];
    for (a, b) in [(l, u), (l, b), (r, b), (r, u)] {
        let q = placement
            .source(crate::coords::CanvasPx([
                (view[0] + a * view[2] / 1000.) * p.width as f64,
                (view[1] + b * view[3] / 1000.) * p.height as f64,
            ]))
            .0;
        for k in 0..2 {
            rect[k] = rect[k].min(q[k].max(0.));
            rect[k + 2] = rect[k + 2].max(q[k].min(1.));
        }
    }
    rect[2] -= rect[0];
    rect[3] -= rect[1];
    ensure!(
        valid_rect(rect) && rect[2] * w as f64 >= 3. && rect[3] * h as f64 >= 4.,
        "选框超出片段，请在原画面内框选"
    );
    Ok(rect)
}

#[derive(Clone, Copy)]
struct Part {
    l: usize,
    t: usize,
    r: usize,
    b: usize,
    n: usize,
}
impl Part {
    fn union(self, p: Self) -> Self {
        Self {
            l: self.l.min(p.l),
            t: self.t.min(p.t),
            r: self.r.max(p.r),
            b: self.b.max(p.b),
            n: self.n + p.n,
        }
    }
    fn w(self) -> f64 {
        (self.r - self.l + 1) as f64
    }
    fn h(self) -> f64 {
        (self.b - self.t + 1) as f64
    }
}
fn lum(p: &image::Rgba<u8>) -> f64 {
    0.299 * p[0] as f64 + 0.587 * p[1] as f64 + 0.114 * p[2] as f64
}
// Infer polarity from connected components, not a particular ink color. Rate
// runs by centre, scale, vertical overlap, ink coverage and projected advance.
// Exclude nearby smaller superscripts and rules outside the requested word.
pub(crate) fn snap(im: &RgbaImage, r: Rect, reading: &str) -> Rect {
    let (sw, sh) = (im.width() as f64, im.height() as f64);
    let (ew, eh) = (r[2] * sw, r[3] * sh);
    let (cx, cy) = (r[0] * sw + ew * 0.5, r[1] * sh + eh * 0.5);
    let (ex, ey) = (ew * 0.96 + eh * 0.5, eh * 1.4);
    let (x, y) = ((cx - ex).max(0.).floor(), (cy - ey).max(0.).floor());
    let (w, h) = (
        ((cx + ex).min(sw) - x) as usize,
        ((cy + ey).min(sh) - y) as usize,
    );
    let (cx, cy) = (cx - x, cy - y);
    if w * h > 4_000_000 || w < 6 || h < 6 {
        return r;
    }
    let mut pix = Vec::with_capacity(w * h);
    let mut hist = [0u32; 256];
    for j in 0..h {
        for i in 0..w {
            let l = lum(im.get_pixel(x as u32 + i as u32, y as u32 + j as u32)) as u8;
            pix.push(l);
            if (i as f64 - cx).abs() <= ew * 0.64 && (j as f64 - cy).abs() <= eh * 0.7 {
                hist[l as usize] += 1;
            }
        }
    }
    let (mut n, mut v, mut score, mut cut) = (0., 0., 0., 128u8);
    let count = hist.iter().sum::<u32>() as f64;
    let sum = hist
        .iter()
        .enumerate()
        .map(|(k, &a)| a as f64 * k as f64)
        .sum::<f64>();
    for (k, &f) in hist.iter().enumerate() {
        n += f as f64;
        v += k as f64 * f as f64;
        if n < count * 0.035 || n > count * 0.965 {
            continue;
        }
        let a = v / n;
        let b = (sum - v) / (count - n);
        let s = (a - b).powi(2) * n * (count - n);
        if b - a > 18. && s > score {
            score = s;
            cut = ((a + b) * 0.5) as u8
        }
    }
    let mut best = (2.15, None);
    let letters = reading.chars().filter(|c| !c.is_whitespace()).count();
    // A model often returns the surrounding card (including its padding).
    // Separate hypotheses for the card, the strokes, and their midtones.
    // Prefer a coherent baseline over a dark component the size of the card.
    let advance: f64 = reading
        .chars()
        .map(|c| match c {
            '.' | ',' | ':' | 'i' | 'l' | 'I' | '!' | ' ' => 0.37,
            'M' | 'W' | 'm' | 'w' => 1.14,
            _ if c.is_ascii_digit() => 0.76,
            _ if c.is_ascii() => 0.9,
            _ => 1.05,
        })
        .sum();
    let mut cuts = vec![cut];
    if letters >= 2 {
        for q in [cut.saturating_sub(38), cut.saturating_add(38)] {
            if q > 15 && q < 242 {
                cuts.push(q)
            }
        }
    }
    for level in cuts {
        for white in [false, true] {
            let mut fg: Vec<_> = pix.iter().map(|&v| (v > level) == white).collect();
            let mut parts = vec![];
            let mut stack = vec![];
            for at in 0..fg.len() {
                if !fg[at] {
                    continue;
                }
                fg[at] = false;
                stack.push(at);
                let mut p = Part {
                    l: w,
                    t: h,
                    r: 0,
                    b: 0,
                    n: 0,
                };
                while let Some(i) = stack.pop() {
                    let (a, b) = (i % w, i / w);
                    p = p.union(Part {
                        l: a,
                        t: b,
                        r: a,
                        b,
                        n: 1,
                    });
                    for j in b.saturating_sub(1)..=(b + 1).min(h - 1) {
                        for k in a.saturating_sub(1)..=(a + 1).min(w - 1) {
                            if fg[j * w + k] {
                                fg[j * w + k] = false;
                                stack.push(j * w + k)
                            }
                        }
                    }
                }
                if p.n >= 3
                    && p.h() >= eh * 0.15
                    && p.h() <= eh * 2.
                    && p.w() <= ew * 1.55
                    && p.n as f64 >= eh * 0.32
                {
                    parts.push(p)
                }
            }
            if parts.len() > 256 {
                continue;
            }
            parts.sort_by_key(|c| c.l);
            for (i, &a) in parts.iter().enumerate() {
                let mut b = a;
                let mut run = 0usize;
                let mut baseline = 0.;
                let mut letter_height = 0.;
                for &q in &parts[i..] {
                    if q.l as f64 > b.r as f64 + eh * 0.65 {
                        break;
                    }
                    if q.t > b.b || q.b < b.t {
                        continue;
                    }
                    if run > 0 {
                        b = b.union(q)
                    }
                    run += 1;
                    baseline += ((q.b as f64) - (a.b as f64)).abs() / a.h();
                    letter_height += (q.h() / a.h()).ln().abs();
                    if b.w() > ew * 1.8 {
                        break;
                    }
                    if b.w() < ew * 0.35 || b.h() < eh * (if letters >= 2 { 0.21 } else { 0.37 }) {
                        continue;
                    }
                    let density = b.n as f64 / (b.w() * b.h());
                    if !(0.056..0.91).contains(&density) {
                        continue;
                    }
                    let dx = (0.5 * (b.l + b.r + 1) as f64 - cx) / ew;
                    let dy = (0.5 * (b.t + b.b + 1) as f64 - cy) / eh;
                    let mut loss = dx.abs() * 2.8
                        + dy.abs() * 2.2
                        + (b.w() / ew).ln().abs() * 0.91
                        + (b.h() / eh).ln().abs() * 0.83;
                    let ratio = (b.w() / b.h() / advance.max(0.3)).ln().abs();
                    loss += ratio * 0.55;
                    // The far edge of a crop often contributes a stripe of
                    // background with the opposite polarity of the label.
                    if (b.r + 1 == w && cx + ew * 0.5 < w as f64 - 3.)
                        || (b.l == 0 && cx - ew * 0.5 > 3.)
                    {
                        loss += 0.82;
                    }
                    if reading
                        .chars()
                        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
                    {
                        loss += ((b.h() / a.h()).ln() * 0.63).min(0.9)
                    }
                    if reading.is_ascii() && letters >= 2 {
                        let miss = run.abs_diff(letters) as f64 / letters as f64;
                        loss += miss.min(1.) * 1.06;
                        let scatter = (baseline + letter_height) / run as f64;
                        loss += scatter.min(1.) * 0.6;
                        if run == letters && scatter < 0.42 && ratio < 0.5 {
                            loss -= 0.48 + 0.28 * (letters as f64 / 5.).min(1.);
                        }
                    } else if letters > 1 && run == 1 {
                        loss += 0.55
                    }
                    if level != cut {
                        loss += 0.12
                    }
                    if loss < best.0 {
                        best = (loss, Some(b))
                    }
                }
            }
        }
    }
    if let Some(b) = best.1 {
        let mx = (b.h() * 0.025).clamp(1., 4.);
        let l = (x + b.l as f64 - mx).max(0.);
        let t = (y + b.t as f64 - mx).max(0.);
        return [
            l / sw,
            t / sh,
            (b.w() + 2. * mx).min(sw - l) / sw,
            (b.h() + 2. * mx).min(sh - t) / sh,
        ];
    }
    r
}

fn corr(a: &[f64], b: &[f64]) -> f64 {
    let (x, y) = (
        a.iter().sum::<f64>() / a.len() as f64,
        b.iter().sum::<f64>() / b.len() as f64,
    );
    let (mut aa, mut bb, mut ab) = (0., 0., 0.);
    for (&p, &q) in a.iter().zip(b) {
        let (l, r) = (p - x, q - y);
        aa += l * l;
        bb += r * r;
        ab += l * r;
    }
    if aa < a.len() as f64 * 50. {
        1.
    } else {
        ab / (aa * bb).sqrt().max(1.)
    }
}
/// Cache decoded observations in source time. Overlapping windows rescan
/// only the uncovered edges; cut detection still uses the exact new bounds.
#[derive(Clone)]
struct Observation {
    sig: Signature,
    gray: std::sync::Arc<[u8]>,
}
struct Strip {
    source: crate::dependency::Source,
    width: usize,
    data: std::collections::BTreeMap<i64, Observation>,
}
static STRIP: std::sync::Mutex<Option<Strip>> = std::sync::Mutex::new(None);
pub(crate) fn clear() {
    *STRIP.lock().unwrap() = None
}
fn observations(
    p: &Project,
    c: &Clip,
    first: i64,
    end: i64,
    w: usize,
    h: usize,
    mut check: impl FnMut() -> Result<()>,
) -> Result<Vec<Observation>> {
    let source = crate::dependency::Source::of(p, c)?;
    let (l, r) = c.source_window(first, end);
    let mut hits = std::collections::BTreeMap::new();
    if let Some(cache) = STRIP.lock().unwrap().as_ref()
        && cache.source == source
        && cache.width == w
    {
        hits.extend(cache.data.range(l..r).map(|(t, obs)| (*t, obs.clone())));
    }
    let asset = p.asset(&c.asset)?;
    let mut media = Media::linear();
    let mut added = vec![];
    // Decode in increasing source order, then put observations back in
    // presentation order. A hold shares its measurements across all repeats.
    let mut order = (first..end).map(|t| c.local(t)).collect::<Vec<_>>();
    if c.reversed() {
        order.reverse();
    }
    order.dedup();
    for (i, f) in order.into_iter().enumerate() {
        if i % 6 == 0 {
            check()?
        }
        if hits.contains_key(&f) {
            continue;
        }
        let im = media.get(&c.id, asset, f, p.rate(), w as u32, h as u32)?;
        let sig = Signature::new(&im);
        let gray = im
            .pixels()
            .map(|x| ((77 * x[0] as u16 + 150 * x[1] as u16 + 29 * x[2] as u16) >> 8) as u8)
            .collect::<Vec<u8>>()
            .into();
        let frame = Observation { sig, gray };
        added.push((f, frame.clone()));
        hits.insert(f, frame);
    }
    let frames = (first..end).map(|t| hits[&c.local(t)].clone()).collect();
    if !added.is_empty() {
        check()?;
        ensure!(
            source == crate::dependency::Source::of(p, c)?,
            "定位期间素材发生变化"
        );
        let mut store = STRIP.lock().unwrap();
        if store
            .as_ref()
            .is_none_or(|s| s.source != source || s.width != w)
        {
            *store = Some(Strip {
                source,
                width: w,
                data: Default::default(),
            });
        }
        let data = &mut store.as_mut().unwrap().data;
        data.extend(added);
        let mid = (l + r) / 2;
        let limit = (80usize << 20) / (w * h + 4352);
        while data.len() > limit {
            if mid - data.first_key_value().unwrap().0 > data.last_key_value().unwrap().0 - mid {
                data.pop_first();
            } else {
                data.pop_last();
            }
        }
    }
    Ok(frames)
}
/// Local-only shot index. Retain a bounded luma strip, so a request to
/// replace two readings on one source incurs a single linear decode.
pub(crate) struct Window {
    edit: Box<Clip>,
    first: i64,
    t: i64,
    at: i64,
    film_span: [i64; 2],
    motion_span: [i64; 2],
    w: usize,
    h: usize,
    /// Vertical pixels per horizontal pixel of a square in source space.
    aspect: f32,
    strip: Vec<std::sync::Arc<[u8]>>,
    pub span: [i64; 2],
}
impl Window {
    pub fn scan(p: &Project, c: &Clip, t: i64, check: impl FnMut() -> Result<()>) -> Result<Self> {
        Self::scan_near(p, c, t, false, check)
    }
    pub(crate) fn scan_near(
        p: &Project,
        c: &Clip,
        t: i64,
        preview: bool,
        check: impl FnMut() -> Result<()>,
    ) -> Result<Self> {
        ensure!(c.active(t), "请在片段内定位");
        let at = t;
        let edit = Box::new(Clip {
            id: c.id.clone(),
            asset: c.asset.clone(),
            start: c.start,
            len: c.len,
            offset: c.offset,
            warp: c.warp.clone(),
            ..Default::default()
        });
        // Measure the continuous exposures around the observed source frame,
        // independently of playback rate. Return only the visit under the head.
        let window = crate::evidence::Window::new(c, c.start, c.end())?;
        let t = edit.local(at);
        let c = &window.film;
        // A first look decodes at most 25 unique source exposures. Keep
        // the final scan's resolution so its strip cache inherits these.
        let full = p.rate().frames(8).min(640);
        let count = (t + full + 1).min(c.end()) - (t - full).max(c.start);
        let span = if preview { full.min(12) } else { full };
        let (l, h) = ((t - span).max(c.start), (t + span + 1).min(c.end()));
        let (w, hp) = if count > 640 { (272, 152) } else { (400, 232) };
        let (sw, sh) = fit(p, p.asset(&c.asset)?);
        let mut v = Self {
            span: [edit.start, edit.end()],
            edit,
            at,
            first: l,
            t,
            w,
            h: hp,
            aspect: hp as f32 * sw as f32 / (w as f32 * sh as f32),
            strip: vec![],
            film_span: [c.start, c.end()],
            motion_span: [c.start, c.end()],
        };
        if c.kind == "image" {
            return Ok(v);
        }
        let samples = observations(p, c, l, h, w, hp, check)?;
        let frames = samples
            .into_iter()
            .map(|o| {
                v.strip.push(o.gray);
                o.sig
            })
            .collect::<Vec<_>>();
        let (mut cuts, _) = shots(&frames, l);
        let k = cuts.partition_point(|&f| f <= t);
        // A foreground crossing a title is a layout change but need not
        // be an edit. Only the measured motion path can bridge this edge.
        v.motion_span = [cuts[k - 1], cuts[k]];
        Signature::layout_cuts(&frames, l, &mut cuts);
        let k = cuts.partition_point(|&f| f <= t);
        v.film_span = [cuts[k - 1], cuts[k]];
        v.span = v.at_head(v.film_span);
        Ok(v)
    }
    pub fn matches(&self, c: &Clip, t: i64) -> bool {
        let s = &self.edit;
        s.id == c.id
            && s.asset == c.asset
            && t == self.at
            && (c.start, c.len, c.offset) == (s.start, s.len, s.offset)
            && match (&s.warp, &c.warp) {
                (None, None) => true,
                (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
                _ => false,
            }
    }
    fn at_head(&self, [l, r]: [i64; 2]) -> [i64; 2] {
        self.edit
            .visits(l as f64 - 0.5, r as f64 - 0.5)
            .into_iter()
            .find(|&[a, b]| a <= self.at && self.at < b)
            .unwrap_or([self.at, self.at + 1])
    }
    pub(crate) fn estimate(&self, rect: Rect) -> ([i64; 2], bool) {
        if self.strip.is_empty() {
            return (self.span, false);
        }
        let scene = self.extent(Some(rect), &mut Vec::new());
        let open = self.open_edge(scene);
        (self.at_head(scene), open)
    }
    fn open_edge(&self, [a, b]: [i64; 2]) -> bool {
        let (l, h) = self.edit.source_window(self.edit.start, self.edit.end());
        a == self.first && a > l || b == self.first + self.strip.len() as i64 && b < h
    }
    /// A quick estimate is useful when opening a view. An actual edit
    /// continues any open edge on the original film, with the last matched
    /// frame as pivot and a half-window of context to check the join.
    pub fn resolve(
        &self,
        p: &Project,
        c: &Clip,
        static_box: Option<Rect>,
        mut check: impl FnMut() -> Result<()>,
    ) -> Result<[i64; 2]> {
        if self.strip.is_empty() {
            return Ok(self.span);
        }
        let film = crate::evidence::Window::new(c, c.start, c.end())?.film;
        let mut reference = vec![];
        let mut span = self.extent(static_box, &mut reference);
        let mut bounds = [self.first, self.first + self.strip.len() as i64];
        for side in 0..2 {
            while span[side] == bounds[side] && span[side] != [film.start, film.end()][side] {
                check()?;
                let pivot = span[side] - side as i64;
                let continuation = Self::scan(p, &film, pivot, &mut check)?;
                let next = continuation.extent(static_box, &mut reference);
                if next[0] > pivot || next[1] <= pivot || next[side] == span[side] {
                    break;
                }
                span[side] = next[side];
                bounds[side] = continuation.first + side as i64 * continuation.strip.len() as i64;
                std::thread::yield_now();
            }
        }
        Ok(self.at_head(span))
    }
    fn extent(&self, static_box: Option<Rect>, reference: &mut Vec<f64>) -> [i64; 2] {
        let [mut a, mut b] = self.film_span;
        let Some(r) = static_box else {
            return self.film_span;
        };
        let mut idx = Vec::with_capacity(32 * 14);
        // Store columns contiguously so a single digit can disagree even
        // when most of a long number is unchanged.
        for i in 0..32 {
            for j in 0..14 {
                let x = ((r[0] + r[2] * (i as f64 + 0.5) / 32.) * self.w as f64) as usize;
                let y = ((r[1] + r[3] * (j as f64 + 0.5) / 14.) * self.h as f64) as usize;
                idx.push(y.min(self.h - 1) * self.w + x.min(self.w - 1));
            }
        }
        let sample = |f: i64| {
            idx.iter()
                .map(|&i| self.strip[(f - self.first) as usize][i] as f64)
                .collect::<Vec<_>>()
        };
        if reference.is_empty() {
            *reference = sample(self.t)
        }
        let anchor = reference.as_slice();
        let ok = |f: i64| {
            let next = sample(f);
            corr(anchor, &next) >= 0.68
                && !anchor.chunks(112).zip(next.chunks(112)).any(|(x, y)| {
                    let delta = x.iter().zip(y).map(|(u, v)| (u - v).abs()).sum::<f64>() / 112.;
                    delta > 24. && corr(x, y) < 0.44
                })
        };
        a = (a..self.t).rev().find(|&f| !ok(f)).map_or(a, |f| f + 1);
        b = (self.t + 1..b).find(|&f| !ok(f)).unwrap_or(b);
        let [l, h] = crate::reading::local_span(
            &self.strip[(a - self.first) as usize..(b - self.first) as usize],
            self.w,
            self.h,
            r,
            (self.t - a) as usize,
        );
        [a + l as i64, a + h as i64]
    }
}
