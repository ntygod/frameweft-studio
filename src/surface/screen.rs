//! A silent video insert uses the observed plane's local clock, not the
//! playhead. Shared instances bind only the source, never the lens or clock.
use super::{art::Content, *};
use crate::action::{Address, Effect};
use std::collections::HashMap;

#[derive(Default, Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Fit {
    #[default]
    Cover,
    Contain,
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum End {
    #[default]
    Hold,
    Loop,
    Hide,
}

fn center() -> [f32; 2] {
    [0.5; 2]
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Screen {
    pub asset: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub link: String,
    #[serde(default)]
    pub fit: Fit,
    #[serde(default = "center")]
    pub focus: [f32; 2],
    #[serde(default)]
    pub end: End,
}

fn source(p: &Project, id: &str) -> Result<()> {
    let a = p.asset(id).context("请先把屏幕视频导入工程")?;
    ensure!(
        a.kind == "video" && !a.preview,
        "屏幕片源需要工程中的原始视频"
    );
    Ok(())
}

impl Screen {
    pub(super) fn check(&self, p: &Project) -> Result<()> {
        source(p, &self.asset)?;
        ensure!(
            self.focus.iter().all(|v| (0.0..=1.).contains(v)),
            "请检查视频对齐位置"
        );
        ensure!(
            self.link.len() <= 128
                && self.link.trim() == self.link
                && !self.link.chars().any(char::is_control),
            "请检查共享片源名称"
        );
        Ok(())
    }

    pub(super) fn frame(&self, local: i64, frames: i64) -> Option<i64> {
        match self.end {
            End::Hold => Some(local.clamp(0, frames - 1)),
            End::Loop => Some(local.rem_euclid(frames)),
            End::Hide => (0..frames).contains(&local).then_some(local),
        }
    }
}

fn linked(c: &Clip) -> impl Iterator<Item = &Screen> {
    c.plane
        .iter()
        .flat_map(|a| &a.artwork)
        .filter_map(|item| match &item.content {
            Content::Video(v) if !v.link.is_empty() => Some(v),
            _ => None,
        })
}

/// A link name is local to this timeline. Keep every clip self-contained
/// when it is detached or carried into a different project.
pub(crate) fn check_links(p: &Project) -> Result<()> {
    let mut links = HashMap::new();
    for v in p.clips.iter().flat_map(linked) {
        ensure!(
            *links.entry(&v.link).or_insert(&v.asset) == &v.asset,
            "共享片源「{}」指向不同视频，请先独立这一处或一起更换",
            v.link
        );
    }
    Ok(())
}

pub(crate) fn replace(p: &mut Project, link: &str, asset: &str, out: &mut Effect) -> Result<()> {
    source(p, asset)?;
    for i in 0..p.clips.len() {
        let c = &p.clips[i];
        if !linked(c).any(|video| video.link == link) {
            continue;
        }
        out.before.push(Address::of(p, c));
        let plane = Arc::make_mut(p.clips[i].plane.as_mut().unwrap());
        for item in &mut plane.artwork {
            if let Content::Video(v) = &mut item.content
                && v.link == link
            {
                v.asset = asset.to_owned();
            }
        }
        out.after.push(Address::of(p, &p.clips[i]));
    }
    out.id = out
        .after
        .first()
        .context("没有使用这组共享片源的平面")?
        .id
        .clone();
    out.fields.push("artwork".into());
    Ok(())
}

#[derive(PartialEq, Clone, Copy)]
pub(super) struct Sample {
    rate: crate::clock::Rate,
    frame: i64,
    board: [u32; 2],
    read: [u32; 2],
    from: [u32; 2],
    to: [u32; 2],
}

impl Screen {
    pub(super) fn sample(
        &self,
        p: &Project,
        src: &Asset,
        local: i64,
        [w, h]: [f32; 2],
    ) -> Option<Sample> {
        let frame = self.frame(local, p.frames(src))?;
        // Freeze the decoding aperture at the reference, including during
        // perspective and scale gestures. Never upscale an input for a crop.
        let (sw, sh) = (src.w as f32, src.h as f32);
        let (x, y) = (w / sw, h / sh);
        let fit = match self.fit {
            Fit::Cover => x.max(y),
            Fit::Contain => x.min(y),
        };
        let factor = 2_f32
            .min(2048. / w.max(h))
            .min((4096. / sw.max(sh)).min(1.) / fit);
        let size = |a: f32| (a * factor).round().max(1.) as u32;
        let board = [size(w), size(h)];
        let read = [size(sw * fit), size(sh * fit)];
        let shift = |a: [u32; 2], b: [u32; 2]| {
            std::array::from_fn(|k| {
                (a[k].saturating_sub(b[k]) as f32 * self.focus[k]).round() as u32
            })
        };
        Some(Sample {
            rate: p.rate(),
            frame,
            board,
            read,
            from: shift(read, board),
            to: shift(board, read),
        })
    }
}

#[derive(Default)]
pub(crate) struct Decoders {
    pub media: Media,
    pub native: crate::linear::Sources,
}

impl Decoders {
    pub(super) fn texture(
        &mut self,
        p: &Project,
        src: &Asset,
        s: Sample,
        managed: bool,
        reverse: bool,
    ) -> Result<PrintMap> {
        let [w, h] = s.board;
        let [rw, rh] = s.read;
        let [left, top] = s.from;
        let [x, y] = s.to;
        let (width, height) = (w.min(rw), h.min(rh));
        if managed {
            let insert = Clip {
                kind: src.kind.clone(),
                asset: src.id.clone(),
                offset: s.frame,
                ..Default::default()
            };
            let (native, input) = self.native.get(p, &insert, 0, true)?;
            let frame = crate::linear::Space::new(input).frame(&native);
            let (sw, sh) = frame.im.dimensions();
            let (sx, sy) = (sw as f32 / rw as f32, sh as f32 / rh as f32);
            let mut tile = crate::linear::Wide::from_pixel(w, h, Rgba([0, 0, 0, 65535]));
            tile.as_mut()
                .par_chunks_exact_mut(4 * w as usize)
                .skip(y as usize)
                .take(height as usize)
                .enumerate()
                .for_each(|(j, row)| {
                    let v = (j as f32 + top as f32 + 0.5) * sy - 0.5;
                    for (i, pixel) in row[4 * x as usize..]
                        .chunks_exact_mut(4)
                        .take(width as usize)
                        .enumerate()
                    {
                        let u = (i as f32 + left as f32 + 0.5) * sx - 0.5;
                        let t = frame.sample(u, v);
                        for k in 0..3 {
                            pixel[k] = (t[k] * 65535. + 0.5) as u16;
                        }
                    }
                });
            return Ok(PrintMap::Light(tile));
        }
        let image = self.media.insert(src, s.frame, s.rate, rw, rh, reverse)?;
        let mut tile = if s.board == s.read {
            Arc::unwrap_or_clone(image)
        } else {
            let mut tile = RgbaImage::from_pixel(w, h, Rgba([0, 0, 0, 255]));
            for j in 0..height {
                let start = ((top + j) * rw + left) as usize * 4;
                let at = ((y + j) * w + x) as usize * 4;
                let n = width as usize * 4;
                tile.as_mut()[at..at + n].copy_from_slice(&image.as_raw()[start..start + n]);
            }
            tile
        };
        // A screen is opaque, including its margins. Clip opacity and
        // foreground are applied once by the shared surface compositor.
        for a in tile.as_mut().iter_mut().skip(3).step_by(4) {
            *a = 255;
        }
        Ok(PrintMap::Byte(tile))
    }
}
