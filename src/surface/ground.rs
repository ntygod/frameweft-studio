//! A low-texture painted surface can still have a strong brightness
//! gradient. Fit its bare perimeter first, then admit consistent samples
//! between the letters. Never learn the dark strokes as illumination.
use super::{Color, d, length, lum, median, quantile};

// Weighted normal equations for a bilinear RGB surface.
#[derive(Default)]
struct Fit([[f32; 7]; 4]);

impl Fit {
    fn add(&mut self, v: [f32; 4], p: Color, weight: f32) {
        for i in 0..4 {
            let a = v[i] * weight;
            for j in i..4 {
                self.0[i][j] += a * v[j];
            }
            for j in 0..3 {
                self.0[i][4 + j] += a * p[j];
            }
        }
    }
    fn solve(self) -> Option<[[f32; 4]; 3]> {
        let mut plane = [[0.; 4]; 3];
        for (k, out) in plane.iter_mut().enumerate() {
            *out = crate::homography::solve(self.0.map(|v| [v[0], v[1], v[2], v[3], v[4 + k]]))?;
        }
        Some(plane)
    }
}

pub(crate) struct Ground {
    plane: [[f32; 4]; 3],
    pub ink: Color,
    contrast: f32,
    pub(super) solid: bool,
    strip: Option<[usize; 2]>,
}

