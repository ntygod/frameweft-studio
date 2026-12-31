//! A local suggestion for one user-selected line. Read the raw source,
//! not the edited frame. No service request and no catalog writes.
use super::{Media, Project, WinOcr};
use crate::{
    homography::{H, size, sized},
    plane::{self, Quad},
};
use anyhow::{Result, ensure};
use image::{GrayImage, Luma, RgbaImage, imageops};
use serde_json::{Value, json};

/// Different squashes, scales and contrast levels share a single call to
/// the installed recognizer. Rows are independent interpretations of one
/// line, not independent samples of the word in the scene.
const ROWS: [(u32, f32, f32); 9] = [
    (38, 1., 1.7),
    (56, 1.12, 1.7),
    (44, 1.42, 1.),
    (60, 1.55, 1.7),
    (42, 1., 0.),
    (56, 1.8, 1.7),
    (56, 2.1, 0.),
    (70, 2.55, 1.),
    (52, 3., 1.7),
];
const PITCH: u32 = 114;

fn quantile(bins: &[u32; 256], q: f32) -> u8 {
    let mut count = (q * bins.iter().sum::<u32>() as f32) as u32;
    for (i, &n) in bins.iter().enumerate() {
        if n > count {
            return i as u8;
        }
        count -= n;
    }
    255
}

fn rectify(frame: &RgbaImage, q: Quad) -> Option<(GrayImage, f32, bool)> {
    let q = sized(q, frame.width() as f32, frame.height() as f32);
    let [w, h] = size(q);
    if w < 6. || h < 5. {
        return None;
    }
    let projection = H::new(q);
    let k = (1200. / w).min(176. / h).min(1.);
    let (tw, th) = (
        (w * k).round().max(6.) as u32,
        (h * k).round().max(5.) as u32,
    );
    let mut hist = [0u32; 256];
    let mut edge = [0u32; 256];
    let mut missing = Vec::new();
    let mut im = GrayImage::from_fn(tw, th, |x, y| {
        let [u, v] = projection.at(
            (2 * x + 1) as f32 / tw as f32 - 1.,
            (2 * y + 1) as f32 / th as f32 - 1.,
        );
        // Off-camera cells contain no evidence. Replicating a bright
        // last scanline would invent vertical strokes in the OCR input.
        if !(0.0..frame.width() as f32).contains(&u) || !(0.0..frame.height() as f32).contains(&v) {
            missing.push((x, y));
            return Luma([0]);
        }
        let [r, g, b] = crate::ocr::rgb(frame, [u, v]);
        let l = (0.299 * r + 0.587 * g + 0.114 * b).round() as u8;
        hist[l as usize] += 1;
        if x < 3 || x + 3 >= tw || y < 3 || y + 3 >= th {
            edge[l as usize] += 1;
        }
        Luma([l])
    });
    let (lo, hi) = (quantile(&hist, 0.08) as f32, quantile(&hist, 0.94) as f32);
    if hi - lo < 7. {
        return None;
    }
    let invert = (quantile(&edge, 0.5) as f32) < 0.5 * (lo + hi);
    for p in im.as_mut() {
        let v = ((*p as f32 - lo) * 255. / (hi - lo)).round() as u8;
        *p = if invert { 255 - v } else { v };
    }
    for &(x, y) in &missing {
        im[(x, y)] = Luma([255]);
    }
    // A crop of amplified grain can look like a dense line of strokes to
    // the recognizer. At normal letter sizes coherent strokes are much
    // smoother along columns, even after contrast normalization.
    if th >= 32 {
        let roughness: u32 = im
            .iter()
            .zip(im.iter().skip(tw as usize))
            .map(|(a, b)| a.abs_diff(*b) as u32)
            .sum();
        if roughness > 42 * tw * (th - 1) {
            return None;
        }
    }
    Some((im, w / h, !missing.is_empty()))
}

