//! Thin, digitally overlaid lettering on a moving, mostly flat background.
//! The chroma of 4:2:0 video leaks well past the visible stem. Keep colour
//! from the wide repair, but reconstruct luma through a tighter aperture.
//! Chords through the ink are constant. Only their endpoints change per frame.
use super::{
    Color, Layers, Optics, Plane, Quad, add, d, length, lerp, lum, median, mul, norm, smooth,
};
use crate::model::{Clip, rgb};
use image::RgbaImage;

#[derive(Debug)]
struct Chord {
    start: u32,
    step: i32,
    len: u16,
    cost: f32,
}
#[derive(Debug)]
pub(super) struct Stencil {
    ink: Vec<u32>,
    chords: Vec<Chord>,
    palette: [Tint; 64],
}

// Moving boundaries can exchange two distinct background colours. Learn
// their chroma only where samples of the same luma agree. This avoids
// dragging the old hue into the newly revealed side of an edge.
#[derive(Debug, Clone, Copy, Default)]
struct Tint {
    tone: Color,
    power: f32,
    count: f32,
}
impl Tint {
    fn learn(samples: &[Color]) -> [Self; 64] {
        let mut table = [Self::default(); 64];
        for &p in samples {
            let y = lum(p);
            let chroma = d(p, [y; 3]);
            let i = (y / 4.) as usize;
            for slot in &mut table[i.saturating_sub(1)..=(i + 1).min(63)] {
                slot.tone = add(slot.tone, chroma);
                slot.power += norm(chroma);
                slot.count += 1.;
            }
        }
        for slot in &mut table {
            let inv = 1. / slot.count.max(1.);
            slot.tone = mul(slot.tone, inv);
            let variance = slot.power * inv - norm(slot.tone);
            slot.power = smooth((slot.count - 6.) / 28.) * (1. - smooth((variance - 9.) / 100.));
        }
        table
    }
}

fn color(pixel: &[u8]) -> Color {
    [pixel[0] as f32, pixel[1] as f32, pixel[2] as f32]
}

impl Stencil {
    pub(super) fn bytes(&self) -> usize {
        size_of::<Self>()
            + self.ink.capacity() * size_of::<u32>()
            + self.chords.capacity() * size_of::<Chord>()
    }
    pub(super) fn build(a: &Plane, layers: &Layers) -> Option<Self> {
        let (w, h) = layers.old.dimensions();
        let (w, h) = (w as usize, h as usize);
        let fg = rgb(&a.atlas.ink).map(f32::from);
        let substrate: Vec<_> = layers
            .paint
            .pixels()
            .step_by((w * h / 16000).max(1))
            .map(|p| color(&p.0))
            .collect();
        let bg = median(&substrate);
        let contrast = length(d(fg, bg));
        if contrast < 72.
            || substrate.iter().filter(|&&p| norm(d(p, bg)) < 81.).count() * 4 < substrate.len() * 3
        {
            return None;
        }
        let mut covered = vec![false; w * h];
        for (i, (orig, paint)) in layers.old.pixels().zip(layers.paint.pixels()).enumerate() {
            if paint[3] == 0 || length(d(color(&orig.0), fg)) >= contrast * 0.63 {
                continue;
            }
            covered[i] = true;
            for j in super::neighbours(i, w, h) {
                covered[j] = true;
            }
        }
        let ink: Vec<_> = covered
            .iter()
            .enumerate()
            .filter_map(|(i, &v)| v.then_some(i as u32))
            .collect();
        if ink.len() < 16 || ink.len() * 2 > w * h {
            return None;
        }
        let mut chords = Vec::new();
        for (dx, dy) in [
            (1, 0),
            (0, 1),
            (1, 1),
            (-1, 1),
            (2, 1),
            (-2, 1),
            (1, 2),
            (-1, 2),
        ] {
            let step = dy * w as i32 + dx;
            let neighbour = |i: u32, sign: i32| {
                let (x, y) = (
                    (i % w as u32) as i32 + sign * dx,
                    (i / w as u32) as i32 + sign * dy,
                );
                (x >= 0 && x < w as i32 && y >= 0 && y < h as i32)
                    .then_some(i.wrapping_add_signed(sign * step))
            };
            for &i in &ink {
                let Some(start) = neighbour(i, -1) else {
                    continue;
                };
                if covered[start as usize] {
                    continue;
                }
                let mut len = 1;
                let mut at = i;
                while let Some(next) = neighbour(at, 1) {
                    len += 1;
                    if len > 40 {
                        break;
                    }
                    if !covered[next as usize] {
                        chords.push(Chord {
                            start,
                            step,
                            len: len as u16,
                            cost: 1. / ((len * len * (dx * dx + dy * dy) + 5) as f32),
                        });
                        break;
                    }
                    at = next;
                }
            }
        }
        Some(Self {
            ink,
            chords,
            palette: Tint::learn(&substrate),
        })
    }
    fn interpolate(&self, values: &mut [f32]) {
        let mut votes = vec![[0.; 2]; values.len()];
        for chord in &self.chords {
            let count = chord.len as i32;
            let mut i = chord.start;
            let a = values[i as usize];
            let b = values[i.wrapping_add_signed(chord.step * count) as usize];
            let wt = chord.cost / (14. + (a - b) * (a - b));
            let dy = (b - a) / count as f32;
            for j in 1..count {
                i = i.wrapping_add_signed(chord.step);
                let vote = &mut votes[i as usize];
                vote[0] += wt * (a + dy * j as f32);
                vote[1] += wt;
            }
        }
        for &i in &self.ink {
            let [val, weight] = votes[i as usize];
            values[i as usize] = if weight > 0. { val / weight } else { -1. };
        }
    }
}