impl Ground {
    fn color(plane: &[[f32; 4]; 3], x: f32, y: f32) -> Color {
        plane.map(|[a, b, c, d]| a + b * x + (c + d * x) * y)
    }
    pub(crate) fn at(&self, u: f32, v: f32) -> Color {
        Self::color(&self.plane, 2. * u - 1., 2. * v - 1.)
    }
    pub(crate) fn faint(&self) -> bool {
        self.contrast.abs() < crate::reading::ink::faded::FAINT_RANGE
    }
    pub(crate) fn coverage(&self, p: Color, u: f32, v: f32) -> f32 {
        let relative = lum(d(p, self.at(u, v))) / self.contrast;
        ((relative - 0.075) / 0.89).clamp(0., 1.)
    }
    // A sharpened stroke has a short overshoot on the opposite side of
    // the stock level. Its chroma can survive even when the ink is gone.
    pub(super) fn overshoot(&self, p: Color, x: f32, y: f32) -> bool {
        if self.solid || self.strip.is_some() || self.contrast.abs() < 70. {
            return false;
        }
        let delta = d(p, Self::color(&self.plane, x, y));
        (-0.18..-0.025).contains(&(lum(delta) / self.contrast))
            && length(delta) < self.contrast.abs() * 0.32
    }
    // A rule along the edge of a nameplate can be the same colour as
    // the letters. Find the first row of exposed stock from either edge,
    // using the same side samples as the solid-ink fit. Keep both the
    // replacement's cap height and its erase mask inside those rows.
    pub(crate) fn letter_rows(
        &self,
        pixels: &[Color],
        w: usize,
        h: usize,
        pad: usize,
    ) -> std::ops::Range<usize> {
        if let Some([top, end]) = self.strip {
            return top + pad..end + pad;
        }
        let rows = pad..h - pad;
        if !self.solid {
            return rows;
        }
        let paper = self.at(0.5, 0.5);
        let exposed = |&y: &usize| {
            let line = &pixels[y * w + pad..(y + 1) * w - pad];
            let bare = line
                .iter()
                .filter(|&&p| lum(d(p, paper)) / self.contrast < 0.24);
            bare.count() * 8 >= line.len()
        };
        let n = rows.len() / 4;
        let top = rows.clone().take(n).find(exposed).unwrap_or(rows.start);
        let last = rows
            .clone()
            .rev()
            .take(n)
            .find(exposed)
            .unwrap_or(rows.end - 1);
        top..last + 1
    }
    pub(crate) fn estimate(pixels: &[Color], w: usize, h: usize, pad: usize) -> Option<Self> {
        let (rw, rh) = (w - 2 * pad, h - 2 * pad);
        if rw < 10 || rh < 14 {
            return None;
        }
        if rw < 28 {
            return Self::solid(pixels, w, h, pad);
        }
        let mut samples = Vec::new();
        for y in (0..rh).step_by((rh / 30).max(1)) {
            for x in (0..rw).step_by((rw / 52).max(1)) {
                let p = pixels[(y + pad) * w + x + pad];
                let x = (2 * x + 1) as f32 / rw as f32 - 1.;
                let y = (2 * y + 1) as f32 / rh as f32 - 1.;
                samples.push(([1., x, y, x * y], p));
            }
        }
        let mut plane = [[0.; 4]; 3];
        // Use a constant physical rim. Eight percent of the width can
        // otherwise include the entire first or last letter.
        let side = 1. - 0.14 * (rh as f32 / rw as f32).min(1.);
        let rim = |x: f32, y: f32| x.abs() > side || y.abs() > 0.86;
        for step in 0..3 {
            let mut fit = Fit::default();
            for &(v, p) in &samples {
                let [_, x, y, _] = v;
                let weight = if step == 0 {
                    if !rim(x, y) {
                        continue;
                    }
                    1.
                } else {
                    let delta = length(d(Self::color(&plane, x, y), p));
                    let cutoff = if step == 1 { 14. } else { 8. };
                    1. / (1. + (delta / cutoff).powi(4))
                };
                fit.add(v, p, weight);
            }
            plane = fit.solve()?;
        }
        let mut clean = 0;
        let mut border = 0;
        let mut known = 0;
        let mut support = 0;
        let mut edge_support = 0;
        let mut residual = Vec::with_capacity(samples.len());
        for &([_, x, y, _], p) in &samples {
            let delta = d(p, Self::color(&plane, x, y));
            residual.push(lum(delta));
            let error = length(delta);
            let bare = error < 8.;
            support += usize::from(error < 14.);
            clean += bare as usize;
            if rim(x, y) {
                border += 1;
                known += bare as usize;
                edge_support += usize::from(error < 14.);
            }
        }
        let lo = quantile(residual.clone(), 0.03);
        let hi = quantile(residual.clone(), 0.97);
        let peak = if -lo > hi { lo } else { hi };
        // A heavy face may cover more than half the tile. Require an
        // almost entirely bare rim before accepting such a dense line.
        let dense = clean * 2 < samples.len();
        // High-contrast edges can have a narrow ringing halo on the
        // paint side. Accept a larger residual only if most of the rim
        // still agrees with the fitted gradient and the ink is one-sided.
        let high_contrast = peak.abs() >= 70.
            && (-lo).min(hi) < 0.25 * peak.abs()
            && support * 3 >= samples.len()
            && edge_support * 20 >= border * 17;
        if !high_contrast
            && (known * 5 < border * 4
                || dense && (known * 20 < border * 19 || clean * 3 < samples.len()))
        {
            if rw > 4 * rh {
                return Self::placard(pixels, w, h, pad);
            }
            return Self::solid(pixels, w, h, pad);
        }
        if peak.abs() < 17. || (-lo).min(hi) > peak.abs() * 0.36 {
            return None;
        }
        let mut core = vec![];
        for (&(_, p), v) in samples.iter().zip(residual) {
            if v / peak > 0.87 {
                core.push(p)
            }
        }
        Some(Self {
            plane,
            ink: median(&core),
            contrast: peak,
            solid: false,
            strip: None,
        })
    }