// Italics may remain after the perspective warp. Keep the original
// crop as well, because the measured direction may belong to a decoration.
fn upright(im: &GrayImage) -> Option<GrayImage> {
    let (w, h) = im.dimensions();
    let stride = w as usize;
    let data = im.as_raw();
    let mut slopes = Vec::new();
    for y in 1..h as usize - 1 {
        for i in y * stride + 1..(y + 1) * stride - 1 {
            let dx = data[i + 1] as f32 - data[i - 1] as f32;
            let dy = data[i + stride] as f32 - data[i - stride] as f32;
            if dx.abs() > 44. && dy.abs() < 0.65 * dx.abs() {
                slopes.push(dy / dx);
            }
        }
    }
    let n = slopes.len() / 2;
    if n < 24 {
        return None;
    }
    let slope = *slopes.select_nth_unstable_by(n, f32::total_cmp).1;
    if slope.abs() < 0.18 {
        return None;
    }
    Some(GrayImage::from_fn(w, h, |x, y| {
        let u = x as f32 - slope * (y as f32 - 0.5 * (h - 1) as f32);
        if !(0.0..(w - 1) as f32).contains(&u) {
            return Luma([255]);
        }
        let k = u.fract();
        let i = y as usize * stride + u as usize;
        Luma([((1. - k) * data[i] as f32 + k * data[i + 1] as f32).round() as u8])
    }))
}

struct Cells {
    ends: Vec<usize>,
    pad: usize,
}

// When the width of a character has fallen far below its height, even a
// near-white gap can close under the lens blur. Check for a *regular* set
// of valleys, then open those gaps in a few OCR variants. Don't cut at
// the low-ink centre of a single glyph, or change the editable artwork.
fn cells(im: &GrayImage) -> Option<Cells> {
    let (w, h) = (im.width() as usize, im.height() as usize);
    if h < 15 || w < 20 || w > 5 * h {
        return None;
    }
    let mut white = vec![0.; w];
    for row in im.as_raw().chunks_exact(w) {
        for (x, &v) in row.iter().enumerate() {
            white[x] += v as f32 / h as f32;
        }
    }
    let r = (h as f32 * 0.13).round().max(3.) as usize;
    let valley = |v: &[f32]| v.iter().copied().fold(255., f32::min);
    let gaps = (3..w - 3)
        .filter(|&x| {
            let p = white[x];
            (125.0..230.).contains(&p)
                && white[x - 2..x].iter().all(|&v| v < p)
                && white[x + 1..x + 3].iter().all(|&v| v <= p)
                && p - valley(&white[x.saturating_sub(r)..x])
                    .max(valley(&white[x + 1..w.min(x + r + 1)]))
                    > 33.
        })
        .map(|x| x as f32 + 0.5)
        .collect::<Vec<_>>();
    let n = gaps.len() as f32;
    if n < 3. {
        return None;
    }
    let mid = (n - 1.) * 0.5;
    let step = gaps
        .iter()
        .enumerate()
        .map(|(i, &x)| (i as f32 - mid) * x)
        .sum::<f32>()
        * 12.
        / (n * (n * n - 1.));
    let first = gaps.iter().sum::<f32>() / n - mid * step;
    let end = w as f32 - first - 2. * mid * step;
    let gap = |i: usize| first + i as f32 * step;
    if !(4.0..h as f32 * 0.51).contains(&step)
        || [first, end]
            .iter()
            .any(|&p| !(0.7..1.9).contains(&(p / step)))
        || gaps
            .iter()
            .enumerate()
            .any(|(i, &x)| (x - gap(i)).abs() > 0.23 * step)
    {
        return None;
    }
    let pad = (step * 0.2).round() as usize;
    let ends = (0..gaps.len())
        .map(|i| gap(i).round() as usize)
        .chain([w])
        .collect();
    Some(Cells { ends, pad })
}

fn separate(im: &GrayImage, cells: &Cells) -> GrayImage {
    let (w, h) = (im.width() as usize, im.height() as usize);
    let pad = cells.pad;
    let width = w + pad * (cells.ends.len() - 1);
    let mut out = GrayImage::from_pixel(width as u32, h as u32, Luma([255]));
    for (src, dst) in im
        .as_raw()
        .chunks_exact(w)
        .zip(out.as_mut().chunks_exact_mut(width))
    {
        let mut start = 0;
        for (i, &end) in cells.ends.iter().enumerate() {
            dst[start + i * pad..end + i * pad].copy_from_slice(&src[start..end]);
            start = end;
        }
    }
    out
}

