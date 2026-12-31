//! Match a small photographed inscription to its own unedited print.
//! All measurements use the original plate. Later edits never learn from
//! a previously substituted digit, or change the boundaries of its cell.
use super::*;

#[derive(Default)]
pub(super) struct Response {
    pub slope: f32,
    pub captured: bool,
    pub sampled: bool,
    pub measured: bool,
    knots: Option<[[f32; 2]; 2]>,
}

impl Response {
    // A change in coverage must also scale premultiplied colour.
    #[inline]
    pub fn factor(&self, a: f32) -> f32 {
        let Some([[x, y], [u, v]]) = self.knots else {
            return 1.;
        };
        if a <= x {
            return y / x;
        }
        let value = if a <= u {
            y + (v - y) * (a - x) / (u - x)
        } else {
            v + (1. - v) * (a - u) / (1. - u)
        };
        value / a
    }
}

// The rectified chart can be a few pixels across per character. Rectifying
// it twice loses the colour of the densest parts of the original stroke.
// Measure those from native camera samples. Keep a few broad bands, never
// a per-pixel copy of the old lettering.
pub(super) fn measure_ramp(
    frame: &RgbaImage,
    quad: Quad,
    layers: &Layers,
    nominal: Color,
) -> Option<Vec<[u8; 3]>> {
    let (w, h) = layers.old.dimensions();
    let paper = rgb4(layers.paint[(w / 2, h / 2)].0.map(f32::from));
    let axis = d(nominal, paper);
    if length(axis) < 80. {
        return None;
    }
    let n = (w as f32 / h as f32).round().clamp(2., 8.) as usize;
    let mut bands = vec![Vec::new(); n];
    let (width, height) = frame.dimensions();
    let q = sized(quad, width as f32, height as f32);
    let inv = H::new(q).inverse();
    let [mut l, mut t, mut r, mut b] = [width, height, 0, 0];
    for [x, y] in q {
        l = l.min(x as u32);
        t = t.min(y as u32);
        r = r.max(x.ceil() as u32).min(width);
        b = b.max(y.ceil() as u32).min(height);
    }
    let stride = ((r - l) as usize).max((b - t) as usize) / 768 + 1;
    for y in (t..b).step_by(stride) {
        for x in (l..r).step_by(stride) {
            let [u, v] = crate::bend::uv(inv, [x as f32 + 0.5, y as f32 + 0.5]);
            if !(0.0..1.).contains(&u) || !(0.05..0.95).contains(&v) {
                continue;
            }
            let p = rgb4(frame[(x, y)].0.map(f32::from));
            let density = dot(d(p, paper), axis) / dot(axis, axis);
            if density > 0.55 && length(d(p, nominal)) < 52. {
                bands[(u * n as f32) as usize].push((density, p));
            }
        }
    }
    let mut ramp = Vec::with_capacity(n);
    for mut band in bands {
        if band.len() < 12 {
            return None;
        }
        let count = (band.len() / 7).max(5);
        band.select_nth_unstable_by(count, |a, b| b.0.total_cmp(&a.0));
        let peak = median(&band[..count].iter().map(|&(_, p)| p).collect::<Vec<_>>());
        if length(d(peak, nominal)) > 36. {
            return None;
        }
        // Filtering the new outlines through the lens will reduce
        // the measured contrast slightly a second time.
        ramp.push(add(peak, mul(axis, 0.017)).map(|x| x.round() as u8));
    }
    Some(ramp)
}

pub(super) fn ramp_at(colors: &[[u8; 3]], u: f32) -> Color {
    let last = colors.len() - 1;
    let x = (u * colors.len() as f32 - 0.5).clamp(0., last as f32);
    let i = x as usize;
    lerp(
        colors[i].map(f32::from),
        colors[(i + 1).min(last)].map(f32::from),
        x - i as f32,
    )
}

