//! PP-OCRv6, native BGR input, DB support polygons and batched CTC decoding.
//! Fixed DML shapes amortise graph compilation across clips. No web service.
use crate::{
    homography::*,
    plane::{Quad, rect},
};
use anyhow::{Context, Result, ensure};
use image::RgbaImage;
use ort::{execution_providers::DirectMLExecutionProvider, session::Session, value::Tensor};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::sync::{Mutex, MutexGuard};

const DW: usize = 960;
const DH: usize = 544;
const BATCH: usize = 4;
const LONG_BATCH: usize = 2;
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Line {
    pub text: String,
    pub quad: Quad,
    pub rect: [f64; 4],
    pub detection: f32,
    pub confidence: f32,
    pub scores: Vec<f32>,
    pub sharpness: f32,
}
pub fn available() -> bool {
    let p = crate::sam::model_dir();
    p.join("onnxruntime.dll").is_file()
        && [
            "v6_small_det.onnx",
            "v6_medium_rec.onnx",
            "v6_medium_rec.yml",
        ]
        .iter()
        .all(|name| p.join("ocr").join(name).is_file())
}
pub struct Reader {
    det: Option<Session>,
    rec: Session,
    wide: Option<Session>,
    dic: Vec<char>,
    pub gpu: bool,
    pub detected: usize,
    pub read: usize,
}
static MODEL: Mutex<Option<Reader>> = Mutex::new(None);
pub fn acquire() -> Result<MutexGuard<'static, Option<Reader>>> {
    let mut s = MODEL
        .lock()
        .map_err(|_| anyhow::anyhow!("请重启识别引擎"))?;
    if s.is_none() {
        *s = Some(
            Reader::open(std::env::var_os("FRAMEWEFT_OCR_CPU").is_none())
                .or_else(|_| Reader::open(false))?,
        );
    }
    Ok(s)
}
fn graph(name: &str, gpu: bool, wide: bool) -> Result<Session> {
    let mut builder = Session::builder()?
        .with_parallel_execution(false)?
        .with_memory_pattern(false)?
        .with_inter_threads(1)?
        .with_intra_threads(if gpu { 2 } else { 5 })?
        .with_config_entry("session.intra_op.allow_spinning", "0")?;
    if gpu {
        // DML can prepare a single dispatch plan when all dimensions are
        // fixed. Wide labels have a separate, smaller batch.
        if name.contains("det") {
            builder = builder
                .with_dimension_override("DynamicDimension.0", 1)?
                .with_dimension_override("DynamicDimension.1", DH as i64)?
                .with_dimension_override("DynamicDimension.2", DW as i64)?;
        } else {
            builder = builder
                .with_dimension_override(
                    "DynamicDimension.0",
                    if wide {
                        LONG_BATCH as i64
                    } else {
                        BATCH as i64
                    },
                )?
                .with_dimension_override("DynamicDimension.1", if wide { 768 } else { 320 })?;
        }
        builder = builder.with_execution_providers([DirectMLExecutionProvider::default()
            .build()
            .error_on_failure()])?
    }
    Ok(builder.commit_from_file(crate::sam::model_dir().join("ocr").join(name))?)
}
impl Reader {
    fn open(gpu: bool) -> Result<Self> {
        Self::load(gpu, true)
    }

    /// A few supplied quads in a short-lived CLI call cost less on CPU
    /// than compiling fixed DirectML graphs for detection and both widths.
    pub(crate) fn line_reader() -> Result<Self> {
        Self::load(false, false)
    }

