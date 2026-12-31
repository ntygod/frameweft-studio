//! Source-coordinate soft ink. Only the stroke path crosses the UI boundary.
//! Sample the actual decoded pixels, keeping both native alpha and recovered
//! edge colours away from the stroke. A smaller binary copy drives tracking.
use super::*;
use image::GrayImage;
#[derive(serde::Deserialize)]
struct Stroke {
    keep: bool,
    diameter: f32,
    hardness: f32,
    points: Vec<[f32; 2]>,
}

fn layer(
    p: &Project,
    id: &str,
    t: i64,
    m: &mut Media,
) -> Result<(Arc<RgbaImage>, RgbaImage, [u32; 4])> {
    let c = p.clip(id)?;
    let h = c
        .rig
        .as_ref()
        .and_then(|r| r.at(c.local(t)))
        .context("此帧没有可修轮廓，请重选主体")?;
    ensure!(c.active(t) && c.kind == "cutout", "请选择当前主体");
    let (src, _) = frames(p, c, t, m, false)?;
    let matte = if let Some(m) = &h.soft {
        m.render(&src, h.rect, false, 1., 0.)
    } else {
        crate::motion::warp(&src, c, t)
    }
    .context("读取主体轮廓失败")?;
    let region = crate::vision::pixels(&src, h.rect);
    Ok((src, matte, region))
}

/// RGB is always the unobscured source, including outside the current
/// matte. The editor uses A for the overlay and the first zoom only.
pub fn surface(p: &Project, id: &str, t: i64) -> Result<Vec<u8>> {
    let (src, matte, [x, y, w, h]) = layer(p, id, t, &mut Media::default())?;
    let mut data = Vec::with_capacity(24 + src.len());
    for v in [src.width(), src.height(), x, y, w, h] {
        data.extend(v.to_le_bytes())
    }
    data.extend_from_slice(src.as_raw());
    let stride = src.width() as usize * 4;
    for (line, row) in data[24..].chunks_exact_mut(stride).enumerate() {
        for a in row.iter_mut().skip(3).step_by(4) {
            *a = 0;
        }
        if (y..y + h).contains(&(line as u32)) {
            for (pixel, m) in row[x as usize * 4..(x + w) as usize * 4]
                .chunks_exact_mut(4)
                .zip(matte.as_raw()[(line - y as usize) * w as usize * 4..].chunks_exact(4))
            {
                pixel[3] = m[3]
            }
        }
    }
    Ok(data)
}