// Thin strokes can lose their cores as the measured point spread changes
// between exposures. Compare visible ink at the native sampling rate with
// the *filtered* replacement. Do not borrow any texture from the old word.
pub(super) fn contrast(
    frame: &RgbaImage,
    warp: H,
    light: &Light,
    a: &Plane,
    print: &Print,
    filter: &optics::Filter<'_>,
    paper: Color,
) -> f32 {
    let [w, h] = size(warp.quad());
    let (iw, ih) = frame.dimensions();
    let mut current = vec![];
    let mut rendered = vec![];
    let pitch = (w * h / 2800.).sqrt().max(1.);
    let [nx, ny] = [w, h].map(|s| (s / pitch).round().clamp(2., 384.) as usize);
    for j in 0..ny {
        let v = (j as f32 + 0.5) / ny as f32;
        if !(0.06..0.94).contains(&v) {
            continue;
        }
        for i in 0..nx {
            let u = (i as f32 + 0.5) / nx as f32;
            let [x, y] = warp.at(2. * u - 1., 2. * v - 1.);
            if x < 0. || y < 0. || x >= iw as f32 || y >= ih as f32 {
                continue;
            }
            let field = light.at(u, v);
            if field.visible < 0.9 || field.lost > 0.1 {
                continue;
            }
            let p = rgb4(frame[(x as u32, y as u32)].0.map(f32::from));
            let base = add(mul(paper, field.gain), field.bias);
            let axis = mul(d(ramp_at(&a.atlas.ink_ramp, u), paper), field.gain);
            let t = dot(d(p, base), axis) / dot(axis, axis).max(1600.);
            if (0.15..1.32).contains(&t) {
                current.push(t);
            }
        }
    }
    if current.len() < 40 {
        return 0.;
    }
    let [nx, ny] = print
        .display
        .map(|s| (s / pitch).round().clamp(1., 160.) as usize);
    for j in 0..ny {
        for i in 0..nx {
            let alpha = filter.sample(
                (i as f32 + 0.5) / nx as f32,
                (j as f32 + 0.5) / ny as f32,
                None,
            )[3] / 255.;
            let v = alpha * print.response.factor(alpha);
            if v > 0.15 {
                rendered.push(v);
            }
        }
    }
    if rendered.len() < 32 {
        return 0.;
    }
    let core = quantile(rendered, 0.89);
    let target = quantile(current, 0.89).min(0.99);
    ((target - core - 0.015) / (core * (1. - core)).max(0.05)).clamp(0., 1.)
}

// Estimate the concentration of real edges on the decoded block grid.
// A moving, heavily compressed sign can lose the texture along a stroke
// but retain the edges across it. Measure each direction independently.
#[derive(Default)]
struct Grid {
    energy: [[f32; 8]; 2],
    count: [[usize; 8]; 2],
}
impl Grid {
    fn read(&mut self, frame: &RgbaImage, x: u32, y: u32, l: f32) {
        if x > 0 && y > 0 {
            for (k, (i, j, phase)) in [(x - 1, y, x), (x, y - 1, y)].into_iter().enumerate() {
                let v = lum(rgb4(frame[(i, j)].0.map(f32::from)));
                let a = phase as usize % 8;
                self.energy[k][a] += (v - l).abs().min(25.);
                self.count[k][a] += 1;
            }
        }
    }
    // Intra-block differences exclude the jumps at every eighth pixel.
    fn detail(&self) -> f32 {
        (0..2)
            .map(|k| {
                self.energy[k][1..].iter().sum::<f32>()
                    / self.count[k][1..].iter().sum::<usize>().max(1) as f32
            })
            .sum()
    }
    fn offsets(&self) -> [f32; 2] {
        std::array::from_fn(|k| {
            let rates = std::array::from_fn::<_, 8, _>(|p| {
                self.energy[k][p] / self.count[k][p].max(1) as f32
            });
            let mean = rates.iter().sum::<f32>() / 8.;
            if self.count[k].iter().any(|&n| n < 32) || mean < 0.55 {
                return 0.;
            }
            ((rates[0] / mean - 1.35) * 0.21).clamp(0., 0.38)
        })
    }
}

