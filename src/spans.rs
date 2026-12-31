//! Time-bounded OCR. Shot changes are tested on every frame, independently
//! of the OCR cadence. Correlation refines first/last appearance between samples.
use crate::{media::*, model::*, vision::*};
use anyhow::{Result, ensure};
use image::RgbaImage;
use serde_json::{Value, json};

type Rect = [f64; 4];
struct Observation {
    shot: usize,
    text: String,
    normalized: String,
    first: i64,
    last: i64,
    count: usize,
    rect: Rect,
    tail: Rect,
    moved: bool,
    prev: Vec<f32>,
    interrupted: bool,
}
fn grid(img: &RgbaImage) -> Vec<i32> {
    let (w, h) = img.dimensions();
    let mut data = Vec::with_capacity(32 * 18 * 3);
    for y in 0..18 {
        for x in 0..32 {
            let p = img[((2 * x + 1) * w / 64, (2 * y + 1) * h / 36)];
            for k in 0..3 {
                data.push(p[k] as i32)
            }
        }
    }
    data
}
fn signature(img: &RgbaImage, r: Rect) -> Vec<f32> {
    let [x, y, w, h] = pixels(img, r);
    let mut v = Vec::with_capacity(64 * 16);
    for j in 0..16 {
        for i in 0..64 {
            let c = img[(x + (2 * i + 1) * w / 128, y + (2 * j + 1) * h / 32)];
            v.push(c[0] as f32 * 0.28 + c[1] as f32 * 0.58 + c[2] as f32 * 0.14)
        }
    }
    let avg = v.iter().sum::<f32>() / v.len() as f32;
    for x in &mut v {
        *x -= avg
    }
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1.);
    for x in &mut v {
        *x /= norm
    }
    v
}
fn match_score(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}
fn nearby(a: Rect, b: Rect) -> bool {
    (0..2).all(|i| {
        let delta = (a[i] + a[i + 2] * 0.5 - b[i] - b[i + 2] * 0.5).abs();
        delta < a[i + 2].max(b[i + 2]) * 0.48
            && (a[i + 2] / b[i + 2]).max(b[i + 2] / a[i + 2]) < 1.65
    })
}
pub fn discover(
    p: &Project,
    id: &str,
    start: i64,
    end: i64,
    step: i64,
    mut update: impl FnMut(f64) -> Result<()>,
) -> Result<Value> {
    if crate::ocr::available() {
        return crate::text_index::index(p, id, start, end, step, update);
    }
    let c = p.clip(id)?;
    ensure!(
        matches!(c.kind.as_str(), "video" | "image")
            && c.start <= start
            && start < end
            && end <= c.end(),
        "请选择当前片段内的时段"
    );
    ensure!(
        step >= 1 && step <= p.rate().frames(3),
        "采样间隔必须在 1 帧至 3 秒内"
    );
    let asset = p.asset(&c.asset)?;
    let (w, h) = fit(p, asset);
    let scale = (1280. / w.max(h) as f64).min(1.);
    let (w, h) = (
        ((w as f64 * scale).round() as u32).max(1),
        ((h as f64 * scale).round() as u32).max(1),
    );
    let mut media = Media::default();
    let mut get = |t| media.get("discover", asset, c.local(t), p.rate(), w, h);
    let mut tracks: Vec<Observation> = vec![];
    let mut bounds = vec![start];
    let mut last_grid: Vec<i32> = vec![];
    let mut previous = start - 1;
    let mut samples = 0;
    let mut active = Vec::<usize>::new();
    for t in start..end {
        update(0.78 * (t - start) as f64 / (end - start) as f64)?;
        let frame = get(t)?;
        let g = grid(&frame);
        let cut = !last_grid.is_empty()
            && g.iter()
                .zip(&last_grid)
                .map(|(a, b)| (a - b).abs())
                .sum::<i32>()
                > g.len() as i32 * 32;
        last_grid = g;
        if cut {
            bounds.push(t)
        }
        let shot = bounds.len() - 1;
        if !cut && t != start && t != end - 1 && (t - start) % step != 0 {
            for &ix in &active {
                let v = &mut tracks[ix];
                if v.interrupted {
                    continue;
                }
                if match_score(&v.prev, &signature(&frame, v.tail)) < 0.26 {
                    v.interrupted = true
                }
            }
            continue;
        }
        let mut next = vec![];
        samples += 1;
        for item in scan(&frame, [0., 0., 1., 1.])? {
            let r: Rect = serde_json::from_value(item["rect"].clone())?;
            let text = text(&item, "text")?;
            let normalized = text.split_whitespace().collect::<String>();
            if normalized.is_empty() {
                continue;
            }
            let sig = signature(&frame, r);
            let existing = active.iter().copied().rev().find(|&ix| {
                let v = &tracks[ix];
                v.shot == shot
                    && v.last == previous
                    && !v.interrupted
                    && v.normalized == normalized
                    && nearby(v.tail, r)
            });
            if let Some(ix) = existing {
                next.push(ix);
                let v = &mut tracks[ix];
                v.moved |= (r[0] - v.rect[0]).abs() * w as f64 > 5.
                    || (r[1] - v.rect[1]).abs() * h as f64 > 5.;
                v.tail = r;
                v.last = t;
                v.count += 1;
                v.prev = sig;
            } else {
                next.push(tracks.len());
                tracks.push(Observation {
                    shot,
                    text,
                    normalized,
                    first: t,
                    last: t,
                    rect: r,
                    tail: r,
                    count: 1,
                    moved: false,
                    prev: sig,
                    interrupted: false,
                })
            }
        }
        active = next;
        previous = t;
    }
    bounds.push(end);
    let mut ops = vec![];
    let mut used: std::collections::HashSet<String> =
        p.clips.iter().map(|c| c.param.clone()).collect();
    let mut index = 1;
    for (i, v) in tracks.iter().enumerate() {
        let percent = 0.78 + 0.22 * i as f64 / tracks.len().max(1) as f64;
        update(percent)?;
        let mut l = v.first;
        let mut b = v.last + 1;
        if step > 1 && l > bounds[v.shot] {
            let ref_img = get(l)?;
            let sig = signature(&ref_img, v.rect);
            for f in (bounds[v.shot].max(l - step + 1)..l).rev() {
                update(percent)?;
                if match_score(&sig, &signature(&*get(f)?, v.rect)) < 0.81 {
                    break;
                }
                l = f;
            }
        }
        if step > 1 && b < bounds[v.shot + 1] {
            for f in b..bounds[v.shot + 1].min(b + step - 1) {
                update(percent)?;
                if match_score(&v.prev, &signature(&*get(f)?, v.tail)) < 0.81 {
                    break;
                }
                b = f + 1;
            }
        }
        let key = loop {
            let k = format!("screen_{index:03}");
            index += 1;
            if used.insert(k.clone()) {
                break k;
            }
        };
        let already = p.clips.iter().any(|a| {
            a.parent == id && a.start < b && a.end() > l && nearby(a.region(v.first), v.rect)
        });
        let uncertain = v.count < 2
            || v.moved
            || v.rect[3] * (h as f64) < 34.
            || v.normalized.chars().count() < 2;
        ops.push(
            json!({"op":"patch","id":id,"t":v.first,"start":l,"end":b,"rect":v.rect,
            "original":v.text,"text":v.text,"param":key,"observations":v.count,"shot":v.shot+1,
            "needsReview":uncertain,"moving":v.moved,"existing":already}),
        );
    }
    update(1.)?;
    Ok(
        json!({"engine":"Windows OCR","clip":id,"start":start,"end":end,"base":p.revision,"ops":ops,"samples":samples,"cuts":&bounds[1..bounds.len()-1],"step":step}),
    )
}
