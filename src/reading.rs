//! Find a timed track per appearance. No glyph recognizer is run here.
//! The editable document only gets a Catalog after transcription/review.
use crate::{
    blueprint::{Signature, shots},
    media::Media,
    model::*,
    plane::Quad,
};
use anyhow::{Context, Result, ensure};
use rayon::prelude::*;
use serde_json::{Value, json};
#[path = "ink.rs"]
pub(crate) mod ink;
use ink::Band;

pub type R = [f64; 4];
struct Frame {
    gray: Vec<u8>,
    lines: Vec<Band>,
}
type Hits = Vec<(usize, Band)>;
#[derive(serde::Serialize, serde::Deserialize)]
struct Row {
    animation: Value,
    t: i64,
    start: i64,
    end: i64,
    shot: usize,
    band: Band,
    path: Vec<(i64, Quad)>,
    quality: f32,
    moving: bool,
}
fn median(mut a: Vec<f32>) -> f32 {
    let j = a.len() / 2;
    *a.select_nth_unstable_by(j, f32::total_cmp).1
}
fn stitch(frames: &[Frame], first: usize, end: usize) -> Vec<Hits> {
    let mut tracks: Vec<Hits> = vec![];
    let mut active = Vec::<usize>::new();
    for (i, f) in frames.iter().enumerate().take(end).skip(first) {
        active.retain(|&n| i - tracks[n].last().unwrap().0 <= 5);
        for line in &f.lines {
            if line.strength < 10. || line.w < 18. || line.w < 1.23 * line.h || line.h < 7. {
                continue;
            }
            // Suppress fragments and offset strokes inside a stronger hypothesis.
            if f.lines
                .iter()
                .take_while(|a| a.strength > line.strength)
                .any(|g| {
                    let dy = (line.y - g.y - (line.x - g.x) * g.slope).abs();
                    let dx = (line.x - g.x).abs();
                    dy < g.h * 0.63 && dx + line.w * 0.32 < g.w * 0.55 && g.w > line.w * 0.8
                })
            {
                continue;
            }
            let mut best = (0.37, None);
            for &n in &active {
                let (previous, q) = tracks[n].last().unwrap();
                let gap = i - *previous;
                if gap == 0
                    || line.light != q.light
                    || (line.slope - q.slope).abs() > 0.15
                    || (line.y - q.y).abs() > q.h * 0.48 * gap.min(2) as f32
                    || line.w.min(q.w) < line.w.max(q.w) * 0.69
                    || line.h.min(q.h) < line.h.max(q.h) * 0.53
                {
                    continue;
                }
                let score = line.overlap(q) - 0.016 * (gap - 1) as f32;
                if score > best.0 {
                    best = (score, Some(n))
                }
            }
            let n = best.1.unwrap_or_else(|| {
                active.push(tracks.len());
                tracks.push(vec![]);
                tracks.len() - 1
            });
            tracks[n].push((i, line.clone()));
        }
    }
    tracks
}

fn grays(im: &image::RgbaImage) -> Vec<u8> {
    im.as_raw()
        .chunks_exact(4)
        .map(|p| ((p[0] as u32 * 77 + p[1] as u32 * 150 + p[2] as u32 * 29) >> 8) as u8)
        .collect()
}
/// Use fixed geometry for each track when testing for changes; otherwise a
/// 1px fluctuation in the outer bounds appears to change every letter.
fn sample(a: &[u8], w: usize, h: usize, b: &Band) -> Vec<u8> {
    let n = ((b.w / b.h * 24.).round() as usize).clamp(24, 768);
    let mut v = Vec::with_capacity(24 * n);
    let unit = 1. / (1. + b.slope * b.slope).sqrt();
    for j in 0..24 {
        let dy = ((j as f32 + 0.5) / 24. - 0.5) * b.h;
        for i in 0..n {
            let dx = ((i as f32 + 0.5) / n as f32 - 0.5) * b.w;
            let x = (b.x + (dx - b.slope * dy) * unit - 0.5).clamp(0., w as f32 - 1.01);
            let y = (b.y + (dy + b.slope * dx) * unit - 0.5).clamp(0., h as f32 - 1.01);
            let k = y as usize * w + x as usize;
            let (u, d) = (x.fract(), y.fract());
            let p = a[k] as f32 * (1. - u) + a[k + 1] as f32 * u;
            let q = a[k + w] as f32 * (1. - u) + a[k + w + 1] as f32 * u;
            let val = (p * (1. - d) + q * d - b.tone).abs();
            v.push((255. - (val - 23.) * 3.2).clamp(0., 255.) as u8);
        }
    }
    v
}
/// Return average disagreement and the peak local disagreement after
/// alignment. A changed fraction digit can occupy under 1% of the whole row.
fn distance(a: &[u8], b: &[u8]) -> (f32, f32) {
    let (w, g) = (a.len() / 24, b.len() / 24);
    let mut cols = [0f32; 768];
    for j in 0..24 {
        for i in 0..w {
            let x = i * g / w;
            let d = a[j * w + i].abs_diff(b[j * g + x]) as f32;
            cols[i] += (d - 16.).max(0.);
        }
    }
    let mut sum = 0f32;
    let mut peak = 0f32;
    let mut area = 0.;
    for i in 0..w {
        area += cols[i];
        sum += cols[i];
        if i >= 12 {
            sum -= cols[i - 12]
        }
        peak = peak.max(sum)
    }
    (area / (239. * 24. * w as f32), peak / (239. * 24. * 12.))
}
// A broad, low-contrast band can enter and leave a moving line without
// substituting letters. Require both transitions and a matching reveal.
fn covered_band(clear: &[u8], hidden: &[u8]) -> bool {
    let w = clear.len() / 24;
    if w < 48 || clear.len() != hidden.len() {
        return false;
    }
    let variance = |row: &[u8], x: usize| {
        let mut s = 0.;
        let mut q = 0.;
        for j in 0..24 {
            for &v in &row[j * w + x..j * w + x + 6] {
                s += v as f32;
                q += (v as f32).powi(2);
            }
        }
        (q - s * s / 144.) / 144.
    };
    let mut run = 0;
    for i in (0..=w - 6).step_by(6) {
        let a = variance(clear, i);
        let b = variance(hidden, i);
        if a > 290. && b < (a * 0.30).min(300.) {
            run += 6;
            if run >= 18.max(w / 10) {
                return true;
            }
        } else {
            run = 0;
        }
    }
    false
}