// A wide gap between capitals exposes the same wall beside each stroke.
// On a short exposure the resolved ink can change much faster than the
// surrounding light. Compare contrast after projection, without bringing
// the old letter shapes into the replacement.
pub(super) fn spaced_ink<'a>(
    frame: &RgbaImage,
    warp: H,
    light: &Light,
    ink: Color,
    print: &'a Print,
    lens: &mut optics::Filter<'a>,
) -> (f32, [f32; 2], Option<Color>) {
    let [w, h] = size(warp.quad());
    let (iw, ih) = frame.dimensions();
    let nx = (w as usize).min(100);
    let ny = (h as usize).min(32);
    let mut values = Vec::with_capacity(nx * ny);
    let mut visible = 0;
    let mut tint = 0.;
    let mut grid = Grid::default();
    for j in 0..ny {
        for i in 0..nx {
            let u = (i as f32 + 0.5) / nx as f32;
            let v = 0.08 + 0.84 * (j as f32 + 0.5) / ny as f32;
            let [x, y] = warp.at(2. * u - 1., 2. * v - 1.);
            if x < 0. || y < 0. || x >= iw as f32 || y >= ih as f32 {
                continue;
            }
            visible += 1;
            let field = light.at(u, v);
            if field.visible < 0.9 || field.lost > 0.1 {
                continue;
            }
            let l = lum(rgb4(frame[(x as u32, y as u32)].0.map(f32::from)));
            grid.read(frame, x as u32, y as u32, l);
            values.push(l);
            tint += lum(add(mul(ink, field.gain), field.bias));
        }
    }
    if values.len() < 320 || values.len() * 4 < visible * 3 {
        return (1., [0.; 2], None);
    }
    let paper = quantile(values.clone(), 0.56);
    let range = paper - tint / values.len() as f32;
    if range < 24. {
        return (1., [0.; 2], None);
    }
    let black = quantile(values.clone(), 0.02);
    let signal = paper - quantile(values, 0.072);
    let strength = signal / range;
    let weak = smooth((0.5 - strength) / 0.32).max(smooth((22. - signal) / 12.));
    let offsets = grid.offsets();
    let coarse = smooth(offsets[0].max(offsets[1]) / 0.24) * (1. - weak);
    let target = (strength * (1.14 - 0.24 * weak + 0.21 * coarse)).clamp(0.08, 1.05);
    let core = |lens: &optics::Filter<'_>| {
        let mut alpha = Vec::new();
        for j in 0..32 {
            for i in 0..96 {
                let a = lens.sample((i as f32 + 0.5) / 96., (j as f32 + 0.5) / 32., None)[3] / 255.;
                if a > 0.045 {
                    alpha.push(a * print.response.factor(a));
                }
            }
        }
        quantile(alpha, 0.77)
    };
    let peak = core(lens);
    if peak < 0.08 {
        return (1., [0.; 2], None);
    }
    // On a washed-out block recording the surviving steps need not be
    // optical edges. Only reduce detail where the rendered stroke is
    // still resolved, and only along the measured block axes.
    let loss = smooth((30. - signal) / 13.)
        * smooth(offsets[0].max(offsets[1]) / 0.26)
        * smooth((peak - 0.3) / 0.25);
    let offsets = offsets.map(|v| v + (1. - v) * smooth((v - 0.06) / 0.28) * 0.44 * loss);
    let fade = smooth((3.15 - grid.detail()) / 1.25) * loss;
    let target = target * (1. - 0.20 * fade);
    let adjust = (target / peak).log2().clamp(-1.6, 0.85);
    // The darkest samples on a fading print are often compression
    // noise. Do not amplify them into a sharp contour.
    lens.focus(
        print,
        1.7 * adjust - 1.1 * weak + coarse * 0.45 - 0.56 * loss - 0.94 * fade,
    );
    let depth = (paper - range - black).clamp(0., 13.) * coarse;
    let tone = (depth > 0.).then(|| ink.map(|x| (x - depth).max(0.)));
    (
        (target / core(lens).max(0.08)).clamp(0.3, 1.18),
        offsets,
        tone,
    )
}

pub(super) struct Study<'a> {
    source: &'a RgbaImage,
    area: [f32; 2],
    ink: Vec<f32>,
    levels: [f32; 2],
    pub face: [u8; 3],
    pub slope: f32,
    dark: f32,
    panel: bool,
    faint: bool,
}

struct Profile {
    offset: f32,
    top: f32,
    bottom: f32,
    peak: f32,
}

fn distribution(mut a: Vec<f32>) -> Option<[f32; 2]> {
    a.retain(|&v| v > 0.10);
    if a.len() < 18 {
        return None;
    }
    Some([quantile(a.clone(), 0.50), quantile(a, 0.91)])
}

