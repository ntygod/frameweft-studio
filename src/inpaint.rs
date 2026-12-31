//! Optional once-per-chart structural inpainting. The observation channel is
//! immutable, including the pixels under a dilated inference-only guard band.
use anyhow::{Context, Result, ensure};
use image::{GrayImage, RgbaImage, imageops};
use ort::{execution_providers::DirectMLExecutionProvider, session::Session, value::Tensor};
use std::sync::Mutex;
const SIDE: usize = 512;
const N: usize = SIDE * SIDE;
const GRAPH: &str = "lama_dml.onnx";
static MODEL: Mutex<Option<Session>> = Mutex::new(None);
pub fn available() -> bool {
    let dir = crate::sam::model_dir();
    dir.join(GRAPH).is_file() && dir.join("onnxruntime.dll").is_file()
}
fn open() -> Result<Session> {
    let dir = crate::sam::model_dir();
    ensure!(available(), "缺少本机 LaMa 模型，请改用纹理补绘");
    ort::init_from(dir.join("onnxruntime.dll").to_string_lossy())
        .with_telemetry(false)
        .commit()?;
    let builder = Session::builder()?
        .with_parallel_execution(false)?
        .with_memory_pattern(false)?
        .with_inter_threads(1)?
        .with_intra_threads(2)?
        .with_config_entry("session.intra_op.allow_spinning", "0")?
        .with_execution_providers([DirectMLExecutionProvider::default()
            .build()
            .error_on_failure()])?;
    builder
        .commit_from_file(dir.join(GRAPH))
        .context("无法启用本机 LaMa 图，请改用纹理补绘")
}
fn predict(source: &RgbaImage, alpha: &GrayImage) -> Result<RgbaImage> {
    let mut buf = vec![0f32; 4 * N];
    for (i, (a, b)) in source.pixels().zip(alpha.pixels()).enumerate() {
        if b[0] > 0 {
            buf[3 * N + i] = 1.;
            continue;
        }
        for k in 0..3 {
            buf[k * N + i] = a[k] as f32 / 255.
        }
    }
    let mut model = MODEL
        .lock()
        .map_err(|_| anyhow::anyhow!("模型不可用，请重新启动编辑器"))?;
    if model.is_none() {
        *model = Some(open()?)
    }
    let tensor = Tensor::from_array(([1usize, 4, SIDE, SIDE], buf))?;
    let out = model.as_mut().unwrap().run(ort::inputs!["input"=>tensor])?;
    let pixels = out["output"].try_extract_tensor::<f32>()?.1;
    ensure!(
        pixels.len() == 3 * N && pixels.iter().all(|v| v.is_finite()),
        "补绘失败，请改用纹理补绘"
    );
    Ok(RgbaImage::from_fn(SIDE as u32, SIDE as u32, |i, j| {
        let pos = i as usize + j as usize * SIDE;
        let v = |k: usize| (pixels[k * N + pos] * 255.).round() as u8;
        image::Rgba([v(0), v(1), v(2), 255])
    }))
}
pub fn complete(chart: &mut RgbaImage, roi: [u32; 4]) -> Result<bool> {
    let [x, y, r, b] = roi;
    let (w, h) = chart.dimensions();
    let far = (r - x).max(b - y);
    let side = (far + ((far / 2).clamp(160, 448))).max(400).min(w.max(h));
    let left = ((r + x) / 2)
        .saturating_sub(side / 2)
        .min(w.saturating_sub(side));
    let top = ((y + b) / 2)
        .saturating_sub(side / 2)
        .min(h.saturating_sub(side));
    // Reflect image boundaries for very narrow charts; do not stretch them.
    let mirror = |x: u32, w: u32| {
        let j = x % (w * 2);
        if j < w { j } else { w * 2 - j - 1 }
    };
    let tile = RgbaImage::from_fn(side, side, |u, v| {
        let p = chart[(mirror(u + left, w), mirror(v + top, h))];
        image::Rgba([p[0], p[1], p[2], 255])
    });
    let missing = GrayImage::from_fn(side, side, |u, v| {
        let known = chart[(mirror(u + left, w), mirror(v + top, h))][3] > 1;
        image::Luma([if known { 0 } else { 255 }])
    });
    let tile = imageops::resize(&tile, 512, 512, imageops::FilterType::CatmullRom);
    let mut mask = imageops::resize(&missing, 512, 512, imageops::FilterType::Triangle);
    let distance = crate::lift::distance(&mask);
    for (p, d) in mask.pixels_mut().zip(distance) {
        p[0] = if d <= 2. { 255 } else { 0 }
    }
    let n = mask.as_raw().iter().filter(|&&v| v > 0).count();
    if n == 0 || n * 10 > 8 * N {
        return Ok(false);
    }
    let result = predict(&tile, &mask)?;
    let up = imageops::resize(&result, side, side, imageops::FilterType::CatmullRom);
    for j in top..(top + side).min(h) {
        for i in left..(left + side).min(w) {
            let q = &mut chart[(i, j)];
            if q[3] > 1 {
                continue;
            }
            let p = up[(i - left, j - top)];
            *q = image::Rgba([p[0], p[1], p[2], 1])
        }
    }
    Ok(true)
}
