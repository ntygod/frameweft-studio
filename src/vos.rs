//! Interactive video object segmentation. The neural state is temporary.
//! A solved project only needs source-space alpha and a sparse fringe colour.
use crate::matte_track::{Sample, build};
use crate::{
    media::{Media, fit},
    model::{Asset, Matte, Project},
    motion::{Rig, Shape, report},
    sam::{Bank, Features, Mask, Net},
    soft,
};
use anyhow::{Context, Result, ensure};
use image::RgbaImage;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Arc, Mutex, MutexGuard, mpsc::sync_channel},
    time::Instant,
};

const S: usize = 512;
struct Runtime {
    net: Net,
    cache: VecDeque<(Arc<RgbaImage>, Arc<Features>)>,
    hits: usize,
    forced_cpu: bool,
}
static RUNTIME: Mutex<Option<Runtime>> = Mutex::new(None);
fn runtime(cpu: bool) -> Result<MutexGuard<'static, Option<Runtime>>> {
    let mut guard = RUNTIME
        .lock()
        .map_err(|_| anyhow::anyhow!("视频分割初始化失败，请重新打开编辑器"))?;
    if guard.as_ref().is_none_or(|r| r.forced_cpu != cpu) {
        *guard = None;
        let net = if cpu {
            Net::open(false)?
        } else {
            Net::open(true).or_else(|e| {
                Net::open(false).with_context(|| format!("DirectML 不可用 ({e:#})，CPU 初始化失败"))
            })?
        };
        *guard = Some(Runtime {
            net,
            cache: VecDeque::new(),
            hits: 0,
            forced_cpu: cpu,
        });
    }
    let r = guard.as_mut().unwrap();
    r.hits = 0;
    r.net.timings.fill(0.);
    Ok(guard)
}
impl Runtime {
    // Byte comparison is cheap (usually rejects after a few bytes). It lets
    // corrected frames and a second object reuse the encoder, without path
    // aliasing or stale results after relinking or replacing source files.
    fn embed(&mut self, im: &Arc<RgbaImage>) -> Result<Arc<Features>> {
        let item = if let Some(i) = self.cache.iter().position(|(x, _)| x == im) {
            self.hits += 1;
            self.cache.remove(i).unwrap()
        } else {
            let feat = Arc::new(self.net.features(im)?);
            (im.clone(), feat)
        };
        let out = item.1.clone();
        self.cache.push_front(item);
        self.cache.truncate(24);
        Ok(out)
    }
}
pub fn prepare() -> Result<()> {
    drop(runtime(false)?);
    Ok(())
}
pub fn clear_features() {
    if let Ok(mut r) = RUNTIME.try_lock()
        && let Some(active) = r.as_mut()
    {
        active.cache.clear();
    }
}
pub fn available() -> bool {
    let path = crate::sam::model_dir();
    [
        "onnxruntime.dll",
        "constants.json",
        "vision_encoder.onnx",
        "mask_decoder.onnx",
        "memory_encoder.onnx",
        "pointer_tpos.onnx",
        "memory_attention.onnx",
    ]
    .iter()
    .all(|x| path.join(x).is_file())
}