pub(super) fn eligible(c: &Clip, a: &Plane) -> bool {
    c.finish
        .as_ref()
        .is_some_and(|f| f.ink_box && f.registration == Some([c.x, c.y, c.scale]))
        && a.optics == Optics::Lens
        && a.mesh.is_none()
        && a.decal.is_empty()
        && a.atlas.paint_area.is_none()
        && (a.method == "auto"
            || a.method == "panel" && c.finish.as_ref().is_some_and(|f| !f.print_cells.is_empty()))
        && c.size <= 80.
        && c.angle == 0.
        && !c.shadow
        && c.outline <= 2
        && !c.backdrop
        && c.ink_color == c.color
        && (c
            .original
            .bytes()
            .chain(c.text.bytes())
            .all(|b| b.is_ascii_alphanumeric() || a.atlas.graded_paper && b == b' ')
            || !a.atlas.ink_ramp.is_empty()
                && c.original.is_ascii()
                && c.text.chars().all(crate::captiming::cjk)
            || c.finish.as_ref().is_some_and(|f| !f.print_cells.is_empty())
                && c.typeset
                    .as_ref()
                    .is_some_and(|s| s.restore == crate::compose::Restoration::Glyph)
                && c.original
                    .chars()
                    .chain(c.text.chars())
                    .all(crate::captiming::cjk))
        && crate::template::observed_ink(c)
}

// A registered gutter can have one faint column on each side. A crossbar
// can still cross it for a few rows. Attribute those samples to the nearer
// digit, independently of which other digits will be edited later.
pub(super) struct Gutters {
    sides: Vec<(f32, f32, f32)>,
    pub tone: Color,
}

impl Gutters {
    pub fn new(c: &Clip, size: f32, atlas: &Layers) -> Self {
        let tone = rgb(&c.ink_color).map(f32::from);
        let mut sides = Vec::new();
        let row = c.original.as_bytes();
        let new = c.text.as_bytes();
        let (w, h) = atlas.old.dimensions();
        let step = size / w as f32;
        // The long side of a stem needs the ordinary soft transition.
        // Only an isolated tip on a mostly clear column can extend it.
        let mut side = |i: usize, edge: f32, dir: f32, gap: f32| {
            if row[i] == new[i] || gap < 0.5 * step {
                return;
            }
            let x = ((edge / size + 0.5) * w as f32 + dir * 0.5).floor();
            if !(0.0..w as f32).contains(&x) {
                return;
            }
            let (mut count, mut core) = (0, false);
            for y in 0..h {
                let old = rgb4(atlas.old.get_pixel(x as u32, y).0.map(f32::from));
                let bg = rgb4(atlas.paint.get_pixel(x as u32, y).0.map(f32::from));
                let axis = d(tone, bg);
                let signal = dot(d(old, bg), axis) / dot(axis, axis).max(400.);
                count += usize::from(signal > 0.22);
                core |= signal >= 0.5;
            }
            // A low-contrast fringe alone is not a protruding stroke.
            if core && count >= 2 && (count as f32) < h as f32 * 0.38 {
                // Register in the design plane. Leave a quarter sample
                // for the atlas rounding error at the middle of a gutter.
                let reach = (gap * 0.5 - step * 0.25).clamp(0., step * 0.75);
                let (a, b) = (edge - dir * reach, edge + dir * 0.5);
                sides.push((a.min(b), a.max(b), dir));
            }
        };
        if let Some(f) = &c.finish
            && row.len() == new.len()
            && f.print_cells.len() == row.len()
        {
            for (i, pair) in f.print_cells.windows(2).enumerate() {
                let (l, r) = (pair[0][1], pair[1][0]);
                side(i, l, -1., r - l);
                side(i + 1, r, 1., r - l);
            }
        }
        Self { sides, tone }
    }

    pub fn fringe(&self, x: f32, atlas: &RgbaImage, u: f32, v: f32, paper: Color) -> f32 {
        let Some(&(_, _, sign)) = self.sides.iter().find(|&&(l, r, _)| l <= x && x < r) else {
            return 0.;
        };
        let axis = d(self.tone, paper);
        let p = u * atlas.width() as f32 - 0.5;
        let q = v * atlas.height() as f32 - 0.5;
        let signal = |s| {
            let old = rgb4(read(atlas, p + s * sign, q));
            dot(d(old, paper), axis) / dot(axis, axis).max(400.)
        };
        smooth((signal(0.) - 0.06) / 0.24) * smooth((signal(1.) - 0.08) / 0.26)
    }
}

impl<'a> Study<'a> {
    pub fn position(&self, slot: [f32; 2]) -> [f32; 2] {
        numerals::center(
            self.source.width() as usize,
            self.source.height() as usize,
            slot,
            |i| self.ink[i],
        )
    }

