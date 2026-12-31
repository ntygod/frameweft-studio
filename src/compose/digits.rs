//! A single line of observed numerals. Keep coverage from the source, never a
//! rectangle of the scene behind it. Other fonts and moving lines still use
//! the normal typesetter.
use super::*;
use crate::{cue::Matte, model::rgb};
use image::RgbaImage;
use std::sync::OnceLock;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Sheet {
    pub reference: i64,
    size: [u32; 2],
    digits: Vec<Digit>,
    #[serde(skip)]
    key: OnceLock<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Digit {
    pub at: u32,
    pub value: char,
    pub rect: [i32; 4], // ink box on the original page, excluding the one-pixel fringe
    alpha: Matte,
}
impl Sheet {
    fn valid(&self) -> bool {
        self.digits.iter().all(|d| {
            let [x, y, w, h] = d.rect;
            x.abs_diff(0) < 32768
                && y.abs_diff(0) < 16384
                && (1..=512).contains(&w)
                && (1..=512).contains(&h)
                && d.alpha.len() == ((w + 2) * (h + 2)) as usize
        })
    }
    pub(crate) fn bytes(&self) -> usize {
        self.digits.iter().map(|d| d.alpha.len()).sum()
    }
    pub(crate) fn key(&self) -> u64 {
        *self.key.get_or_init(|| {
            let parts = self
                .digits
                .iter()
                .map(|d| (d.at, d.value, d.rect, &d.alpha[..]))
                .collect::<Vec<_>>();
            crate::soundstage::hash((self.reference, self.size, parts))
        })
    }
    pub(super) fn cell(&self, size: [u32; 2], at: u32) -> Option<&Digit> {
        self.digits.iter().find(|d| self.size == size && d.at == at)
    }
    pub(super) fn donor(&self, target: &Digit, value: char) -> Option<&Digit> {
        self.digits
            .iter()
            .filter(|d| d.value == value)
            .min_by_key(|d| d.at.abs_diff(target.at))
    }
}
impl Digit {
    pub(super) fn raster(&self, [r, g, b]: [u8; 3]) -> Option<RgbaImage> {
        let [_, _, w, h] = self.rect;
        let pixels = self.alpha.iter().flat_map(|&a| [r, g, b, a]).collect();
        RgbaImage::from_raw((w + 2) as u32, (h + 2) as u32, pixels)
    }
}

pub(crate) fn sheet(c: &Clip) -> Option<&Sheet> {
    let sheet = c.slot.as_ref()?.digits.as_deref()?;
    if c.typeset.as_ref()?.restore != Restoration::Glyph
        || !crate::retouch::ink::supported(c)
        || !sheet.valid()
    {
        return None;
    }
    crate::template::observed_ink(c).then_some(sheet)
}

/// Matching erase seeds for the replaced numerals. A moving white line
/// passing behind a white number should not turn into part of the hole.
pub(crate) struct Stencil<'a> {
    cells: Vec<&'a Digit>,
    x: i32,
    y: i32,
}
impl<'a> Stencil<'a> {
    pub fn new(c: &'a Clip, cx: f64, cy: f64) -> Option<Self> {
        let sheet = sheet(c)?;
        let page = compose(c).ok()?;
        let cells = page
            .changed_digits()?
            .map(|at| sheet.cell(sheet.size, at))
            .collect::<Option<Vec<_>>>()?;
        let [w, h] = sheet.size;
        let x = (cx + c.x + shift(c, page.advance) - w as f64 * 0.5).round() as i32;
        let y = (cy + c.y - h as f64 * 0.5).round() as i32;
        Some(Self { cells, x, y })
    }
    pub fn at(&self, x: u32, y: u32) -> u8 {
        for d in &self.cells {
            let [l, t, w, h] = d.rect;
            let u = x as i32 - self.x - l + 1;
            let v = y as i32 - self.y - t + 1;
            if (0..w + 2).contains(&u) && (0..h + 2).contains(&v) {
                return d.alpha[(v * (w + 2) + u) as usize];
            }
        }
        0
    }
}