pub fn segment(p: &Project, id: &str, t: i64, pts: &Value, cpu: bool) -> Result<Value> {
    let c = p.clip(id)?;
    ensure!(
        matches!(c.kind.as_str(), "video" | "image" | "cutout") && c.active(t),
        "请选择当前画面中的图层"
    );
    let points: Vec<[f32; 3]> = serde_json::from_value(pts.clone())?;
    ensure!(
        (1..=32).contains(&points.len())
            && points.iter().all(|&[x, y, k]| (0.0..=1.).contains(&x)
                && (0.0..=1.).contains(&y)
                && matches!(k, 0. | 1. | 2. | 3.)),
        "请在画面中点选或框选"
    );
    let im = Media::default().get("prompt", p.asset(&c.asset)?, c.local(t), p.rate(), 512, 512)?;
    let mut run = runtime(cpu)?;
    let r = run.as_mut().unwrap();
    let feat = r.embed(&im)?;
    let mask = r.net.prompt(&feat, &points)?;
    ensure!(mask.logit > 0., "未找到主体，请框选或补点");
    let box_ = Bounds::estimate(&mask, &im).context("主体过小，请框选完整主体")?;
    let [l, u, x2, y2] = box_.bounds;
    let (l, u, x2, y2) = (
        l.saturating_sub(14),
        u.saturating_sub(14),
        (x2 + 14).min(S),
        (y2 + 14).min(S),
    );
    let mut runs = Vec::new();
    for y in u..y2 {
        let mut x = l;
        while x < x2 {
            if mask.map[y * S + x] <= 0. {
                x += 1;
                continue;
            }
            let a = x;
            x += 1;
            while x < x2 && mask.map[y * S + x] > 0. {
                x += 1
            }
            runs.push([(y - u) as u32, (a - l) as u32, (x - l) as u32]);
        }
    }
    let matte = Matte {
        w: (x2 - l) as u32,
        h: (y2 - u) as u32,
        runs,
    };
    ensure!(matte.valid(), "轮廓太复杂，请缩小选区");
    Ok(
        json!([{"matte":matte,"area":box_.mass/262144.,"score":mask.iou.clamp(0.,1.),"rect":[l as f64/512.,u as f64/512.,matte.w as f64/512.,matte.h as f64/512.],"engine":if r.net.gpu{"DirectML"}else{"CPU"},"cached":r.hits>0}]),
    )
}