    pub fn new(c: &Clip, a: &'a Plane, area: [f32; 2], managed: bool) -> Option<Self> {
        if !eligible(c, a) {
            return None;
        }
        let finish = c.finish.as_ref()?;
        let layers = a.atlas.layers().ok()?;
        let (w, h) = layers.old.dimensions();
        let nominal = rgb(&c.color).map(f32::from);
        let pairs = || {
            layers
                .old
                .pixels()
                .zip(layers.paint.pixels())
                .map(|(p, q)| (rgb4(p.0.map(f32::from)), rgb4(q.0.map(f32::from))))
        };
        let projection = |p: Color, bg: Color, tone: Color| {
            let axis = d(tone, bg);
            dot(d(p, bg), axis) / dot(axis, axis).max(1e-6)
        };
        let paper = median(&pairs().step_by(3).map(|(_, bg)| bg).collect::<Vec<_>>());
        // A fine pen can have only a few fully covered pixels. On a
        // measured low-contrast stock, resolve the darkest stroke core
        // before applying the lens again. Keep at least a dozen samples.
        let faint = a.atlas.graded_paper && a.atlas.guide(layers).pigment.is_some();
        let tail = if faint {
            (12. / (w * h) as f32).clamp(0.01, 0.035)
        } else {
            0.035
        };
        let edge = quantile(
            pairs()
                .filter_map(|(p, bg)| {
                    (length(d(nominal, bg)) > 18.).then(|| projection(p, bg, nominal))
                })
                .collect(),
            1. - tail,
        );
        if edge < 0.56 {
            return None;
        }
        // A dark photographic fringe on a blue or black sign can be
        // classified as an outline by the initial fit. Preserve outlines
        // distinguishable from the substrate and all manual styling.
        if c.outline != 0 && length(d(paper, rgb(&finish.stroke_color).map(f32::from))) > 21. {
            return None;
        }
        let peak: Vec<_> = pairs()
            .filter_map(|(p, bg)| {
                (length(d(nominal, bg)) > 18. && projection(p, bg, nominal) >= edge).then_some(p)
            })
            .collect();
        // On a dense, soft print the darkest fringe of the capture
        // is not the face. A broad population at the registered colour
        // is more reliable than deepening it using the extreme tail.
        let tone = if a.atlas.graded_paper
            && !a.atlas.solid_paper
            && !faint
            && ground::neutral_stock(paper, nominal)
            && pairs().filter(|(p, _)| length(d(*p, nominal)) < 6.).count() > 2 * peak.len()
        {
            nominal
        } else {
            lerp(
                lerp(paper, nominal, edge.clamp(1., 1.20)),
                median(&peak),
                0.6,
            )
        };
        // The darkest measured sample includes the blur of the original stroke.
        // Estimate the ink beyond that sample only for a dark stroke on light paper.
        let dark = smooth((paper[1] - tone[1] - 36.) / 42.);
        let face = lerp(paper, tone, 1. + dark * 0.085).map(|v| v.round() as u8);
        let space = |p: Color| {
            if managed {
                p.map(|x| crate::linear::s_decode(x / 255.))
            } else {
                p
            }
        };
        let dye = space(face.map(f32::from));
        let panel = a.method == "panel";
        let ink: Vec<_> = pairs()
            .enumerate()
            .map(|(i, (p, bg))| {
                if length(d(nominal, bg)) < 15. {
                    return 0.;
                }
                let pos = ((i / w as usize) as f32 + 0.5 - h as f32 * 0.5) * area[1] / h as f32;
                let y = (pos - c.y as f32).abs() / c.scale as f32;
                let half = c.size as f32 * finish.height_ratio * 0.5;
                let band = if panel {
                    // Suppress the rule itself, including its compressed
                    // highlight. The rule often has the same colour as ink.
                    let row = (i / w as usize) as u32;
                    smooth((row.min(h - 1 - row) as f32 + 0.5 - 0.065 * h as f32) / 1.3)
                } else if half > 2. {
                    let extent = if a.atlas.graded_paper { 2.2 } else { 0.7 };
                    smooth((half + extent - y) / 1.2)
                } else {
                    1.
                };
                band * projection(space(p), space(bg), dye).clamp(0., 1.)
            })
            .collect();
        let levels = distribution(ink.clone())?;
        let mut study = Self {
            source: &layers.old,
            area,
            ink,
            face,
            levels,
            slope: 0.,
            dark,
            panel,
            faint,
        };
        if !finish.italic && h >= 13 && w >= 18 {
            let mut slopes = vec![];
            for (digit, &limits) in c.original.bytes().zip(&finish.print_cells) {
                if !matches!(digit, b'0' | b'8') {
                    continue;
                }
                let [l, r] = study.columns(limits);
                let center = |top: usize, bottom: usize| {
                    let (mut mass, mut cx) = (0., 0.);
                    for y in top..bottom {
                        for x in l..r {
                            let a = study.ink[y * w as usize + x].powi(2);
                            mass += a;
                            cx += a * (x as f32 + 0.5);
                        }
                    }
                    (mass > 2.).then_some(cx / mass)
                };
                let n = h as usize;
                if let (Some(a), Some(b)) = (center(n / 6, n * 2 / 5), center(n * 3 / 5, n * 5 / 6))
                {
                    slopes.push((b - a) / (h as f32 * 0.445));
                }
            }
            study.slope = quantile(slopes, 0.5).clamp(-0.14, 0.14);
        }
        Some(study)
    }

