//! One request per worker. Exiting releases the inference arena, including on cancellation.
use anyhow::{Context, Result, ensure};
use ort::{session::Session, value::Tensor};
use serde_json::{Value, json};
use std::{env, fs};

fn candidate(data: &[f32], w: usize, h: usize, score: f32) -> Option<Value> {
    let (mut left, mut top, mut right, mut bottom) = (w, h, 0usize, 0usize);
    let mut area = 0;
    let mut runs = vec![];
    for (y, row) in data.chunks_exact(w).enumerate() {
        let mut x = 0;
        while x < w {
            if row[x] < 0. {
                x += 1;
                continue;
            }
            let i = x;
            while x < w && row[x] >= 0. {
                x += 1
            }
            if i == x {
                return None;
            }
            left = left.min(i);
            right = right.max(x);
            top = top.min(y);
            bottom = bottom.max(y + 1);
            runs.push([y, i, x]);
            area += x - i;
        }
    }
    if area < 24 || area * 100 > w * h * 99 || runs.len() > 65000 {
        return None;
    }
    left = left.saturating_sub(2);
    top = top.saturating_sub(2);
    right = (right + 2).min(w);
    bottom = (bottom + 2).min(h);
    for [y, x0, x1] in &mut runs {
        *y -= top;
        *x0 -= left;
        *x1 -= left;
    }
    let rect = [
        left as f64 / w as f64,
        top as f64 / h as f64,
        (right - left) as f64 / w as f64,
        (bottom - top) as f64 / h as f64,
    ];
    Some(
        json!({"score":score,"area":area as f64/(w*h) as f64,"rect":rect,
        "matte":{"w":right-left,"h":bottom-top,"runs":runs}}),
    )
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args().collect();
    ensure!(
        args.len() == 4,
        "Internal mask worker. Please open Frameweft.exe."
    );
    let w: usize = args[1].parse()?;
    let h: usize = args[2].parse()?;
    ensure!(
        (4..=1024).contains(&w) && (4..=1024).contains(&h),
        "图片分辨率无效"
    );
    let points: Vec<[f32; 3]> = serde_json::from_str(&args[3])?;
    ensure!((1..=6).contains(&points.len()), "请选择 1 至 6 个提示点");
    let mut xy = vec![];
    let mut labels = vec![];
    for [x, y, k] in points {
        ensure!(
            (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y) && [0., 1., 2., 3.].contains(&k),
            "点坐标无效"
        );
        xy.extend_from_slice(&[x * w as f32, y * h as f32]);
        labels.push(k)
    }
    let n = labels.len();
    let rgba = fs::read("frame.rgba")?;
    ensure!(rgba.len() == w * h * 4, "帧尺寸不符");
    let mut input = vec![0f32; w * h * 3];
    for (i, p) in rgba.chunks_exact(4).enumerate() {
        for k in 0..3 {
            input[k * w * h + i] = p[k] as f32 / 255.
        }
    }
    let bin = env::current_exe()?
        .parent()
        .context("未找到模型路径")?
        .to_owned();
    let path = if bin.join("onnxruntime.dll").exists() {
        bin
    } else {
        bin.join("bin/segment")
    };
    let dll = path.join("onnxruntime.dll");
    ensure!(dll.is_file(), "缺少 ONNX Runtime");
    ort::init_from(dll.to_string_lossy())
        .with_telemetry(false)
        .commit()?;
    let mut session = Session::builder()?
        .with_intra_threads(4)?
        .with_inter_threads(1)?
        .with_memory_pattern(false)?
        .commit_from_file(path.join("efficientsam_ti.onnx"))?;
    let output = session.run(ort::inputs![
        "batched_images"=>Tensor::from_array(([1usize,3,h,w],input))?,
        "batched_point_coords"=>Tensor::from_array(([1usize,1,n,2],xy))?,
        "batched_point_labels"=>Tensor::from_array(([1usize,1,n],labels))?
    ])?;
    let (_, masks) = output[0].try_extract_tensor::<f32>()?;
    let (_, scores) = output[1].try_extract_tensor::<f32>()?;
    ensure!(masks.len() == w * h * scores.len(), "模型输出尺寸错误");
    let mut items: Vec<Value> = masks
        .chunks_exact(w * h)
        .zip(scores)
        .filter_map(|(a, &score)| candidate(a, w, h, score))
        .collect();
    items.sort_by(|a, b| {
        b["score"]
            .as_f64()
            .partial_cmp(&a["score"].as_f64())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    println!("{}", json!(items));
    Ok(())
}
