//! An illuminated seven-segment display can be edited by switching bars.
//! Measure the lattice on the reference, then read the actual exposure
//! through it. An unchanged bar never needs to be erased and repainted.
use super::*;

fn code(ch: u8) -> Option<u8> {
    // Top, upper right, lower right, bottom, lower left, upper left, middle.
    Some(match ch {
        b'0' => 0x3f,
        b'1' => 0x06,
        b'2' => 0x5b,
        b'3' => 0x4f,
        b'4' => 0x66,
        b'5' => 0x6d,
        b'6' => 0x7d,
        b'7' => 0x07,
        b'8' => 0x7f,
        b'9' => 0x6f,
        b'A' => 0x77,
        b'C' => 0x39,
        b'E' => 0x79,
        b'F' => 0x71,
        b'H' => 0x76,
        b'J' => 0x1e,
        b'L' => 0x38,
        b'P' => 0x73,
        b'U' => 0x3e,
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug)]
struct Grid {
    x: [f32; 2],
    y: [f32; 3],
    pitch: f32,
    height: f32,
}
#[derive(Clone, Copy, Debug)]
struct Cell {
    old: u8,
    new: u8,
}
#[derive(Clone, Copy)]
struct Tone {
    paper: Color,
    ink: Color,
}
impl Tone {
    fn amount(self, p: Color) -> f32 {
        let axis = d(self.ink, self.paper);
        dot(d(p, self.paper), axis) / dot(axis, axis).max(1.)
    }
}

impl Grid {
    // All coordinates are in the rectified shot, local to one character.
    fn at(&self, bar: usize, s: f32) -> V2 {
        let [l, r] = self.x;
        let [t, c, b] = self.y;
        let x = l + (r - l) * s;
        match bar {
            0 => [x, t],
            1 => [r, t + (c - t) * s],
            2 => [r, c + (b - c) * s],
            3 => [x, b],
            4 => [l, c + (b - c) * s],
            5 => [l, t + (c - t) * s],
            _ => [x, c],
        }
    }
    fn region(&self, [x, y]: V2) -> (usize, f32) {
        let [l, r] = self.x;
        let [t, c, b] = self.y;
        let upper = y < c;
        let left = x < (l + r) * 0.5;
        let dx = if left { x - l } else { r - x };
        let mid = y > (c + t) * 0.5 && y < (c + b) * 0.5;
        let dy = if mid {
            (y - c).abs()
        } else if upper {
            y - t
        } else {
            b - y
        };
        if dx > dy {
            (
                if mid {
                    6
                } else if upper {
                    0
                } else {
                    3
                },
                dy.abs(),
            )
        } else {
            let bar = match (left, upper) {
                (true, true) => 5,
                (true, false) => 4,
                (false, true) => 1,
                (false, false) => 2,
            };
            (bar, dx.abs())
        }
    }
    fn paper(&self, sample: &impl Fn(V2) -> Color) -> Color {
        let mut samples = vec![];
        for y in self.y.windows(2) {
            for offset in [-0.1, 0., 0.1] {
                samples.push(sample([
                    (self.x[0] + self.x[1]) * 0.5 + self.pitch * offset,
                    (y[0] + y[1]) * 0.5,
                ]));
            }
        }
        median(&samples)
    }
}

type V2 = [f32; 2];
pub(super) struct Display {
    grid: Grid,
    cells: Vec<Cell>,
    // For a new bar, choose an observed bar with the same orientation.
    donors: Vec<[Option<(usize, usize)>; 7]>,
    color: Tone,
    radius: f32,
}

impl Display {
    pub fn fit(c: &Clip, a: &Plane) -> Option<Self> {
        let n = c.original.len();
        if !(2..=12).contains(&n)
            || n != c.text.len()
            || c.text == c.original
            || !c
                .typeset
                .as_ref()
                .is_some_and(|s| s.restore == crate::compose::Restoration::Glyph)
            || a.optics != Optics::Lens
            || a.digits.is_some()
            || a.mesh.is_some()
            || a.method != "auto"
            || a.clean.is_some()
            || a.atlas.paint_area.is_some()
            || !crate::template::observed_ink(c)
            || c.align != "center"
            || c.angle != 0.
            || c.keys.keys().any(|k| k != "opacity")
            || c.backdrop
            || c.shadow
            || c.outline != 0
        {
            return None;
        }
        let cells = c
            .original
            .bytes()
            .zip(c.text.bytes())
            .map(|(old, new)| {
                Some(Cell {
                    old: code(old)?,
                    new: code(new)?,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        let old = &a.atlas.layers().ok()?.old;
        let w = old.width() as f32 / n as f32;
        let h = old.height() as f32;
        if !(20.0..=320.).contains(&w) || !(0.38..0.82).contains(&(w / h)) {
            return None;
        }
        let sample = |i: usize, [x, y]: V2| rgb4(read(old, i as f32 * w + x - 0.5, y - 0.5));
        let mut grid = Grid {
            x: [0.2 * w, 0.8 * w],
            y: [0.11 * h, 0.5 * h, 0.89 * h],
            pitch: w,
            height: h,
        };
        let paper = median(
            &(0..n)
                .map(|i| grid.paper(&|p| sample(i, p)))
                .collect::<Vec<_>>(),
        );
        let color = Tone {
            paper,
            ink: rgb(&c.ink_color).map(f32::from),
        };
        if length(d(paper, color.ink)) < 32. {
            return None;
        }
        // Recover occupied rows and columns of the display. Averaging
        // across a segment avoids learning an isolated reflection.
        let position = |bars: &[usize], axis: usize| {
            let mut mass = 0.;
            let mut moment = 0.;
            let mut count = 0.;
            let reach = (0.24 * w).ceil() as i32;
            for (i, cell) in cells.iter().enumerate() {
                for &bar in bars {
                    if cell.old & (1 << bar) == 0 {
                        continue;
                    }
                    for along in [0.37, 0.5, 0.63] {
                        let base = grid.at(bar, along);
                        count += 1.;
                        for j in -reach..=reach {
                            let mut p = base;
                            p[axis] += j as f32;
                            let weight = smooth((color.amount(sample(i, p)) - 0.24) / 0.55);
                            mass += weight;
                            moment += p[axis] * weight;
                        }
                    }
                }
            }
            (count > 0. && mass > 0.05 * w * count && mass < 0.31 * w * count)
                .then(|| (moment / mass, mass / count))
        };
        let (left, lw) = position(&[4, 5], 0)?;
        let (right, rw) = position(&[1, 2], 0)?;
        let (top, tw) = position(&[0], 1)?;
        let (mid, mw) = position(&[6], 1)?;
        let bottom = position(&[3], 1).map_or(2. * mid - top, |v| v.0);
        grid.x = [left, right];
        grid.y = [top, mid, bottom];
        let stroke = (lw + rw + tw + mw) * 0.25;
        if !(0.42..0.82).contains(&((right - left) / w))
            || !(0.56..0.90).contains(&((bottom - top) / h))
            || bottom > h - 0.3 * stroke
            || top < 0.3 * stroke
            || (top + bottom - 2. * mid).abs() > stroke * 0.6
        {
            return None;
        }
        let mut donors = vec![];
        for (i, cell) in cells.iter().enumerate() {
            let mut row = [None; 7];
            for (bar, donor) in row.iter_mut().enumerate() {
                let bit = 1 << bar;
                if cell.old & bit != 0 || cell.new & bit == 0 {
                    continue;
                }
                for source in [bar, [3, 5, 4, 0, 2, 1, 6][bar], [3, 2, 1, 0, 5, 4, 6][bar]] {
                    if let Some(j) = (0..n)
                        .filter(|&j| cells[j].old & (1 << source) != 0)
                        .min_by_key(|&j| j.abs_diff(i))
                    {
                        *donor = Some((j, source));
                        break;
                    }
                }
                (*donor)?;
            }
            donors.push(row);
        }
        let display = Self {
            grid,
            cells,
            donors,
            color,
            radius: stroke,
        };
        display.exposure(sample, true)?;
        Some(display)
    }

    fn exposure(
        &self,
        sample: impl Fn(usize, V2) -> Color,
        strict: bool,
    ) -> Option<(Vec<Tone>, bool)> {
        let mut weak = false;
        let mut tones = vec![];
        for (i, cell) in self.cells.iter().enumerate() {
            let paper = self.grid.paper(&|p| sample(i, p));
            let mut on = vec![];
            let mut off = vec![];
            for bar in 0..7 {
                let zone = if cell.old & (1 << bar) != 0 {
                    &mut on
                } else {
                    &mut off
                };
                for s in [0.28, 0.5, 0.72] {
                    zone.push(sample(i, self.grid.at(bar, s)));
                }
            }
            let tone = Tone {
                paper,
                ink: median(&on),
            };
            if self.color.amount(tone.ink) - self.color.amount(tone.paper) < 0.37
                || on
                    .iter()
                    .any(|&v| tone.amount(v) < if strict { 0.54 } else { 0.22 })
                || off
                    .iter()
                    .any(|&v| tone.amount(v) > if strict { 0.24 } else { 0.50 })
            {
                return None;
            }
            // A typeset font usually joins the bars. A real segmented
            // display leaves a slit between the ends of adjacent bars.
            if strict {
                let joints = self
                    .grid
                    .x
                    .into_iter()
                    .flat_map(|x| self.grid.y.map(|y| [x, y]));
                if joints.filter(|&p| tone.amount(sample(i, p)) < 0.65).count() < 3 {
                    return None;
                }
            }
            // A rolling shutter can dim just one side of a letter.
            // Keep its actual pixels and request review. A different
            // pattern (above) instead suspends the replacement.
            if !strict {
                weak |= on.chunks_exact(3).any(|part| {
                    part.iter()
                        .filter(|&&p| self.color.amount(p) - self.color.amount(paper) < 0.55)
                        .count()
                        >= 2
                });
            }
            tones.push(tone);
        }
        Some((tones, weak))
    }

    fn uv(&self, i: usize, [x, y]: V2) -> V2 {
        [
            (i as f32 + x / self.grid.pitch) / self.cells.len() as f32,
            y / self.grid.height,
        ]
    }

    pub fn project<'a>(&'a self, frame: &RgbaImage, warp: H) -> Projected<'a> {
        let sample = |i, pt| {
            let [u, v] = self.uv(i, pt);
            let [x, y] = warp.at(u * 2. - 1., v * 2. - 1.);
            rgb4(read(frame, x - 0.5, y - 0.5))
        };
        let (tones, weak) = match self.exposure(sample, false) {
            Some((tones, weak)) => (Some(tones), weak),
            None => (None, false),
        };
        // Snapshot before drawing. A second changed bar must never read
        // pixels that were just written by the first one.
        let (w, h) = (
            (self.grid.pitch * self.cells.len() as f32).round() as u32,
            self.grid.height as u32,
        );
        let current = RgbaImage::from_fn(w, h, |i, j| {
            let [x, y] = warp.at(
                (2 * i + 1) as f32 / w as f32 - 1.,
                (2 * j + 1) as f32 / h as f32 - 1.,
            );
            pixel(rgb4(read(frame, x - 0.5, y - 0.5)), 255)
        });
        Projected {
            display: self,
            current,
            tones,
            weak,
        }
    }
    fn locate(&self, u: f32, v: f32) -> (usize, V2, usize, f32) {
        let col = u * self.cells.len() as f32;
        let i = (col as usize).min(self.cells.len() - 1);
        let p = [col.fract() * self.grid.pitch, v * self.grid.height];
        let (bar, dist) = self.grid.region(p);
        (i, p, bar, dist)
    }
    fn donor(&self, i: usize, p: V2, bar: usize) -> (usize, V2) {
        // Opposite bars share a taper. Reflect the measured exposure
        // about the slot before trying a neighbouring donor.
        let (j, source) = self.donors[i][bar].unwrap_or((i, bar));
        let [x, y] = self.grid.at(source, 0.5);
        let [x0, y0] = self.grid.at(bar, 0.5);
        let (dx, dy) = (p[0] - x0, p[1] - y0);
        (
            j,
            self.uv(
                j,
                [
                    x + if x0 == x { dx } else { -dx },
                    y + if y0 == y { dy } else { -dy },
                ],
            ),
        )
    }
    pub fn draw(&self, target: &mut RgbaImage, original: &RgbaImage) {
        let [w, h] = [target.width() as f32, target.height() as f32];
        for (x, y, dst) in target.enumerate_pixels_mut() {
            let (i, p, bar, dist) = self.locate((x as f32 + 0.5) / w, (y as f32 + 0.5) / h);
            let cell = self.cells[i];
            if cell.new == cell.old || cell.new & (1 << bar) == 0 || dist > self.radius {
                continue;
            }
            let (_, uv) = self.donor(i, p, bar);
            let a = self.color.amount(sample(original, uv)).clamp(0., 1.);
            // The layers canvas is premultiplied until the final
            // opacity pass in art::view.
            *dst = pixel(mul(self.color.ink, a), (255. * a).round() as u8);
        }
    }
}

fn sample(raster: &RgbaImage, [u, v]: V2) -> Color {
    rgb4(read(
        raster,
        u * raster.width() as f32 - 0.5,
        v * raster.height() as f32 - 0.5,
    ))
}

pub(super) struct Projected<'a> {
    display: &'a Display,
    current: RgbaImage,
    tones: Option<Vec<Tone>>,
    pub weak: bool,
}

impl Projected<'_> {
    pub fn visible(&self) -> bool {
        self.tones.is_some()
    }

    pub fn change(&self, u: f32, v: f32, bg: Color) -> (Color, f32) {
        let Some(tones) = &self.tones else {
            return (bg, 0.);
        };
        let display = self.display;
        let (i, p, bar, dist) = display.locate(u, v);
        let cell = display.cells[i];
        let bit = 1 << bar;
        if (cell.old ^ cell.new) & bit == 0 || dist >= display.radius * 1.1 {
            return (bg, 0.);
        }
        let tone = tones[i];
        let edge = 1. - smooth((dist / display.radius - 0.65) / 0.45);
        if cell.new & bit != 0 {
            let (j, uv) = display.donor(i, p, bar);
            let donor = sample(&self.current, uv);
            let coverage = tones[j].amount(donor);
            let free = 1. - smooth((tone.amount(bg) - 0.14) / 0.38);
            (
                add(tone.paper, d(donor, tones[j].paper)),
                edge * smooth(coverage / 0.25) * free,
            )
        } else {
            // The chroma halo of a switched-off segment can extend
            // beyond its luminance. Maintain the gaps at the joints.
            (
                tone.paper,
                edge * smooth((length(d(bg, tone.paper)) - 0.5) / 4.),
            )
        }
    }
}