    fn columns(&self, [l, r]: [f32; 2]) -> [usize; 2] {
        let w = self.source.width() as f32;
        [l, r].map(|x| ((x / self.area[0] + 0.5) * w).round().clamp(0., w) as usize)
    }

    // Compare only the core of each cell. A digit printed on the lit
    // side of a curved object can be twice as bright as its neighbour.
    fn profile(&self, l: usize, r: usize) -> Option<Profile> {
        let mut peaks = Vec::new();
        let mut columns = vec![0f32; r - l];
        let rows: Vec<_> = self
            .ink
            .chunks_exact(self.source.width() as usize)
            .map(|row| {
                let ink = &row[l..r];
                for (max, &v) in columns.iter_mut().zip(ink) {
                    *max = max.max(v);
                }
                peaks.extend(ink.iter().copied().filter(|&v| v > 0.08));
                ink.iter().copied().fold(0., f32::max)
            })
            .collect();
        if peaks.len() < 8 {
            return None;
        }
        let peak = quantile(peaks, 0.9);
        let top = rows.iter().position(|&a| a > peak * 0.5)? as f32;
        let bottom = rows.iter().rposition(|&a| a > peak * 0.5)? as f32 + 1.;
        let left = columns.iter().position(|&a| a > peak * 0.5)?;
        let right = columns.iter().rposition(|&a| a > peak * 0.5)? + 1;
        let offset = (left as f32 + right as f32 - (r - l) as f32) * 0.5;
        (bottom - top >= 5.).then_some(Profile {
            offset,
            top,
            bottom,
            peak,
        })
    }

    pub fn donor(
        &self,
        c: &Clip,
        index: usize,
        limits: [f32; 2],
        size: &mut [f32; 2],
        center: &mut [f32; 2],
    ) -> Option<RgbaImage> {
        if c.text.len() != c.original.len()
            || c.text.as_bytes().get(index) == c.original.as_bytes().get(index)
        {
            return None;
        }
        let value = *c.text.as_bytes().get(index)?;
        let cells = &c.finish.as_ref()?.print_cells;
        if cells.len() != c.original.len() {
            return None;
        }
        let [l, r] = self.columns(*cells.get(index)?);
        let [a, b] = c
            .original
            .bytes()
            .zip(cells)
            .filter(|(d, _)| *d == value)
            .map(|(_, cell)| self.columns(*cell))
            .min_by_key(|&[x, y]| (y - x).abs_diff(r - l))?;
        let w = self.source.width() as usize;
        let h = self.source.height() as usize;
        if b - a < 4 || r - l < 4 || !self.panel && b - a > r - l + 3 {
            return None;
        }
        let donor = self.profile(a, b)?;
        let target = self.profile(l, r)?;
        let gain = (target.peak / donor.peak).clamp(0.38, 2.8);
        // Include the faint outer fringe when the digit has no neighbour.
        // Keep the measured bearing independent of this sampling margin.
        let left = if !self.panel && self.columns(cells[0])[0] == a {
            a.min(2)
        } else {
            0
        };
        let right = if !self.panel && self.columns(*cells.last()?)[1] == b {
            (w - b).min(2)
        } else {
            0
        };
        let sampled = b - a + left + right;
        let mut amount = 0.;
        let [red, green, blue] = self.face;
        let image = RgbaImage::from_fn(sampled as u32, h as u32, |x, y| {
            let alpha = (self.ink[y as usize * w + a - left + x as usize] * gain).min(1.);
            amount += alpha;
            Rgba([red, green, blue, (alpha * 255.).round() as u8])
        });
        let ratio = amount / ((b - a) * h) as f32;
        if !(0.055..0.79).contains(&ratio) {
            return None;
        }
        let scale = c.scale as f32;
        let y_scale = if self.panel {
            ((target.bottom - target.top) / (donor.bottom - donor.top)).clamp(0.5, 2.)
        } else {
            1.
        };
        let y_shift = if self.panel {
            ((target.top + target.bottom - h as f32)
                - (donor.top + donor.bottom - h as f32) * y_scale)
                * 0.5
                * self.area[1]
                / h as f32
        } else {
            0.
        };
        let unit = self.area[0] / (w as f32 * scale);
        let pitch = (unit * y_scale).min((limits[1] - limits[0]) / (b - a) as f32);
        *size = [pitch * sampled as f32, self.area[1] * y_scale / scale];
        let shift =
            target.offset * unit - (donor.offset + (left as f32 - right as f32) * 0.5) * pitch;
        *center = [
            (limits[0] + limits[1]) * 0.5 + shift,
            (y_shift - c.y as f32) / scale,
        ];
        Some(image)
    }

