//! Explicit, silent excerpts for a second look at previously numbered
//! examples. Never infer a shareable crop or time range from a model reply.
use super::*;
use crate::{media::Media, preview::resize};
use image::{Rgba, RgbaImage, imageops};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    key: String,
    windows: Vec<Window>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Window {
    target: usize,
    range: Span,
    rect: [f64; 4],
}

#[derive(Serialize)]
struct Segment {
    target: usize,
    source: Span,
    output: Span,
    crop: [u32; 4],
    size: [u32; 2],
}

#[derive(Serialize)]
pub(super) struct Sequence {
    segments: Vec<Segment>,
    rate: [i64; 2],
    size: [u32; 2],
    frames: i64,
    audio: bool,
}

pub(super) fn source<'a>(p: &'a Project, report: &Value) -> Result<&'a Clip> {
    p.clip(
        report["context"]["example"]["clip"]
            .as_str()
            .context("局部短片需要用 example 指定原片样例")?,
    )
}

impl Sequence {
    pub(super) fn plan(
        p: &Project,
        c: &Clip,
        data: &Value,
        key: &str,
        labels: &[Label],
    ) -> Result<Self> {
        let request: Request = serde_json::from_value(data.clone())?;
        ensure!(
            request.key == key,
            "短片需要上一次原片样例的编号，请检查工程、时段和候选"
        );
        ensure!(
            !request.windows.is_empty(),
            "请逐段指定要查看的目标、时段和原片裁切范围"
        );
        let a = p.asset(&c.asset)?;
        let rate = p.rate();
        let mut out = Self {
            segments: vec![],
            rate: [rate.num, rate.den],
            size: [16, 16],
            frames: 0,
            audio: false,
        };
        for win in request.windows {
            let [l, r] = win.range;
            let label = labels
                .iter()
                .find(|x| x.target == win.target)
                .context("请使用上次给出的目标编号")?;
            ensure!(
                l < r && label.available.iter().any(|&[a, b]| a <= l && r <= b),
                "短片不能超过对应镜头或包含跳过的时段"
            );
            let end = out.frames + r - l;
            ensure!(
                end <= 240 && end * rate.den <= 8 * rate.num,
                "连续画面预算最多 8 秒且不超过 240 帧"
            );
            let [x, y, w, h] = win.rect;
            ensure!(
                x >= 0. && y >= 0. && w > 0. && h > 0. && x + w <= 1. && y + h <= 1.,
                "请给出原片范围内的归一化矩形"
            );
            // Round inward at native resolution, then crop before resampling.
            // A scaler applied to the whole frame could sample outside the ROI.
            let (x0, y0) = (
                (x * a.w as f64).ceil() as u32,
                (y * a.h as f64).ceil() as u32,
            );
            let (x1, y1) = (
                ((x + w) * a.w as f64).floor() as u32,
                ((y + h) * a.h as f64).floor() as u32,
            );
            ensure!(x1 >= x0 + 2 && y1 >= y0 + 2, "裁切范围太小");
            let (w, h) = (x1 - x0, y1 - y0);
            let k = (640. / w.max(h) as f64).min(1.);
            let size = [w, h].map(|d| ((d as f64 * k).round() as u32).max(1));
            for (d, n) in out.size.iter_mut().zip(size) {
                *d = (*d).max(n.next_multiple_of(2));
            }
            out.segments.push(Segment {
                target: win.target,
                source: win.range,
                output: [out.frames, end],
                crop: [x0, y0, w, h],
                size,
            });
            out.frames = end;
        }
        Ok(out)
    }

    pub(super) fn render(&self, p: &Project, c: &Clip, path: &Path) -> Result<Value> {
        let a = p.asset(&c.asset)?;
        a.require_original()?;
        let mut media = Media::linear();
        let [width, height] = self.size;
        let verified =
            crate::encode::silent_preview(path, self.size, p.rate(), self.frames, |t| {
                let seg = &self.segments[self.segments.partition_point(|s| s.output[1] <= t)];
                let frame = seg.source[0] + t - seg.output[0];
                let im = media.observation(c, a, frame, p.rate(), a.w, a.h)?;
                let [x, y, w, h] = seg.crop;
                let [tw, th] = seg.size;
                let crop = imageops::crop_imm(im.as_ref(), x, y, w, h).to_image();
                let mut canvas = RgbaImage::from_pixel(width, height, Rgba([0, 0, 0, 255]));
                imageops::replace(
                    &mut canvas,
                    &resize(&crop, tw, th),
                    ((width - tw) / 2) as i64,
                    ((height - th) / 2) as i64,
                );
                Ok(canvas)
            })?;
        Ok(json!({"bytes":std::fs::metadata(path)?.len(),"checked":verified}))
    }
}
