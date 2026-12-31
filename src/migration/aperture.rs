//! Register in picture coordinates. Only stable, opposing near-black borders
//! across a shot qualify. Reinsert both borders in the returned UV transform.
use super::{H, W};
use crate::homography::H as Map;
use image::{RgbaImage, imageops};
use std::sync::Arc;

/// Keep enough samples in the middle of a tall social cut for registration.
/// Common 16:9 movies retain the original 192 x 112 decode path.
pub(super) fn size(w: u32, h: u32) -> (u32, u32) {
    let ratio = w as f32 / h.max(1) as f32;
    if ratio < 1.4 {
        (W as u32, ((W as f32 / ratio).min(448.) as u32 + 1) & !1)
    } else if ratio > 2.2 {
        (((H as f32 * ratio).min(448.) as u32 + 1) & !1, H as u32)
    } else {
        (W as u32, H as u32)
    }
}

fn border(im: &RgbaImage, vertical: bool) -> Option<[u32; 2]> {
    let (w, h) = im.dimensions();
    let (d, n) = if vertical { (h, w) } else { (w, h) };
    let edge = |reverse: bool| {
        for k in 0..d * 42 / 100 {
            let line = if reverse { d - k - 1 } else { k };
            let mut light = 0;
            let mut count = 0;
            for i in (n / 8..n - n / 8).step_by(3) {
                let p = if vertical {
                    im[(i, line)]
                } else {
                    im[(line, i)]
                };
                let v = p[0].max(p[1]).max(p[2]) as u32;
                light += v;
                count += u32::from(v > 12);
            }
            if light > n * 2 || count > n / 48 {
                // A gradual fade or a few bright points on a dark picture
                // do not establish a picture edge.
                if k < (d / 30).max(4) || count < n / 12 {
                    return None;
                }
                return Some(k);
            }
        }
        None
    };
    let a = edge(false)?;
    let b = edge(true)?;
    (a.abs_diff(b) <= 2).then_some([a, b])
}

pub(super) struct Aperture {
    area: [u32; 4],
    pub to_source: Map,
}

impl Aperture {
    pub(super) fn detect(frames: &[(i64, Arc<RgbaImage>)]) -> Self {
        let (w, h) = frames[0].1.dimensions();
        let margins = |vertical| {
            let n = frames.len().min(7);
            let mut edges = (0..n)
                .filter_map(|i| border(&frames[(2 * i + 1) * frames.len() / (2 * n)].1, vertical))
                .collect::<Vec<_>>();
            if edges.len() < 2 || edges.len() * 4 < n * 3 {
                return [0, 0];
            }
            edges.sort_unstable();
            let best = edges[edges.len() / 2];
            if edges
                .iter()
                .all(|[a, b]| a.abs_diff(best[0]) <= 1 && b.abs_diff(best[1]) <= 1)
            {
                best
            } else {
                [0, 0]
            }
        };
        let [x, right] = margins(false);
        let [y, bottom] = margins(true);
        let area = [x, y, w - x - right, h - y - bottom];
        let to_source = Map([
            [area[2] as f32 / w as f32, 0., x as f32 / w as f32],
            [0., area[3] as f32 / h as f32, y as f32 / h as f32],
            [0., 0., 1.],
        ]);
        Self { area, to_source }
    }

    pub(super) fn picture(&self, rgb: Arc<RgbaImage>) -> Arc<RgbaImage> {
        let [x, y, w, h] = self.area;
        let size = (W as u32, H as u32);
        if rgb.dimensions() == size && (w, h) == size {
            return rgb;
        }
        let view = imageops::crop_imm(&*rgb, x, y, w, h);
        Arc::new(imageops::resize(
            &*view,
            size.0,
            size.1,
            imageops::FilterType::Triangle,
        ))
    }
}