fn substitutions(
    profiles: &[Vec<u8>],
    changes: &[(f32, f32)],
    moving: bool,
    floor: f32,
) -> Vec<usize> {
    let mut cuts = Vec::new();
    for (i, &(avg, peak)) in changes.iter().enumerate() {
        let j = i + 1;
        if peak < 0.078 + floor * 1.36 || peak < avg * 1.75 + 0.025 && avg < 0.22 {
            continue;
        }
        // Ignore a global dissolve or illumination pulse. Small glyph
        // substitutions change only a local block of the row.
        if !moving && peak < avg * 1.9 && (j < 9 || j + 9 > profiles.len()) {
            continue;
        }
        if j < 2 || j + 2 > profiles.len() {
            continue;
        }
        let (past, future) = (
            distance(&profiles[j - 2], &profiles[j - 1]),
            distance(&profiles[j], &profiles[j + 1]),
        );
        let persist = distance(&profiles[j - 2], &profiles[j + 1]);
        if peak > past.1.max(future.1) * 1.25 + 0.024 && persist.1 > peak * 0.6 {
            cuts.push(j)
        }
    }

    if moving && cuts.len() >= 2 {
        let mut i = 0;
        while i + 1 < cuts.len() {
            let (a, b) = (cuts[i], cuts[i + 1]);
            // A moving background can change broadly during the gap. A
            // persistent changed glyph is local, and remains a peak after
            // subtracting that floor. Require a much closer reveal than
            // either transition even on a high-motion background.
            let (avg, peak) = distance(&profiles[a - 1], &profiles[b]);
            let edge = changes[a - 1].1.min(changes[b - 1].1);
            if avg < 0.075
                && peak < (0.08 + 2. * avg + floor).min(0.22)
                && peak - avg < edge * 0.50 + floor
                && covered_band(&profiles[a - 1], &profiles[a])
                && covered_band(&profiles[b], &profiles[b - 1])
            {
                cuts.drain(i..i + 2);
            } else {
                i += 1;
            }
        }
    }
    cuts
}
// The Assistant's thumbnail strip is already in memory. A full-line
// correlation can miss a change to one decimal digit. Test the same
// persistent local changes as the full-size detector on normalised luma.
pub(crate) fn local_span(
    frames: &[std::sync::Arc<[u8]>],
    w: usize,
    h: usize,
    r: R,
    t: usize,
) -> [usize; 2] {
    if frames.len() < 4 || r[3] * (h as f64) < 4.0 {
        return [0, frames.len()];
    }
    let n = ((r[2] * w as f64 / (r[3] * h as f64) * 24.).round() as usize).clamp(24, 768);
    let mut indices = Vec::with_capacity(n * 24);
    for j in 0..24 {
        for i in 0..n {
            let x = ((r[0] + r[2] * (i as f64 + 0.5) / n as f64) * w as f64) as usize;
            let y = ((r[1] + r[3] * (j as f64 + 0.5) / 24.) * h as f64) as usize;
            indices.push(y.min(h - 1) * w + x.min(w - 1));
        }
    }
    let mut tone: Vec<u8> = indices.iter().map(|&i| frames[t][i]).collect();
    tone.sort_unstable();
    let black = tone[tone.len() / 12] as f32;
    let white = tone[11 * tone.len() / 12] as f32;
    if white - black < 32. {
        return [0, frames.len()];
    }
    let gain = (255. / (white - black)).min(2.);
    let lut: [u8; 256] = std::array::from_fn(|i| ((i as f32 - black) * gain).clamp(0., 255.) as u8);
    let profiles: Vec<Vec<u8>> = frames
        .iter()
        .map(|im| indices.iter().map(|&i| lut[im[i] as usize]).collect())
        .collect();
    profile_span(&profiles, t, false)
}
pub(crate) fn profile_span(profiles: &[Vec<u8>], t: usize, moving: bool) -> [usize; 2] {
    let (mut a, mut b) = (0, profiles.len());
    let changes: Vec<_> = profiles
        .windows(2)
        .map(|r| distance(&r[0], &r[1]))
        .collect();
    let floor = median(changes.iter().map(|v| v.1).collect());
    for j in substitutions(profiles, &changes, moving, floor) {
        if j <= t {
            a = j
        } else {
            b = j;
            break;
        }
    }
    [a, b]
}
fn middle_edge(hits: &Hits, side: f32) -> f32 {
    median(hits.iter().map(|(_, b)| b.x + side * b.w).collect())
}
fn resolve(
    hits: &Hits,
    frames: &[Frame],
    w: usize,
    h: usize,
    shot: usize,
    origin: i64,
) -> Vec<Row> {
    let n = hits.len();
    let first = hits[0].0;
    let end = hits.last().unwrap().0 + 1;
    let mut out = vec![];
    if frames.len() == 1 && n == 1 {
        let mut band = hits[0].1.clone();
        band.mask = sample(&frames[0].gray, w, h, &band);
        if band.strength > 16. {
            out.push(Row {
                animation: Value::Null,
                t: origin,
                start: origin,
                end: origin + 1,
                shot,
                quality: band.strength,
                band,
                path: vec![],
                moving: false,
            });
        }
        return out;
    }
    if n < 2 || n * 2 < end - first {
        return out;
    }
    let middle = |f: fn(&Band) -> f32| median(hits.iter().map(|(_, b)| f(b)).collect());
    let quality = middle(|q| q.strength);
    if quality < 15.8 || (quality < 18. && n < 5) {
        return out;
    }
    let mut anchor = hits[n / 2].1.clone();
    anchor.h = middle(|q| q.h);
    anchor.w = middle(|q| q.w);
    anchor.x = middle(|q| q.x);
    anchor.y = middle(|q| q.y);
    anchor.slope = middle(|q| q.slope);
    anchor.tone = middle(|q| q.tone);
    if anchor.w < anchor.h * 1.68 && quality < 20. {
        return out;
    }
    if anchor.slope.abs() < 0.07 && anchor.w / anchor.h < 6. && n >= 5 {
        // Tighten the baseline with independent projection evidence.
        let frame = &frames[hits[n / 2].0];
        let energy = |s: f32| {
            let mut q = anchor.clone();
            q.slope = s;
            let m = sample(&frame.gray, w, h, &q);
            let k = m.len() / 24;
            m.chunks_exact(k)
                .map(|r| (r.iter().map(|&v| v as f32).sum::<f32>()).powi(2))
                .sum::<f32>()
        };
        if energy(0.) >= energy(anchor.slope) * 0.965 {
            anchor.slope = 0.
        }
    }
    let path = |j: usize| {
        let k = hits.partition_point(|v| v.0 < j).min(n - 1);
        let prev = k.saturating_sub(1);
        let a = &hits[prev];
        let b = &hits[k];
        let s = (j - a.0) as f32 / (b.0 - a.0).max(1) as f32;
        let point = |f: fn(&Band) -> f32| f(&a.1) * (1. - s) + f(&b.1) * s;
        (point(|q| q.x), point(|q| q.y))
    };
    let center = |l: usize, r: usize| {
        let x = median(hits[l..r].iter().map(|o| o.1.x).collect());
        let y = median(hits[l..r].iter().map(|o| o.1.y).collect());
        (x, y)
    };
    // An isolated final letter may fuse to its shadow. Avoid measuring
    // a changing width as translation. Estimate the stable core from
    // interior observations; reserve lead-in and tail for fade analysis.
    let k = (n / 7).clamp(1, 7);
    let trim = if n > 14 { n / 5 } else { 0 };
    let (ax, ay) = center(trim, trim + k);
    let (bx, by) = center(n - trim - k, n - trim);
    let motion = (ax - bx).hypot(ay - by);
    let dispersion = middle(|q| q.w);
    let varying_width = hits
        .iter()
        .filter(|(_, q)| (q.w - dispersion).abs() > dispersion * 0.075)
        .count();
    let fixed_edge = |side: f32| {
        let edge = middle_edge(hits, side);
        hits.iter()
            .filter(|(_, b)| (b.x + b.w * side - edge).abs() < 2.)
            .count()
            * 5
            >= n * 4
    };
    let mut moving = motion > 4.5;
    if varying_width > 0 && (fixed_edge(-0.5) || fixed_edge(0.5)) {
        moving = false;
        if fixed_edge(-0.5) && varying_width * 12 >= n {
            let mut widths: Vec<_> = hits.iter().map(|(_, q)| q.w).collect();
            widths.sort_by(f32::total_cmp);
            let upper = widths[(n * 9 / 10).min(n - 1)];
            let recurrent = widths.iter().filter(|&&v| (v - upper).abs() < 2.).count() * 5 >= n;
            if upper < anchor.w * 1.23
                && (recurrent
                    || (middle_edge(hits, -0.5) + upper * 0.5 - anchor.x).abs() < anchor.h * 0.12)
            {
                anchor.w = upper;
                anchor.x = middle_edge(hits, -0.5) + upper * 0.5;
            }
        }
    }
    if motion < anchor.h * 0.14 && motion < 8. {
        moving = false
    }
    let mut profiles = vec![];
    for j in first..end {
        let mut b = anchor.clone();
        if moving {
            (b.x, b.y) = path(j);
        }
        profiles.push(sample(&frames[j].gray, w, h, &b))
    }
    let mut cuts = vec![first];
    let changes: Vec<_> = profiles
        .windows(2)
        .map(|r| distance(&r[0], &r[1]))
        .collect();
    let stability = median(changes.iter().map(|v| v.0).collect());
    if stability > 0.165 || stability > 0.090 && quality < 20. {
        return out;
    }
    let floor = median(changes.iter().map(|v| v.1).collect());
    if floor > 0.04 && quality < 18.0 || anchor.h < 8.5 && quality < 24. {
        return out;
    }
    cuts.extend(
        substitutions(&profiles, &changes, moving, floor)
            .into_iter()
            .map(|j| first + j),
    );
    cuts.push(end);
    for pair in cuts.windows(2) {
        let (l, r) = (pair[0], pair[1]);
        let mut positions = vec![];
        let mut frame = l;
        let mut best = f32::NEG_INFINITY;
        for j in l..r {
            let mask = &profiles[j - first];
            let edge = mask
                .windows(2)
                .map(|p| p[0].abs_diff(p[1]) as u32)
                .sum::<u32>() as f32
                / mask.len() as f32;
            let score = edge - 3. * (((l + r - 1) as f32 * 0.5 - j as f32) / (r - l) as f32).abs();
            if score > best {
                best = score;
                frame = j
            }
            if (j - l) % 4 == 0 || j == r - 1 {
                let mut b = anchor.clone();
                (b.x, b.y) = path(j);
                positions.push((origin + j as i64, b.corners(w as f32, h as f32, 0.)))
            }
        }
        if cuts.len() > 2 && quality < 18. && r - l < 6 {
            continue;
        }
        let mut band = anchor.clone();
        if moving {
            (band.x, band.y) = path(frame);
        }
        band.mask = std::mem::take(&mut profiles[frame - first]);
        out.push(Row {
            animation: Value::Null,
            t: origin + frame as i64,
            start: origin + l as i64,
            end: origin + r as i64,
            shot,
            band,
            path: positions,
            quality,
            moving,
        });
    }
    // A fade often begins just below the connected-component threshold.
    // Use the full contrast of the reference glyph for a cheap trigger.
    // Only then fit the same opacity/motion model as a template.
    for row in &mut out {
        if row.end - row.start < 9
            || row.end - row.start > 240
            || row.moving
            || row.band.slope.abs() > 0.044
        {
            continue;
        }
        let r = rect(row.band.corners(w as f32, h as f32, 0.));
        let (x, y) = ((r[0] * w as f64) as usize, (r[1] * h as f64) as usize);
        let (ex, ey) = (
            ((r[0] + r[2]) * w as f64) as usize,
            ((r[1] + r[3]) * h as f64) as usize,
        );
        let energy = |f: i64| {
            let im = &frames[(f - origin) as usize].gray;
            let mut v = 0u64;
            for j in (y..ey.min(h - 3)).step_by(2) {
                for k in (x..ex.min(w - 3)).step_by(2) {
                    let i = j * w + k;
                    v += u64::from(im[i].abs_diff(im[i + 3])).pow(2)
                        + u64::from(im[i].abs_diff(im[i + 3 * w])).pow(2)
                }
            }
            v
        };
        let peak = energy(row.t);
        if peak == 0
            || [row.start, row.end - 1]
                .iter()
                .all(|&f| energy(f) * 10 >= peak * 7)
        {
            continue;
        }
        let mut candidate = json!({"start":row.start,"end":row.end,"rect":r,"t":row.t});
        let mut film =
            crate::blueprint::Film::new(std::slice::from_ref(&candidate), w as u32, h as u32);
        for f in (row.start - 6).max(origin)..(row.end + 6).min(origin + frames.len() as i64) {
            let raw = &frames[(f - origin) as usize].gray;
            film.record_with(f, |x, y| raw[y as usize * w + x as usize] as i16);
        }
        film.animate(&mut candidate, &[origin, origin + frames.len() as i64]);
        if let Some(track) = candidate["anim"].as_array()
            && track
                .iter()
                .filter(|a| a[1][3].as_f64().is_some_and(|v| v < 0.79))
                .count()
                >= 2
        {
            row.animation = candidate["anim"].clone();
        }
    }
    out
}
fn rect(q: Quad) -> R {
    let a = |k: usize| q.iter().map(|p| p[k] as f64).fold(1., f64::min);
    let b = |k: usize| q.iter().map(|p| p[k] as f64).fold(0., f64::max);
    [a(0), a(1), b(0) - a(0), b(1) - a(1)]
}
fn blocks(
    p: &Project,
    id: &str,
    start: i64,
    end: i64,
    w: u32,
    h: u32,
    refresh: bool,
    progress: &mut impl FnMut(f64) -> Result<()>,
) -> Result<(Vec<Row>, Vec<i64>)> {
    let c = p.clip(id)?;
    let a = p.asset(&c.asset)?;
    let mut media = Media::linear();
    let wave = rayon::current_num_threads().clamp(3, 12);
    let mut output: Vec<Row> = vec![];
    let mut cuts = vec![];
    let mut frames = vec![];
    let mut keys = vec![];
    let mut origin = start;
    let chunk = (125_000_000 / (w * h)).clamp(52, 220) as i64;
    let disk = if end - start > chunk {
        Some(crate::memo::visual(p, c, || progress(0.))?)
    } else {
        None
    };
    // Keep a complete dissolve (up to 36 observations) in the detector.
    // Each cache entry owns one disjoint core and its evidence on both sides.
    let guard = (p.rate().frames(1) * 3 / 4).clamp(20, 38);

    let mut begin = start;
    while begin < end {
        let last = end.min(begin + chunk);
        let right = end.min(last + guard);
        let left = (begin - guard).max(start);
        let k = disk.as_ref().map(|s| {
            crate::memo::key(&format!(
                "read-block2|{s}|{w}x{h}|{left}|{begin}|{last}|{right}"
            ))
        });
        let hit = k
            .as_deref()
            .filter(|_| !refresh)
            .and_then(crate::memo::get)
            .and_then(|bytes| {
                miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(&bytes, 32 << 20).ok()
            })
            .and_then(|bytes| serde_json::from_slice::<(Vec<Row>, Vec<i64>)>(&bytes).ok());
        let (part, breaks) = if let Some(data) = hit {
            progress((last - start) as f64 / (end - start) as f64 * 0.86)?;
            frames.clear();
            keys.clear();
            origin = (last - guard).max(start);
            data
        } else {
            let mut part = vec![];
            let mut breaks = vec![];
            for t in (origin + frames.len() as i64..right).step_by(wave) {
                progress((t - start) as f64 / (end - start) as f64 * 0.86)?;
                let mut images = vec![];
                for f in t..right.min(t + wave as i64) {
                    images.push(media.observation(c, a, f, p.rate(), w, h)?);
                }
                for (key, frame) in images
                    .par_iter()
                    .map(|im| {
                        let gray = grays(im);
                        let lines = ink::detect(&gray, w as usize, h as usize);
                        (Signature::new(im), Frame { gray, lines })
                    })
                    .collect::<Vec<_>>()
                {
                    keys.push(key);
                    frames.push(frame);
                }
            }
            let (mut edges, events) = shots(&keys, origin);
            Signature::layout_cuts(&keys, origin, &mut edges);
            for e in edges.windows(2) {
                if e[1] <= begin || e[0] >= last {
                    continue;
                }
                if e[0] > start && e[0] >= begin {
                    breaks.push(e[0]);
                }
                let m = (e[0] - origin) as usize;
                let n = (e[1] - origin) as usize;
                let lines = stitch(&frames, m, n);
                let mut rows = lines
                    .par_iter()
                    .flat_map_iter(|track| {
                        resolve(track, &frames, w as usize, h as usize, 0, origin)
                    })
                    .collect::<Vec<_>>();
                let flashes: Vec<_> = events.iter().filter(|ev| ev["kind"] == "flash").collect();
                rows.retain(|r| {
                    !flashes
                        .iter()
                        .any(|z| num(z, "start", -1) == r.start && num(z, "end", -1) == r.end)
                });
                // Adjacent detections can split when one radical briefly
                // joins the background. Re-evaluate the *same* crop on both
                // sides of such a join before treating it as a new string.
                rows.sort_by_key(|r| r.start);
                let mut joined: Vec<Row> = vec![];
                for mut b in rows {
                    let near = joined.iter_mut().rev().find(|a| {
                        a.end <= b.start
                            && b.start - a.end <= 2
                            && a.band.overlap(&b.band) > 0.61
                            && a.band.light == b.band.light
                    });
                    if let Some(a) = near {
                        let k = (a.end - 1 - origin) as usize;
                        let j = (b.start - origin) as usize;
                        let x = sample(&frames[k].gray, w as usize, h as usize, &a.band);
                        let y = sample(&frames[j].gray, w as usize, h as usize, &a.band);
                        let d = distance(&x, &y);
                        if d.0 < 0.038 && d.1 < 0.08
                            || flashes.iter().any(|z| {
                                num(z, "start", -1) == a.end && num(z, "end", -1) == b.start
                            }) && d.0 < 0.09
                        {
                            if b.end - b.start > a.end - a.start {
                                a.band = b.band;
                                a.t = b.t;
                                a.quality = b.quality
                            }
                            a.path.append(&mut b.path);
                            a.end = b.end;
                            continue;
                        }
                    }
                    joined.push(b);
                }
                let mut rows = joined;
                rows.sort_by(|x, y| y.quality.total_cmp(&x.quality));
                let mut keep: Vec<Row> = vec![];
                for row in rows {
                    if row.end <= begin || row.start >= last {
                        continue;
                    }
                    if keep.iter().any(|a| {
                        let span = row.end.min(a.end) - row.start.max(a.start);
                        if span * 2 < row.end - row.start {
                            return false;
                        }
                        let (b, g) = (&row.band, &a.band);
                        let dy = (b.y - g.y - (b.x - g.x) * g.slope).abs();
                        b.overlap(g) > 0.31
                            || dy < 0.56 * g.h && (b.x - g.x).abs() + b.w * 0.33 < g.w * 0.58
                    }) {
                        continue;
                    }
                    keep.push(row)
                }
                part.extend(keep);
            }
            let slide = (last - origin - guard).max(0) as usize;
            frames.drain(..slide);
            keys.drain(..slide);
            origin += slide as i64;
            if let Some(key) = k
                && let Ok(raw) = serde_json::to_vec(&(&part, &breaks))
            {
                crate::memo::put(&key, &miniz_oxide::deflate::compress_to_vec_zlib(&raw, 2));
            }
            (part, breaks)
        };
        cuts.extend(breaks);
        for mut row in part {
            row.shot = cuts.partition_point(|&t| t <= row.start.max(begin)) + 1;
            let crossing = row.start < begin;
            row.start = row.start.max(begin);
            row.end = row.end.min(last);
            row.t = row.t.clamp(row.start, row.end - 1);
            row.path.retain(|(t, _)| *t >= row.start && *t < row.end);
            if crossing
                && let Some(old) = output.iter_mut().rev().take(90).find(|a| {
                    a.end == begin
                        && a.shot == row.shot
                        && a.path
                            .last()
                            .zip(row.path.first())
                            .is_some_and(|(l, r)| crate::ocr::overlap(rect(l.1), rect(r.1)) > 0.5)
                })
            {
                if old.animation.is_array() || row.animation.is_array() {
                    // Retain both ends of a dissolve crossing a decode
                    // block. Join on the stable middle frames only.
                    let mut combined = Vec::new();
                    for (side, left, right) in [(&*old, old.start, begin), (&row, begin, row.end)] {
                        if let Some(keys) = side.animation.as_array() {
                            combined.extend(
                                keys.iter()
                                    .filter(|v| {
                                        let t = v[0].as_i64().unwrap_or(-1);
                                        if left == begin { t >= begin } else { t < begin }
                                    })
                                    .cloned(),
                            );
                        } else {
                            combined.push(json!([left, [0., 0., 1., 1.]]));
                            if right - left > 1 {
                                combined.push(json!([right - 1, [0., 0., 1., 1.]]));
                            }
                        }
                    }
                    old.animation = Value::Array(combined);
                }
                if row.quality > old.quality {
                    old.t = row.t;
                    old.band = row.band
                }
                old.end = row.end;
                old.moving |= row.moving;
                if old.moving {
                    old.path.extend(row.path)
                } else if let Some(pt) = row.path.last().copied() {
                    old.path.truncate(1);
                    old.path.push(pt)
                }
                continue;
            }

            output.push(row)
        }
        begin = last;
        std::thread::yield_now();
    }
    Ok((output, cuts))
}
pub fn plan(
    p: &Project,
    id: &str,
    start: i64,
    end: i64,
    refresh: bool,
    mut progress: impl FnMut(f64) -> Result<()>,
) -> Result<Value> {
    let c = p.clip(id)?;
    let a = p.asset(&c.asset)?;
    ensure!(
        matches!(c.kind.as_str(), "image" | "video")
            && c.start <= start
            && end <= c.end()
            && start < end,
        "请在片段内选择分析范围"
    );
    let clock = std::time::Instant::now();
    let ratio = ((if a.w.max(a.h) > 2500 { 1824. } else { 1216. }) / a.w.max(a.h) as f32).min(1.);
    let (w, h) = (
        (a.w as f32 * ratio).round().max(8.) as u32,
        (a.h as f32 * ratio).round().max(8.) as u32,
    );
    let (mut rows, cuts) = blocks(p, id, start, end, w, h, refresh, &mut progress)?;
    rows.sort_by_key(|r| (r.start, r.band.y as i32, r.band.x as i32));
    // Aspect bins are only a shortlist. Keep the local stroke comparison
    // for near-identical counters, small price changes and punctuation.
    let mut bin = std::collections::HashMap::<(bool, i32), Vec<(usize, usize)>>::new();
    let mut printed = 0usize;
    let mut ops = vec![];
    for (i, row) in rows.iter().enumerate() {
        let b = &row.band;
        let quad = b.corners(w as f32, h as f32, 0.);
        if i % 80 == 0 {
            progress(0.86 + 0.14 * i as f64 / rows.len() as f64)?
        }
        let bucket = ((b.w / b.h).ln() * 10.).floor() as i32;
        let pos = (bucket - 1..=bucket + 1)
            .filter_map(|x| bin.get(&(b.light, x)))
            .filter_map(|list| {
                list.iter().rev().find_map(|&(k, number)| {
                    let prev = &rows[k].band;
                    if ((b.w / b.h) / (prev.w / prev.h) - 1.).abs() > 0.075 {
                        return None;
                    }
                    let (avg, peak) = distance(&b.mask, &prev.mask);
                    (avg < 0.047 && peak < 0.067).then_some(number)
                })
            })
            .min()
            .unwrap_or_else(|| {
                let number = printed;
                printed += 1;
                bin.entry((b.light, bucket)).or_default().push((i, number));
                number
            });
        ops.push(json!({"op":"patch","id":id,"t":row.t,"start":row.start,"end":row.end,"rect":rect(quad),
          "quad":quad,"text":"","original":"","param":format!("screen_{:03}",i+1),"shot":row.shot,
          "quality":row.quality,"observations":row.end-row.start,"readId":if pos>=9000 {pos+4}else{pos+1},
          "moving":row.moving,"projected":b.slope.abs()>0.044,"path":if row.moving{row.path.clone()}else{vec![]},
          "repair":"detail","fitStyle":true}));
        if !row.animation.is_null() {
            ops.last_mut().unwrap()["anim"] = row.animation.clone()
        }
    }
    Ok(
        json!({"base":p.revision,"clip":id,"start":start,"end":end,"engine":"视觉 API","ops":ops,
        "cuts":cuts,"ms":clock.elapsed().as_millis(),"regions":printed,"detections":rows.len(),"truncated":false}),
    )
}
// Pages are generated on demand. No encoded image, prompt or service
// credential is ever serialized into the project.
pub const CAP: usize = 16;
pub struct Sheet {
    pub numbers: Vec<i64>,
    pub frames: Vec<i64>,
    pub image: image::RgbaImage,
    pub context: Vec<i64>,
}
impl Sheet {
    pub fn preview(&self) -> Result<Value> {
        Ok(
            json!({"ids":self.numbers,"frames":self.frames,"context":self.context,
        "image":crate::scenes::send_image(&self.image)?,"size":[self.image.width(),self.image.height()]}),
        )
    }
}
fn unique(plan: &Value) -> Vec<&Value> {
    // Pages and the manual editor must always agree, including a
    // partially completed catalog reordered by time after a trim.
    let mut rows = std::collections::BTreeMap::new();
    for row in plan["ops"].as_array().into_iter().flatten() {
        let n = num(row, "readId", 0);
        if n > 0 && !(9001..=9003).contains(&n) && row["done"] != true {
            rows.entry(n).or_insert(row);
        }
    }
    rows.into_values().collect()
}
/// The continuous visit to this text around the playhead. Timing analysis
/// needs neither a transcription nor an online service.
pub fn text_span(
    p: &Project,
    id: &str,
    t: i64,
    rect: R,
    mut check: impl FnMut() -> Result<()>,
) -> Result<[i64; 2]> {
    let c = p.clip(id)?;
    ensure!(
        c.active(t) && matches!(c.kind.as_str(), "video" | "image") && valid_rect(rect),
        "请在当前原片中选择一行字"
    );
    if c.kind == "image" {
        return Ok([c.start, c.end()]);
    }
    crate::locate::Window::scan(p, c, t, &mut check)?.resolve(p, c, Some(rect), check)
}