// Large, clean gutters are already separating the glyphs. Stretching
// them threefold turns a single word into isolated, ambiguous symbols.
fn broad_gaps(im: &GrayImage) -> bool {
    let (w, h) = im.dimensions();
    if h < 20 || w < 48 {
        return false;
    }
    let mut spaces = 0;
    let mut count = 0;
    let mut run = 0;
    for x in 0..w {
        let ink = (0..h).filter(|&y| im[(x, y)][0] < 128).count() as u32;
        if ink * 16 < h {
            run += 1;
            continue;
        }
        if run * 9 >= h && x > run {
            spaces += run;
            count += 1;
        }
        run = 0;
    }
    count >= 3 && spaces * 6 > w
}

fn sheet(source: &GrayImage, aspect: f32, cells: Option<&Cells>) -> (GrayImage, [u32; ROWS.len()]) {
    let straight = upright(source);
    let spaced = cells.map(|cells| separate(source, cells));
    let mut widths = ROWS.map(|(h, k, _)| (h as f32 * k * aspect).round().clamp(8., 1184.) as u32);
    let mut detail = None;
    if let Some(v) = &spaced {
        let gain = aspect * v.width() as f32 / source.width() as f32;
        for (i, scale) in (3..ROWS.len()).zip([1.6, 2.0, 2.2, 2.5, 2.8, 3.2]) {
            widths[i] = (ROWS[i].0 as f32 * scale * gain).round().min(1184.) as u32;
        }
    } else {
        // On a long row, extreme widening breaks ideographs up into
        // radicals. A short line in perspective still needs wider trials.
        let trials = if broad_gaps(source) {
            Some([0.88, 1.23, 0.97, 1.08])
        } else if aspect >= 3.5 {
            Some([0.81, 0.91, 1.17, 1.27])
        } else {
            // Keep the first three votes on the original signal. The
            // expanded trials benefit from separating close thin strokes
            // before interpolation stretches their blur into a single bar.
            detail = Some(imageops::unsharpen(source, 1.25, 8));
            None
        };
        if let Some(scales) = trials {
            for (i, scale) in (5..ROWS.len()).zip(scales) {
                widths[i] = (ROWS[i].0 as f32 * scale * aspect).round().clamp(8., 1184.) as u32;
            }
        }
    }
    let width = widths.iter().max().unwrap() + 72;
    let mut paper = GrayImage::from_pixel(width, PITCH * ROWS.len() as u32, Luma([255]));
    for (i, (h, _, contrast)) in ROWS.into_iter().enumerate() {
        let w = widths[i];
        let opened = spaced.as_ref().filter(|_| i >= 3);
        let sample = opened
            .or_else(|| detail.as_ref().filter(|_| i >= 3))
            .or_else(|| straight.as_ref().filter(|_| i < 4))
            .unwrap_or(source);
        let mut row = imageops::resize(sample, w, h, imageops::FilterType::CatmullRom);
        for v in row.as_mut() {
            *v = if opened.is_some() && i % 2 == 0 {
                ((*v as f32 - 90.) * 3. + 90.).round() as u8
            } else if contrast == 0. {
                if *v >= 124 { 255 } else { 0 }
            } else {
                ((*v as f32 - 40.) * contrast + 40.).round() as u8
            };
        }
        imageops::replace(
            &mut paper,
            &row,
            ((width - w) / 2) as i64,
            (i as u32 * PITCH + (PITCH - h) / 2) as i64,
        );
    }
    (paper, widths)
}

pub fn read(p: &Project, id: &str, t: i64, quad: Quad) -> Result<Value> {
    let c = p.clip(id)?;
    ensure!(
        c.active(t) && !c.hidden && matches!(c.kind.as_str(), "video" | "image"),
        "请在原片中选一行文字"
    );
    let frame = Media::default().source(p, c, t)?;
    suggest(&frame, quad)
}

