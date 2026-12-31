//! Compare two bounded areas. Exposure offsets cancel in the signed
//! gradients. A local disagreement must not disappear into a long title.
use super::{Media, Project, Result, Value, ensure, json};
use crate::{
    model::Clip,
    plane::{self, Quad},
};
use anyhow::Context;
use image::RgbaImage;
type Rect = [f64; 4];

fn read(p: &Project, id: &str, t: i64, r: Rect) -> Result<(RgbaImage, Rect)> {
    let c = p.clip(id)?;
    ensure!(
        c.parent.is_empty()
            && matches!(c.kind.as_str(), "video" | "image")
            && c.applies(t)
            && crate::model::valid_rect(r),
        "请选择原片上的有效画面区域"
    );
    let a = p.asset(&c.asset)?;
    ensure!(!a.preview && a.online(), "请先定位原片");
    let im = Media::default().observation(c, a, t, p.rate(), a.w, a.h)?;
    Ok(crate::locate::crop(&im, r))
}

/// Measure visible agreement only. This cannot identify which of two
/// identical copies the editor meant, or authorize copying an edit.
pub fn compare_region(
    old: &Project,
    old_id: &str,
    old_t: i64,
    old_rect: Rect,
    new: &Project,
    new_id: &str,
    new_t: i64,
    new_rect: Rect,
) -> Result<Value> {
    let (a, _) = read(old, old_id, old_t, old_rect)?;
    let (b, _) = read(new, new_id, new_t, new_rect)?;
    Ok(compare(&a, &b).0)
}

/// A single printed line can be remeasured. A mesh, manual clean plate,
/// decal or painted correction needs a new binding chosen by the editor.
pub fn supports_plane(c: &Clip) -> bool {
    c.kind == "patch"
        && c.object_kind() == "text"
        && c.touch.is_none()
        && (c.slot.is_none() || crate::template::observed_text(c))
        && c.shield.is_none()
        && !c.original.trim().is_empty()
        && c.plane.as_ref().is_some_and(|p| {
            p.mesh.is_none()
                && p.artwork.is_empty()
                && p.aspect.is_none()
                && p.clean.is_none()
                && matches!(p.method.as_str(), "auto" | "light" | "dark")
        })
}

/// Register one observed quad within the selected new box. Never transfer
/// a track, atlas or mask. The caller must retrack and inspect the new cut.
pub fn plane_seed(
    old: &Project,
    id: &str,
    old_t: i64,
    new: &Project,
    new_id: &str,
    new_t: i64,
    rect: Rect,
) -> Result<(Quad, Value)> {
    let c = old.clip(id)?;
    ensure!(
        supports_plane(c) && c.applies(old_t),
        "请在新片上重新建立平面"
    );
    let hit = c
        .plane
        .as_ref()
        .and_then(|p| p.sample(c, old_t))
        .context("缺少旧版四角观测")?;
    let (a, src) = read(old, &c.parent, old_t, plane::rect(hit.q))?;
    let (b, dst) = read(new, new_id, new_t, rect)?;
    let (mut report, fit) = compare(&a, &b);
    let fit = fit.context("平面笔画或轮廓不一致，请重新框选或绑定新图层")?;
    let mut quad = hit.q.map(|point| {
        std::array::from_fn(|k| {
            let at = (point[k] as f64 - src[k]) / src[k + 2];
            let [offset, scale] = fit[k];
            (dst[k] + dst[k + 2] * (offset + at * scale)) as f32
        })
    });
    // A corner placed exactly on the frame boundary can register a
    // fraction of a pixel past that same edge after recompression.
    // Measure in the new source's native pixels, not the comparison grid.
    let asset = new.asset(&new.clip(new_id)?.asset)?;
    let mut adjustment = 0f32;
    for (before, after) in hit.q.iter().zip(&mut quad) {
        for (k, dim) in [asset.w, asset.h].into_iter().enumerate() {
            let edge = after[k].clamp(0., 1.);
            let delta = (edge - after[k]).abs() * dim as f32;
            if delta > 0. {
                let limit = if edge == 0. {
                    rect[k]
                } else {
                    1. - rect[k] - rect[k + 2]
                };
                ensure!(
                    before[k] == edge && limit * dim as f64 <= 0.5 && delta <= 0.5,
                    "新片中的平面被裁切，角点超出画面 {delta:.2} 像素，请重新选择"
                );
                adjustment = adjustment.max(delta);
                after[k] = edge;
            }
        }
    }
    if adjustment > 0. {
        report["edgeAdjustmentPx"] = json!(adjustment);
    }
    ensure!(
        plane::valid(quad) && quad.iter().flatten().all(|v| (0.0..=1.0).contains(v)),
        "新片中的平面被裁切，请重新选择"
    );
    Ok((quad, report))
}