    // A long sign may have a thin bare rail inside its top and bottom
    // edges, both surrounded by wall. The wall is the stronger perimeter,
    // yet the colour visible between the letters belongs to those rails.
    fn placard(pixels: &[Color], w: usize, h: usize, pad: usize) -> Option<Self> {
        let (rw, rh) = (w - 2 * pad, h - 2 * pad);
        let row = |y: usize| &pixels[(y + pad) * w + pad..(y + pad + 1) * w - pad];
        let central: Vec<_> = (rh / 4..rh - rh / 4)
            .step_by((rh / 36).max(1))
            .flat_map(|y| row(y).iter().step_by((rw / 180).max(1)).copied())
            .collect();
        let values: Vec<_> = central.iter().copied().map(lum).collect();
        let low = quantile(values.clone(), 0.09);
        let high = quantile(values, 0.91);
        if high - low < 52. {
            return None;
        }
        for (base, text) in [(high, low), (low, high)] {
            let paper = median(
                &central
                    .iter()
                    .copied()
                    .filter(|&p| (lum(p) - base).abs() < 13.)
                    .collect::<Vec<_>>(),
            );
            let plain = |&y: &usize| {
                row(y)
                    .iter()
                    .filter(|&&p| length(d(p, paper)) < 31.)
                    .count()
                    * 4
                    >= 3 * rw
            };
            let Some(t) = (0..rh / 4).find(plain) else {
                continue;
            };
            let Some(b) = (rh - rh / 4..rh).rev().find(plain) else {
                continue;
            };
            let mut core = Vec::new();
            let mut clean = 0;
            let mut sections = 0u16;
            let mut fit = Fit::default();
            for y in t..=b {
                let v = (2 * y + 1) as f32 / rh as f32 - 1.;
                for (x, &p) in row(y).iter().enumerate() {
                    if (lum(p) - base) / (text - base) > 0.87 {
                        core.push(p);
                        sections |= 1 << (x * 12 / rw);
                    }
                    if length(d(p, paper)) >= 28. {
                        continue;
                    }
                    clean += 1;
                    let u = (2 * x + 1) as f32 / rw as f32 - 1.;
                    fit.add([1., u, v, u * v], p, 1.);
                }
            }
            let area = rw * (b + 1 - t);
            if sections.count_ones() < 8 || clean * 3 < area || core.len() * 20 < area {
                continue;
            }
            let ink = median(&core);
            let plane = fit.solve()?;
            return Some(Self {
                plane,
                ink,
                contrast: lum(d(ink, paper)),
                solid: false,
                strip: Some([t, b + 1]),
            });
        }
        None
    }

    // On a foreshortened number the blurred stems can occupy almost every
    // interior pixel and a different paint stripe can touch the cap line.
    // Use the two ends only if they agree, then require the word to be a
    // mixture of that surface colour and a single ink.
    fn solid(pixels: &[Color], w: usize, h: usize, pad: usize) -> Option<Self> {
        let (rw, rh) = (w - 2 * pad, h - 2 * pad);
        if rw > 4 * rh || rh > 120 || (rw < rh && (rw >= 28 || rh > 3 * rw)) {
            return None;
        }
        let mut sides = Vec::new();
        let mut paint = Vec::new();
        for y in rh / 8..rh - rh / 8 {
            let i = (y + pad) * w + pad;
            let row = &pixels[i..i + rw];
            sides.extend([row[0], row[rw - 1]]);
            paint.extend(row.iter().step_by((rw / 80).max(1)).copied());
        }
        let base = if rw < 28 {
            // One tight letter may touch both sides. Require the perimeter
            // to favour one end of the same two-colour mixture as the body.
            for y in [pad, h - pad - 1] {
                sides.extend_from_slice(&pixels[y * w + pad..(y + 1) * w - pad]);
            }
            let side = lum(median(&sides)) - lum(median(&paint));
            if side.abs() < 8. {
                return None;
            }
            sides.sort_unstable_by(|&a, &b| lum(a).total_cmp(&lum(b)));
            let n = sides.len() / 4;
            median(if side > 0. {
                &sides[sides.len() - n..]
            } else {
                &sides[..n]
            })
        } else {
            let base = median(&sides);
            if sides.iter().filter(|&&p| length(d(p, base)) < 8.).count() * 10 < sides.len() * 9 {
                return None;
            }
            base
        };
        let delta = |p| lum(d(p, base));
        let signed = paint.iter().copied().map(delta).collect::<Vec<_>>();
        let lo = quantile(signed.clone(), 0.03);
        let hi = quantile(signed, 0.97);
        let peak = if -lo > hi { lo } else { hi };
        if peak.abs() < 35. || (-lo).min(hi) > 9. {
            return None;
        }
        let core = paint
            .iter()
            .copied()
            .filter(|&p| delta(p) / peak > 0.87)
            .collect::<Vec<_>>();
        let ink = median(&core);
        let mut strong = 0;
        let mut mixed = 0;
        for &p in &paint {
            let alpha = delta(p) / peak;
            strong += usize::from(alpha > 0.4);
            mixed += usize::from(length(d(p, super::lerp(base, ink, alpha.clamp(0., 1.)))) < 10.);
        }
        if !(0.32..0.83).contains(&(strong as f32 / paint.len() as f32))
            || mixed * 10 < paint.len() * 9
        {
            return None;
        }
        Some(Self {
            plane: base.map(|x| [x, 0., 0., 0.]),
            ink,
            contrast: peak,
            solid: true,
            strip: None,
        })
    }
}

