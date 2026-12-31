//! Classical, bounded matte for small printed overlays. Seed a chromatic
//! region using contrast to a surrounding ring. Trace the exterior instead
//! of punching holes through lettering inside the emblem. Decline weak masks.
use crate::{blueprint, lift, vision};
use crate::{locate::Rect, media::Media, model::*};
use anyhow::{Context, Result, ensure};
use image::RgbaImage;
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// A printed badge may have a thin keyline of a second colour. Accept it
/// only when the same outer transition runs along all four sides. Sampling
/// distant corners alone would include nearby lettering and drop shadows.
fn printed_border(
    colors: &[[u8; 3]],
    stride: usize,
    [l, t, r, b]: [usize; 4],
    face: [i32; 3],
) -> usize {
    let depth = ((r - l).min(b - t) / 7)
        .min(14)
        .min(l)
        .min(t)
        .min(stride - r)
        .min(colors.len() / stride - b);
    if depth < 2 {
        return 0;
    }
    let dist = |a: [i32; 3], b: [i32; 3]| (0..3).map(|k| (a[k] - b[k]).pow(2)).sum::<i32>();
    let lines = |d: usize| {
        std::array::from_fn::<_, 4, _>(|edge| {
            let points = std::array::from_fn::<_, 17, _>(|n| {
                let x = l + (n + 2) * (r - l) / 20;
                let y = t + (n + 2) * (b - t) / 20;
                let (u, v) = match edge {
                    0 => (l - d, y),
                    1 => (r + d - 1, y),
                    2 => (x, t - d),
                    _ => (x, b + d - 1),
                };
                colors[v * stride + u].map(i32::from)
            });
            let median = std::array::from_fn(|k| {
                let mut row = points.map(|c| c[k]);
                *row.select_nth_unstable(8).1
            });
            let uniform = points
                .iter()
                .filter(|&&p| dist(median, p) <= 40 * 40)
                .count()
                >= 14;
            (median, uniform)
        })
    };
    let mut rim = lines(1);
    let mut best = (48 * 48, 0);
    for d in 1..depth {
        if rim
            .iter()
            .any(|&(c, plain)| !plain || dist(c, rim[0].0) > 48 * 48 || dist(c, face) < 44 * 44)
        {
            break;
        }
        let outside = lines(d + 1);
        let contrast = (0..4).map(|i| dist(rim[i].0, outside[i].0)).min().unwrap();
        if contrast > best.0 {
            best = (contrast, d);
        }
        // An anti-aliased inner edge is possible. Do not cross a second
        // abrupt transition to pick up an unrelated surrounding panel.
        if contrast > 110 * 110 && d > 1 {
            break;
        }
        rim = outside;
    }
    best.1
}