pub(super) struct Frame<'a> {
    values: Vec<f32>,
    width: usize,
    pub(super) weight: f32,
    palette: &'a [Tint; 64],
}

impl<'a> Frame<'a> {
    pub(super) fn resolve(
        src: &RgbaImage,
        layers: &Layers,
        c: &Clip,
        a: &'a Plane,
        q: Quad,
    ) -> Option<Self> {
        if a.optics == Optics::Legacy
            || a.atlas.used > 0
            || a.mesh.is_some()
            || !matches!(a.method.as_str(), "auto" | "light" | "dark")
            || c.finish.as_ref().is_none_or(|f| !f.ink_box)
            || c.ink_tail != Some([0.; 3])
            || a.halo > 8.
        {
            return None;
        }
        let (w, h) = layers.old.dimensions();
        let [x, y] = q[0].map(f32::round);
        if x < 0. || y < 0. || x as u32 + w > src.width() || y as u32 + h > src.height() {
            return None;
        }
        // A pixel-aligned overlay moves with the output raster. Taper to the
        // regular tracked material as soon as perspective or shrink sets in.
        let corners = [
            [x, y],
            [x + w as f32, y],
            [x + w as f32, y + h as f32],
            [x, y + h as f32],
        ];
        let delta = q
            .into_iter()
            .flatten()
            .zip(corners.into_iter().flatten())
            .map(|(u, v)| (u - v).abs())
            .fold(0., f32::max);
        let weight = 1. - smooth((delta - 0.12) / 0.33);
        if weight <= 0. {
            return None;
        }
        let stencil = a
            .atlas
            .overlay
            .get_or_init(|| Stencil::build(a, layers).map(Box::new))
            .as_ref()?;
        let width = w as usize;
        let mut values = Vec::with_capacity(width * h as usize);
        for j in y as u32..y as u32 + h {
            let offset = (j as usize * src.width() as usize + x as usize) * 4;
            values.extend(
                src.as_raw()[offset..offset + 4 * width]
                    .chunks_exact(4)
                    .map(|p| lum(color(p))),
            );
        }
        stencil.interpolate(&mut values);
        Some(Self {
            values,
            width,
            weight,
            palette: &stencil.palette,
        })
    }
    #[inline]
    pub(super) fn correct(&self, paper: Color, u: f32, v: f32) -> Color {
        let height = self.values.len() / self.width;
        let i = (u * self.width as f32) as usize;
        let j = (v * height as f32) as usize;
        let level = self.values[j.min(height - 1) * self.width + i.min(self.width - 1)];
        if level < 0. {
            return paper;
        }
        let delta = level - lum(paper);
        let strength = self.weight * smooth((delta.abs() - 3.) / 12.);
        if strength == 0. {
            return paper;
        }
        let tint = self.palette[((level * 0.25) as usize).min(63)];
        let moved = lerp(
            add(paper, [delta; 3]),
            add(tint.tone, [level; 3]),
            tint.power,
        );
        lerp(paper, moved, strength)
    }
}