// WinRT word padding shrinks the visible gap, especially for
// condensed Latin words. Keep CJK punctuation except within numbers.
fn join(parts: &[(String, windows::Foundation::Rect)], i: usize, stretch: f32) -> String {
    let h = ROWS[i].0;
    let scale = h as f32 * stretch;
    let mut text = String::new();
    let mut last = 0.;
    for (index, (word, r)) in parts.iter().enumerate() {
        let prev = text.chars().next_back();
        let next = parts.get(index + 1).and_then(|v| v.0.chars().next());
        let digit = prev.is_some_and(|c| c.is_ascii_digit());
        let letters = prev.is_some_and(|c| c.is_ascii_alphanumeric())
            || word.starts_with(|c: char| c.is_ascii_alphanumeric());
        let space = if !word.starts_with(char::is_alphanumeric)
            || !prev.is_some_and(char::is_alphanumeric)
        {
            0.23
        } else if !letters || digit && word.starts_with(|c: char| c.is_ascii_digit()) {
            0.205
        } else {
            0.13
        };
        if index > 0 && (r.X - last) / scale > space {
            text.push(' ');
        }
        let below = r.Y + r.Height * 0.5 > (i as f32 + 0.5) * PITCH as f32 + 0.19 * h as f32;
        let between = digit && next.is_some_and(|c| c.is_ascii_digit());
        match word.trim() {
            "·" if below && between => text.push('.'),
            "一" if prev.is_some_and(|c| c.is_ascii_alphanumeric())
                && next.is_some_and(|c| c.is_ascii_alphanumeric())
                && r.Height < 0.18 * h as f32
                && r.Width < 0.5 * scale =>
            {
                text.push('-')
            }
            "：" if between => text.push(':'),
            "％" if digit => text.push('%'),
            s => text.push_str(s),
        }
        last = r.X + r.Width;
    }
    text
}

#[derive(Default)]
struct Guess {
    text: String,
    votes: u32,
    rank: f32,
}

// When OCR disagrees about just one tabular digit, the shared strokes
// dominate a whole-line comparison. Vote on that cell at source resolution.
fn compare_cell(source: &GrayImage, cells: &Cells, items: &mut [Guess]) {
    let [a, b, ..] = items else { return };
    let n = cells.ends.len();
    if b.votes < 2
        || a.votes > b.votes * 2
        || [&a.text, &b.text]
            .iter()
            .any(|t| t.len() != n || !t.bytes().all(|c| c.is_ascii_digit()))
    {
        return;
    }
    let mut changes = a
        .text
        .bytes()
        .zip(b.text.bytes())
        .enumerate()
        .filter(|(_, (x, y))| x != y);
    let Some((idx, (x, y))) = changes.next() else {
        return;
    };
    if changes.next().is_some() {
        return;
    }
    let right = cells.ends[idx];
    let left = if idx > 0 { cells.ends[idx - 1] } else { 0 };
    let width = source.width() as usize;
    let rows = source.as_raw().chunks_exact(width);
    let ink = |row: &[u8]| row.iter().map(|&v| v as usize).sum::<usize>() < 205 * width;
    let top = rows.clone().position(ink).unwrap_or(0);
    let bottom = rows
        .rev()
        .position(ink)
        .map_or(0, |i| source.height() as usize - i);
    if bottom <= top + 10 || right - left < 5 {
        return;
    }
    let mut crop = imageops::crop_imm(
        source,
        left as u32,
        top as u32,
        (right - left) as u32,
        (bottom - top) as u32,
    )
    .to_image();
    imageops::invert(&mut crop);
    let [first, second] = [x, y].map(|d| crate::typography::digit_evidence(&crop, char::from(d)));
    if second > 0.5 && second > first + 0.08 {
        items.swap(0, 1);
    }
}