    pub fn align(
        &self,
        c: &Clip,
        index: usize,
        image: &RgbaImage,
        size: &mut [f32; 2],
        center: &mut [f32; 2],
    ) {
        if !c.original.is_ascii() || c.text.len() != c.original.len() || index >= c.text.len() {
            return;
        }
        let Some(&edges) = c.finish.as_ref().and_then(|s| s.print_cells.get(index)) else {
            return;
        };
        let [l, r] = self.columns(edges);
        let (w, h) = self.source.dimensions();
        let mut bounds = [w as f32, h as f32, 0., 0.];
        for y in 0..h as usize {
            for x in l..r {
                if self.ink[y * w as usize + x] > self.levels[1] * 0.5 {
                    bounds[0] = bounds[0].min(x as f32);
                    bounds[1] = bounds[1].min(y as f32);
                    bounds[2] = bounds[2].max(x as f32 + 1.);
                    bounds[3] = bounds[3].max(y as f32 + 1.);
                }
            }
        }
        let (bw, bh) = image.dimensions();
        let mut shape = [bw as f32, bh as f32, 0., 0.];
        for (x, y, px) in image.enumerate_pixels() {
            if px[3] >= 128 {
                shape[0] = shape[0].min(x as f32);
                shape[1] = shape[1].min(y as f32);
                shape[2] = shape[2].max(x as f32 + 1.);
                shape[3] = shape[3].max(y as f32 + 1.);
            }
        }
        for axis in 0..2 {
            let n = [w, h][axis] as f32;
            let m = [bw, bh][axis] as f32;
            let source = if axis == 0 && c.original.as_bytes()[index] == b'1' {
                (r - l) as f32 * 0.90
            } else {
                bounds[2 + axis] - bounds[axis]
            };
            let target = shape[2 + axis] - shape[axis];
            if source < 4. || target < 2. {
                continue;
            }
            if axis == 0 && c.text.as_bytes()[index] == b'1' {
                continue;
            }
            let step = self.area[axis] / (n * c.scale as f32);
            let delta = source * step / (target * size[axis] / m);
            let delta = if self.panel || axis == 0 && c.original.as_bytes()[index] == b'1' {
                delta.clamp(0.45, 1.55)
            } else {
                delta.clamp(0.85, 1.25)
            };
            size[axis] *= delta;
            let middle = if axis == 0 && c.original.as_bytes()[index] == b'1' {
                (l + r) as f32
            } else {
                bounds[axis] + bounds[axis + 2]
            };
            let goal = (middle - n) * 0.5 * step - [c.x, c.y][axis] as f32 / c.scale as f32;
            let actual = (shape[axis] + shape[axis + 2] - m) * 0.5 * size[axis] / m;
            if self.panel {
                center[axis] = goal - actual;
            } else {
                center[axis] += (goal - actual - center[axis]).clamp(-1.5, 1.5);
            }
        }
    }