pub(crate) fn capture(
    c: &Clip,
    t: i64,
    frame: &RgbaImage,
    origin: [u32; 2],
    dims: (u32, u32),
) -> Option<Arc<Sheet>> {
    if c.outline != 0 || c.shadow || c.backdrop || c.scale != 1. || c.angle != 0. {
        return None;
    }
    let mut original = c.clone();
    original.text.clone_from(&c.original);
    Arc::make_mut(original.typeset.as_mut()?).restore = Restoration::Line;
    let page = compose(&original).ok()?;
    let (pw, ph) = page.bitmap.dimensions();
    let [cx, cy] = c.word_pose(t).center(dims.0, dims.1);
    let left =
        (cx + c.x + shift(c, page.advance) - pw as f64 * 0.5).round() as i32 - origin[0] as i32;
    let top = (cy + c.y - ph as f64 * 0.5).round() as i32 - origin[1] as i32;
    let tone = rgb(&c.ink_color).map(f32::from);
    let mut digits = vec![];
    for cell in &page.clusters {
        let mut chars = slice(&c.original, cell.start..cell.end).chars();
        let value = chars.next()?;
        if !value.is_ascii_digit() || chars.next().is_some() || cell.rtl {
            continue;
        }
        let w = cell.width().round() as i32;
        let h = (cell.bottom - cell.top).round() as i32;
        if !(6..=384).contains(&w) || !(12..=512).contains(&h) {
            continue;
        }
        let x = cell.left.round() as i32 - w / 4;
        let y = cell.top.round() as i32;
        let width = (w + w / 2) as usize;
        let height = h as usize;
        if left + x < 0
            || top + y < 0
            || left + x + width as i32 > frame.width() as i32
            || top + y + h > frame.height() as i32
        {
            continue;
        }
        let mut distance = Vec::with_capacity(width * height);
        for j in 0..h {
            for i in 0..width as i32 {
                let p = frame[((left + x + i) as u32, (top + y + j) as u32)];
                distance.push(
                    ((0..3).map(|k| (tone[k] - p[k] as f32).powi(2)).sum::<f32>() / 3.).sqrt(),
                );
            }
        }
        if let Some((mut rect, alpha)) = numeral(&distance, width, height) {
            rect[0] += x;
            rect[1] += y;
            digits.push(Digit {
                at: cell.start,
                value,
                rect,
                alpha,
            });
        }
    }
    (digits.len() >= 2).then(|| {
        Arc::new(Sheet {
            reference: c.local(t),
            size: [pw, ph],
            digits,
            key: OnceLock::new(),
        })
    })
}

// Pick a complete connected core close to the fitted cell. Do not include
// highlights touching the search border or other digits in the same crop.
fn numeral(d: &[f32], w: usize, h: usize) -> Option<([i32; 4], Matte)> {
    let mut seen = vec![false; d.len()];
    let mut best = None;
    let around = |i: usize| {
        [
            i - w - 1,
            i - w,
            i - w + 1,
            i - 1,
            i + 1,
            i + w - 1,
            i + w,
            i + w + 1,
        ]
    };
    for start in 0..d.len() {
        if seen[start] || d[start] > 20. {
            continue;
        }
        let mut core = vec![start];
        seen[start] = true;
        let (mut l, mut r, mut t, mut b) = (w, 0, h, 0);
        let mut j = 0;
        while j < core.len() {
            let i = core[j];
            j += 1;
            let (x, y) = (i % w, i / w);
            l = l.min(x);
            r = r.max(x);
            t = t.min(y);
            b = b.max(y);
            if x == 0 || x + 1 == w || y == 0 || y + 1 == h {
                continue;
            }
            for n in around(i) {
                if !seen[n] && d[n] <= 20. {
                    seen[n] = true;
                    core.push(n);
                }
            }
        }
        let (dx, dy) = (r - l + 1, b - t + 1);
        if l < 2
            || t < 2
            || r + 2 >= w
            || b + 2 >= h
            || dy * 3 < h
            || dx * 5 > w * 4
            || (l + r + 1).abs_diff(w) * 3 > w
            || core.len() < 18
        {
            continue;
        }
        if best.is_some() {
            return None;
        }
        best = Some((core, [l, t, dx, dy]));
    }
    let (core, [x, y, dx, dy]) = best?;
    let mut mask = vec![0u8; (dx + 2) * (dy + 2)];
    for i in core {
        for n in around(i).into_iter().chain([i]) {
            let outside = around(n).into_iter().map(|j| d[j]).fold(0., f32::max);
            let a = if d[n] < 6. {
                255
            } else if outside >= 45. {
                (255. * (1. - d[n] / outside).clamp(0., 1.)).round() as u8
            } else if d[n] <= 20. {
                255
            } else {
                0
            };
            mask[(n / w + 1 - y) * (dx + 2) + n % w + 1 - x] = a;
        }
    }
    Some(([x as i32, y as i32, dx as i32, dy as i32], Matte::new(mask)))
}
