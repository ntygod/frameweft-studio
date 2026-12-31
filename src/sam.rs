//! SAM 2.1 Hiera Tiny, 512px static video export. The host owns the
//! conditioning mask, temporal bank and pointers. No Python runtime.
use anyhow::{Context, Result, ensure};
use image::RgbaImage;
use ort::{
    execution_providers::DirectMLExecutionProvider,
    session::Session,
    value::{Tensor, TensorRef},
};
use serde::Deserialize;
use std::{collections::VecDeque, path::Path, sync::Arc, time::Instant};
const SP: usize = 1024;
const TILE: usize = SP * 64;
const PTR: usize = 16;
const TOTAL: usize = 7 * SP + PTR * 4;
const SIDE: usize = 512;
const PIX: usize = SIDE * SIDE;
#[derive(Deserialize)]
struct Config {
    image_size: usize,
    memory_frames: usize,
    image_mean: [f32; 3],
    image_std: [f32; 3],
    memory_temporal_positional_encoding: Vec<Vec<f32>>,
}
pub struct Features {
    a: Vec<f32>,
    b: Vec<f32>,
    c: Vec<f32>,
    seq: Vec<f32>,
    no: Vec<f32>,
}
pub struct Mask {
    pub map: Vec<f32>,
    pub iou: f32,
    pub logit: f32,
    pub(crate) pointer: Vec<f32>,
    pub(crate) tokens: Option<Vec<f32>>,
}
struct Object {
    f: i64,
    pointer: Vec<f32>,
    tokens: Vec<f32>,
}
#[derive(Clone)]
pub struct Bank {
    seed: Arc<Object>,
    recent: VecDeque<Arc<Object>>,
    duration: i64,
}
pub struct Net {
    config: Config,
    vision: Session,
    decoder: Session,
    single: Option<Session>,
    encoder: Session,
    attention: Session,
    fused: bool,
    temporal: Session,
    seq_pos: Vec<f32>,
    mem_pos: Vec<f32>,
    mem: Vec<f32>,
    pos: Vec<f32>,
    pub timings: [f64; 5],
    pub gpu: bool,
}
fn sequence(x: &[f32]) -> Vec<f32> {
    let mut y = vec![0f32; SP * 256];
    for g in (0..SP).step_by(32) {
        for k in 0..256 {
            for i in g..g + 32 {
                y[i * 256 + k] = x[k * SP + i]
            }
        }
    }
    y
}
pub fn model_dir() -> std::path::PathBuf {
    let exe = std::env::current_exe().unwrap_or_default();
    let folder = exe.parent().unwrap_or(Path::new("."));
    let root = if folder.ends_with("examples") {
        folder.parent().unwrap_or(folder)
    } else {
        folder
    };
    root.join("bin/vos")
}
impl Net {
    pub fn open(gpu: bool) -> Result<Self> {
        let path = model_dir();
        if gpu {
            let system = std::env::var_os("SystemRoot")
                .map(std::path::PathBuf::from)
                .unwrap_or_default();
            ensure!(
                system.join("System32/DirectML.dll").is_file()
                    || path.join("DirectML.dll").is_file(),
                "系统未提供 DirectML"
            );
        }
        let cpu_dll = path.with_file_name("segment").join("onnxruntime.dll");
        let dll = if !gpu && cpu_dll.is_file() {
            cpu_dll
        } else {
            path.join("onnxruntime.dll")
        };
        ensure!(
            dll.is_file() && path.join("constants.json").is_file(),
            "缺少视频分割运行库或 SAM 2.1 模型，可使用快速跟踪"
        );
        ort::init_from(dll.to_string_lossy())
            .with_telemetry(false)
            .commit()?;
        let config: Config = serde_json::from_slice(&std::fs::read(path.join("constants.json"))?)?;
        ensure!(
            config.image_size == SIDE
                && config.memory_frames == 7
                && config.memory_temporal_positional_encoding.len() == 7
                && config
                    .memory_temporal_positional_encoding
                    .iter()
                    .all(|r| r.len() == 64),
            "模型版本不匹配"
        );
        let session = |name: &str, gpu: bool| -> Result<Session> {
            let single = name == "single";
            let name = if single { "mask_decoder" } else { name };
            let path = if !gpu && path.join("cpu").join(format!("{name}.onnx")).is_file() {
                path.join("cpu")
            } else {
                path.clone()
            };
            let mut builder = Session::builder()?
                .with_intra_threads(if gpu { 1 } else { 6 })?
                .with_config_entry("session.intra_op.allow_spinning", "0")?
                .with_config_entry("session.inter_op.allow_spinning", "0")?
                .with_inter_threads(1)?
                .with_parallel_execution(false)?
                .with_memory_pattern(false)?;
            if single {
                builder = builder.with_dimension_override("num_points", 1)?;
            }
            if gpu {
                builder =
                    builder.with_execution_providers([DirectMLExecutionProvider::default()
                        .build()
                        .error_on_failure()])?;
            }
            if std::env::var_os("FRAMEWEFT_VOS_PROFILE").is_some() {
                builder = builder.with_profiling(format!("sam-{name}"))?;
            }
            Ok(builder
                .commit_from_file(path.join(format!("{name}.onnx")))
                .with_context(|| format!("无法加载 {name}"))?)
        };
        let fused = gpu
            && path.join("step.onnx").is_file()
            && std::env::var_os("FRAMEWEFT_VOS_SPLIT").is_none();
        Ok(Self {
            fused,
            config,
            vision: session("vision_encoder", gpu)?,
            decoder: session("mask_decoder", gpu)?,
            single: if gpu && !fused {
                Some(session("single", gpu)?)
            } else {
                None
            },
            encoder: session("memory_encoder", gpu)?,
            attention: session(if fused { "step" } else { "memory_attention" }, gpu)?,
            temporal: session("pointer_tpos", false)?,
            seq_pos: vec![],
            mem_pos: vec![],
            mem: vec![0.; TOTAL * 64],
            pos: vec![0.; TOTAL * 64],
            timings: [0.; 5],
            gpu,
        })
    }
    pub fn features(&mut self, im: &RgbaImage) -> Result<Features> {
        let now = Instant::now();
        ensure!(im.dimensions() == (512, 512), "图像尺寸错误");
        let mut data = vec![0.; PIX * 3];
        let mean = self.config.image_mean;
        let std = self.config.image_std;
        for (i, p) in im.as_raw().chunks_exact(4).enumerate() {
            for k in 0..3 {
                data[k * PIX + i] = (p[k] as f32 / 255. - mean[k]) / std[k]
            }
        }
        let out = self
            .vision
            .run(ort::inputs!["pixel_values"=>Tensor::from_array(([1usize,3,512,512],data))?])?;
        if self.seq_pos.is_empty() {
            self.seq_pos = sequence(out["vision_pos_embed"].try_extract_tensor::<f32>()?.1);
        }
        let c = out["feats2"].try_extract_tensor::<f32>()?.1.to_vec();
        let feat = Features {
            seq: sequence(&c),
            c,
            a: out["feats0"].try_extract_tensor::<f32>()?.1.to_vec(),
            b: out["feats1"].try_extract_tensor::<f32>()?.1.to_vec(),
            no: out["feats2_no_mem"].try_extract_tensor::<f32>()?.1.to_vec(),
        };
        self.timings[0] += now.elapsed().as_secs_f64() * 1e3;
        Ok(feat)
    }
    fn decode(&mut self, feat: &Features, cond: &[f32], points: &[[f32; 3]]) -> Result<Mask> {
        let now = Instant::now();
        let mut xy = Vec::new();
        let mut labels = Vec::new();
        for &[x, y, k] in points {
            xy.extend([x * 512., y * 512.]);
            labels.push(k as i32)
        }
        let n = labels.len();
        let dec = if n == 1 {
            self.single.as_mut().unwrap_or(&mut self.decoder)
        } else {
            &mut self.decoder
        };
        let out = dec.run(ort::inputs![
         "feats0"=>TensorRef::from_array_view(([1usize,32,128,128],feat.a.as_slice()))?,
         "feats1"=>TensorRef::from_array_view(([1usize,64,64,64],feat.b.as_slice()))?,
         "feats2_cond"=>TensorRef::from_array_view(([1usize,256,32,32],cond))?,
         "input_points"=>Tensor::from_array(([1usize,1,n,2],xy))?,
         "input_labels"=>Tensor::from_array(([1usize,1,n],labels))?
        ])?;
        let mask = Mask {
            tokens: None,
            map: out["high_res_mask"].try_extract_tensor::<f32>()?.1.to_vec(),
            iou: out["iou"].try_extract_tensor::<f32>()?.1[0],
            logit: out["object_score_logits"].try_extract_tensor::<f32>()?.1[0],
            pointer: out["object_pointer"]
                .try_extract_tensor::<f32>()?
                .1
                .to_vec(),
        };
        ensure!(
            mask.map.len() == PIX && mask.iou.is_finite() && mask.logit.is_finite(),
            "分割模型返回无效值"
        );
        self.timings[1] += now.elapsed().as_secs_f64() * 1e3;
        Ok(mask)
    }
    pub fn prompt(&mut self, feat: &Features, points: &[[f32; 3]]) -> Result<Mask> {
        self.decode(feat, &feat.no, points)
    }
    fn encode(&mut self, feat: &Features, x: &Mask, f: i64, seed: bool) -> Result<Arc<Object>> {
        let now = Instant::now();
        let out = self.encoder.run(ort::inputs![
         "feats2"=>TensorRef::from_array_view(([1usize,256,32,32],feat.c.as_slice()))?,
         "high_res_mask"=>TensorRef::from_array_view(([1usize,1,512,512],x.map.as_slice()))?,
         "object_score_logits"=>Tensor::from_array(([1usize,1],vec![x.logit]))?,
         "binarize"=>Tensor::from_array(([] as [usize;0],vec![if seed{1f32}else{0f32}]))?
        ])?;
        if self.mem_pos.is_empty() {
            let base = out["memory_pos"].try_extract_tensor::<f32>()?.1;
            for row in &self.config.memory_temporal_positional_encoding {
                self.mem_pos
                    .extend(base.iter().enumerate().map(|(i, &v)| v + row[i % 64]))
            }
        }
        let tokens = out["memory_tokens"].try_extract_tensor::<f32>()?.1.to_vec();
        self.timings[2] += now.elapsed().as_secs_f64() * 1e3;
        Ok(Arc::new(Object {
            f,
            pointer: x.pointer.clone(),
            tokens,
        }))
    }
    pub fn begin(&mut self, feat: &Features, mask: &Mask, f: i64, duration: i64) -> Result<Bank> {
        Ok(Bank {
            seed: self.encode(feat, mask, f, true)?,
            recent: VecDeque::new(),
            duration,
        })
    }
    pub fn push(&mut self, bank: &mut Bank, feat: &Features, mask: &Mask, f: i64) -> Result<()> {
        let obj = if let Some(tokens) = &mask.tokens {
            Arc::new(Object {
                f,
                pointer: mask.pointer.clone(),
                tokens: tokens.clone(),
            })
        } else {
            self.encode(feat, mask, f, false)?
        };
        bank.recent.push_front(obj);
        bank.recent.truncate(PTR - 1);
        Ok(())
    }
    pub fn predict(&mut self, b: &Bank, feat: &Features, f: i64) -> Result<Mask> {
        let now = Instant::now();
        // Seven spatial slots. Keep the manual reference for the entire walk,
        // then use recent observations from oldest to newest. Pad by duplication.
        let last = b.recent.front().unwrap_or(&b.seed);
        let get = |k: usize| {
            if k == 0 {
                &b.seed
            } else {
                b.recent.get(k - 1).unwrap_or(last)
            }
        };
        for i in 0..7 {
            let obj = get(if i == 0 { 0 } else { 7 - i });
            let pos = if obj.f == b.seed.f {
                6
            } else {
                (obj.f - f).unsigned_abs().clamp(1, 6) as usize - 1
            };
            self.mem[i * TILE..(i + 1) * TILE].copy_from_slice(&obj.tokens);
            self.pos[i * TILE..(i + 1) * TILE]
                .copy_from_slice(&self.mem_pos[pos * TILE..(pos + 1) * TILE]);
        }
        let mut diffs = vec![0.; PTR];
        for i in 0..PTR {
            let obj = get(i);
            let s = 7 * TILE + i * 256;
            diffs[i] = (obj.f - f).unsigned_abs() as f32 / (b.duration.clamp(2, 16) - 1) as f32;
            self.mem[s..s + 256].copy_from_slice(&obj.pointer);
        }
        let enc = self
            .temporal
            .run(ort::inputs!["normalized_diffs"=>Tensor::from_array(([PTR],diffs))?])?;
        let positions = enc["pointer_pos"].try_extract_tensor::<f32>()?.1;
        for i in 0..PTR * 4 {
            let pos = i / 4 * 64;
            let s = 7 * TILE + i * 64;
            self.pos[s..s + 64].copy_from_slice(&positions[pos..pos + 64]);
        }
        self.timings[3] += now.elapsed().as_secs_f64() * 1e3;
        let now = Instant::now();
        if self.fused {
            let out=self.attention.run(ort::inputs![
       "current_vision_features"=>TensorRef::from_array_view(([SP,1,256],feat.seq.as_slice()))?,
       "current_vision_position_embeddings"=>TensorRef::from_array_view(([SP,1,256],self.seq_pos.as_slice()))?,
       "memory"=>TensorRef::from_array_view(([TOTAL,1,64],self.mem.as_slice()))?,
       "memory_pos"=>TensorRef::from_array_view(([TOTAL,1,64],self.pos.as_slice()))?,
       "feats0"=>TensorRef::from_array_view(([1usize,32,128,128],feat.a.as_slice()))?,
       "feats1"=>TensorRef::from_array_view(([1usize,64,64,64],feat.b.as_slice()))?,
       "feats2"=>TensorRef::from_array_view(([1usize,256,32,32],feat.c.as_slice()))?
      ])?;
            let x = Mask {
                map: out["high_res_mask"].try_extract_tensor::<f32>()?.1.to_vec(),
                iou: out["iou"].try_extract_tensor::<f32>()?.1[0],
                logit: out["object_score_logits"].try_extract_tensor::<f32>()?.1[0],
                pointer: out["object_pointer"]
                    .try_extract_tensor::<f32>()?
                    .1
                    .to_vec(),
                tokens: Some(out["memory_tokens"].try_extract_tensor::<f32>()?.1.to_vec()),
            };
            self.timings[4] += now.elapsed().as_secs_f64() * 1000.;
            return Ok(x);
        }
        let att=self.attention.run(ort::inputs![
   "current_vision_features"=>TensorRef::from_array_view(([SP,1,256],feat.seq.as_slice()))?,
   "current_vision_position_embeddings"=>TensorRef::from_array_view(([SP,1,256],self.seq_pos.as_slice()))?,
   "memory"=>TensorRef::from_array_view(([TOTAL,1,64],self.mem.as_slice()))?,
   "memory_pos"=>TensorRef::from_array_view(([TOTAL,1,64],self.pos.as_slice()))?
  ])?;
        let state = att["conditioned_feats"]
            .try_extract_tensor::<f32>()?
            .1
            .to_vec();
        self.timings[4] += now.elapsed().as_secs_f64() * 1e3;
        drop(enc);
        drop(att);
        self.decode(feat, &state, &[[0., 0., -1.]])
    }
}