pub(super) fn paint(p: &mut Project, id: &str, t: i64, data: &Value) -> Result<Delta> {
    let strokes: Vec<Stroke> = serde_json::from_value(data.clone())?;
    ensure!(
        !strokes.is_empty()
            && strokes.len() <= 4096
            && strokes.iter().map(|s| s.points.len()).sum::<usize>() <= 65536,
        "请分次保存笔画"
    );
    let mut decoder = Media::default();
    let (src, old, [x, y, bw, bh]) = layer(p, id, t, &mut decoder)?;
    let [sw, sh] = [src.width(), src.height()];
    let (mut l, mut u, mut r, mut b) = (x, y, x + bw, y + bh);
    for s in &strokes {
        ensure!(
            (0.5..=256.).contains(&s.diameter)
                && (0.0..=1.).contains(&s.hardness)
                && !s.points.is_empty(),
            "请指定有效笔刷大小和硬度"
        );
        let pad = s.diameter * 0.5 + 2.;
        for &[a, c] in &s.points {
            ensure!(
                (0.0..=1.).contains(&a) && (0.0..=1.).contains(&c),
                "笔刷超出了原片范围"
            );
            let (px, py) = (a * sw as f32, c * sh as f32);
            l = l.min((px - pad) as u32);
            u = u.min((py - pad) as u32);
            r = r.max((px + pad).ceil() as u32).min(sw);
            b = b.max((py + pad).ceil() as u32).min(sh);
        }
    }
    let (w, h) = (r - l, b - u);
    let mut tile = RgbaImage::new(w, h);
    imageops::replace(&mut tile, &old, (x - l) as i64, (y - u) as i64);
    let mut labels = vec![2u8; (w * h) as usize];
    let mut count = 0u32;
    let mut field = vec![0u8; labels.len()];
    let mut changed = Vec::new();
    let mut weights = vec![0f32; labels.len()];
    // Union all segments within each stroke before compositing. Coverage
    // must not depend on input sample density or the user's drawing speed.
    let mut work = 0usize;
    for s in strokes {
        let radius = 0.5 * s.diameter;
        let edge = (radius * (1. - s.hardness)).max(1.);
        let reach = radius + 0.5;
        let local = |[a, b]: [f32; 2]| [a * sw as f32 - l as f32, b * sh as f32 - u as f32];
        let mut a = local(s.points[0]);
        for q in s.points {
            let z = local(q);
            let vx = z[0] - a[0];
            let vy = z[1] - a[1];
            let inv = 1. / (vx * vx + vy * vy).max(1e-6);
            let x0 = (a[0].min(z[0]) - reach) as u32;
            let y0 = (a[1].min(z[1]) - reach) as u32;
            let x1 = ((a[0].max(z[0]) + reach).ceil() as u32).min(w);
            let y1 = ((a[1].max(z[1]) + reach).ceil() as u32).min(h);
            work += ((x1 - x0) * (y1 - y0)) as usize;
            ensure!(work < 400_000_000, "请分次保存大面积涂抹");
            for row in y0..y1 {
                for col in x0..x1 {
                    let dx = col as f32 + 0.5 - a[0];
                    let dy = row as f32 + 0.5 - a[1];
                    let k = ((dx * vx + dy * vy) * inv).clamp(0., 1.);
                    let d = ((dx - k * vx).powi(2) + (dy - k * vy).powi(2)).sqrt();
                    let f = ((reach - d) / edge).clamp(0., 1.);
                    let coverage = (f * f * (3. - 2. * f) * 255. + 0.5) as u8;
                    let j = (row * w + col) as usize;
                    if coverage > field[j] {
                        if field[j] == 0 {
                            changed.push(j);
                        }
                        field[j] = coverage;
                    }
                }
            }
            a = z;
        }
        for j in changed.drain(..) {
            let (i, k) = (j as u32 % w, j as u32 / w);
            let v = &mut tile[(i, k)];
            let q = std::mem::take(&mut field[j]) as u32;
            let old = v[3];
            let alpha = q as f32 / 255.;
            weights[j] = weights[j] * (1. - alpha) + if s.keep { alpha } else { -alpha };
            if s.keep && (old == 0 || q > 190) {
                *v = src[(l + i, u + k)];
            }
            v[3] = ((old as u32 * (255 - q) + if s.keep { 255 * q } else { 0 } + 127) / 255) as u8;
            if q >= 128 {
                labels[j] = u8::from(s.keep);
            }
            count += 1;
        }
    }
    let alpha = GrayImage::from_fn(w, h, |i, j| image::Luma([tile[(i, j)][3]]));
    let rect = [
        l as f64 / sw as f64,
        u as f64 / sh as f64,
        w as f64 / sw as f64,
        h as f64 / sh as f64,
    ];
    let bounds = soft::extent(alpha.as_raw(), rect, w, h);
    let scale = (1024. / w.max(h) as f64).min(1.);
    let (a, d) = (
        ((w as f64 * scale).round() as u32).max(1),
        ((h as f64 * scale).round() as u32).max(1),
    );
    let small = if scale < 1. {
        imageops::resize(&alpha, a, d, imageops::FilterType::Triangle)
    } else {
        alpha
    };
    let matte = encode(small.as_raw(), a as usize, [0, 0, a as usize, d as usize])?;
    let mut runs = vec![];
    for j in 0..d {
        let y = ((j * 2 + 1) * h / (d * 2)).min(h - 1);
        let get = |i: u32| labels[(y * w + ((i * 2 + 1) * w / (a * 2)).min(w - 1)) as usize];
        let mut i = 0;
        while i < a {
            let start = i;
            let label = get(i);
            i += 1;
            while i < a && get(i) == label {
                i += 1
            }
            if label != 2 {
                runs.push([j, start, i, label as u32])
            }
        }
    }
    crate::motion::anchor(
        p,
        &json!({"id":id,"op":"anchor","t":t,"rect":rect,"matte":matte,"paint":runs}),
    )?;
    let c = p.clips.iter_mut().find(|v| v.id == id).unwrap();
    let f = c.local(t);
    let rig = Arc::make_mut(c.rig.as_mut().unwrap());
    rig.roto = true;
    let hit = rig.frames.iter_mut().find(|v| v.f == f).unwrap();
    hit.soft = Some(Arc::new(soft::Soft::painted(&tile, count, None)?));
    hit.subject = Some(bounds);
    hit.center = [bounds[0] + bounds[2] * 0.5, bounds[1] + bounds[3] * 0.5];
    let dots = weights
        .iter()
        .copied()
        .enumerate()
        .filter_map(|(j, weight)| {
            if weight.abs() < 0.005 {
                return None;
            }
            let (x, y) = (l + j as u32 % w, u + j as u32 / w);
            let color = pixel(&src, x, y);
            Some(Dab {
                anchor: [x as f32, y as f32],
                x: x as f32,
                y: y as f32,
                weight,
                original: color,
                last: color,
                reliability: 1.,
            })
        })
        .take(140001)
        .collect();
    Ok(Delta {
        dots,
        rect: [l, u, w],
        field: weights,
        image: src,
        decoder,
    })
}