fn peel(im: &RgbaImage, r: Rect) -> Result<(Rect, Matte, bool)> {
    let [x, y, w, h] = vision::pixels(im, r);
    ensure!(
        w >= 10 && h >= 10 && w.max(h) < 650,
        "目标需为 10 至 649 像素的小图标"
    );
    let x0 = x.saturating_sub(w / 4);
    let y0 = y.saturating_sub(h / 4);
    let pw = (x + w + w / 4).min(im.width()) - x0;
    let ph = (y + h + h / 4).min(im.height()) - y0;
    let mut colors = vec![];
    let mut votes = BTreeMap::<[u8; 3], (f32, i32, [i32; 3])>::new();
    for j in 0..ph {
        for i in 0..pw {
            let q = im.get_pixel(x0 + i, y0 + j);
            let dist = (((x0 + i) as f32 - x as f32) / w as f32 - 0.5)
                .abs()
                .max((((y0 + j) as f32 - y as f32) / h as f32 - 0.5).abs());
            let rgb = [q[0], q[1], q[2]];
            let item = votes.entry(rgb.map(|v| v / 22)).or_default();
            item.0 += if dist < 0.38 {
                1.
            } else if dist < 0.51 {
                0.25
            } else {
                -1.3
            };
            item.1 += 1;
            for k in 0..3 {
                item.2[k] += rgb[k] as i32;
            }
            colors.push(rgb)
        }
    }
    let &(weight, n, total) = votes
        .values()
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .context("未找到印刷区域")?;
    ensure!(
        weight > 0.038 * (w * h) as f32,
        "找不到清晰图标，请框紧目标"
    );
    let rgb = total.map(|x| x / n);
    let mut mask = colors
        .iter()
        .map(|c| {
            if (0..3).map(|k| (c[k] as i32 - rgb[k]).pow(2)).sum::<i32>() < 72 * 72 {
                1u8
            } else {
                0
            }
        })
        .collect::<Vec<_>>();
    let (pw, ph) = (pw as usize, ph as usize);
    let mut outer = vec![];
    for i in 0..mask.len() {
        let (x, y) = (i % pw, i / pw);
        if x == 0 || y == 0 || x == pw - 1 || y == ph - 1 {
            outer.push(i)
        }
    }
    while let Some(i) = outer.pop() {
        if mask[i] != 0 {
            continue;
        }
        mask[i] = 2;
        let x = i % pw;
        if x > 0 {
            outer.push(i - 1)
        }
        if x < pw - 1 {
            outer.push(i + 1)
        }
        if i >= pw {
            outer.push(i - pw)
        }
        if i + pw < mask.len() {
            outer.push(i + pw)
        }
    }
    let mut best = vec![];
    for at in 0..mask.len() {
        if mask[at] >= 2 {
            continue;
        }
        let mut ids = vec![at];
        mask[at] = 3;
        let mut pos = 0;
        while pos < ids.len() {
            let i = ids[pos];
            pos += 1;
            let (a, b) = (i % pw, i / pw);
            for j in b.saturating_sub(1)..=(b + 1).min(ph - 1) {
                for k in a.saturating_sub(1)..=(a + 1).min(pw - 1) {
                    let pt = j * pw + k;
                    if mask[pt] < 2 {
                        mask[pt] = 3;
                        ids.push(pt);
                    }
                }
            }
        }
        if ids.len() > best.len() {
            best = ids
        }
    }
    ensure!(
        best.len() as f32 > 0.13 * (w * h) as f32,
        "未找到连通图标轮廓"
    );
    mask.fill(0);
    let (mut l, mut top, mut right, mut b) = (pw, ph, 0, 0);
    for i in best {
        l = l.min(i % pw);
        top = top.min(i / pw);
        right = right.max(i % pw + 1);
        b = b.max(i / pw + 1);
        mask[i] = 1;
    }
    // Moment fit with a trimmed tail. Sharp marks often share a few
    // compressed pixels with a similar coloured branch or specular highlight.
    let mut pts = mask
        .iter()
        .enumerate()
        .filter(|(_, v)| **v == 1)
        .map(|(i, _)| ((i % pw) as f64 + 0.5, (i / pw) as f64 + 0.5))
        .collect::<Vec<_>>();
    let mut circle = false;
    for _ in 0..4 {
        let n = pts.len() as f64;
        let cx = pts.iter().map(|p| p.0).sum::<f64>() / n;
        let cy = pts.iter().map(|p| p.1).sum::<f64>() / n;
        let rx = 2. * (pts.iter().map(|p| (p.0 - cx).powi(2)).sum::<f64>() / n).sqrt();
        let ry = 2. * (pts.iter().map(|p| (p.1 - cy).powi(2)).sum::<f64>() / n).sqrt();
        if rx < 4. || ry < 4. {
            break;
        }
        let dist = |x: f64, y: f64| ((x - cx) / rx).powi(2) + ((y - cy) / ry).powi(2);
        let mut both = 0;
        let mut any = 0;
        for (i, &v) in mask.iter().enumerate() {
            let inside = dist((i % pw) as f64 + 0.5, (i / pw) as f64 + 0.5) <= 1.;
            if inside && v == 1 {
                both += 1
            }
            if inside || v == 1 {
                any += 1
            }
        }
        let count = pts.len();
        pts.retain(|p| dist(p.0, p.1) < 1.15);
        if count - pts.len() <= pts.len() / 500 && both * 100 >= any * 92 {
            l = (cx - rx).round().max(1.) as usize;
            top = (cy - ry).round().max(1.) as usize;
            right = ((cx + rx).round() as usize).min(pw - 1);
            b = ((cy + ry).round() as usize).min(ph - 1);

            // Locate the actual colour transition on opposite arcs to avoid
            // sampling one extra column of the old background. The median
            // rejects small highlights or touching leaf edges.
            let width_hint = |v: f64| (1.4 * v) as usize;
            let mut xs = vec![];
            let mut ys = vec![];
            let match_pixel = |i: usize, j: usize| {
                (0..3)
                    .map(|k| (colors[j * pw + i][k] as i32 - rgb[k]).pow(2))
                    .sum::<i32>()
                    < 50 * 50
            };
            for j in (cy - ry * 0.48) as usize..=((cy + ry * 0.48) as usize).min(ph - 1) {
                let mut row =
                    (l.saturating_sub(1)..(right + 1).min(pw)).filter(|&x| match_pixel(x, j));
                if let (Some(i), Some(k)) = (row.next(), row.next_back())
                    && k - i > width_hint(rx)
                {
                    xs.push((i + k + 1, k + 1 - i));
                }
            }
            for i in (cx - rx * 0.48) as usize..=((cx + rx * 0.48) as usize).min(pw - 1) {
                let mut col =
                    (top.saturating_sub(1)..(b + 1).min(ph)).filter(|&y| match_pixel(i, y));
                if let (Some(j), Some(k)) = (col.next(), col.next_back())
                    && k - j > width_hint(ry)
                {
                    ys.push((j + k + 1, k + 1 - j));
                }
            }
            let fit = |mut arcs: Vec<(usize, usize)>, left: &mut usize, end: &mut usize| {
                if arcs.len() < 5 {
                    return;
                }
                arcs.sort_unstable();
                let center = arcs[arcs.len() / 2].0;
                arcs.sort_unstable_by_key(|a| a.1);
                let span = arcs[arcs.len() * 4 / 5].1;
                if center.abs_diff(*left + *end) > 6
                    || span.abs_diff(*end - *left) > 5
                    || center < span
                {
                    return;
                }
                let offset = (center - span) / 2;
                *left = offset;
                *end = offset + span;
            };
            fit(xs, &mut l, &mut right);
            fit(ys, &mut top, &mut b);

            circle = true;
            break;
        }
    }
    if !circle && mask.iter().filter(|&&v| v == 1).count() * 100 >= (right - l) * (b - top) * 96 {
        let border = printed_border(&colors, pw, [l, top, right, b], rgb);
        if border > 0 {
            l -= border;
            top -= border;
            right += border;
            b += border;
            for y in top..b {
                mask[y * pw + l..y * pw + right].fill(1);
            }
        }
    }
    let (width, height) = ((right - l) as u32, (b - top) as u32);
    ensure!(
        l > 0 && top > 0 && right < pw && b < ph && width * height >= w * h / 6,
        "轮廓越出选区，请重新框选或明确指定几何形状"
    );
    let mut runs = vec![];
    for j in top..b {
        let mut start = None;
        for i in l..=right {
            if mask[j * pw + i] == 1 {
                start.get_or_insert(i);
            } else if let Some(k) = start.take() {
                runs.push([(j - top) as u32, (k - l) as u32, (i - l) as u32])
            }
        }
    }
    Ok((
        [
            (x0 + l as u32) as f64 / im.width() as f64,
            (y0 + top as u32) as f64 / im.height() as f64,
            width as f64 / im.width() as f64,
            height as f64 / im.height() as f64,
        ],
        Matte {
            w: width,
            h: height,
            runs,
        },
        circle,
    ))
}