#[derive(Clone)]
struct Bounds {
    bounds: [usize; 4],
    mass: f32,
    center: [f32; 2],
    hist: [f32; 64],
}
impl Bounds {
    fn estimate(m: &Mask, im: &RgbaImage) -> Option<Self> {
        let (mut x0, mut y0, mut x1, mut y1) = (S, S, 0, 0);
        let (mut count, mut sx, mut sy) = (0u32, 0u32, 0u32);
        let mut hist = [0f32; 64];
        for (i, &a) in m.map.iter().enumerate() {
            if a <= 0. {
                continue;
            }
            let (x, y) = (i % S, i / S);
            x0 = x0.min(x);
            x1 = x1.max(x + 1);
            y0 = y0.min(y);
            y1 = y1.max(y + 1);
            sx += x as u32;
            sy += y as u32;
            count += 1;
            let c = &im.as_raw()[4 * i..4 * i + 3];
            let j = ((c[0] >> 6) << 4) | ((c[1] >> 6) << 2) | (c[2] >> 6);
            hist[j as usize] += 1.;
        }
        if count < 10 {
            return None;
        }
        let mass = count as f32;
        Some(Self {
            bounds: [x0, y0, x1, y1],
            mass,
            center: [sx as f32 / mass, sy as f32 / mass],
            hist: hist.map(|n| (n / mass).sqrt()),
        })
    }
    fn affinity(&self, b: &Self) -> f32 {
        self.hist.iter().zip(&b.hist).map(|(&x, &y)| x * y).sum()
    }
    fn width(&self) -> f32 {
        let [x0, y0, x1, y1] = self.bounds;
        ((x1 - x0) as f32).hypot((y1 - y0) as f32)
    }
}
fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let mut s = [0f32; 3];
    for (&x, &y) in a.iter().zip(b) {
        s[0] += x * x;
        s[1] += y * y;
        s[2] += x * y
    }
    (s[2] / (s[0] * s[1]).sqrt().max(1e-7)).clamp(0., 1.)
}
fn cut(a: &RgbaImage, b: &RgbaImage) -> bool {
    let (mut sum, mut changed) = (0, 0);
    for y in (8..S).step_by(16) {
        for x in (8..S).step_by(16) {
            let i = (y * S + x) * 4;
            let d = (0..3)
                .map(|k| a.as_raw()[i + k].abs_diff(b.as_raw()[i + k]) as i32)
                .sum::<i32>();
            sum += d;
            changed += i32::from(d > 90);
        }
    }
    sum > 1024 * 3 * 46 && changed > 680
}
impl Sample {
    fn from(m: &Mask, b: &Bounds, f: i64, s: &Shape, base: f32, identity: f32, score: f32) -> Self {
        let [l, u, r, d] = b.bounds;
        let (l, u, r, d) = (
            l.saturating_sub(8),
            u.saturating_sub(8),
            (r + 8).min(S),
            (d + 8).min(S),
        );
        let mut data = Vec::with_capacity((r - l) * (d - u));
        for y in u..d {
            data.extend(
                m.map[y * S + l..y * S + r]
                    .iter()
                    .map(|&x| (128. + 18. * x) as u8),
            );
        }
        Self {
            grid: [512, 512],
            f,
            key: s.id,
            distance: (f - s.f).abs(),
            region: [l, u, r, d],
            data,
            info: [m.iou, m.logit, identity],
            score,
            scale: (b.mass / base).sqrt().clamp(0.1, 5.),
            paired: false,
            marks: vec![],
        }
    }
    fn place(&mut self, grid: [u32; 2], offset: [u32; 2]) {
        self.grid = grid;
        for (i, v) in self.region.iter_mut().enumerate() {
            *v += offset[i % 2] as usize
        }
    }
}
// Allocate more of the fixed neural grid to a small subject. All windows
// share one source-space lattice so two independently walking crop centres
// can still fuse their logits exactly, and the alpha pass stays native.
fn extent(src: [u32; 2], keys: &[&Shape]) -> [u32; 2] {
    if std::env::var_os("FRAMEWEFT_VOS_WIDE").is_some() {
        return [512, 512];
    }
    let mut side = (src[0].max(src[1]) as f32 / 2.4).max(470.);
    for s in keys {
        let [_, _, w, h] = bounds(s);
        side = side.max((w * src[0] as f32).max(h * src[1] as f32) * 1.93)
    }
    src.map(|len| ((len as f32 / side * 512. / 16.).round() as u32 * 16).clamp(512, 1232))
}
fn bounds(s: &Shape) -> [f32; 4] {
    let m = &s.matte;
    let left = m.runs.iter().map(|r| r[1]).min().unwrap_or(0);
    let right = m.runs.iter().map(|r| r[2]).max().unwrap_or(m.w);
    let top = m.runs.first().map_or(0, |r| r[0]);
    let bottom = m.runs.last().map_or(m.h, |r| r[0] + 1);
    let [l, t, w, h] = s.rect.map(|v| v as f32);
    let (sx, sy) = (w / m.w as f32, h / m.h as f32);
    [
        l + left as f32 * sx,
        t + top as f32 * sy,
        (right - left) as f32 * sx,
        (bottom - top) as f32 * sy,
    ]
}
fn window(im: &Arc<RgbaImage>, [x, y]: [u32; 2]) -> Arc<RgbaImage> {
    if im.dimensions() == (512, 512) {
        im.clone()
    } else {
        Arc::new(image::imageops::crop_imm(&**im, x, y, 512, 512).to_image())
    }
}
fn shift_window(mut pos: [u32; 2], grid: [u32; 2], b: &Bounds) -> [u32; 2] {
    for i in 0..2 {
        let center = (b.bounds[i] + b.bounds[i + 2]) as i32 / 2;
        let change = (center - 256).clamp(-24, 24);
        if change.abs() > 20 || b.bounds[i] < 38 || b.bounds[i + 2] > 474 {
            pos[i] = (pos[i] as i32 + change).clamp(0, grid[i] as i32 - 512) as u32;
        }
    }
    pos
}
struct Seed {
    offset: [u32; 2],
    frame: Arc<RgbaImage>,
    bank: Bank,
    mask: Mask,
    area: Bounds,
}
// Preserve the last full observation separately from the visible sliver
// during an occlusion. Predict in the uncropped lattice, never in local
// window coordinates. The model can confidently return a *different*
// object after an absence, including both objects in a single mask.
struct Identity {
    center: [f32; 2],
    velocity: [f32; 2],
    bounds: Bounds,
    age: f32,
}
impl Identity {
    fn new(seed: &Seed) -> Self {
        Self {
            center: std::array::from_fn(|i| seed.area.center[i] + seed.offset[i] as f32),
            velocity: [0.; 2],
            bounds: seed.area.clone(),
            age: 0.,
        }
    }
    fn predict(&self, offset: [u32; 2]) -> [f32; 2] {
        std::array::from_fn(|i| {
            self.center[i] + self.velocity[i] * self.age.min(11.) - offset[i] as f32
        })
    }
    fn update(&mut self, area: &Bounds, offset: [u32; 2]) {
        for i in 0..2 {
            let center = area.center[i] + offset[i] as f32;
            let v = (center - self.center[i]) / self.age.max(1.);
            self.velocity[i] = 0.75 * self.velocity[i] + 0.25 * v;
            self.center[i] = center;
        }
        self.bounds = area.clone();
        self.age = 0.;
    }
    fn error(&self, area: &Bounds, offset: [u32; 2]) -> f32 {
        let [x, y] = self.predict(offset);
        (x - area.center[0]).hypot(y - area.center[1])
            / (self.bounds.width().max(40.) + self.age.min(20.) * 3.)
    }
    fn separate(&self, m: &mut Mask, offset: [u32; 2]) {
        const N: usize = 128;
        let [x, y] = self.predict(offset);
        let mut label = vec![0u16; N * N];
        for (i, &v) in m.map.iter().enumerate() {
            if v > 0. {
                label[i / S / 4 * N + i % S / 4] = 1
            }
        }
        let mut stack = Vec::new();
        let mut groups = vec![(0, 0.); 2];
        for i in 0..label.len() {
            if label[i] != 1 {
                continue;
            }
            let id = groups.len() as u16;
            label[i] = id;
            stack.push(i);
            let (mut n, mut dx, mut dy) = (0, 0., 0.);
            while let Some(j) = stack.pop() {
                n += 1;
                dx += (4 * (j % N) + 2) as f32;
                dy += (4 * (j / N) + 2) as f32;
                for v in (j / N).saturating_sub(1)..=(j / N + 1).min(N - 1) {
                    for u in (j % N).saturating_sub(1)..=(j % N + 1).min(N - 1) {
                        let k = v * N + u;
                        if label[k] == 1 {
                            label[k] = id;
                            stack.push(k)
                        }
                    }
                }
            }
            groups.push((n, (dx / n as f32 - x).hypot(dy / n as f32 - y)));
        }
        if groups.len() <= 3 {
            return;
        }
        let radius = self.bounds.width() * 0.54 + 16.;
        let dist = groups[2..]
            .iter()
            .filter(|(n, _)| *n > 12)
            .map(|p| p.1)
            .fold(f32::INFINITY, f32::min);
        if dist > radius {
            return;
        }
        let mut changed = false;
        for (i, v) in m.map.iter_mut().enumerate() {
            let id = label[i / S / 4 * N + i % S / 4] as usize;
            if id > 1 && groups[id].1 > radius.max(dist + 0.35 * radius) {
                *v = -8.;
                changed = true;
            }
        }
        if changed {
            m.tokens = None
        }
    }
}
struct Walk<'a> {
    grid: [u32; 2],
    model: &'a mut Runtime,
    media: Media,
    asset: &'a Asset,
    rate: crate::clock::Rate,
    n: i64,
    done: i64,
    total: i64,
    cuts: Vec<i64>,
    progress: &'a mut dyn FnMut(f64) -> Result<()>,
}
impl Walk<'_> {
    fn step(&mut self, n: i64) -> Result<()> {
        self.done += n;
        (self.progress)(0.03 + 0.95 * (self.done as f64 / self.total as f64).min(1.))
    }
    fn seed(&mut self, s: &Shape) -> Result<Seed> {
        self.step(1)?;
        let [gw, gh] = self.grid;
        let full = self
            .media
            .get("inference", self.asset, s.f, self.rate, gw, gh)?;
        let [x, y, w, h] = bounds(s);
        let offset = std::array::from_fn(|i| {
            let center = [x + w * 0.5, y + h * 0.5][i] * self.grid[i] as f32;
            (center.round() as u32)
                .saturating_sub(256)
                .min(self.grid[i] - 512)
        });
        let frame = window(&full, offset);
        let feat = self.model.embed(&frame)?;
        let [l, u, w, h] = crate::vision::pixels(&full, s.rect);
        let resized = s.matte.raster(w, h);
        let mut map = vec![-8f32; S * S];
        let (mut x0, mut y0, mut x1, mut y1) = (512, 512, 0, 0);
        for y in 0..h {
            for x in 0..w {
                let value = resized[(x, y)][0];
                let (x, y) = (
                    (x + l).wrapping_sub(offset[0]),
                    (y + u).wrapping_sub(offset[1]),
                );
                if x >= 512 || y >= 512 {
                    continue;
                }
                map[(x + y * 512) as usize] = (value as f32 - 127.5) / 16.;
                if value >= 128 {
                    x0 = x0.min(x);
                    x1 = x1.max(x + 1);
                    y0 = y0.min(y);
                    y1 = y1.max(y + 1);
                }
            }
        }
        ensure!(x1 > x0 && y1 > y0, "参考轮廓过小，无法建立视频记忆");
        // Obtain an identity pointer for the marked object, then encode the
        // user's actual brush/selected mask rather than the box prediction.
        let mut mask = self.model.net.prompt(
            &feat,
            &[
                [x0 as f32 / 512., y0 as f32 / 512., 2.],
                [x1 as f32 / 512., y1 as f32 / 512., 3.],
            ],
        )?;
        mask.map = map;
        mask.logit = 8.;
        mask.iou = 1.;
        let area = Bounds::estimate(&mask, &frame).context("参考轮廓太小，请放大选区")?;
        let bank = self.model.net.begin(&feat, &mask, s.f, self.n)?;
        Ok(Seed {
            offset,
            bank,
            mask,
            frame,
            area,
        })
    }
    fn run(
        &mut self,
        s: &Shape,
        seed: &Seed,
        end: i64,
        mut send: impl FnMut(Sample) -> Result<()>,
    ) -> Result<()> {
        let dir = (end - s.f).signum();
        let mut lock = Identity::new(seed);
        let mut bank = seed.bank.clone();
        let mut prev = seed.frame.clone();
        let mut offset = seed.offset;
        let mut last_offset = offset;
        let mut brush = crate::brush::Brush::new(s, self.grid, offset);
        let mut last = seed.area.clone();
        let mut speed = [0f32; 2];
        let mut gap = 0;
        let trace = std::env::var_os("FRAMEWEFT_VOS_TRACE").is_some();
        let max_missing = (self.rate.hz() * 1.5).round() as i64;
        for j in 1..=(end - s.f).abs() {
            self.step(1)?;
            let f = s.f + j * dir;
            let [gw, gh] = self.grid;
            let full = self
                .media
                .get("inference", self.asset, f, self.rate, gw, gh)?;
            let next = if gap == 0 {
                shift_window(offset, self.grid, &last)
            } else {
                offset
            };
            let frame = window(&full, next);
            if cut(&prev, &frame) && (next == offset || cut(&prev, &window(&full, offset))) {
                self.cuts.push(f);
                self.step((end - f).abs())?;
                break;
            }
            offset = next;
            let feat = self.model.embed(&frame)?;
            lock.age += 1.;
            let mut mask = self.model.net.predict(&bank, &feat, f)?;
            if mask.logit > 0. && (lock.age > 1. || mask.logit < 5.5) {
                lock.separate(&mut mask, offset);
            }
            let candidate = if mask.logit > 0. && mask.iou > 0.34 {
                Bounds::estimate(&mask, &frame)
            } else {
                None
            };
            let mut accepted = false;
            if let Some(area) = candidate {
                let app = area.affinity(&seed.area);
                let nearby = area.affinity(&last);
                let cos = cosine(&seed.mask.pointer, &mask.pointer);
                let identity = 0.47 * app + 0.30 * nearby + 0.23 * cos;
                let ratio = area.mass / last.mass;
                let dt = (gap + 1) as f32;
                let [dx, dy] = std::array::from_fn(|i| {
                    area.center[i] + offset[i] as f32
                        - last.center[i]
                        - last_offset[i] as f32
                        - speed[i] * dt.min(4.)
                });
                let drift = dx.hypot(dy) / (last.width().max(28.) + 12. * dt.min(6.));
                let gone = area.mass / seed.area.mass < 0.035;
                let spatial = lock.error(&area, offset);
                let plausible = if gap == 0 {
                    (drift < 0.85 || (identity > 0.80 && mask.logit > 4.8 && drift < 1.32))
                        && ((0.095..5.8).contains(&ratio)
                            || (ratio > 5.8 && area.mass < 1.4 * lock.bounds.mass))
                        && (lock.age <= 2. || spatial < 0.59 || mask.logit > 5.0)
                        && identity > 0.38
                        && nearby > 0.31
                } else {
                    mask.logit > 1.25
                        && (spatial < 0.48 || (mask.logit > 5. && spatial < 0.90))
                        && drift < 0.74 + 0.026 * dt.min(18.)
                        && identity > 0.54
                        && app > 0.34
                        && mask.iou > 0.52
                        && (0.10..9.).contains(&ratio)
                };
                if trace {
                    eprintln!(
                        "vos {f} iou {:.3} obj {:.2} mass {} jump {:.3} ref {:.2} near {:.2} cos {:.2} id {:.2} spatial {spatial:.3} ok {}",
                        mask.iou,
                        mask.logit,
                        area.mass,
                        drift,
                        app,
                        nearby,
                        cos,
                        identity,
                        plausible && !gone
                    )
                }
                if !gone && plausible {
                    accepted = true;
                    let mut score =
                        0.63 * mask.iou + 0.25 * identity + 0.12 * (mask.logit / 5.).min(1.);
                    if gap > 0
                        || drift > 0.38
                        || identity < 0.54
                        || !(0.50..1.95).contains(&ratio)
                        || mask.logit < 2.0
                        || mask.iou < 0.62
                    {
                        score = score.min(0.58);
                    }
                    let mut sample = Sample::from(
                        &mask,
                        &area,
                        f,
                        s,
                        seed.area.mass,
                        identity,
                        score.clamp(0., 1.),
                    );
                    brush.advance(
                        &seed.frame,
                        &prev,
                        &frame,
                        [
                            area.center[0] - last.center[0],
                            area.center[1] - last.center[1],
                        ],
                        j,
                    );
                    sample.place(self.grid, offset);
                    sample.marks = brush.marks(self.grid, offset);
                    send(sample)?;
                    // Freeze memory on a doubtful or nearly hidden object. Do not
                    // teach the network a transient occluder as a new appearance.
                    // A fast but unambiguous observation is still useful for
                    // motion prediction. Keep the stricter memory update gate.
                    let moving = gap == 0
                        && identity > 0.84
                        && mask.logit > 4.0
                        && mask.iou > 0.80
                        && (0.66..1.55).contains(&ratio);
                    if (score > 0.62 || moving) && area.mass > 0.62 * lock.bounds.mass {
                        lock.update(&area, offset);
                    }
                    if score > 0.62 && area.mass > seed.area.mass * 0.19 && lock.age < 2. {
                        self.model.net.push(&mut bank, &feat, &mask, f)?;
                    }
                    for i in 0..2 {
                        speed[i] = 0.6 * speed[i]
                            + 0.4
                                * (area.center[i] + offset[i] as f32
                                    - last.center[i]
                                    - last_offset[i] as f32)
                                / dt;
                    }
                    last_offset = offset;
                    last = area;
                    gap = 0;
                }
            } else if trace {
                eprintln!("vos {f} missing iou {:.2} obj {:.2}", mask.iou, mask.logit)
            }
            prev = frame;
            if !accepted {
                brush.clear();
                gap += 1;
                if gap >= max_missing {
                    self.step((end - f).abs())?;
                    break;
                }
            }
        }
        Ok(())
    }
}
pub fn follow(
    p: &mut Project,
    id: &str,
    t: i64,
    between: bool,
    cpu: bool,
    mut progress: impl FnMut(f64) -> Result<()>,
) -> Result<Value> {
    let started = Instant::now();
    let c = p.clip(id)?;
    let asset = p.asset(&c.asset)?;
    ensure!(
        c.kind == "cutout" && c.mask == "subject" && c.active(t) && asset.kind == "video",
        "请选择视频主体层并把播放头移到该层"
    );
    let mut rig = Rig::from_clip(c, t)?;
    let mut keys: Vec<_> = rig
        .shapes
        .iter()
        .filter(|s| rig.keys.contains(&s.id) && s.f >= c.bounds().0 && s.f < c.bounds().1)
        .collect();
    keys.sort_by_key(|s| s.f);
    ensure!(!keys.is_empty(), "请在片段内选择主体，添加参考帧");
    let (mut lo, mut hi) = c.bounds();
    if between {
        let i = keys
            .windows(2)
            .position(|w| w[0].f <= c.local(t) && w[1].f >= c.local(t))
            .context("请把播放头移至两个参考帧之间")?;
        lo = keys[i].f;
        hi = keys[i + 1].f + 1;
        keys = keys[i..=i + 1].to_vec();
    }
    ensure!(
        hi - lo <= 18000,
        "单次最多分析 18000 帧，可在两个参考帧间分析"
    );
    let (w, h) = fit(p, asset);
    let grid = extent([w, h], &keys);
    let rate = p.rate();
    let total = hi - lo + keys.last().unwrap().f - keys[0].f + 1 - keys.len() as i64;
    progress(0.01)?;
    let mut guard = runtime(cpu)?;
    let r = guard.as_mut().unwrap();
    let init = started.elapsed().as_secs_f64() * 1e3;
    progress(0.03)?;
    let (hits, refine_ms, decode_ms, cuts) = std::thread::scope(|scope| -> Result<_> {
        // Bound the CPU queue to two cropped logit planes. Decoding and matting at
        // the working resolution overlap the GPU on a different cursor.
        let (tx, rx) = sync_channel::<Sample>(2);
        let refs = &keys;
        let worker = scope.spawn(move || -> Result<_> {
            let mut media = Media::default();
            let mut history = None;
            let mut lookback = soft::Lookback::default();
            let mut bases = BTreeMap::new();
            let mut guides = BTreeMap::new();
            let mut hits = Vec::new();
            let (mut cost, mut read) = (0., 0.);
            let mut bytes = 0;
            for sample in rx {
                let now = Instant::now();
                let src = media.get("matte", asset, sample.f, rate, w, h)?;
                read += now.elapsed().as_secs_f64() * 1e3;
                let now = Instant::now();
                let manual = refs.iter().find(|s| s.f == sample.f).copied();
                let basis = bases.entry(sample.key).or_default();
                let guided = !sample.marks.is_empty();
                let hit = build(
                    sample,
                    &src,
                    &mut guides,
                    &mut history,
                    manual,
                    basis,
                    false,
                )?;
                lookback.revisit(
                    &mut hits,
                    history.as_ref().unwrap(),
                    manual.is_some() || guided || hit.soft.as_ref().is_some_and(|m| m.guided > 0),
                )?;
                bytes += hit.soft.as_ref().map_or(0, |m| m.bytes());
                ensure!(bytes < 384 << 20, "本段轮廓数据过大，请分段分析");
                hits.push(hit);
                cost += now.elapsed().as_secs_f64() * 1e3;
            }
            Ok((hits, cost, read))
        });
        let mut walk = Walk {
            grid,
            model: r,
            media: Media::default(),
            asset,
            rate,
            n: hi - lo,
            done: 0,
            total,
            cuts: vec![],
            progress: &mut progress,
        };
        let send = |s: Sample| tx.send(s).map_err(|_| anyhow::anyhow!("轮廓分析中断"));
        let result = (|| -> Result<()> {
            let mut pending = BTreeMap::new();
            for (i, &s) in keys.iter().enumerate() {
                let seed = walk.seed(s)?;
                let mut anchor =
                    Sample::from(&seed.mask, &seed.area, s.f, s, seed.area.mass, 1., 1.);
                anchor.place(grid, seed.offset);
                anchor.marks =
                    crate::brush::Brush::new(s, grid, seed.offset).marks(grid, seed.offset);
                send(anchor)?;
                if i == 0 {
                    walk.run(s, &seed, lo, send)?
                } else {
                    walk.run(s, &seed, keys[i - 1].f + 1, |v| {
                        if let Some(a) = pending.remove(&v.f) {
                            send(v.combine(a))
                        } else {
                            send(v)
                        }
                    })?;
                    for v in std::mem::take(&mut pending).into_values() {
                        send(v)?
                    }
                }
                if let Some(next) = keys.get(i + 1) {
                    let mut bytes = 0;
                    walk.run(s, &seed, next.f - 1, |v| {
                        bytes += v.data.len()
                            + v.marks.len() * std::mem::size_of::<crate::brush::Mark>();
                        ensure!(
                            bytes < 256 << 20,
                            "两参考帧之间的主体过大，请在中间补一个参考帧"
                        );
                        pending.insert(v.f, v);
                        Ok(())
                    })?;
                } else {
                    walk.run(s, &seed, hi - 1, send)?
                }
            }
            Ok(())
        })();
        drop(tx);
        let (hits, cost, read) = worker
            .join()
            .map_err(|_| anyhow::anyhow!("轮廓分析中断"))??;
        result?;
        Ok((hits, cost, read, walk.cuts))
    })?;
    progress(1.)?;
    let frames = hits.len();
    rig.frames.retain(|h| h.f < lo || h.f >= hi);
    rig.frames.extend(hits);
    rig.frames.sort_by_key(|h| h.f);
    let cuts: Vec<_> = cuts.into_iter().map(|f| c.timeline(f)).collect();
    let c = p.clips.iter_mut().find(|v| v.id == id).unwrap();
    rig.roto = false;
    rig.install(c);
    c.raw_motion = false;
    let mut out = report(c, false)?;
    out["cuts"] = json!(cuts);
    out["analysis"] = json!({"backend":if r.net.gpu{"DirectML"}else{"CPU"},"frames":frames,"lattice":grid,"initMs":init,"networkMs":r.net.timings,"featuresReused":r.hits,"refineMs":refine_ms,"readMs":decode_ms,"elapsedMs":started.elapsed().as_secs_f64()*1e3});
    p.check()?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn colliding_directions_do_not_blend_two_subjects() {
        let sample = |l: usize, a: u8| Sample {
            grid: [1024, 512],
            f: 120,
            key: 2,
            distance: 4,
            region: [l, 20, l + 10, 21],
            data: vec![a; 10],
            info: [1., 1., 1.],
            score: 1.,
            scale: 1.,
            paired: false,
            marks: vec![],
        };
        let positive = sample(410, 170).combine(sample(411, 210));
        assert!(positive.paired);
        assert_eq!(positive.at(412, 20), 190);
        let conflict = sample(410, 190).combine(sample(540, 210));
        assert!(!conflict.paired);
        assert!(conflict.score < 0.64);
        assert_eq!(conflict.at(540, 20), 0);
        assert_eq!(conflict.at(410, 20), 190);
    }
}