type Edge = [f32; 6];
struct Grid {
    w: usize,
    h: usize,
    edges: Vec<Edge>,
    energy: f32,
}
fn dot(a: Edge, b: Edge) -> f32 {
    a.into_iter().zip(b).map(|(a, b)| a * b).sum()
}
impl Grid {
    fn new(im: &RgbaImage, w: usize, h: usize) -> Self {
        let view = crate::preview::resize(im, w as u32, h as u32);
        let pix = view.as_raw().as_chunks::<4>().0;
        let mut edges = vec![[0.; 6]; w * h];
        let mut energy = 0.;
        for y in 1..h - 1 {
            for x in 1..w - 1 {
                let i = y * w + x;
                let g = std::array::from_fn(|k| {
                    let step = if k < 3 { 1 } else { w };
                    let c = k % 3;
                    (pix[i + step][c] as f32 - pix[i - step][c] as f32).clamp(-112., 112.)
                });
                let mass = dot(g, g);
                if mass > 256. {
                    energy += mass;
                    edges[i] = g;
                }
            }
        }
        Self {
            w,
            h,
            edges,
            energy,
        }
    }
    fn offset(&self, b: &Self) -> [f32; 4] {
        let (w, h) = (self.w as i32, self.h as i32);
        let (rx, ry) = ((w / 14).clamp(2, 9), (h / 14).clamp(2, 9));
        let mut best = (0., [0.; 4]);
        for dy in -ry..=ry {
            for dx in -rx..=rx {
                let mut sum = 0.;
                let len = (w - dx.abs()) as usize;
                for y in (-dy).max(0)..h - dy.max(0) {
                    let i = (y * w + (-dx).max(0)) as usize;
                    let j = ((y + dy) * w + dx.max(0)) as usize;
                    sum += self.edges[i..i + len]
                        .iter()
                        .zip(&b.edges[j..j + len])
                        .map(|(&p, &q)| dot(p, q))
                        .sum::<f32>();
                }
                if sum > best.0 {
                    best = (sum, [dx as f32, dy as f32, 0., 0.])
                }
            }
        }
        best.1
    }
    fn sample(&self, x: f32, y: f32) -> Edge {
        if x < 0. || y < 0. || x >= (self.w - 1) as f32 || y >= (self.h - 1) as f32 {
            return [0.; 6];
        }
        let i = y as usize * self.w + x as usize;
        let (fx, fy) = (x.fract(), y.fract());
        std::array::from_fn(|k| {
            let row = |i: usize| self.edges[i][k] * (1. - fx) + self.edges[i + 1][k] * fx;
            row(i) * (1. - fy) + row(i + self.w) * fy
        })
    }
    fn score<const LOCAL: bool>(&self, b: &Self, [dx, dy, zx, zy]: [f32; 4]) -> (f32, f32) {
        let (w, h) = (self.w, self.h);
        let tiles = |s: usize| (s * 3 / w.min(h)).min(28);
        let (nx, ny) = (tiles(w), tiles(h));
        let mut cells = if LOCAL {
            vec![[0f32; 3]; nx * ny]
        } else {
            Vec::new()
        };
        let mut all = [0.; 3];
        for y in 1..h - 1 {
            let v = y as f32 + dy + zy * (y as f32 - h as f32 * 0.5);
            for x in 1..w - 1 {
                let u = x as f32 + dx + zx * (x as f32 - w as f32 * 0.5);
                let a = self.edges[y * w + x];
                let q = b.sample(u, v);
                for (i, k) in [dot(a, a), dot(a, q), dot(q, q)].into_iter().enumerate() {
                    all[i] += k;
                    if LOCAL {
                        cells[y * ny / h * nx + x * nx / w][i] += k;
                    }
                }
            }
        }
        let similarity = |[aa, ab, bb]: [f32; 3]| (ab / (aa * bb).sqrt().max(1.)).clamp(0., 1.);
        let support = (all[0] + all[2]) / (nx * ny) as f32 * 0.55;
        let weak = cells
            .iter()
            .filter(|c| c[0] + c[2] > support.max(12_000.))
            .map(|&c| similarity(c))
            .fold(1., f32::min);
        (similarity(all), weak)
    }
}

fn compare(a: &RgbaImage, b: &RgbaImage) -> (Value, Option<[[f64; 2]; 2]>) {
    let uncertain = || {
        (
            json!({"status":"review","score":0.,"reason":"框内可辨认的笔画或轮廓不足"}),
            None,
        )
    };
    let w = a.width().min(b.width()).min(192);
    let h = a.height().min(b.height()).min(192);
    if w.min(h) < 6 {
        return uncertain();
    }
    let aspect = (a.width() * b.height()) as f32 / (a.height() * b.width()) as f32;
    let first = Grid::new(a, w as usize, h as usize);
    let second = Grid::new(b, w as usize, h as usize);
    if first.energy.min(second.energy) < 50_000. {
        return uncertain();
    }
    let mut pos = first.offset(&second);
    let mut best = first.score::<false>(&second, pos).0;
    // Subpixel registration at the confirmed location, never a search
    // beyond the supplied box for a better-looking neighbour.
    for d in [1., 0.5, 0.25, 0.125] {
        for (i, s) in [d, d, d * 0.045, d * 0.045].into_iter().enumerate() {
            let base = pos;
            for step in [-s, s] {
                let mut next = base;
                next[i] += step;
                let hit = first.score::<false>(&second, next).0;
                if hit > best {
                    pos = next;
                    best = hit
                }
            }
        }
    }
    let (global, local) = first.score::<true>(&second, pos);
    let score = global * 0.75 + local * 0.25;
    let (status, reason) = if !(0.72..=1.39).contains(&aspect) {
        ("review", "两个区域的宽高比相差较大")
    } else if global < 0.46 {
        ("different", "主要笔画或图形轮廓不一致")
    } else if global >= 0.83 && local >= 0.68 {
        ("matched", "区域内的笔画和轮廓一致")
    } else {
        ("review", "局部轮廓有差异，请核对内容和遮挡")
    };
    // Grid samples are indexed by centre, while UV uses pixel edges.
    let fit = (status == "matched").then(|| {
        std::array::from_fn(|k| {
            let n = [w, h][k] as f64;
            let zoom = pos[k + 2] as f64;
            [(pos[k] as f64 - zoom * (n + 1.) * 0.5) / n, 1. + zoom]
        })
    });
    (
        json!({"status":status,"score":score,"reason":reason,"edgeScore":global,"weakestRegion":local}),
        fit,
    )
}