/// A stationary printed overlay should compare against itself, not the
/// high contrast background passing the corners of its bounding box.
fn fixed_span(
    p: &Project,
    c: &Clip,
    t: i64,
    lo: i64,
    hi: i64,
    r: Rect,
    matte: &Matte,
    check: &impl Fn() -> Result<()>,
) -> Result<Option<Value>> {
    let a = p.asset(&c.asset)?;
    let ratio = (720. / (a.w.max(a.h) as f64)).min(1.);
    let (w, h) = (
        (a.w as f64 * ratio).round() as u32,
        (a.h as f64 * ratio).round() as u32,
    );
    let key = Media::default().get(&c.id, a, c.local(t), p.rate(), w, h)?;
    let [x, y, b, d] = vision::pixels(&key, r);
    if b.min(d) < 10 {
        return Ok(None);
    }
    let mask = matte.raster(b, d);
    let mut points = vec![];
    let step = ((b * d / 900) as f64).sqrt().max(1.) as usize;
    for j in (1..d - 1).step_by(step) {
        for i in (1..b - 1).step_by(step) {
            if [(i - 1, j), (i + 1, j), (i, j - 1), (i, j + 1)]
                .into_iter()
                .all(|(u, v)| mask[(u, v)][0] > 208)
            {
                points.push((x + i, y + j, key[(x + i, y + j)]))
            }
        }
    }
    if points.len() < 40 {
        return Ok(None);
    }
    let mut ok = vec![];
    let mut media = Media::linear();
    for f in lo..hi {
        check()?;
        let img = media.get(&c.id, a, c.local(f), p.rate(), w, h)?;
        let matched = points
            .iter()
            .filter(|&&(i, j, px)| {
                (0..3)
                    .map(|k| img[(i, j)][k].abs_diff(px[k]) as i32)
                    .sum::<i32>()
                    < 56
            })
            .count();
        ok.push(matched * 100 >= points.len() * 86)
    }
    let mut l = t;
    let mut h = t + 1;
    while l > lo && ok[(l - lo - 1) as usize] {
        l -= 1
    }
    while h < hi && ok[(h - lo) as usize] {
        h += 1
    }
    Ok(
        (h - l >= 4 && (h - l) * 3 >= (hi - lo) * 2)
            .then(|| json!({"start":l,"end":h,"motion":[]})),
    )
}