pub fn suggest(frame: &RgbaImage, quad: Quad) -> Result<Value> {
    ensure!(plane::valid(quad), "请检查文字四角");
    let empty = |status: &str| json!({"status":status,"candidates":[],"variants":0});
    let Some((source, aspect, clipped)) = rectify(frame, quad) else {
        return Ok(empty("no_contrast"));
    };
    let Ok((_guard, engine)) = WinOcr::open() else {
        return Ok(empty("unavailable"));
    };
    let cells = cells(&source);
    let (im, widths) = sheet(&source, aspect, cells.as_ref());
    let bitmap = WinOcr::bitmap(im.as_raw(), im.width(), im.height())?;
    let result = engine.RecognizeAsync(&bitmap)?.get()?;
    let mut rows: [Guess; ROWS.len()] = std::array::from_fn(|_| Guess::default());
    for line in result.Lines()? {
        let (mut left, mut right, mut middle) = (f32::MAX, 0f32, 0f32);
        let mut parts = Vec::new();
        for word in line.Words()? {
            let r = word.BoundingRect()?;
            let text = word.Text()?.to_string();
            if text.trim().is_empty() {
                continue;
            }
            left = left.min(r.X);
            right = right.max(r.X + r.Width);
            middle += r.Y + 0.5 * r.Height;
            parts.push((text, r));
        }
        if parts.is_empty() {
            continue;
        }
        let i = (middle / (PITCH as f32 * parts.len() as f32)) as usize;
        let Some(row) = rows.get_mut(i) else { continue };
        let w = widths[i] as f32;
        let fraction = (right - left) / w;
        if fraction < 0.46 || fraction > 1.16 {
            continue;
        }
        let h = ROWS[i].0;
        let stretch = w / (h as f32 * aspect);
        let text = join(&parts, i, stretch);
        let chars = text.chars().count();
        let letters = text.chars().filter(|p| p.is_alphanumeric()).count();
        if chars > 120 || letters == 0 {
            continue;
        }
        let cjk = text
            .chars()
            .filter(|&p| ('\u{3400}'..='\u{9fff}').contains(&p))
            .count();
        let mut rank = fraction.min(1.);
        if cjk > 0 {
            // Separating the two halves of a glyph can give a confident
            // reading of two radicals on extremely widened rows.
            let ratio = w / (h as f32 * letters as f32);
            rank *= (1. - (ratio - 1.).abs() * 0.6).clamp(0.1, 1.);
            if stretch > 1.8 {
                rank *= 0.25;
            }
        }
        if chars > letters + text.matches(' ').count() {
            rank *= 0.82;
        }
        if rank > row.rank {
            *row = Guess {
                text,
                rank,
                votes: 1,
            };
        }
    }
    let mut items = Vec::<Guess>::new();
    for row in rows.into_iter().filter(|r| r.votes > 0) {
        if let Some(item) = items.iter_mut().find(|v| v.text == row.text) {
            item.votes += 1;
            item.rank += row.rank;
        } else {
            items.push(row);
        }
    }
    items.sort_by(|a, b| b.rank.total_cmp(&a.rank));
    let language = engine.RecognizerLanguage()?.LanguageTag()?.to_string();
    let Some(best) = items.first() else {
        return Ok(
            json!({"status":"no_text","language":language,"variants":ROWS.len(),"candidates":[]}),
        );
    };
    let status = if !clipped
        && best.votes >= 3
        && !best.text.chars().any(char::is_numeric)
        && !items.get(1).is_some_and(|v| v.rank > best.rank * 0.55)
    {
        "agreement"
    } else {
        "review"
    };
    let threshold = best.rank * 0.28;
    items.truncate(3);
    items.retain(|r| r.rank >= threshold);
    // Whole-line silhouettes help with split or merged glyphs. They are
    // unreliable for a single change of case on a blurry, moving sign.
    if status == "review"
        && items[0].votes >= 2
        && items
            .iter()
            .skip(1)
            .any(|v| v.text.chars().count() != items[0].text.chars().count())
        && items.iter().all(|v| v.text.chars().count() <= 36)
        && let Some(fit) = crate::typography::letter_evidence(frame, quad)
    {
        // Only break a tie. Lack of a close installed font is not
        // evidence against a reading. Keep all alternatives for review.
        for item in &mut items {
            let value = fit(&item.text);
            item.rank *= 1. + (value - 0.45).max(0.) * 3.;
        }
        items.sort_by(|a, b| b.rank.total_cmp(&a.rank));
    }
    if status == "review"
        && let Some(cells) = cells
    {
        compare_cell(&source, &cells, &mut items);
    }
    let candidates = items
        .iter()
        .map(|r| json!({"text":r.text,"votes":r.votes}))
        .collect::<Vec<_>>();
    Ok(json!({"status":status,"language":language,
        "variants":ROWS.len(),"candidates":candidates,"clipped":clipped}))
}