// At a foreground crossing the lighting grid may contain both surfaces.
// A calibrated two-colour print has a much stronger per-pixel constraint:
// defocus can mix the ink with its support, but cannot invent a third tint.
pub(super) fn coating(
    frame: &image::RgbaImage,
    [left, top, right, bottom]: [u32; 4],
    base: Color,
    ink: Color,
    protect: f32,
) -> Vec<f32> {
    use super::{dot, lerp, smooth};
    let width = (right - left) as usize;
    let ray = d(ink, base);
    let inv = 1. / dot(ray, ray).max(1.);
    let threshold = 16. - 11. * protect;
    let mut mask = Vec::with_capacity(width * (bottom - top) as usize);
    for y in top..bottom {
        let i = (y * frame.width() + left) as usize * 4;
        for pixel in frame.as_raw()[i..i + width * 4].chunks_exact(4) {
            let p = [pixel[0] as f32, pixel[1] as f32, pixel[2] as f32];
            let fraction = dot(d(p, base), ray) * inv;
            let expected = lerp(base, ink, fraction.clamp(-0.04, 1.12));
            mask.push(1. - smooth((length(d(p, expected)) - threshold) / 9.));
        }
    }
    // A highlight on an occluder may briefly match a letter. Do not
    // punch isolated holes in the matte. Keep high-contrast stroke edges
    // when the surrounding pixels also belong to the printed surface.
    let support = super::average(&mask, width, 2);
    for (p, n) in mask.iter_mut().zip(support) {
        *p *= smooth((n - 0.34) / 0.31) * (1. + (1. - *p) * smooth((n - 0.64) / 0.24));
    }
    mask
}
// Estimate missing paint from the bare samples in this exposure. Start
// with a broad neighbourhood, then follow local colour where supported.
// The caller supplies a measured fallback for a fully covered region.
pub(super) fn fill(paper: &mut [Color], obs: &[Color], w: usize, seed: &[f32]) {
    let h = paper.len() / w;
    use super::average;
    for radius in [(h / 3).max(5), (h / 8).max(2)] {
        let blur = |v: &[f32]| average(&average(v, w, radius), w, radius);
        let support = blur(seed);
        for j in 0..3 {
            let values: Vec<_> = obs.iter().zip(seed).map(|(p, s)| s * p[j]).collect();
            let mean = blur(&values);
            for i in 0..paper.len() {
                let weight = super::smooth(support[i] / 0.09);
                paper[i][j] += weight * (mean[i] / support[i].max(0.002) - paper[i][j]);
            }
        }
    }
}

// Texture is meaningful even on a nominally uniform sign. A large
// halo can cover every gap between letters. Measure the actual strokes
// here, including the shaded side of raised characters.
pub(super) struct Lettering {
    w: usize,
    paper: Vec<Color>,
    mask: Vec<f32>,
}