    fn load(gpu: bool, detect: bool) -> Result<Self> {
        let root = crate::sam::model_dir();
        ort::init_from(root.join("onnxruntime.dll").to_string_lossy())
            .with_telemetry(false)
            .commit()?;
        // This is the single-codepoint character_dict in the pinned inference.yml.
        // CTC index zero is blank. The final (extra) output is space.
        let raw = std::fs::read_to_string(root.join("ocr/v6_medium_rec.yml"))?;
        let mut dic = vec!['\0'];
        for item in raw
            .lines()
            .skip_while(|s| s.trim() != "character_dict:")
            .skip(1)
        {
            let Some(s) = item.strip_prefix("  - ") else {
                break;
            };
            let ch = if s.starts_with('\'') {
                s.chars().nth(1)
            } else {
                s.chars().next()
            };
            dic.push(ch.context("缺少字典字符")?);
        }
        dic.push(' ');
        ensure!(dic.len() == 18710, "字符表与模型不符");
        Ok(Self {
            det: detect
                .then(|| graph("v6_small_det.onnx", gpu, false))
                .transpose()?,
            rec: graph("v6_medium_rec.onnx", gpu, false)?,
            wide: None,
            dic,
            gpu,
            read: 0,
            detected: 0,
        })
    }
    pub fn detect(&mut self, img: &RgbaImage, roi: [u32; 4]) -> Result<Vec<Line>> {
        let [x, y, w, h] = roi;
        let k = (DW as f32 / w as f32).min(DH as f32 / h as f32);
        let (a, b) = (
            (k * w as f32).round() as usize,
            (k * h as f32).round() as usize,
        );
        let (l, t) = ((DW - a) / 2, (DH - b) / 2);
        let mut input = vec![0f32; DW * DH * 3];
        let dx = w as f32 / a as f32;
        let dy = h as f32 / b as f32;
        let mean = [0.485, 0.456, 0.406];
        let scale = [1. / 0.229, 1. / 0.224, 1. / 0.225];
        // Sample the three planar channels in one traversal. Reuse column
        // weights and split disjoint row bands while DML consumes the last job.
        let xs = (0..a)
            .map(|i| {
                let px =
                    (x as f32 + (i as f32 + 0.5) * dx - 0.5).clamp(0., (img.width() - 1) as f32);
                let n = px as usize;
                (
                    n * 4,
                    (n + 1).min(img.width() as usize - 1) * 4,
                    px - n as f32,
                )
            })
            .collect::<Vec<_>>();
        let (blue, rest) = input.split_at_mut(DW * DH);
        let (green, red) = rest.split_at_mut(DW * DH);
        let stride = img.width() as usize * 4;
        blue.par_chunks_mut(DW)
            .zip(green.par_chunks_mut(DW))
            .zip(red.par_chunks_mut(DW))
            .enumerate()
            .with_min_len(38)
            .for_each(|(j, ((b0, b1), b2))| {
                if j < t || j >= t + b {
                    return;
                }
                let py = (y as f32 + (j as f32 - t as f32 + 0.5) * dy - 0.5)
                    .clamp(0., (img.height() - 1) as f32);
                let low = py as usize;
                let v = py - low as f32;
                let high = (low + 1).min(img.height() as usize - 1);
                let top = &img.as_raw()[low * stride..(low + 1) * stride];
                let bottom = &img.as_raw()[high * stride..(high + 1) * stride];
                for (i, &(left, right, u)) in xs.iter().enumerate() {
                    let val = |idx: usize| {
                        let k = 2 - idx;
                        let p = (1. - v)
                            * ((1. - u) * top[left + k] as f32 + u * top[right + k] as f32)
                            + v * ((1. - u) * bottom[left + k] as f32
                                + u * bottom[right + k] as f32);
                        (p * (1. / 255.) - mean[idx]) * scale[idx]
                    };
                    b0[l + i] = val(0);
                    b1[l + i] = val(1);
                    b2[l + i] = val(2);
                }
            });
        let z = Tensor::from_array(([1, 3, DH, DW], input))?;
        let out = self
            .det
            .as_mut()
            .context("未加载文字检测器")?
            .run(ort::inputs![z])?;
        self.detected += 1;
        let mut prob = out[0].try_extract_tensor::<f32>()?.1.to_vec();
        ensure!(prob.len() == DW * DH, "检测模型尺寸不符");
        let mut lines = vec![];
        let mut points = vec![];
        for pos in 0..prob.len() {
            if prob[pos] < 0.2 {
                continue;
            }
            let mut total = prob[pos];
            prob[pos] = 0.;
            points.clear();
            points.push(pos);
            let mut n = 0;
            while n < points.len() {
                let p = points[n];
                n += 1;
                for q in [p.wrapping_sub(DW), p.wrapping_sub(1), p + 1, p + DW] {
                    if q < prob.len() && prob[q] >= 0.2 && (q % DW).abs_diff(p % DW) <= 1 {
                        points.push(q);
                        total += prob[q];
                        prob[q] = 0.;
                    }
                }
            }
            let score = total / n as f32;
            if n < 14 || score < 0.45 {
                continue;
            }
            if let Some(corners) = support(&points) {
                let quad = corners.map(|[u, v]| {
                    [
                        (x as f32 + (u - l as f32) * dx) / img.width() as f32,
                        (y as f32 + (v - t as f32) * dy) / img.height() as f32,
                    ]
                });
                if !crate::plane::valid(quad) {
                    continue;
                }
                let r = rect(quad);
                if !crate::model::valid_rect(r)
                    || r[2] * (img.width() as f64) < 6.
                    || r[3] * (img.height() as f64) < 5.
                {
                    continue;
                }
                let near = |i: f32, j: f32| i < j + 1.5;
                if corners.iter().any(|&[u, v]| {
                    (x > 0 && near(u, l as f32))
                        || (y > 0 && near(v, t as f32))
                        || (x + w < img.width() && near((l + a) as f32, u))
                        || (y + h < img.height() && near((t + b) as f32, v))
                }) {
                    continue;
                }
                lines.push(Line {
                    quad,
                    rect: r,
                    detection: score,
                    ..Line::default()
                });
            }
        }
        lines.sort_by(|a, b| b.detection.total_cmp(&a.detection));
        lines.truncate(180);
        Ok(lines)
    }
    pub fn boxes(&mut self, img: &RgbaImage, roi: [u32; 4], detail: bool) -> Result<Vec<Line>> {
        let [l, t, w, h] = roi;
        let mut lines = self.detect(img, roi)?;
        if detail && (w > 1250 || h > 780) {
            let nx = if w > 1250 {
                if w > 2900 { 3 } else { 2 }
            } else {
                1
            };
            let ny = if h > 780 {
                if h > 1670 { 3 } else { 2 }
            } else {
                1
            };
            let a = if nx == 1 { w } else { w * 5 / (nx * 4) };
            let b = if ny == 1 { h } else { h * 6 / (ny * 5) };
            for j in 0..ny {
                for i in 0..nx {
                    let x = (w - a) * i / (nx - 1).max(1);
                    let y = (h - b) * j / (ny - 1).max(1);
                    for z in self.detect(img, [l + x, t + y, a, b])? {
                        if let Some(v) = lines.iter_mut().find(|v| overlap(v.rect, z.rect) > 0.59) {
                            if z.detection + 0.06 > v.detection
                                && z.rect[2] > v.rect[2] * 0.8
                                && z.rect[2] < v.rect[2] * 1.5
                            {
                                *v = z
                            }
                        } else {
                            lines.push(z)
                        }
                    }
                }
            }
        }
        lines.sort_by(|a, b| {
            a.rect[1]
                .total_cmp(&b.rect[1])
                .then(a.rect[0].total_cmp(&b.rect[0]))
        });
        Ok(lines)
    }
    pub fn recognize(&mut self, img: &RgbaImage, lines: &mut [Line]) -> Result<()> {
        for wide in [false, true] {
            let mut ix = vec![];
            for (i, z) in lines.iter().enumerate() {
                let [w, h] = size(sized(z.quad, img.width() as f32, img.height() as f32));
                let width = (w * 48. / h).round().max(12.) as usize;
                if wide == (width > 348) {
                    ix.push((i, width))
                }
            }
            let rw = if wide { 768 } else { 320 };
            if wide && self.gpu && !ix.is_empty() && self.wide.is_none() {
                self.wide = Some(graph("v6_medium_rec.onnx", self.gpu, true)?)
            }
            let cap = if wide { LONG_BATCH } else { BATCH };
            for batch in ix.chunks(cap) {
                self.read += batch.len();
                let n = if self.gpu { cap } else { batch.len() };
                let mut input = vec![0f32; n * 3 * 48 * rw];
                for (k, &(i, width)) in batch.iter().enumerate() {
                    let map = H::new(sized(
                        lines[i].quad,
                        img.width() as f32,
                        img.height() as f32,
                    ));
                    let width = width.min(rw);
                    let mut energy = 0.;
                    for j in 0..48 {
                        let mut prev = 0.;
                        for x in 0..width {
                            let p = map.at(
                                (2 * x + 1) as f32 / width as f32 - 1.,
                                (2 * j + 1) as f32 / 48. - 1.,
                            );
                            let s = rgb(img, p);
                            if x > 0 {
                                energy += (s[1] - prev).abs()
                            }
                            prev = s[1];
                            for c in 0..3 {
                                input[((k * 3 + c) * 48 + j) * rw + x] =
                                    s[2 - c] * (1. / 127.5) - 1.
                            }
                        }
                    }
                    lines[i].sharpness = energy / (width * 48) as f32;
                }
                let sess = if wide && self.gpu {
                    self.wide.as_mut().unwrap()
                } else {
                    &mut self.rec
                };
                let z = Tensor::from_array(([n, 3, 48, rw], input))?;
                let out = sess.run(ort::inputs![z])?;
                let (shape, prob) = out[0].try_extract_tensor::<f32>()?;
                let d = self.dic.len();
                let compact = if out.len() == 2 {
                    let ids = out[1].try_extract_tensor::<i64>()?.1;
                    ensure!(
                        ids.len() == prob.len() && shape[2] == 1,
                        "压缩识别输出尺寸不符"
                    );
                    Some(ids)
                } else {
                    ensure!(shape[2] == d as i64, "字符集不匹配");
                    None
                };
                let steps = shape[1] as usize;
                for (line, (data, &(i, _))) in
                    prob.chunks_exact(prob.len() / n).zip(batch).enumerate()
                {
                    let z = &mut lines[i];
                    z.scores.clear();
                    z.text.clear();
                    let mut last = 0;
                    for (j, row) in data
                        .chunks_exact(if compact.is_some() { 1 } else { d })
                        .enumerate()
                    {
                        let (ch, peak) = if let Some(ids) = compact {
                            (ids[line * steps + j] as usize, row[0])
                        } else {
                            // Softmax. A majority blank cannot lose argmax.
                            // Positive finite probabilities have the same order
                            // as their binary representation (SIMD max reduction).
                            if row[0] > 0.5 {
                                last = 0;
                                continue;
                            }
                            let peak = f32::from_bits(
                                row.iter().map(|v| v.to_bits()).max().unwrap_or_default(),
                            );
                            let ch = row.iter().position(|v| *v == peak).unwrap_or(0);
                            (ch, peak)
                        };
                        if ch != 0 && ch < d && ch != last {
                            z.text.push(self.dic[ch]);
                            z.scores.push(peak)
                        }
                        last = ch;
                    }
                    z.confidence = z.scores.iter().sum::<f32>() / z.scores.len().max(1) as f32;
                    crate::typography::spacing(img, z);
                }
            }
        }
        Ok(())
    }
}
pub fn scan(img: &RgbaImage, roi: [u32; 4]) -> Result<Vec<Line>> {
    let mut state = acquire()?;
    let s = state.as_mut().unwrap();
    let run = |s: &mut Reader| -> Result<Vec<Line>> {
        let mut lines = s.boxes(img, roi, true)?;
        s.recognize(img, &mut lines)?;
        lines.retain(useful);
        Ok(lines)
    };
    match run(s) {
        Err(_) if s.gpu => {
            *s = Reader::open(false)?;
            run(s)
        }
        res => res,
    }
}
pub fn useful(v: &Line) -> bool {
    let n = v.text.chars().filter(|c| c.is_alphanumeric()).count();
    n > 0 && v.confidence > if n == 1 { 0.82 } else { 0.55 }
}
pub fn overlap(a: [f64; 4], b: [f64; 4]) -> f64 {
    let area = |r: [f64; 4]| r[2] * r[3];
    let d = |i: usize| ((a[i] + a[i + 2]).min(b[i] + b[i + 2]) - a[i].max(b[i])).max(0.);
    d(0) * d(1) / area(a).min(area(b)).max(1e-12)
}
#[inline(always)]
pub fn rgb(img: &RgbaImage, [x, y]: [f32; 2]) -> [f32; 3] {
    let (w, h) = img.dimensions();
    let (x, y) = (
        (x - 0.5).clamp(0., (w - 1) as f32),
        (y - 0.5).clamp(0., (h - 1) as f32),
    );
    let (i, j) = (x as u32, y as u32);
    let (u, v) = (x - i as f32, y - j as f32);
    let (a, b, c, d) = (
        img[(i, j)],
        img[((i + 1).min(w - 1), j)],
        img[(i, (j + 1).min(h - 1))],
        img[((i + 1).min(w - 1), (j + 1).min(h - 1))],
    );
    std::array::from_fn(|k| {
        (1. - v) * ((1. - u) * a[k] as f32 + u * b[k] as f32)
            + v * ((1. - u) * c[k] as f32 + u * d[k] as f32)
    })
}