#[derive(serde::Deserialize, Clone, Copy, Default)]
#[serde(rename_all = "lowercase")]
enum Shape {
    #[default]
    Auto,
    Ellipse,
    Rect,
}
#[derive(serde::Deserialize)]
pub struct Graphic {
    pub id: String,
    pub t: i64,
    pub rect: Rect,
    start: Option<i64>,
    end: Option<i64>,
    #[serde(default)]
    shape: Shape,
    #[serde(default)]
    remove: bool,
    #[serde(default)]
    dx: f64,
    #[serde(default)]
    dy: f64,
    scale: Option<f64>,
}
pub struct Extracted {
    pub key: String,
    pub shape: &'static str,
    pub rect: Rect,
    pub span: [i64; 2],
}
impl Graphic {
    pub fn guided(
        source: String,
        t: i64,
        rect: Rect,
        shot: Option<crate::action::Span>,
        v: &Value,
    ) -> Result<Self> {
        Ok(Self {
            id: source,
            t,
            rect,
            start: shot.map(|r| r.0),
            end: shot.map(|r| r.1),
            shape: v
                .get("shape")
                .filter(|s| !s.is_null())
                .map(|s| serde_json::from_value(s.clone()))
                .transpose()?
                .unwrap_or_default(),
            remove: v["remove"] == true,
            dx: v["dx"].as_f64().unwrap_or_default(),
            dy: v["dy"].as_f64().unwrap_or_default(),
            scale: v["scale"].as_f64(),
        })
    }
    pub fn apply(
        self,
        p: &mut Project,
        media: &mut Media,
        progress: impl Fn(f64, &str) -> Result<()>,
    ) -> Result<Extracted> {
        let source = self.id;
        let c = p.clip(&source)?.clone();
        let t = self.t;
        ensure!(
            c.kind == "video" && c.active(t) && !c.hidden && valid_rect(self.rect),
            "请在当前可见视频内框选图形"
        );
        let mut rect = self.rect;
        progress(0.01, "定位图形所在镜头")?;
        let [lo, hi] = match (self.start, self.end) {
            (Some(l), Some(h)) => [l.max(c.start), h.min(c.end())],
            (None, None) => {
                crate::locate::Window::scan(p, &c, t, || progress(0.03, "定位图形所在镜头"))?
                    .resolve(p, &c, None, || progress(0.06, "延续镜头边界"))?
            }
            _ => anyhow::bail!("请同时指定起点和终点"),
        };
        ensure!(lo <= t && t < hi, "图形区间应包含参考帧");
        let scope = crate::evidence::Window::new(&c, lo, hi)?;
        let [lo, hi] = [scope.film.start, scope.film.end()];
        let pivot = c.local(t);
        crate::evidence::track_budget(hi - lo, size_of::<(i64, Rect, f64)>())?;
        progress(0.12, "分离印刷轮廓")?;
        ensure!(rect[2] * rect[3] < 0.26, "请缩小图形范围");
        let mut stationary = None;
        let mut mask = Value::Null;
        let shape = match self.shape {
            Shape::Rect => "rect",
            Shape::Ellipse => "ellipse",
            _ => {
                let (tight, matte, circle) =
                    peel(media.source(p, &scope.film, pivot)?.as_ref(), rect)?;
                rect = tight;
                stationary = fixed_span(p, &scope.film, pivot, lo, hi, tight, &matte, &|| {
                    progress(0.13, "核对图形边界")
                })?;
                mask = json!(matte);
                if circle { "ellipse" } else { "subject" }
            }
        };
        let spans = if let Some(hit) = stationary {
            json!({"layers":[hit]})
        } else {
            blueprint::search(
                &scope.project(p),
                &json!({"id":source,"t":pivot,"start":lo,"end":hi,"rect":rect}),
                |s| progress(0.13 + 0.22 * s, "确认图形持续时间"),
            )?
        };
        let confirmed = spans["layers"]
            .as_array()
            .and_then(|a| {
                a.iter()
                    .find(|s| num(s, "start", lo) <= pivot && pivot < num(s, "end", hi))
            })
            .context("没有可靠的跨帧匹配")?;
        let (l, r) = (
            num(confirmed, "start", lo).max(lo),
            num(confirmed, "end", hi).min(hi),
        );
        ensure!(r - l >= 4 || hi - lo <= 4, "相似区域只出现几帧，需手动检查");
        let (src_l, src_r) = (l, r);
        let [l, r] = scope
            .edit
            .visits(l as f64 - 0.5, r as f64 - 0.5)
            .into_iter()
            .find(|&[l, r]| l <= t && t < r)
            .context("图形不在当前播放时段内")?;
        let key = vision::extract(
            p,
            &json!({"op":"cutout","mask":shape,"matte":mask,"id":source,"start":l,"end":r,"rect":rect,"t":t}),
        )?;
        let part = p.clips.iter_mut().find(|c| c.id == key).unwrap();
        if let Ok(motion) = serde_json::from_value::<Vec<(i64, Rect)>>(confirmed["motion"].clone())
            && motion.len() > 1
        {
            part.motion = motion
                .into_iter()
                .filter(|(f, _)| src_l <= *f && *f < src_r)
                .collect()
        }
        let remove = self.remove;
        if !remove {
            let scale = self.scale.unwrap_or(1.);
            let values =
                json!({"dx":self.dx,"dy":self.dy,"scale":part.scale*scale,"pivot":"subject"});
            let patch =
                crate::properties::Patch::parse(p, p.clip(&key)?, t, false, &values, false)?;
            crate::action::Edit::Set(key.clone(), patch).apply(p)?;
            let part = p.clip(&key)?;
            p.check_clip(part)?;
            let (x, y) =
                crate::coords::subject_center(crate::media::fit(p, p.asset(&part.asset)?), part, t);
            ensure!(
                x >= 0. && y >= 0. && x < p.width as f64 && y < p.height as f64,
                "图标中心越界"
            );
        }
        lift::bake(
            p,
            &key,
            &json!({"mode":if remove{"remove"}else{"lift"},"expand":4.5,"method":"texture","overlay":true}),
            |s, label| progress(0.35 + 0.65 * s, label),
        )?;
        Ok(Extracted {
            key,
            shape,
            rect,
            span: [l, r],
        })
    }
}