// On neutral stock a brightness offset can be applied across the
// channels. A coloured wall or metal face needs its own chroma model.
pub(super) fn neutral_stock(paper: Color, ink: Color) -> bool {
    let strength = lum(d(paper, ink));
    let chroma = |p| length(d(p, [lum(p); 3]));
    chroma(paper) < 0.4 * strength && chroma(d(paper, ink)) < 0.3 * strength
}

impl Lettering {
    // Raised metal and its shadow can interrupt the rim used to
    // estimate the plane. Transfer only its gradient from the reference
    // if this view agrees after a global change of illumination.
    pub(super) fn follow(g: &super::Guide, obs: &[Color], inside: &[bool]) -> Option<Self> {
        let mut p = Ground::estimate(&g.points, g.w, g.h, 0)?;
        let dye = d(p.ink, p.at(0.5, 0.5));
        let cast = length(d(dye, [lum(dye); 3]));
        let metal = p.contrast > 0. && cast >= 10.;
        let plate = neutral_stock(p.at(0.5, 0.5), p.ink) && inside.iter().all(|&x| x);
        if !metal && !plate {
            return None;
        }
        // A moving inscription can be clipped before the last word
        // disappears. Only visible samples support the illumination
        // change or contribute to the current background.
        let diff: Vec<_> = obs
            .iter()
            .zip(&g.points)
            .zip(inside)
            .filter_map(|((&a, &b), &valid)| valid.then(|| d(a, b)))
            .collect();
        if diff.len() < 96 {
            return None;
        }
        let offset = median(&diff);
        if diff.iter().filter(|&&a| length(d(a, offset)) < 13.).count() * 4 < diff.len() * 3 {
            return None;
        }
        for (channel, v) in p.plane.iter_mut().zip(offset) {
            channel[0] += v;
        }
        p.ink = super::add(p.ink, offset);
        Self::measure(&p, obs, g.w, inside)
    }