pub fn region(
    p: &Project,
    id: &str,
    t: i64,
    req: &Value,
    check: impl Fn() -> Result<()>,
) -> Result<Value> {
    let r: R = serde_json::from_value(req["rect"].clone())?;
    let q: Quad = serde_json::from_value(req["quad"].clone())?;
    ensure!(crate::plane::valid(q), "请在当前画面选择一行字");
    let [start, end] = text_span(p, id, t, r, check)?;
    Ok(
        json!({"base":p.revision,"clip":id,"start":start,"end":end,"reader":"sheets-1","engine":"视觉 API","cuts":[],"single":true,"ops":[
            {"op":"patch","id":id,"start":start,"end":end,"t":t,"readId":1,"param":"screen_001","rect":r,"quad":q,
            "shot":1,"original":"","text":"","fitStyle":true,"repair":"detail","projected":(q[0][1]-q[1][1]).abs()>0.012,"observations":1}
        ]}),
    )
}
pub fn pending(plan: &Value) -> usize {
    unique(plan).len()
}
fn crop(im: &image::RgbaImage, row: &Value, max_w: u32, max_h: u32) -> Result<image::RgbaImage> {
    use crate::homography::{H, size, sized};
    let quad: Quad = serde_json::from_value(row["quad"].clone())?;
    ensure!(crate::plane::valid(quad), "选区太小或在画面外");
    let q = sized(quad, im.width() as f32, im.height() as f32);
    let [w, h] = size(q);
    let step = (max_h as f32 / (h * 1.42))
        .min(max_w as f32 / (w + h * 0.63))
        .min(4.5);
    let dst = H::new(q);
    let cols = ((w + h * 0.63) * step).round() as u32;
    let rows = (h * 1.42 * step).round() as u32;
    Ok(image::RgbaImage::from_fn(
        cols.max(1),
        rows.max(1),
        |x, y| {
            let u = 0.5 + (x as f32 + 0.5 - cols as f32 * 0.5) / (step * w);
            let v = 0.5 + (y as f32 + 0.5 - rows as f32 * 0.5) / (step * h);
            let [a, b, c] = crate::ocr::rgb(im, dst.at(2. * u - 1., 2. * v - 1.));
            image::Rgba([a.round() as u8, b.round() as u8, c.round() as u8, 255])
        },
    ))
}
fn ordinal(page: &mut image::RgbaImage, n: i64, x: u32, y: u32) {
    let w = 12 * n.to_string().len() as u32;
    let mut tile = image::RgbaImage::new(w, 15);
    crate::scenes::label(&mut tile, n as usize, 0, 0);
    image::imageops::overlay(
        page,
        &image::imageops::resize(&tile, w * 2, 30, image::imageops::FilterType::Nearest),
        x as i64,
        y as i64,
    );
}
pub fn sheet(
    p: &Project,
    plan: &Value,
    page: usize,
    large: bool,
    context: bool,
    mut check: impl FnMut() -> Result<()>,
) -> Result<Sheet> {
    use image::{Rgba, RgbaImage, imageops};
    ensure!(plan["base"] == p.revision, "工程已修改，重新分析后再分享");
    let c = p.clip(&text(plan, "clip")?)?;
    let mut media = Media::default();
    let cap = if large { CAP / 2 } else { CAP };
    let todo: Vec<_> = unique(plan)
        .into_iter()
        .skip(page.saturating_mul(cap))
        .take(cap)
        .collect();
    let mut refs = vec![];
    if context && page == 0 {
        let mut bounds = vec![num(plan, "start", c.start)];
        bounds.extend(
            plan["cuts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_i64),
        );
        bounds.push(num(plan, "end", c.end()));
        for pair in bounds.windows(2).take(3) {
            let t = (pair[0] + pair[1] - 1) / 2;
            ensure!(c.active(t), "镜头不可用");
            refs.push(t);
        }
    }
    ensure!(!todo.is_empty() || !refs.is_empty(), "本页没有待识别的文字");
    let cols = if todo.len() <= 7 || large { 1 } else { 2 };
    let cell = if cols == 2 { 686 } else { 1100 };
    let slot = if large { 134 } else { 94 };
    let width = cell * cols;
    let number = todo
        .iter()
        .map(|o| num(o, "readId", 0))
        .max()
        .unwrap_or(1)
        .to_string()
        .len() as u32
        * 24
        + 18;
    let header = if refs.is_empty() { 0 } else { 294 };
    let rows = (todo.len() as u32).div_ceil(cols);
    let mut image = RgbaImage::from_pixel(width, rows * slot + header, Rgba([14, 23, 31, 255]));
    let mut numbers = vec![];
    let mut frames = vec![];
    // One BTree ordering for preview, service and offline entry.
    for (i, row) in todo.iter().enumerate() {
        check()?;
        let t = num(row, "t", -1);
        ensure!(c.active(t), "所选文字超出片段");
        let im = media.source(p, c, t)?;
        let strip = crop(&im, row, cell - number - 8, slot - 12)?;
        let (x, y) = (i as u32 % cols * cell, i as u32 / cols * slot);
        let n = num(row, "readId", 0);
        let background = if (i + i / cols as usize) % 2 == 0 {
            [18, 28, 37, 255]
        } else {
            [28, 39, 50, 255]
        };
        for j in y + 2..y + slot - 2 {
            for k in x + 2..x + cell - 2 {
                image.put_pixel(k, j, Rgba(background))
            }
        }
        ordinal(&mut image, n, x + 9, y + (slot - 30) / 2);
        imageops::replace(
            &mut image,
            &strip,
            (x + number) as i64,
            (y + (slot - strip.height()) / 2) as i64,
        );
        if todo.len() == 1 && refs.is_empty() {
            // Crop the actual shared image, keeping both the full strip and its ID.
            let h = strip.height().max(30) + 12;
            image = imageops::crop_imm(&image, 0, (slot - h) / 2, number + strip.width() + 8, h)
                .to_image();
        }
        numbers.push(n);
        frames.push(t);
    }
    let each = width / refs.len().max(1) as u32;
    for (i, &t) in refs.iter().enumerate() {
        check()?;
        let src = media.source(p, c, t)?;
        let k = ((each - 8) as f32 / src.width() as f32).min(246. / src.height() as f32);
        let im = imageops::thumbnail(
            &*src,
            (k * src.width() as f32).round() as u32,
            (k * src.height() as f32).round() as u32,
        );
        let x = i as u32 * each;
        let y = rows * slot;
        ordinal(&mut image, 9001 + i as i64, x + 4, y + 4);
        imageops::replace(&mut image, &im, x as i64 + 4, y as i64 + 42);
    }
    Ok(Sheet {
        numbers,
        frames,
        image,
        context: refs,
    })
}

// Reopening a recognised project is a local lookup. Partial passes retain
// the untranscribed regions without storing any pictures in the document.
pub fn resume(p: &Project, id: &str, start: i64, end: i64) -> Option<Value> {
    let mut cat = crate::text_index::query(p, id, "", None).ok()?;
    if cat["start"] != start || cat["end"] != end || cat["reader"] != "sheets-1" {
        return None;
    }
    if cat["sourceOrigin"] != p.clip(id).ok()?.start - p.clip(id).ok()?.offset {
        return None;
    }
    let rest = cat
        .as_object_mut()?
        .remove("pendingRows")
        .unwrap_or(json!([]));
    cat["ops"]
        .as_array_mut()?
        .extend(rest.as_array()?.iter().cloned());
    cat["cached"] = true.into();
    cat["restored"] = true.into();
    cat["ms"] = 0.into();
    Some(cat)
}
pub fn prepare(
    p: &Project,
    id: &str,
    start: i64,
    end: i64,
    refresh: bool,
    progress: impl FnMut(f64) -> Result<()>,
) -> Result<Value> {
    if !refresh && let Some(v) = resume(p, id, start, end) {
        return Ok(v);
    }
    local_plan(p, id, start, end, refresh, progress)
}
// Keep only native geometry (no recognition, shared images or account state).
// Serialized size bounds avoid undercounting large motion paths. A narrower
// request rebases the same observations using the saved-catalog mapper.
struct Located {
    source: crate::dependency::Source,
    first: i64,
    last: i64,
    bytes: std::sync::Arc<[u8]>,
}
static LOCATED: std::sync::Mutex<std::collections::VecDeque<Located>> =
    std::sync::Mutex::new(std::collections::VecDeque::new());
pub(crate) fn clear_cache() {
    LOCATED.lock().unwrap().clear()
}
fn local_plan(
    p: &Project,
    id: &str,
    start: i64,
    end: i64,
    refresh: bool,
    mut progress: impl FnMut(f64) -> Result<()>,
) -> Result<Value> {
    let c = p.clip(id)?;
    ensure!(
        start >= c.start && start < end && end <= c.end(),
        "请在原片段内选择时段"
    );
    let source = crate::dependency::Source::of(p, c)?;
    let scope = crate::evidence::Window::new(c, start, end)?;
    let (first, last) = scope.film.bounds();
    let fingerprint = crate::memo::visual(p, c, || progress(0.))?;
    let key = |a, b| crate::memo::key(&format!("geometry|{fingerprint}|{a}|{b}"));
    let disk = key(first, last);
    let memory = if refresh {
        None
    } else {
        let mut cache = LOCATED.lock().unwrap();
        cache
            .iter()
            .position(|x| x.source == source && x.first <= first && x.last >= last)
            .map(|pos| {
                let row = cache.remove(pos).unwrap();
                let hit = (key(row.first, row.last), row.bytes.clone());
                cache.push_front(row);
                hit
            })
    };
    let hit = memory.or_else(|| {
        (!refresh)
            .then(|| crate::memo::get(&disk).map(|b| (disk.clone(), b.into())))
            .flatten()
    });
    let hit = hit.filter(|(_, raw)| !raw.windows(16).any(|w| w == br#""truncated":true"#));
    let warm = hit.is_some();
    let (identity, bytes) = if let Some(pair) = hit {
        pair
    } else {
        let native = scope.project(p);
        let mut raw = plan(&native, id, first, last, refresh, &mut progress)?;
        ensure!(
            source == crate::dependency::Source::of(p, c)?,
            "分析期间素材已变化，请重新定位"
        );
        raw["reader"] = "sheets-1".into();
        // Geometry survives relinking and has no project identity.
        raw.as_object_mut().unwrap().remove("base");
        raw.as_object_mut().unwrap().remove("clip");
        for row in raw["ops"].as_array_mut().unwrap() {
            row.as_object_mut().unwrap().remove("id");
        }
        let bytes: std::sync::Arc<[u8]> = serde_json::to_vec(&raw)?.into();
        crate::memo::put(&disk, &bytes);
        (disk, bytes)
    };
    let mut raw: Value = serde_json::from_slice(&bytes)?;
    if num(&raw, "start", -1) == first && num(&raw, "end", -1) == last {
        let mut cache = LOCATED.lock().unwrap();
        cache.retain(|x| x.source != source || x.last <= first || x.first >= last);
        cache.push_front(Located {
            source,
            first,
            last,
            bytes,
        });
        while cache.len() > 8 || cache.iter().map(|x| x.bytes.len()).sum::<usize>() > 16 << 20 {
            cache.pop_back();
        }
    }
    // Numbering is meaningful only within an identical set of detections.
    let identity = crate::review::object_hash(&(identity, &raw["ops"]))?;
    raw["pendingRows"] = raw["ops"].take();
    raw["ops"] = json!([]);
    let mut data = crate::text_index::remap(p, &scope.edit, 0, raw, "", None)?;
    data["ops"] = data["pendingRows"].take();
    data.as_object_mut().unwrap().remove("pendingRows");
    data["cached"] = warm.into();
    if warm {
        data["ms"] = 0.into()
    }
    scope.stamp(&mut data);
    data["geometry"] = identity.into();
    data["sourceDigest"] = fingerprint.into();
    let count = pending(&data);
    data["regions"] = count.into();
    if refresh && let Some(key) = readings_key(&data) {
        crate::memo::forget(&key)
    }
    if !refresh
        && let Some(saved) = known(&data)
        && !saved.is_empty()
    {
        let check = std::cell::RefCell::new(&mut progress);
        feed(
            p,
            &mut data,
            &json!({"calibrated":true,"rows":saved.into_iter().collect::<Vec<_>>()}),
            || (check.borrow_mut())(0.98),
        )?;
        data["reusedReads"] = count.saturating_sub(pending(&data)).into();
    }
    progress(1.)?;
    Ok(data)
}

fn readings_key(plan: &Value) -> Option<String> {
    let geom = plan["geometry"].as_str()?;
    Some(crate::memo::key(&format!("verified-reads-v1|{geom}")))
}
fn known(plan: &Value) -> Option<std::collections::BTreeMap<i64, String>> {
    let k = readings_key(plan)?;
    serde_json::from_slice(&crate::memo::get(&k)?).ok()
}

pub fn feed(
    p: &Project,
    plan: &mut Value,
    reads: &Value,
    check: impl Fn() -> Result<()>,
) -> Result<()> {
    let id = text(plan, "clip")?;
    let c = p.clip(&id)?;
    ensure!(plan["base"] == p.revision, "工程已变化，请重开文字轨");
    let mut media = Media::default();
    let mut given = std::collections::BTreeMap::<i64, String>::new();
    for row in reads["rows"].as_array().context("请提供 rows 数组")? {
        let Some(k) = row[0].as_i64() else { continue };
        if let Some(s) = row[1].as_str() {
            given.insert(k, s.trim().chars().take(220).collect());
        }
    }
    let (lo, hi) = (num(plan, "start", c.start), num(plan, "end", c.end()));
    let cuts: Vec<i64> = serde_json::from_value(plan["cuts"].clone())?;
    let automatic = reads["model"].is_string();
    if automatic && let Some(k) = readings_key(plan) {
        // Store only verified packet IDs, before any interruptible local
        // calibration. A stop after a paid response must not require resending.
        static COMMIT: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = COMMIT.lock().unwrap();
        let mut saved = known(plan).unwrap_or_default();
        for row in plan["ops"].as_array().context("无字轨")? {
            let i = num(row, "readId", -1);
            if i > 0
                && row["manual"] != true
                && row["done"] != true
                && let Some(s) = given.get(&i)
            {
                saved.insert(i, s.clone());
            }
        }
        crate::memo::put(&k, &serde_json::to_vec(&saved)?);
    }
    let ops = plan["ops"].as_array_mut().context("无字轨")?;
    // Only working copies of this page are speculative. Never mutate an
    // already confirmed page on a late or repeated service response.
    let mut changed = vec![];
    for (index, original) in ops.iter().enumerate() {
        let Some(s) = given.get(&num(original, "readId", -1)) else {
            continue;
        };
        if original["done"] == true {
            continue;
        }
        changed.push((index, original.clone()));
        let row = &mut changed.last_mut().unwrap().1;
        check()?;
        row["done"] = true.into();
        let certainty = row["quality"].as_f64().unwrap_or_default();
        row["original"] = s.clone().into();
        row["text"] = s.clone().into();
        row["needsReview"] = (certainty < 18.
            || row["projected"] == true
            || row["moving"] == true
            || s.chars().count() <= 1
            || num(row, "end", 0) - num(row, "start", 0) <= 3)
            .into();
        if s.is_empty() {
            continue;
        }
        let t = num(row, "t", -1);
        let (a, b) = (num(row, "start", -1), num(row, "end", -1));
        ensure!(
            lo <= a && b <= hi && a <= t && t < b && c.active(t),
            "条目超出所选范围"
        );
        let mut r: R = serde_json::from_value(row["rect"].clone())?;
        if row["projected"] != true && row["manual"] != true {
            let im = media.source(p, c, t)?;
            let small = crate::locate::snap(&im, r, s);
            if small != r
                && crate::ocr::overlap(small, r) > 0.63
                && (0.88..1.18).contains(&(small[2] / r[2]))
                // The detector already has a strong baseline. A coarse
                // snap must not grow into a second line or swallow its
                // shadow just because the narrower box is inside it.
                && (0.77..1.25).contains(&(small[3]/r[3]))
                && (small[1]+small[3]*0.5-r[1]-r[3]*0.5).abs()<r[3]*0.19
            {
                r = small;
                row["rect"] = json!(r);
                row["quad"] = json!(corners(r));
            }
        }
        let bq = row["quad"].clone();
        if (automatic || reads["calibrated"] == true) && s.contains(' ') && row["manual"] != true {
            let im = media.source(p, c, t)?;
            let spaced =
                crate::typography::visual_spacing(&im, serde_json::from_value(bq.clone())?, s);
            row["original"] = spaced.clone().into();
            row["text"] = spaced.into();
        }
        row["evidence"] = json!([{"frame":t,"text":s,"quad":bq,"sharpness":certainty}]);
        row["existing"] = p
            .clips
            .iter()
            .any(|a| a.parent == id && a.active(t) && crate::ocr::overlap(a.region(t), r) > 0.54)
            .into();
    }
    let mut extra_rows = vec![];
    let mut win: Option<crate::locate::Window> = None;
    for extra in reads["extra"].as_array().into_iter().flatten().take(4) {
        let t = num(extra, "t", -1);
        let Ok(s) = text(extra, "text") else { continue };
        if s.is_empty() || !c.active(t) || t < lo || t >= hi {
            continue;
        }
        let Ok([x, y, x2, y2]) = serde_json::from_value::<[f64; 4]>(extra["box"].clone()) else {
            continue;
        };
        let r = [x / 1000., y / 1000., (x2 - x) / 1000., (y2 - y) / 1000.];
        if !valid_rect(r) || r[2] * r[3] > 0.35 {
            continue;
        }
        let im = media.source(p, c, t)?;
        let q = crate::locate::snap(&im, r, &s);
        if r == q
            || ops.iter().chain(extra_rows.iter()).any(|z| {
                num(z, "start", -1) <= t
                    && t < num(z, "end", -1)
                    && serde_json::from_value::<R>(z["rect"].clone())
                        .is_ok_and(|r| crate::ocr::overlap(q, r) > 0.29)
            })
        {
            continue;
        }
        let j = cuts.partition_point(|&x| x <= t);
        if win.as_ref().is_none_or(|w| !w.matches(c, t)) {
            win = Some(crate::locate::Window::scan(p, c, t, &check)?)
        }
        let [a, b] = win.as_ref().unwrap().resolve(p, c, Some(q), &check)?;
        let (a, b) = (
            a.max(if j > 0 { cuts[j - 1] } else { lo }),
            b.min(cuts.get(j).copied().unwrap_or(hi)),
        );
        if a > t || b <= t {
            continue;
        }
        extra_rows.push(json!({"op":"patch","id":id,"start":a,"end":b,"t":t,"quad":corners(q),"rect":q,"original":s,"text":s,"needsReview":true,"done":true,
          "param":format!("screen_{:03}",ops.len()+extra_rows.len()+1),"repair":"detail","fitStyle":true,"shot":j+1,"observations":1,"fromOverview":true}));
    }
    check()?;
    for (i, row) in changed {
        ops[i] = row
    }
    ops.extend(extra_rows);
    Ok(())
}
fn corners([x, y, w, h]: R) -> [[f64; 2]; 4] {
    [[x, y], [x + w, y], [x + w, y + h], [x, y + h]]
}
pub fn catalog(p: &Project, plan: &Value) -> Result<Value> {
    ensure!(plan["base"] == p.revision, "工程已变化，请重新载入片段");
    let mut data = plan.clone();
    let mut pending = vec![];
    let mut rows = Vec::<Value>::new();
    let id = text(plan, "clip")?;
    let c = p.clip(&id)?;
    let cuts: Vec<i64> = serde_json::from_value(plan["cuts"].clone())?;
    let mut all = data["ops"]
        .as_array_mut()
        .context("无可用候选")?
        .drain(..)
        .collect::<Vec<_>>();
    all.sort_by_key(|a| num(a, "start", 0));
    let mut skipped = 0;
    let mut used: std::collections::HashSet<_> = p.clips.iter().map(|c| c.param.clone()).collect();
    let mut next = 1;
    for mut row in all {
        if row["done"] != true {
            pending.push(row);
            continue;
        }
        if row["original"].as_str().is_none_or(str::is_empty) {
            skipped += 1;
            continue;
        }
        let (a, b, t) = (
            num(&row, "start", -1),
            num(&row, "end", -1),
            num(&row, "t", -1),
        );
        let r: R = serde_json::from_value(row["rect"].clone())?;
        ensure!(
            valid_rect(r) && row["id"] == id && c.start <= a && a <= t && t < b && b <= c.end(),
            "字轨范围已经改变"
        );
        if let Some(prior) = rows.iter_mut().rev().take(32).find(|z| {
            z["shot"] == row["shot"]
                && z["original"] == row["original"]
                && z["end"] == a
                && z["moving"] != true
                && row["moving"] != true
                && serde_json::from_value::<R>(z["rect"].clone())
                    .is_ok_and(|q| crate::ocr::overlap(q, r) > 0.67)
        }) {
            prior["end"] = b.into();
            prior["observations"] = (b - num(prior, "start", 0)).into();
            if let Some(items) = prior["evidence"].as_array_mut() {
                items.extend(row["evidence"].as_array().into_iter().flatten().cloned())
            }
            continue;
        }
        while !used.insert(text(&row, "param")?) {
            row["param"] = format!("screen_{next:03}").into();
            next += 1;
        }
        rows.push(row);
    }
    // A read ID remains tied to the sampled crop. Expand a dissolve only
    // after adjacent identical fragments have been resolved. Do not cross
    // the next value, a shot boundary or a pending transcription.
    for i in 0..rows.len() {
        let row = &rows[i];
        let Some(anim) = row["anim"].as_array().filter(|a| !a.is_empty()) else {
            continue;
        };
        let a = num(row, "start", -1);
        let b = num(row, "end", -1);
        let lo = anim[0][0].as_i64().unwrap_or(a);
        let hi = anim.last().unwrap()[0].as_i64().unwrap_or(b - 1) + 1;
        let r: R = serde_json::from_value(row["rect"].clone())?;
        if row["manual"] == true
            || lo > a
            || hi < b
            || lo < num(plan, "start", 0)
            || hi > num(plan, "end", 0)
            || cuts.iter().any(|&f| f > lo && f < hi)
            || rows.iter().chain(&pending).any(|v| {
                let l = num(v, "start", 0);
                let h = num(v, "end", 0);
                ((hi > b && l < hi && h > b) || (lo < a && h > lo && l < a))
                    && serde_json::from_value::<R>(v["rect"].clone())
                        .is_ok_and(|z| crate::ocr::overlap(r, z) > 0.32)
            })
        {
            rows[i].as_object_mut().unwrap().remove("anim");
            continue;
        }
        rows[i]["start"] = lo.into();
        rows[i]["end"] = hi.into();
    }
    for i in 0..rows.len() {
        let row = &rows[i];
        if row["moving"] == true || row["projected"] == true {
            continue;
        }
        let (a, b) = (num(row, "start", -1), num(row, "end", -1));
        let r: R = serde_json::from_value(row["rect"].clone())?;
        let mut near = vec![];
        if b - a <= p.rate().frames(5) {
            for f in [a - 1, b] {
                if f >= num(plan, "start", 0)
                    && f < num(plan, "end", 0)
                    && !cuts.contains(&f.max(a))
                    && !rows.iter().any(|z| {
                        num(z, "start", 0) <= f
                            && f < num(z, "end", 0)
                            && serde_json::from_value::<R>(z["rect"].clone())
                                .is_ok_and(|q| crate::ocr::overlap(q, r) > 0.32)
                    })
                {
                    near.push(f)
                }
            }
        }
        rows[i]["neighbors"] = json!(near);
    }
    for row in &mut rows {
        describe(p, row)
    }
    crate::text_index::layout(&mut rows);
    data["ops"] = json!(rows);
    data["skipped"] = skipped.into();
    data["pendingRows"] = json!(pending);
    Ok(data)
}

// Compare against source geometry, never the translated new lettering.
// A repeated edit should keep hand-tuned style and animation. A partial
// overlap (e.g. a one-frame correction) must never widen into a whole row.
enum Linked<'a> {
    Free,
    Entire(&'a Clip),
    // Keep actual layer references for navigation, never as write permission.
    Partial(Vec<&'a Clip>),
}
fn linked<'a>(p: &'a Project, row: &Value) -> Result<Linked<'a>> {
    let (a, b, t) = (
        num(row, "start", -1),
        num(row, "end", -1),
        num(row, "t", -1),
    );
    let id = text(row, "id")?;
    let rect: R = serde_json::from_value(row["rect"].clone())?;
    let src = p.clip(&id)?;
    ensure!(
        src.active(a) && src.active(b - 1) && a <= t && t < b,
        "片段已移动，请重新查找文字"
    );
    let mut matches = p.clips.iter().filter(|c| {
        c.parent == id
            && c.kind == "patch"
            && c.decal().is_none()
            && c.slot.as_ref().is_none_or(|s| s.role == "text")
            && c.start < b
            && a < c.end()
            && crate::ocr::overlap(c.region(c.handle(t)), rect) > 0.54
    });
    let Some(c) = matches.next() else {
        return Ok(Linked::Free);
    };
    if c.start == a
        && c.end() == b
        && row["original"] == c.original
        && (!c.hidden || c.script.as_ref().is_some_and(|u| u.version_only))
        && c.slot.as_ref().is_none_or(|s| !s.suppressed)
        && matches.clone().next().is_none()
    {
        return Ok(Linked::Entire(c));
    }
    Ok(Linked::Partial(std::iter::once(c).chain(matches).collect()))
}
pub(crate) fn describe(p: &Project, row: &mut Value) {
    let binding = linked(p, row);
    row["existing"] = (!matches!(binding, Ok(Linked::Free))).into();
    if let Some(obj) = row.as_object_mut() {
        obj.remove("targetId");
        obj.remove("overlapIds");
        obj.remove("currentText");
    }
    match binding {
        Ok(Linked::Entire(c)) => {
            row["targetId"] = c.id.clone().into();
            row["currentText"] = c.text.clone().into();
        }
        Ok(Linked::Partial(clips)) => {
            row["overlapIds"] =
                Value::Array(clips.iter().map(|c| Value::from(c.id.as_str())).collect());
        }
        _ => {}
    }
}
pub fn replacement(p: &Project, row: &Value) -> Result<Option<Value>> {
    let c = match linked(p, row)? {
        Linked::Entire(c) => Some(c),
        Linked::Partial(_) => anyhow::bail!("这一段已有局部修改或隐藏层，请选择相应图层"),
        Linked::Free => None,
    };
    if let Some(c) = c {
        return Ok(Some(
            json!({"op":"set","id":c.id,"values":{"text":text(row,"text")?,"hidden":false}}),
        ));
    }
    ensure!(row["existing"] != true, "改字层已变化，请重新查找文字");
    Ok(None)
}

// Resolve all selectors against a single snapshot before allocating any
// layers. The catalog remains a transcription of the original, not the edit.
pub(crate) fn resolve_edits(p: &Project, actions: &[Value]) -> Result<Vec<Value>> {
    let mut by_id =
        std::collections::HashMap::<String, std::collections::HashMap<String, Value>>::new();
    actions
        .iter()
        .map(|op| {
            if op["op"] != "reading" {
                return Ok(op.clone());
            }
            let id = text(op, "id")?;
            let name = text(op, "param")?;
            let rows = match by_id.entry(id.clone()) {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(e) => {
                    let cat = crate::text_index::query(p, &id, "", None)?;
                    let arr = cat["ops"].as_array().context("请先保存文字索引")?;
                    e.insert(
                        arr.iter()
                            .filter_map(|v| Some((v["param"].as_str()?.to_owned(), v.clone())))
                            .collect(),
                    )
                }
            };
            let mut action = rows
                .remove(&name)
                .context("文字参数不存在或重复，请重新查询")?;
            let s = op["text"].as_str().context("请提供替换的文字")?;
            ensure!(s.chars().count() <= 2048, "替换内容太长");
            action["text"] = s.into();
            if op["versionOnly"] == true {
                ensure!(action["existing"] != true, "此处已有图层");
                action["versionOnly"] = true.into()
            }
            if let Some(existing) = replacement(p, &action)? {
                return Ok(existing);
            }
            if let Some(f) = op["visit"].as_i64() {
                let c = p.clip(&id)?;
                let (a, b) = (num(&action, "start", 0), num(&action, "end", 0));
                let (l, r, _) = c
                    .passes()
                    .into_iter()
                    .find(|&(l, r, _)| l <= f && f < r && a <= f && f < b)
                    .context("播放头不在目标经过内")?;
                if a < l || r < b {
                    // Crop the existing projection, not its source envelope.
                    let start = a.max(l);
                    let end = b.min(r);
                    let identity = Clip {
                        start,
                        offset: start,
                        len: end - start,
                        ..Default::default()
                    };
                    let mut rows = json!({"start":a,"end":b,"ops":[action]});
                    crate::evidence::project(&identity, &identity, &mut rows)?;
                    action = rows["ops"][0].take();
                    ensure!(action.is_object(), "此经过内没有可用原字");
                    if !(start..end).contains(&num(&action, "t", -1)) {
                        action["t"] = f.into();
                        if let Some(point) = action["path"].as_array().and_then(|pts| {
                            pts.iter()
                                .min_by_key(|v| v[0].as_i64().unwrap_or(f).abs_diff(f))
                        }) {
                            let quad = point[1].clone();
                            if let Ok(q) = serde_json::from_value::<Quad>(quad.clone()) {
                                action["quad"] = quad;
                                action["rect"] = json!(rect(q));
                            }
                        }
                    }
                }
            }
            Ok(action)
        })
        .collect()
}
