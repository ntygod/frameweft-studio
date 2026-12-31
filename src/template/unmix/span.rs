//! Look near the selected frame for an entry and exit local to the box.
//! A cut or pan also changes the surrounding ring. These are suggestions;
//! full resolution plate registration and fitting remain independent checks.
use super::{Media, Request};
use crate::model::*;
use anyhow::{Context, Result, ensure};
use image::RgbaImage;
use serde_json::{Value, json};

fn change(a: &RgbaImage, b: &RgbaImage, [x, y, w, h]: [u32; 4]) -> f32 {
    let pad = (h.min(w) / 4).clamp(4, 24);
    let step = ((w * h) as f32 / 1200.).sqrt().max(1.) as usize;
    let delta = |motion: bool| {
        let mut bins = [[0usize; 64]; 2];
        for v in (y.saturating_sub(pad)..(y + h + pad).min(a.height())).step_by(step) {
            for u in (x.saturating_sub(pad)..(x + w + pad).min(a.width())).step_by(step) {
                let k = usize::from(u < x || u >= x + w || v < y || v >= y + h);
                let p = a[(u, v)];
                let error = |q: image::Rgba<u8>| {
                    (0..3).map(|i| p[i].abs_diff(q[i]) as usize).sum::<usize>()
                };
                let mut d = error(b[(u, v)]);
                if motion && d > 12 {
                    // A moving leaf at one depth can hide an entry elsewhere
                    // in the box. Discount colours present a few pixels away.
                    for j in (v.saturating_sub(6)..=(v + 6).min(b.height() - 1)).step_by(3) {
                        for i in (u.saturating_sub(6)..=(u + 6).min(b.width() - 1)).step_by(3) {
                            d = d.min(error(b[(i, j)]));
                        }
                    }
                }
                bins[k][(d / 6).min(63)] += 1;
            }
        }
        bins
    };
    let high = |hist: &[usize; 64]| {
        let total = (hist.iter().sum::<usize>() / 4).max(1);
        let mut n = total;
        let mut sum = 0;
        for i in (0..64).rev() {
            let take = n.min(hist[i]);
            sum += i * take;
            n -= take;
            if n == 0 {
                break;
            }
        }
        2. * sum as f32 / total as f32
    };
    let [inside, ring] = delta(false);
    let change = high(&inside);
    let score = change - 1.18 * high(&ring);
    if score <= 7. && change > 14. {
        let [inside, ring] = delta(true);
        return score.max((high(&inside) - 1.18 * high(&ring)).min(9.));
    }
    score
}

pub fn suggest(
    p: &Project,
    v: &Value,
    mut progress: impl FnMut(f64, &str) -> Result<()>,
) -> Result<Value> {
    let request: Request = serde_json::from_value(v.clone())?;
    let t = request.t.context("请选择图形清晰可见的一帧")?;
    let c = p.clip(&request.id)?;
    let rect = request.rect.context("请框选图形")?;
    let (range, source) = locate(p, c, t, rect, [c.start, c.end()], &mut progress)?;
    Ok(json!({"range":range,"source":source}))
}

pub(crate) fn locate(
    p: &Project,
    c: &Clip,
    t: i64,
    rect: [f64; 4],
    limits: [i64; 2],
    mut progress: impl FnMut(f64, &str) -> Result<()>,
) -> Result<(Option<[i64; 2]>, [i64; 2])> {
    ensure!(
        c.kind == "video" && c.active(t) && (limits[0]..limits[1]).contains(&t) && valid_rect(rect),
        "请在当前视频内框选图形"
    );
    let film =
        crate::evidence::Window::new(c, limits[0].max(c.start), limits[1].min(c.end()))?.film;
    let a = p.asset(&c.asset)?;
    let pivot = c.local(t);
    let radius = (p.fps * 6).clamp(36, 180);
    let (lo, hi) = (
        (pivot - radius).max(film.start),
        (pivot + radius + 1).min(film.end()),
    );
    let scale = (512. / a.w.max(a.h) as f64).min(1.);
    let (w, h) = (
        (a.w as f64 * scale).round().max(1.) as u32,
        (a.h as f64 * scale).round().max(1.) as u32,
    );
    let box_px = crate::coords::pixel_rect((w, h), rect);
    let mut media = Media::linear();
    let mut prev = media.source_at_size(&film, a, lo, p.rate(), w, h)?;
    let mut hits = vec![];
    for f in lo + 1..hi {
        progress(
            (f - lo) as f64 / (hi - lo) as f64,
            "寻找图形出现和消失的位置",
        )?;
        let now = media.source_at_size(&film, a, f, p.rate(), w, h)?;
        let d = change(&prev, &now, box_px);
        if d > 7. {
            hits.push((f, d));
        }
        prev = now;
    }
    let edge = |left: bool| {
        hits.iter()
            .filter(|(f, _)| (*f <= pivot) == left)
            .max_by(|(f, u), (g, v)| {
                let score = |t: i64, k: f32| k / (1. + 0.012 * (t - pivot).abs() as f32);
                score(*f, *u).total_cmp(&score(*g, *v))
            })
            .map(|q| q.0)
    };
    let range = edge(true).zip(edge(false)).and_then(|(l, r)| {
        c.visits(l as f64 - 0.5, r as f64 - 0.5)
            .into_iter()
            .find(|&[x, y]| x <= t && t < y && y - x >= 2)
    });
    Ok((range, [lo, hi]))
}