    pub(super) fn measure(
        paper: &Ground,
        obs: &[Color],
        w: usize,
        inside: &[bool],
    ) -> Option<Self> {
        if paper.faint() || paper.solid || paper.strip.is_some() || paper.contrast.abs() > 96. {
            return None;
        }
        let h = obs.len() / w;
        let mut ramp = Vec::with_capacity(obs.len());
        let mut seed = Vec::with_capacity(obs.len());
        let mut core = Vec::with_capacity(obs.len());
        for (i, &p) in obs.iter().enumerate() {
            let u = ((i % w) as f32 + 0.5) / w as f32;
            let v = ((i / w) as f32 + 0.5) / h as f32;
            let base = paper.at(u, v);
            let delta = d(p, base);
            ramp.push(base);
            if !inside[i] {
                seed.push(0.);
                core.push(0.);
                continue;
            }
            seed.push(1. - super::smooth((length(delta) - 5.) / 8.));
            core.push(super::smooth((paper.coverage(p, u, v) - 0.12) / 0.36));
        }
        let light = paper.contrast > 0.;
        let mut radius = (h as f32 * if light { 0.21 } else { 0.07 })
            .round()
            .clamp(2., 10.) as usize;
        // When the digit nearly fills its cell, even the fitted rim
        // includes some dark ink. Use the exposed stock between strokes
        // to anchor the fill, including counters inside the digit.
        if neutral_stock(paper.at(0.5, 0.5), paper.ink) {
            let gaps: Vec<_> = (0..obs.len())
                .filter(|&i| inside[i] && core[i] < 0.01)
                .map(|i| lum(d(obs[i], ramp[i])))
                .collect();
            let bright = super::quantile(gaps, 0.76);
            if bright > 3. && bright < -paper.contrast * 0.32 {
                radius = radius.max((h / 7).min(10));
                for i in 0..obs.len() {
                    let offset = lum(d(obs[i], ramp[i]));
                    ramp[i] = super::add(ramp[i], [bright; 3]);
                    if inside[i] {
                        seed[i] = super::smooth((offset - bright + 5.) / 6.)
                            * super::smooth((bright + 11. - offset) / 6.);
                    }
                }
            }
        }
        let mask = super::average(&core, w, radius);
        // A fine metal letter can tint the dark pixels either side
        // without raising their luma. Use the colour of unprinted gaps
        // for a uniform plate, retaining its measured brightness ramp.
        if light {
            let chroma = |p: Color| d(p, [lum(p); 3]);
            // The underside of a raised stroke is darker than the
            // board but often still tinted like the metal. Estimate
            // neutral paint from the gaps furthest from that pigment.
            let dye = chroma(paper.ink);
            let gaps: Vec<_> = obs
                .iter()
                .enumerate()
                .filter(|&(i, _)| core[i] < 0.01 && seed[i] > 0.28)
                .map(|(_, &p)| chroma(p))
                .collect();
            if gaps.len() * 6 >= inside.iter().filter(|&&ok| ok).count().max(96) {
                let radius =
                    super::quantile(gaps.iter().map(|&p| length(d(p, dye))).collect(), 0.56);
                let clear: Vec<_> = gaps
                    .iter()
                    .copied()
                    .filter(|&p| length(d(p, dye)) >= radius)
                    .collect();
                let neutral = median(&clear);
                if radius > 10.
                    && clear
                        .iter()
                        .filter(|&&p| length(d(p, neutral)) < 3.5)
                        .count()
                        * 5
                        > clear.len() * 4
                {
                    for i in 0..obs.len() {
                        if !inside[i] {
                            continue;
                        }
                        let distance = length(d(chroma(obs[i]), neutral));
                        let shift = lum(d(obs[i], ramp[i])).abs();
                        seed[i] = (1. - super::smooth((distance - 1.8) / 2.6))
                            * (1. - super::smooth((shift - 6.) / 6.));
                        ramp[i] = neutral.map(|c| (c + lum(ramp[i])).max(0.));
                    }
                }
            }
        }
        fill(&mut ramp, obs, w, &seed);
        Some(Self {
            w,
            paper: ramp,
            mask,
        })
    }
    pub(super) fn repair(&self, u: f32, v: f32, bg: Color, ink: &mut f32) -> Color {
        let w = self.w;
        let x = (u * w as f32 - 0.5).clamp(0., w as f32 - 1.001);
        let y = (v * (self.mask.len() / w) as f32 - 0.5)
            .clamp(0., (self.mask.len() / w) as f32 - 1.001);
        let i = x as usize + y as usize * w;
        let row = |i: usize| self.mask[i] + x.fract() * (self.mask[i + 1] - self.mask[i]);
        let support = row(i) + y.fract() * (row(i + w) - row(i));
        let tone = |i: usize| super::lerp(self.paper[i], self.paper[i + 1], x.fract());
        let paint = super::lerp(tone(i), tone(i + w), y.fract());
        let diff = d(bg, paint);
        let visible = super::smooth((lum(diff).abs() - 2.) / 7.)
            .max(super::smooth((length(diff) - 5.) / 10.));
        // Do not grow the mask into a partial foreground at the
        // margin. The original atlas is authoritative there.
        let interior = super::smooth((x.min(w as f32 - 1. - x) - 1.) / 3.);
        *ink = (*ink).max(visible * interior) * super::smooth((support - 0.008) / 0.075);
        paint
    }
}

/// How much of the reference pigment is visible at each point of the
/// rectified surface. Keep the samples in the same grid as the light field.
#[derive(Debug)]
pub(super) struct Pigment {
    strength: Vec<f32>,
    base: Color,
    contrast: f32,
}
impl Pigment {
    pub(super) fn read(old: &[Color], w: usize, h: usize) -> Option<Self> {
        let ground = Ground::estimate(old, w, h, 0).filter(Ground::faint)?;
        let strength = old
            .iter()
            .enumerate()
            .map(|(i, &p)| ground.coverage(p, (i % w) as f32 / w as f32, (i / w) as f32 / h as f32))
            .collect();
        Some(Self {
            strength,
            base: ground.at(0.5, 0.5),
            contrast: ground.contrast,
        })
    }