    // Let open counters survive the lens pass. Compare ink area in
    // original plane pixels, then move the outline inwards by at most
    // one supersampled pixel. No dilation into a neighbouring cell.
    pub fn balance(&self, c: &Clip, image: &mut RgbaImage, size: [f32; 2], index: usize) {
        if !c.original.bytes().all(|b| b.is_ascii_digit())
            || c.original.len() < 2
            || c.original.len() != c.text.len()
            || c.original.as_bytes().get(index) == Some(&b'1')
        {
            return;
        }
        let expected = self.ink.iter().sum::<f32>() / c.original.len() as f32;
        let (w, h) = image.dimensions();
        let area = size[0] * size[1] * (c.scale as f32).powi(2) / (w * h) as f32;
        let mass = image.pixels().map(|p| p[3] as f32 / 255.).sum::<f32>() * area;
        let excess = mass - expected * 1.08;
        if excess <= 0. {
            return;
        }
        let mut inner = image.clone();
        let mut loss = 0.;
        for (x, y, p) in inner.enumerate_pixels_mut() {
            let a = p[3];
            for (u, v) in [
                (x.wrapping_sub(1), y),
                (x + 1, y),
                (x, y.wrapping_sub(1)),
                (x, y + 1),
            ] {
                p[3] = p[3].min(image.get_pixel_checked(u, v).map_or(0, |q| q[3]));
            }
            loss += (a - p[3]) as f32 / 255.;
        }
        let shift = (excess / (loss * area).max(1.)).min(0.88);
        for (p, q) in image.pixels_mut().zip(inner.pixels()) {
            p[3] = (p[3] as f32 - (p[3] - q[3]) as f32 * shift).round() as u8;
        }
    }

    pub fn tint(&self, bitmap: &mut RgbaImage) {
        for pixel in bitmap.pixels_mut() {
            pixel.0[..3].copy_from_slice(&self.face);
        }
    }

    pub fn calibrate(&self, print: &mut Print, c: &Clip, a: &Plane, index: Option<usize>) {
        print.response.measured = true;
        // The faint-ink light field already measures the surviving
        // contrast against the current paper, including motion blur.
        if self.faint {
            return;
        }
        let (w, h) = self.source.dimensions();
        let warp = H::new([
            [0., 0.],
            [w as f32, 0.],
            [w as f32, h as f32],
            [0., h as f32],
        ]);
        let Some(filter) = optics::Filter::new(
            self.source,
            a,
            a.base,
            print,
            warp,
            self.area,
            c.scale as f32,
            [0., 1.],
            0.,
            &OnceLock::new(),
        ) else {
            return;
        };
        let mut alphas = Vec::new();
        let [nx, ny] = print
            .display
            .map(|v| (v * c.scale as f32).ceil().clamp(1., 512.) as usize);
        for j in 0..ny {
            for i in 0..nx {
                alphas.push(
                    filter.sample(
                        (i as f32 + 0.5) / nx as f32,
                        (j as f32 + 0.5) / ny as f32,
                        None,
                    )[3] / 255.,
                );
            }
        }
        // A bold substitute can have nearly the right peak density and
        // still close its counters. Use the original stroke area as a soft
        // upper bound. Do not stretch a narrow digit to match a wider one.
        let mut pressure = 1.;
        if let Some(i) = index
            && c.original.is_ascii()
            && let Some(&edges) = c.finish.as_ref().and_then(|s| s.print_cells.get(i))
            && c.original.as_bytes().get(i) != Some(&b'1')
        {
            let [l, r] = self.columns(edges);
            let mass: f32 = self
                .ink
                .chunks_exact(w as usize)
                .map(|row| row[l..r].iter().sum::<f32>())
                .sum();
            let predicted: f32 = alphas.iter().sum();
            pressure = (1.08 * mass / predicted.max(1.)).clamp(0.72, 1.);
        }
        if let Some([x, u]) = distribution(alphas) {
            let [a, b] = self.levels;
            let y = ((x + 0.85 * (a - x)) * pressure + self.dark * 0.105)
                .clamp(x * 0.6, x * 2.)
                .min(0.84);
            let v = (u + 1.05 * (b - u) + self.dark * 0.085)
                .clamp(u * 0.82, u * 1.90)
                .clamp(y + 0.03, 0.995);
            if u > x + 0.04 && u < 0.999 {
                print.response.knots = Some([[x, y], [u, v]]);
            }
        }
    }
}
