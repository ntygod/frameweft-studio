//! Short-range brush constraints. Track *where* a correction applies,
//! without ever moving RGB from one source frame into another.
use crate::motion::Shape;
use image::RgbaImage;
use rayon::prelude::*;
use std::collections::BTreeMap;

#[derive(Clone, Copy)]
pub(crate) struct Mark {
    pub key: u32,
    pub origin: [f32; 2],
    pub bounds: [f32; 4],
    pub keep: bool,
    pub weight: f32,
}
struct Tile {
    start: [i32; 2],
    position: [i32; 2],
    speed: [i32; 2],
    marks: Vec<Mark>,
    quality: f32,
}
pub(crate) struct Brush {
    cells: Vec<Tile>,
    origin: [u32; 2],
}
impl Brush {
    pub fn new(s: &Shape, grid: [u32; 2], origin: [u32; 2]) -> Self {
        let mut cells = BTreeMap::new();
        let step_x = s.rect[2] as f32 / s.matte.w as f32;
        let step_y = s.rect[3] as f32 / s.matte.h as f32;
        for &[y, mut l, r, k] in &s.paint {
            while l < r {
                let right = (l + 8).min(r);
                let x0 = s.rect[0] as f32 + step_x * l as f32;
                let x1 = s.rect[0] as f32 + step_x * right as f32;
                let y0 = s.rect[1] as f32 + step_y * y as f32;
                let cx = ((((x0 + x1) * grid[0] as f32 * 0.5 - origin[0] as f32) / 8.) as i32 * 8
                    + 4)
                .clamp(5, 506);
                let cy =
                    (((y0 * grid[1] as f32 - origin[1] as f32) / 8.) as i32 * 8 + 4).clamp(5, 506);
                let cell = cells.entry((cx, cy)).or_insert_with(|| Tile {
                    start: [cx, cy],
                    position: [cx, cy],
                    speed: [0, 0],
                    marks: vec![],
                    quality: 1.,
                });
                cell.marks.push(Mark {
                    key: s.id,
                    origin: [(x0 + x1) * 0.5, y0 + step_y * 0.5],
                    bounds: [x0, y0, x1, y0 + step_y],
                    keep: k == 1,
                    weight: 1.,
                });
                l = right;
            }
        }
        Self {
            origin,
            cells: cells.into_values().collect(),
        }
    }
    pub fn marks(&self, grid: [u32; 2], offset: [u32; 2]) -> Vec<Mark> {
        let mut out = Vec::new();
        for cell in &self.cells {
            let dx = (cell.position[0] - cell.start[0] + offset[0] as i32 - self.origin[0] as i32)
                as f32
                / grid[0] as f32;
            let dy = (cell.position[1] - cell.start[1] + offset[1] as i32 - self.origin[1] as i32)
                as f32
                / grid[1] as f32;
            for m in &cell.marks {
                let [x0, y0, x1, y1] = m.bounds;
                out.push(Mark {
                    key: m.key,
                    origin: m.origin,
                    bounds: [x0 + dx, y0 + dy, x1 + dx, y1 + dy],
                    keep: m.keep,
                    weight: cell.quality,
                });
            }
        }
        out
    }
    pub fn clear(&mut self) {
        self.cells.clear()
    }
    pub fn advance(
        &mut self,
        reference: &RgbaImage,
        prev: &RgbaImage,
        current: &RgbaImage,
        delta: [f32; 2],
        age: i64,
    ) {
        if age > 48 {
            self.cells.clear();
            return;
        }
        self.cells.par_iter_mut().with_min_len(4).for_each(|cell| {
            let [x, y] = cell.position;
            let [dx, dy] = cell.speed;
            let [gx, gy] = delta.map(|v| v.round() as i32);
            let mut best = f32::INFINITY;
            let mut winner = cell.position;
            let mut search = |origin: [i32; 2], step: i32| {
                for i in -1..=1 {
                    for j in -1..=1 {
                        let (a, b) = (origin[0] + step * i, origin[1] + step * j);
                        if !(5..507).contains(&a) || !(5..507).contains(&b) {
                            continue;
                        }
                        let candidate = [a, b];
                        let prior = ((a - x - gx).abs() + (b - y - gy).abs()).min(14) as f32;
                        let continuity = ((a - x - dx).abs() + (b - y - dy).abs()).min(10) as f32;
                        let cost = distance(prev, [x, y], current, candidate)
                            + 0.28 * distance(reference, cell.start, current, candidate)
                            + 0.41 * prior
                            + 0.37 * continuity;
                        if cost < best {
                            best = cost;
                            winner = candidate
                        }
                    }
                }
                winner
            };
            search([x + dx, y + dy], 4);
            let a = search([x + gx, y + gy], 4);
            let b = search(a, 2);
            search(b, 1);
            let [a, b] = winner;
            let mut back = distance(current, winner, prev, [x, y]);
            let original = back;
            for (u, v) in [(-3, 0), (3, 0), (0, 3), (0, -3)] {
                if x + u >= 5 && y + v >= 5 && x + u < 507 && y + v < 507 {
                    back = back.min(distance(current, winner, prev, [x + u, y + v]));
                }
            }
            let q =
                ((40. - best) / 20.).clamp(0., 1.) * ((10. + back - original) / 6.).clamp(0., 1.);
            cell.quality = q * ((49 - age) as f32 / 16.).min(1.);
            cell.position = winner;
            cell.speed = [a - x, b - y];
        });
        self.cells.retain(|c| c.quality > 0.12);
    }
}
fn distance(a: &RgbaImage, pa: [i32; 2], b: &RgbaImage, pb: [i32; 2]) -> f32 {
    let mut sum = 0u32;
    for y in -2..=2 {
        for x in -2..=2 {
            let index = |[u, v]: [i32; 2]| ((v + 2 * y) * 512 + u + 2 * x) as usize * 4;
            let i = index(pa);
            let j = index(pb);
            sum += (0..3)
                .map(|k| a.as_raw()[i + k].abs_diff(b.as_raw()[j + k]) as u32)
                .sum::<u32>()
                .min(225);
        }
    }
    sum as f32 / 75.
}
pub(crate) fn apply(
    alpha: &mut [u8],
    colors: &mut [u16],
    origin: [u32; 2],
    stride: u32,
    src: &RgbaImage,
    marks: &[Mark],
) -> u32 {
    let mut count = 0;
    let h = alpha.len() as u32 / stride;
    let [l, u] = origin;
    for m in marks {
        let [x0, y0, x1, y1] = m.bounds;
        let x = |v: f32| {
            ((v * src.width() as f32).round() as u32)
                .saturating_sub(l)
                .min(stride)
        };
        let y = |v: f32| {
            ((v * src.height() as f32).round() as u32)
                .saturating_sub(u)
                .min(h)
        };
        for row in y(y0)..y(y1) {
            for col in x(x0)..x(x1) {
                let p = &mut alpha[(row * stride + col) as usize];
                let before = *p;
                let q = if m.keep { 255. } else { 0. };
                *p = (before as f32 + (q - before as f32) * m.weight + 0.5) as u8;
                if (before == 0 || before == 255) && before != *p {
                    let [r, g, b, _] = src[(l + col, u + row)].0;
                    colors[(row * stride + col) as usize] =
                        ((r as u16 >> 3) << 11) | ((g as u16 >> 2) << 5) | (b as u16 >> 3);
                }
                if before.abs_diff(*p) > 25 {
                    count += 1
                }
            }
        }
    }
    count
}
