//! Sparse, deterministic frame inspection for tools and review clients.
//! Work in presentation order, report results in request order. The same
//! renderer and source checks are used by the editor and by fw preview.
use crate::{
    encode,
    model::{Project, canonical, uid},
    render::Renderer,
};
use anyhow::{Context, Result, ensure};
pub use frameweft_core::frames::Job;
use image::{
    ImageEncoder, RgbaImage,
    codecs::png::{CompressionType, FilterType, PngEncoder},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufWriter, Write},
    path::Path,
};

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub frames: Vec<i64>,
    #[serde(default)]
    pub original: bool,
    pub width: Option<u32>,
    pub base: Option<String>,
}

pub struct Batch<'a> {
    project: &'a Project,
    jobs: Vec<Job>,
    width: u32,
    height: u32,
    original: bool,
}

impl<'a> Batch<'a> {
    pub fn new(p: &'a Project, request: &Request) -> Result<Self> {
        if let Some(base) = &request.base {
            ensure!(base == &p.revision, "工程已变化，请刷新帧请求");
        }
        let jobs = frameweft_core::frames::plan(p.duration(), &request.frames)?;
        let width = request.width.unwrap_or(p.width);
        ensure!(
            (1..=p.width).contains(&width),
            "预览宽度应在 1 到工程宽度之间"
        );
        encode::ready(p)?;
        let height =
            ((p.height as u64 * width as u64 + p.width as u64 / 2) / p.width as u64).max(1) as u32;
        Ok(Self {
            project: p,
            jobs,
            width,
            height,
            original: request.original,
        })
    }
    pub fn jobs(&self) -> &[Job] {
        &self.jobs
    }
    /// Each callback receives a unique frame and its original request slots.
    /// Returning an error stops the batch before decoding another picture.
    pub fn render(&self, mut accept: impl FnMut(&Job, RgbaImage) -> Result<()>) -> Result<()> {
        let mut renderer = Renderer::linear();
        for job in &self.jobs {
            let t = job.frame;
            let pixels = renderer
                .display_frame(self.project, t, self.original, self.width, self.height)
                .with_context(|| format!("无法渲染第 {t} 帧"))?;
            accept(job, pixels)?;
        }
        Ok(())
    }
    pub fn manifest(&self) -> Value {
        let n = self.jobs.iter().map(|job| job.slots.len()).sum::<usize>();
        let mut images = vec![Value::Null; n];
        for job in &self.jobs {
            for &slot in &job.slots {
                images[slot] = json!({"frame":job.frame,"file":name(job.frame)});
            }
        }
        json!({"base":self.project.revision,"frameRate":self.project.rate(),
            "width":self.width,"height":self.height,"original":self.original,
            "requested":n,"rendered":self.jobs.len(),"images":images})
    }
    /// Encode the previous picture while the next one is rendered. The
    /// rendezvous channel never queues whole timelines of RGBA images.
    pub fn save(&self, path: &Path, mut update: impl FnMut(f64) -> Result<()>) -> Result<Value> {
        let dest = canonical(path)?;
        ensure!(!dest.try_exists()?, "帧预览需要一个新的目录，请更换名称");
        update(0.)?;
        let temp = dest.with_file_name(format!(".fw-{}.partial", uid()));
        fs::create_dir(&temp).context("无法创建临时预览目录")?;
        let result = (|| {
            std::thread::scope(|scope| -> Result<()> {
                let (tx, rx) = std::sync::mpsc::sync_channel::<(i64, RgbaImage)>(0);
                let output = &temp;
                let writer = scope.spawn(move || -> Result<()> {
                    for (t, pic) in rx {
                        let mut file = BufWriter::new(fs::File::create_new(output.join(name(t)))?);
                        PngEncoder::new_with_quality(
                            &mut file,
                            CompressionType::Fast,
                            FilterType::Sub,
                        )
                        .write_image(
                            pic.as_raw(),
                            pic.width(),
                            pic.height(),
                            image::ExtendedColorType::Rgba8,
                        )?;
                        file.flush()?;
                    }
                    Ok(())
                });
                let mut count = 0;
                let rendered = self.render(|job, pixels| {
                    tx.send((job.frame, pixels))
                        .map_err(|_| anyhow::anyhow!("帧写入已结束"))?;
                    count += 1;
                    if count < self.jobs.len() {
                        update(count as f64 / self.jobs.len() as f64)?;
                    }
                    Ok(())
                });
                drop(tx);
                writer
                    .join()
                    .map_err(|_| anyhow::anyhow!("预览写入中断"))??;
                rendered
            })?;
            let info = self.manifest();
            fs::write(temp.join("frames.json"), serde_json::to_vec_pretty(&info)?)?;
            update(1.)?;
            fs::rename(&temp, &dest).context("保存预览目录失败")?;
            Ok(info)
        })();
        if result.is_err() {
            let _ = fs::remove_dir_all(&temp);
        }
        result
    }
}

fn name(frame: i64) -> String {
    format!("{frame:08}.png")
}