    // Dark paint carries a moving reflection. Interpolate that reflection
    // from the *current* gaps between strokes, excluding foreground pixels.
    // Then measure the surviving contrast of the old lettering against it.
    pub(super) fn illuminate(
        &self,
        obs: &[Color],
        w: usize,
        grid: &mut [super::Field],
        sweep: Option<super::optics::Sweep>,
    ) {
        use super::{add, average, mul, smooth};
        let h = obs.len() / w;
        let radius = (h / 10).clamp(3, 18);
        let blur = |v: &[f32]| average(&average(v, w, radius), w, radius);
        // Match the reference to the same shutter as the new lettering.
        // Otherwise motion reduces both the estimated pigment density and
        // the coverage of the replacement, and faint prices disappear.
        let exposed = sweep.map(|s| {
            let [dx, dy] = s.step;
            let offsets = (-s.radius..=s.radius)
                .map(|i| {
                    (
                        (dx * i as f32 * w as f32).round() as isize,
                        (dy * i as f32 * h as f32).round() as isize,
                    )
                })
                .collect::<Vec<_>>();
            (0..obs.len())
                .map(|i| {
                    let (x, y) = (i % w, i / w);
                    offsets
                        .iter()
                        .map(|&(u, v)| {
                            let l = x.saturating_add_signed(u).min(w - 1);
                            let t = y.saturating_add_signed(v).min(h - 1);
                            self.strength[t * w + l]
                        })
                        .sum::<f32>()
                        / offsets.len() as f32
                })
                .collect::<Vec<_>>()
        });
        let strength = exposed.as_deref().unwrap_or(&self.strength);
        let support: Vec<_> = strength
            .iter()
            .zip(grid.iter())
            .zip(obs)
            .map(|((&a, g), &p)| {
                let predicted = add(mul(self.base, g.gain), g.bias);
                let distance = length(d(p, predicted));
                g.visible * (1. - smooth((a - 0.02) / 0.21)) / (1. + (distance / 14.).powi(4))
            })
            .collect();
        let mass = blur(&support);
        let mut paint = vec![[0.; 3]; obs.len()];
        for k in 0..3 {
            let values = obs
                .iter()
                .zip(&support)
                .map(|(p, v)| p[k] * v)
                .collect::<Vec<_>>();
            let colors = blur(&values);
            for (i, g) in grid.iter().enumerate() {
                let prior = self.base[k] * g.gain + g.bias[k];
                paint[i][k] = (colors[i] + 0.003 * prior) / (mass[i] + 0.003);
            }
        }
        let (mut sum, mut power) = (0., 0.);
        for (i, g) in grid.iter().enumerate() {
            let z = strength[i];
            let signal = lum(d(obs[i], paint[i])) / self.contrast;
            let weight = g.visible * smooth(mass[i] / 0.08);
            sum += weight * z * signal.clamp(-0.2, 1.4);
            power += weight * z * z;
        }
        let gain = ((sum + 1.) / (power + 1.)).clamp(0.42, 1.12);
        for (g, p) in grid.iter_mut().zip(paint) {
            g.gain = gain;
            g.bias = d(p, mul(self.base, gain));
        }
    }

    #[inline]
    pub(super) fn paper(&self, tone: &super::Field, p: Color, amount: &mut f32) -> Color {
        let paper = super::add(super::mul(self.base, tone.gain), tone.bias);
        // A narrow trim can cross the soft boundary of the tracked word.
        // Reject it by contrast, never threshold on glyph edges again.
        let signal = (lum(d(p, paper)) / self.contrast).abs();
        *amount *= super::smooth((2.3 - signal) / 0.75);
        paper
    }
}
