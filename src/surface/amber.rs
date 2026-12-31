//! Amber dot-matrix displays saturate the red channel before the green.
//! Estimate the dark housing and lit cells separately on the live shot.
//! The white reflection above a route sign is neither a lamp nor a donor.
use super::*;

pub(super) struct Amber {
    pub base: Color,
    face: Color,
    rows: Vec<f32>,
    columns: Vec<f32>,
    drift: Vec<f32>,
    pub touches: bool,
    pub spread: [f32; 2],
    trail: f32,
    digit: bool,
}

impl Amber {
    pub fn read(c: &Clip, a: &Plane, frame: &RgbaImage, warp: H) -> Option<Self> {
        if a.optics != Optics::Lens
            || a.method != "auto"
            || a.mesh.is_some()
            || a.clean.is_some()
            || a.atlas.solid_paper
            || a.atlas.paint_area.is_some()
            || c.original.is_empty()
            || a.digits.is_some()
            || !crate::template::observed_ink(c)
            || c.keys.keys().any(|k| k != "opacity")
            || c.shadow
            || c.backdrop
            || c.outline != 0
        {
            return None;
        }
        let [r, g, b] = rgb(&c.ink_color);
        if r < 235 || !(118..=242).contains(&g) || b > 95 {
            return None;
        }
        let [w, h] = size(warp.quad());
        if !(15.0..=100.).contains(&h) || w < h || w > 630. {
            return None;
        }
        let mut shadows = vec![];
        let mut lamps = vec![];
        let mut rows = vec![];
        let columns = w.round().min(198.) as i32;
        let height = h.round() as i32;
        let mut vertical = vec![Vec::new(); columns as usize];
        let mut spans = vec![];
        let mut touches = 0;
        for y in 0..height {
            let mut line = vec![];
            let mut ends = [columns, 0];
            for x in 0..columns {
                let u = (x as f32 + 0.5) / columns as f32;
                let v = (y as f32 + 0.5) / height as f32;
                let [l, t] = warp.at(2. * u - 1., 2. * v - 1.);
                let p = rgb4(read(frame, l - 0.5, t - 0.5));
                let [r, g, b] = p;
                if r > 240. && g > 118. && r - b > 130. && g - b > 75. {
                    lamps.push(p);
                    line.push(g);
                    vertical[x as usize].push(g);
                    ends = [ends[0].min(x), ends[1].max(x)];
                    if x == 0 || x == columns - 1 || y == 0 || y == height - 1 {
                        touches += 1;
                    }
                } else if r < 85. && g < 75. && b < 75. && r - b < 34. {
                    shadows.push(p);
                }
            }
            spans.push(ends);
            rows.push((line.len() >= 4).then(|| quantile(line, 0.66)));
        }
        let area = (columns * height) as usize;
        if lamps.len() * 9 < area || shadows.len() * 9 < area {
            return None;
        }
        let base = median(&shadows);
        if lum(base) > 62. {
            return None;
        }
        let green = quantile(lamps.iter().map(|p| p[1]).collect(), 0.86);
        let blue = quantile(lamps.iter().map(|p| p[2]).collect(), 0.38);
        let face = [255., green, blue];
        let texture = |lines: Vec<Option<f32>>| {
            lines
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    let span = lines[i.saturating_sub(2)..(i + 3).min(lines.len())]
                        .iter()
                        .flatten();
                    let count = span.clone().count();
                    if count < 3 {
                        return 0.;
                    }
                    p.map_or(0., |v| {
                        (v - span.sum::<f32>() / count as f32).clamp(-38., 38.)
                    })
                })
                .collect()
        };
        let rows = texture(rows);
        let vertical = vertical
            .into_iter()
            .map(|line| (line.len() >= 4).then(|| quantile(line, 0.66)))
            .collect();
        let columns = texture(vertical);
        // Rolling readout: transfer the displacement shared by the two
        // illuminated ends of a row, not the shape of either letter.
        let drift = spans
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let ends = &spans[i.saturating_sub(3)..(i + 4).min(spans.len())];
                let mut d = [0.; 2];
                let mut count = 0;
                for p in ends {
                    if p[1] - p[0] < w as i32 / 3 {
                        continue;
                    }
                    for k in 0..2 {
                        d[k] += (p[k] - s[k]) as f32;
                    }
                    count += 1;
                }
                if count < 4 || d[0] * d[1] <= 0. || s[1] - s[0] < w as i32 / 3 {
                    return 0.;
                }
                let shift = d[0].signum() * d[0].abs().min(d[1].abs()) / count as f32;
                (shift / w).clamp(-0.04, 0.04)
            })
            .collect();
        let digit = c
            .typeset
            .as_ref()
            .is_some_and(|s| s.restore == crate::compose::Restoration::Glyph);
        let sigma = if digit {
            1.10 + 0.018 * h
        } else {
            0.86 + 0.012 * h
        };
        let [x, y] = optics::measure(frame, warp, [w, h]);
        let trail = ((x - 0.4) * 1.5).clamp(0.039 * h, 0.078 * h) / w;
        Some(Self {
            base,
            face,
            rows,
            columns,
            drift,
            trail,
            digit,
            touches: touches >= 2,
            spread: [
                x.clamp(sigma * 1.20, sigma * 1.55),
                y.clamp(sigma, sigma * 1.17),
            ],
        })
    }
    pub fn layout(
        c: &Clip,
        a: &Plane,
        print: &Print,
        dims: [f32; 2],
        scale: f32,
    ) -> Option<([f32; 2], [f32; 2])> {
        if !a.artwork.is_empty() || !print.cells.is_empty() {
            return None;
        }
        let old = &a.atlas.layers().ok()?.old;
        let [w, h] = [old.width() as f32, old.height() as f32];
        let anchor = H::new([[0., 0.], [w, 0.], [w, h], [0., h]]);
        Self::read(c, a, old, anchor)?.register(old, print, dims, scale)
    }
    // A lit neighbour contributes to both sides of a cell boundary.
    // Keep that part of the glow inside the edit. The adjacent cell
    // itself stays untouched, even if the two digits touch.
    pub fn neighbour(
        &self,
        old: &RgbaImage,
        [u, v]: [f32; 2],
        edge: f32,
        side: f32,
        width: f32,
    ) -> f32 {
        let sigma = self.spread[0] / width;
        let distance = (u - edge).abs() / sigma;
        if distance >= 1.65 {
            return 0.;
        }
        let x = edge + side * sigma * 1.35;
        if !(0.0..1.).contains(&x) {
            return 0.;
        }
        let [r, g, b, _] = read(
            old,
            x * old.width() as f32 - 0.5,
            v * old.height() as f32 - 0.5,
        );
        let glow = (r - b).min(1.65 * (g - b));
        smooth((glow - 55.) / 100.) * (1. - smooth((distance + 0.12) / 1.77))
    }

    pub fn erase(&self, [r, g, b]: Color) -> f32 {
        let [red, green, blue] = self.base;
        let tint = ((r - b) - (red - blue)).min(1.7 * ((g - b) - (green - blue)));
        smooth((tint - 5.) / 24.)
    }
    fn sample(values: &[f32], v: f32) -> f32 {
        let p = (v * values.len() as f32 - 0.5).clamp(0., values.len() as f32 - 1.001);
        values[p as usize] * (1. - p.fract()) + values[p as usize + 1] * p.fract()
    }
    pub fn shift(&self, v: f32) -> f32 {
        Self::sample(&self.drift, v) * 0.62
    }

    // Fit the illuminated extent of a whole replacement once in reference
    // space. Glare above the sign and dark padding do not count as cap height.
    // An individual digit must keep the original cell boundaries.
    pub fn register(
        &self,
        old: &RgbaImage,
        print: &Print,
        dims: [f32; 2],
        scale: f32,
    ) -> Option<([f32; 2], [f32; 2])> {
        if self.digit || !print.cells.is_empty() {
            return None;
        }
        let mut original = [1., 1., 0., 0.];
        let mut ink = original;
        for r in 0..48 {
            for c in 0..96 {
                let x = (c as f32 + 0.5) / 96.;
                let y = (r as f32 + 0.5) / 48.;
                let extend = |b: &mut [f32; 4]| {
                    *b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
                };
                let [red, green, blue, _] = read(
                    old,
                    x * old.width() as f32 - 0.5,
                    y * old.height() as f32 - 0.5,
                );
                if red > 238. && green > 116. && red - blue > 130. && green - blue > 72. {
                    extend(&mut original);
                }
                if print.sharp.sample(
                    x * print.sharp.width() as f32 - 0.5,
                    y * print.sharp.height() as f32 - 0.5,
                )[3] > 115.
                {
                    extend(&mut ink);
                }
            }
        }
        let mut grow = [1.; 2];
        let mut center = [0.; 2];
        for i in 0..2 {
            let dst = original[i + 2] - original[i];
            let src = ink[i + 2] - ink[i];
            if dst < 0.28 || src < 0.16 {
                return None;
            }
            let ratio = dst * dims[i] / (src * print.display[i] * scale);
            grow[i] = ratio.clamp(
                if i == 1 { 0.81 } else { 0.94 },
                if i == 1 { 1.08 } else { 1.17 },
            );
            center[i] = (original[i] + original[i + 2] - 1.) * 0.5 * dims[i]
                - (ink[i] + ink[i + 2] - 1.) * 0.5 * print.display[i] * scale * grow[i];
        }
        Some((center, grow))
    }
    pub fn illuminate(
        &self,
        print: &Print,
        [x, y]: [f32; 2],
        alpha: f32,
        [u, v]: [f32; 2],
        bg: Color,
        step: f32,
    ) -> (Color, f32) {
        // Limit horizontal bloom before it closes the counters of small
        // characters. Preserve the actual lamp texture where the original
        // and replacement both have a fully lit stroke.
        let t = self.trail * step;
        let sides = print.sharp.sample(x - t, y)[3] + print.sharp.sample(x + t, y)[3];
        let lamp = (0.65 * alpha + 0.175 * sides) / 255.;
        let coverage =
            lamp + (smooth((lamp - 0.11) / 0.81) - lamp) * if self.digit { 0.20 } else { 0.52 };
        let [r, g, b] = bg;
        let glint = smooth((r.min(g).min(b) - 120.) / 76.);
        let common = smooth((r - 237.) / 17.)
            * smooth((g - b - 95.) / 51.)
            * smooth((coverage - 0.43) / 0.35);
        let pivot = if self.digit { 0.80 } else { 0.57 };

        let pulse = (1.76 * Self::sample(&self.rows, v) + 1.04 * Self::sample(&self.columns, u))
            .clamp(-46., 38.);
        let k = coverage.min(1.);
        let red = k * (2.12 - 1.12 * k);
        let green = k * (1.54 - 0.54 * k);
        let tone = [
            255.,
            (self.face[1] - 4. + pulse).clamp(105., 255.) * green / red.max(0.001),
            (self.face[2] * 0.83 + 0.83 * pulse).max(0.),
        ];
        (lerp(tone, bg, pivot * common), red * (1. - glint))
    }
}