// Fit the long axis first, then the two independent envelopes of the
// shrunken DB line. Ignore rounded tips when estimating perspective.
fn support(points: &[usize]) -> Option<Quad> {
    let mut mean = [0.; 2];
    let pt = |v: usize| [(v % DW) as f32 + 0.5, (v / DW) as f32 + 0.5];
    let n = points.len() as f32;
    for &p in points {
        let [x, y] = pt(p);
        mean[0] += x;
        mean[1] += y
    }
    mean = mean.map(|v| v / n);
    let mut cov = [0.; 3];
    for &p in points {
        let [x, y] = pt(p);
        let (x, y) = (x - mean[0], y - mean[1]);
        cov[0] += x * x;
        cov[1] += x * y;
        cov[2] += y * y
    }
    let mut theta = 0.5 * (2. * cov[1]).atan2(cov[0] - cov[2]);
    if theta.abs() < 0.012 || (cov[0] - cov[2]).hypot(2. * cov[1]) < 0.25 * (cov[0] + cov[2]) {
        theta = 0.
    }
    let (s, c) = theta.sin_cos();
    let uv = |p| {
        let [x, y] = pt(p);
        let (x, y) = (x - mean[0], y - mean[1]);
        [x * c + y * s, y * c - x * s]
    };
    let (mut l, mut r, mut t, mut b) = (1e5f32, -1e5f32, 1e5f32, -1e5f32);
    for &p in points {
        let [x, y] = uv(p);
        l = l.min(x);
        r = r.max(x);
        t = t.min(y);
        b = b.max(y)
    }
    let (w, h) = (r - l + 1., b - t + 1.);
    if h < 2.4 || w < 3. {
        return None;
    }
    let mut slope = [0.; 2];
    let mut mid = [t, b];
    if w > 2.4 * h && w > 28. {
        let mut envelope = [[1e5f32, -1e5f32]; 16];
        for &p in points {
            let [x, y] = uv(p);
            let e = &mut envelope[(((x - l) * 16. / w) as usize).min(15)];
            e[0] = e[0].min(y);
            e[1] = e[1].max(y)
        }
        for k in 0..2 {
            let mut a = vec![];
            let mut v = vec![];
            for i in 1..15 {
                if envelope[i][0] > envelope[i][1] {
                    continue;
                }
                for j in i + 4..15 {
                    if envelope[j][0] <= envelope[j][1] {
                        a.push((envelope[j][k] - envelope[i][k]) * 16. / (j - i) as f32)
                    }
                }
            }
            if a.len() < 6 {
                continue;
            }
            a.sort_by(f32::total_cmp);
            slope[k] = a[a.len() / 2].clamp(-0.48 * h, 0.48 * h);
            for (i, p) in envelope.iter().enumerate().take(15).skip(1) {
                if p[0] <= p[1] {
                    v.push(p[k] - slope[k] * ((i as f32 + 0.5) / 16. - 0.5))
                }
            }
            v.sort_by(f32::total_cmp);
            mid[k] = v[if k == 0 { v.len() / 4 } else { v.len() * 3 / 4 }];
        }
    }
    let mut q = [[0.; 2]; 4];
    let pad = 0.69 * w * (mid[1] - mid[0] + 1.) / (w + (mid[1] - mid[0] + 1.)) + 0.5;
    for (i, [a, b]) in CORNERS.iter().copied().enumerate() {
        let k = (b > 0.) as usize;
        let d = (1. + a * 0.5 * (slope[1] - slope[0]) / h).clamp(0.68, 1.4);
        let x = if a < 0. { l - pad * d } else { r + pad * d };
        let y = mid[k] + b * pad * d + slope[k] * ((x - l) / w - 0.5);
        q[i] = [mean[0] + x * c - y * s, mean[1] + x * s + y * c];
    }
    Some(q)
}