// Transport the edit, not the whole selection. The neighbouring mattes
// may contain recovered filaments or other corrections that have no
// relationship to the stroke. Displacement is subpixel and pixels are
// always sampled in the current source image.
#[derive(Clone, Copy)]
struct Dab {
    anchor: [f32; 2],
    x: f32,
    y: f32,
    weight: f32,
    original: [u8; 3],
    last: [u8; 3],
    reliability: f32,
}
fn pixel(im: &RgbaImage, x: u32, y: u32) -> [u8; 3] {
    let [r, g, b, _] = im[(x, y)].0;
    [r, g, b]
}
fn error(a: [u8; 3], b: [u8; 3]) -> f32 {
    (a[0].abs_diff(b[0]) as f32 + 2. * a[1].abs_diff(b[1]) as f32 + a[2].abs_diff(b[2]) as f32)
        * 0.25
}
pub(super) struct Delta {
    dots: Vec<Dab>,
    rect: [u32; 3],
    field: Vec<f32>,
    image: Arc<RgbaImage>,
    decoder: Media,
}
impl Delta {
    pub(super) fn local(&self) -> bool {
        self.dots.len() <= 140000
    }
    // Pull the original soft stroke through a smooth inverse displacement
    // field. Direct splatting leaves pinholes under expansion and accumulates
    // brush opacity under compression. Never sample yesterday's coverage.
    fn footprint(
        &self,
        points: &[Dab],
        now: &RgbaImage,
        [l, u, w, h]: [u32; 4],
        fade: f32,
    ) -> Vec<f32> {
        const CELL: f32 = 3.;
        let cols = (w as f32 / CELL) as usize + 2;
        let rows = (h as f32 / CELL) as usize + 2;
        let mut offsets = vec![[0f32; 4]; cols * rows];
        let neighbours = |x: f32, y: f32| {
            let (x, y) = ((x - l as f32) / CELL, (y - u as f32) / CELL);
            let base = x as usize + y as usize * cols;
            let (a, b) = (x.fract(), y.fract());
            [
                (base, (1. - a) * (1. - b)),
                (base + 1, a * (1. - b)),
                (base + cols, (1. - a) * b),
                (base + cols + 1, a * b),
            ]
        };
        let mut range = [l + w, u + h, l, u];
        for q in points {
            range[0] = range[0].min((q.x as u32).saturating_sub(2).max(l));
            range[1] = range[1].min((q.y as u32).saturating_sub(2).max(u));
            range[2] = range[2].max((q.x as u32 + 4).min(l + w));
            range[3] = range[3].max((q.y as u32 + 4).min(u + h));
            for (index, t) in neighbours(q.x, q.y) {
                let k = t * q.reliability * q.weight.abs().sqrt();
                let v = &mut offsets[index];
                v[0] += k * (q.anchor[0] - q.x);
                v[1] += k * (q.anchor[1] - q.y);
                v[2] += k * q.reliability;
                v[3] += k;
            }
        }
        let mut result = vec![0f32; (w * h) as usize];
        let [x0, y0, width] = self.rect;
        let height = self.field.len() / width as usize;
        for y in range[1]..range[3] {
            for x in range[0]..range[2] {
                let mut d = [0f32; 4];
                for (index, k) in neighbours(x as f32, y as f32) {
                    let v = offsets[index];
                    for z in 0..4 {
                        d[z] += v[z] * k;
                    }
                }
                if d[3] < 0.016 {
                    continue;
                }
                let a = x as f32 + d[0] / d[3] - x0 as f32;
                let b = y as f32 + d[1] / d[3] - y0 as f32;
                if a < 0. || b < 0. || a > width as f32 - 1. || b > height as f32 - 1. {
                    continue;
                }
                let i = a as u32;
                let j = b as u32;
                let sample = |row: u32| {
                    let s = &self.field[(row * width) as usize..];
                    s[i as usize] * (1. - a.fract())
                        + s[(i + 1).min(width - 1) as usize] * a.fract()
                };
                let weight = sample(j) * (1. - b.fract())
                    + sample((j + 1).min(height as u32 - 1)) * b.fract();
                if weight.abs() < 0.002 {
                    continue;
                }
                let observed = pixel(now, x, y);
                let source = pixel(&self.image, x0 + a.round() as u32, y0 + b.round() as u32);
                let similar = ((105. - error(observed, source)) / 56.).clamp(0., 1.);
                let confidence = (d[2] / d[3] * 1.38).min(1.) * (d[3] * 6.).min(1.);
                result[((y - u) * w + x - l) as usize] = weight * fade * confidence * similar;
            }
        }
        result
    }
    pub(super) fn update(
        mut self,
        p: &mut Project,
        id: &str,
        t: i64,
        near: bool,
        mut progress: impl FnMut(f64) -> Result<()>,
    ) -> Result<Value> {
        let started = Instant::now();
        let c = p.clip(id)?;
        let (l, r) = c.bounds();
        let f = c.local(t);
        let asset = p.asset(&c.asset)?;
        let (w, h) = self.image.dimensions();
        let distance = if near {
            p.rate().frames(1).clamp(6, 48)
        } else {
            0
        };
        let mut rig = Rig::from_clip(c, t)?;
        let mut changed = [f, f + 1];
        let mut stops = Vec::new();
        let fraction = if c.lift.is_some() { 0.65 } else { 1. };
        let mut done = 0.;
        let total = ((r - f - 1).min(distance) + (f - l).min(distance)).max(1) as f64;
        for direction in [-1, 1] {
            if distance == 0 {
                break;
            }
            let mut prev = self.image.clone();
            let mut points = self.dots.clone();
            if points.is_empty() {
                break;
            }
            for age in 1..=distance {
                let n = f + direction * age;
                if n < l || n >= r {
                    break;
                }
                let Ok(index) = rig.frames.binary_search_by_key(&n, |v| v.f) else {
                    stops.push(c.timeline(n));
                    break;
                };
                if rig
                    .shapes
                    .iter()
                    .any(|s| s.f == n && rig.keys.contains(&s.id))
                {
                    break;
                }
                done += 1.;
                progress(fraction * done / total)?;
                let hit = &mut rig.frames[index];
                let Some(old) = hit.soft.as_ref() else {
                    stops.push(c.timeline(n));
                    break;
                };
                let now = self
                    .decoder
                    .measured(asset, n, p.rate(), w, h, direction < 0)?;
                let [x, y, bw, bh] = crate::vision::pixels(&now, hit.rect);
                let area = points
                    .iter()
                    .fold([w as usize, h as usize, 0, 0], |[l, u, r, b], d| {
                        [
                            l.min(d.x as usize),
                            u.min(d.y as usize),
                            r.max(d.x as usize + 1),
                            b.max(d.y as usize + 1),
                        ]
                    });
                let roi = pad(area, 64, [w, h]);
                let (a, b) = rayon::join(|| crop(&prev, roi, [w, h]), || crop(&now, roi, [w, h]));
                let flow = crate::inbetween::Motion::new(&a, &b);
                if flow.cut && reacquire::change(&prev, &now) > 35. {
                    stops.push(c.timeline(n));
                    break;
                }
                let [left, top, _, _] = roi.map(|q| q as f32);
                points.retain_mut(|d| {
                    let (x, y) = (d.x - left, d.y - top);
                    let q = flow.motion(x, y, false);
                    let a = d.x + q.x;
                    let b = d.y + q.y;
                    if a < 0. || b < 0. || a > w as f32 - 1. || b > h as f32 - 1. {
                        return false;
                    }
                    let back = flow.motion(x + q.x, y + q.y, true);
                    let cycle = (q.x + back.x).hypot(q.y + back.y);
                    // Snap a thin stroke to the nearest matching source colour
                    // instead of dilating it every time the mask is resampled.
                    let mut best = 1e6f32;
                    let mut exact = (a, b, d.last);
                    for j in (b as u32).saturating_sub(1)..=(b as u32 + 2).min(h - 1) {
                        for i in (a as u32).saturating_sub(1)..=(a as u32 + 2).min(w - 1) {
                            let c = pixel(&now, i, j);
                            let cost = error(c, d.original) * 0.44
                                + error(c, d.last) * 0.56
                                + 12. * ((a - i as f32).powi(2) + (b - j as f32).powi(2));
                            if cost < best {
                                best = cost;
                                exact = (i as f32, j as f32, c)
                            }
                        }
                    }
                    let lock =
                        ((error(pixel(&now, a.round() as u32, b.round() as u32), d.original)
                            - best)
                            / 26.)
                            .clamp(0., 0.9);
                    d.x = a + (exact.0 - a) * lock;
                    d.y = b + (exact.1 - b) * lock;
                    d.last = exact.2;
                    let consistency = 1. / (1. + (cycle / 3.5).powi(2) + (best / 52.).powi(2));
                    d.reliability *= 0.48 + 0.52 * consistency;
                    d.reliability > 0.10 && best < 87. && cycle < 10.
                });
                if points.len() < self.dots.len() / 14 + 1 {
                    stops.push(c.timeline(n));
                    break;
                }
                let [l, u, r, b] = points
                    .iter()
                    .fold([x, y, x + bw, y + bh], |[l, u, r, b], d| {
                        [
                            l.min(d.x as u32),
                            u.min(d.y as u32),
                            r.max(d.x as u32 + 2).min(w),
                            b.max(d.y as u32 + 2).min(h),
                        ]
                    });
                let (tw, th) = (r - l, b - u);
                let mut tile = RgbaImage::new(tw, th);
                let original = old
                    .render(&now, hit.rect, false, 1., 0.)
                    .context("未能读取邻帧蒙版")?;
                imageops::replace(&mut tile, &original, (x - l) as i64, (y - u) as i64);
                let fade = ((distance + 1 - age) as f32 / (distance as f32 * 0.26)).min(1.);
                let coverage = self.footprint(&points, &now, [l, u, tw, th], fade);
                let mut count = 0;
                let mut bounds = [w, h, 0, 0];
                for (k, v) in tile.pixels_mut().enumerate() {
                    let (i, j) = (l + k as u32 % tw, u + k as u32 / tw);
                    let weight = coverage[k].clamp(-1., 1.);
                    if weight.abs() >= 0.003 {
                        let a = v[3] as f32;
                        if weight > 0. && v[3] == 0 {
                            *v = now[(i, j)]
                        }
                        v[3] = (a * (1. - weight.abs()) + 255. * weight.max(0.) + 0.5) as u8;
                        count += 1;
                    }
                    if v[3] >= 105 {
                        bounds = [
                            bounds[0].min(i),
                            bounds[1].min(j),
                            bounds[2].max(i + 1),
                            bounds[3].max(j + 1),
                        ]
                    }
                }
                if bounds[2] <= bounds[0] || bounds[3] <= bounds[1] {
                    stops.push(c.timeline(n));
                    break;
                }
                let [a, b, c, d] = bounds;
                let subject = [
                    a as f32 / w as f32,
                    b as f32 / h as f32,
                    (c - a) as f32 / w as f32,
                    (d - b) as f32 / h as f32,
                ];
                hit.subject = Some(subject);
                hit.center = [subject[0] + 0.5 * subject[2], subject[1] + 0.5 * subject[3]];
                hit.rect = [
                    l as f64 / w as f64,
                    u as f64 / h as f64,
                    tw as f64 / w as f64,
                    th as f64 / h as f64,
                ];
                hit.soft = Some(Arc::new(soft::Soft::painted(&tile, count, Some(old))?));
                changed[0] = changed[0].min(n);
                changed[1] = changed[1].max(n + 1);
                prev = now;
            }
        }
        let layer = p.clips.iter_mut().find(|v| v.id == id).unwrap();
        rig.install(layer);
        layer.raw_motion = false;
        let mut report = report(layer, false)?;
        report["stopped"] = json!(stops);
        report["analysis"] =
            json!({"backend":"brush","elapsedMs":started.elapsed().as_secs_f64()*1000.});
        finish_update(p, id, report, changed, fraction, progress)
    }
}
