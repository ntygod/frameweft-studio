use super::*;
use crate::{cue::Occlusion, linear::Film};
use std::collections::BTreeMap;

fn ramp(x: f32) -> f32 {
    let k = x.clamp(0., 1.);
    k * k * (3. - 2. * k)
}

pub(super) fn draw(im: &RgbaImage, q: &Request, scale: f32) -> Result<Dab> {
    raster(
        [im.width(), im.height()],
        &q.points,
        q.radius.unwrap_or(16.),
        q.softness.unwrap_or(0.12),
        scale,
        q.edges.unwrap_or(true).then_some(im),
        q.action == Action::Protect,
    )
}

/// Same pixel centres and soft caps for foreground strokes and local mattes.
pub(crate) fn footprint(
    grid: [u32; 2],
    points: &[Point],
    radius: f32,
    softness: f32,
) -> Result<([u32; 4], Matte)> {
    let dab = raster(grid, points, radius, softness, 1., None, false)?;
    Ok((dab.rect, dab.alpha))
}

fn raster(
    grid: [u32; 2],
    points: &[Point],
    radius: f32,
    softness: f32,
    scale: f32,
    guide: Option<&RgbaImage>,
    protect: bool,
) -> Result<Dab> {
    ensure!(
        (0.5..=320.).contains(&radius) && (0.0..=1.0).contains(&softness),
        "画笔半径为 0.5 至 320 个原片像素，柔边为 0 至 1"
    );
    ensure!(
        (1..=4096).contains(&points.len())
            && points.iter().flatten().all(|x| (0.0..=1.0).contains(x)),
        "请提供画面内的笔画轨迹"
    );
    let radius = (radius * scale).max(0.5);
    let (w, h) = (grid[0] as f32, grid[1] as f32);
    let mut start = [w, h];
    let mut end = [0f32, 0.];
    let mut line = Vec::new();
    for &[x, y] in points {
        let p = [
            (x * w - 0.5).clamp(0., w - 1.),
            (y * h - 0.5).clamp(0., h - 1.),
        ];
        for i in 0..2 {
            start[i] = start[i].min(p[i]);
            end[i] = end[i].max(p[i]);
        }
        if line
            .last()
            .is_none_or(|[u, v]: &Point| (x * w - 0.5 - u).abs() + (y * h - 0.5 - v).abs() > 0.25)
        {
            line.push(p);
        }
    }
    let pad = radius + 1.;
    let [l, t] = start.map(|x| (x - pad).floor() as u32);
    let [r, b] = [end[0] + pad, end[1] + pad].map(|x| x.ceil() as u32 + 1);
    let (rw, rh) = (r.min(grid[0]) - l, b.min(grid[1]) - t);
    ensure!(rw * rh <= MAX_AREA, "这笔范围较大，请分成数笔绘制");
    let n = (rw * rh) as usize;
    let mut alpha = vec![0; n];
    let width = (softness * radius).max(1.);
    let mut boundary = (guide.is_some() && protect).then(|| vec![0; n]);
    let mut total = 0usize;
    // Evaluate distance to the actual polyline. Fast mouse motion cannot
    // leave holes, and repeated touches never harden a soft edge.
    for pair in line.windows(line.len().min(2)) {
        let [x, y] = pair[0];
        let [u, v] = pair[pair.len() - 1];
        let dx = u - x;
        let dy = v - y;
        let inv = 1. / (dx * dx + dy * dy).max(1e-6);
        let left = ((x.min(u) - pad) as u32).max(l);
        let right = ((x.max(u) + pad) as u32 + 1).min(l + rw);
        let top = ((y.min(v) - pad) as u32).max(t);
        let bot = ((y.max(v) + pad) as u32 + 1).min(t + rh);
        total += (right - left) as usize * (bot - top) as usize;
        ensure!(total < 160_000_000, "笔画过长，请分段绘制");
        for j in top..bot {
            for i in left..right {
                let (a, b) = (i as f32 - x, j as f32 - y);
                let f = ((a * dx + b * dy) * inv).clamp(0., 1.);
                let d2 = (a - f * dx).powi(2) + (b - f * dy).powi(2);
                if d2 > pad * pad {
                    continue;
                }
                let d = d2.sqrt();
                let mut k = ramp((radius + 0.5 - d) / width);
                let index = ((j - t) * rw + i - l) as usize;
                if d > 0.75
                    && let Some(im) = guide
                {
                    let px = &im[(i, j)];
                    let core = &im[((x + f * dx).round() as u32, (y + f * dy).round() as u32)];
                    let diff = (0..3).map(|ch| px[ch].abs_diff(core[ch])).max().unwrap() as f32;
                    if k > 0.12
                        && let Some(mask) = &mut boundary
                    {
                        // Repeated segments cannot turn fully trusted
                        // central ink into a weak cap at another endpoint.
                        if diff <= 22. && d <= 0.6 * radius && k >= 1. {
                            mask[index] = 0;
                        } else if (diff > 22. || d > 0.6 * radius)
                            && (alpha[index] < 255 || mask[index] > 0)
                        {
                            mask[index] = mask[index].max((k * 255.).round() as u8)
                        }
                    }
                    k *= 1. - ramp((diff - 24.) / 46.) * ramp((d - 0.75) / 1.5);
                }
                alpha[index] = alpha[index].max((k * 255.).round() as u8);
            }
        }
    }
    Ok(Dab {
        grid,
        rect: [l, t, rw, rh],
        alpha: Matte::new(alpha),
        edge: boundary.map(Matte::new),
    })
}

impl Dab {
    fn sample(&self, x: f32, y: f32) -> f32 {
        let [_, _, w, h] = self.rect;
        let at = |a: i32, b: i32| {
            if a >= 0 && b >= 0 && a < w as i32 && b < h as i32 {
                self.alpha[(b as u32 * w + a as u32) as usize] as f32 / 255.
            } else {
                0.
            }
        };
        let (l, t) = (x.floor() as i32, y.floor() as i32);
        let (a, b) = (x - l as f32, y - t as f32);
        if a == 0. && b == 0. {
            return at(l, t);
        }
        (at(l, t) * (1. - a) + at(l + 1, t) * a) * (1. - b)
            + (at(l, t + 1) * (1. - a) + at(l + 1, t + 1) * a) * b
    }
}

// Tile only the touched areas. Two small strokes near opposite corners of
// a 4K frame must not allocate a full-frame matte or copy a full plate.
const SIDE: u32 = 64;
#[derive(Clone, Copy, Default)]
struct Cell {
    alpha: f32,
    snap: bool,
}
struct Field(BTreeMap<(u32, u32), Box<[Cell; 4096]>>);
impl Field {
    fn push(&mut self, d: &Dab, [dx, dy]: Point, keep: bool, w: u32, h: u32) {
        let [l, t, rw, rh] = d.rect;
        let (ox, oy) = (l as f32 + dx, t as f32 + dy);
        let sx = d.grid[0] as f32 / w as f32;
        let sy = d.grid[1] as f32 / h as f32;
        let left = ((ox - 1.) / sx) as u32;
        let top = ((oy - 1.) / sy) as u32;
        let right = (((ox + rw as f32 + 1.) / sx).ceil() as u32).min(w);
        let bottom = (((oy + rh as f32 + 1.) / sy).ceil() as u32).min(h);
        if left >= right || top >= bottom {
            return;
        }
        for ty in top / SIDE..=(bottom - 1) / SIDE {
            for tx in left / SIDE..=(right - 1) / SIDE {
                let tile = if keep {
                    self.0
                        .entry((tx, ty))
                        .or_insert_with(|| Box::new([Cell::default(); 4096]))
                } else if let Some(tile) = self.0.get_mut(&(tx, ty)) {
                    tile
                } else {
                    continue;
                };
                for y in top.max(ty * SIDE)..bottom.min((ty + 1) * SIDE) {
                    let v = (y as f32 + 0.5) * sy - 0.5 - oy;
                    for x in left.max(tx * SIDE)..right.min((tx + 1) * SIDE) {
                        let u = (x as f32 + 0.5) * sx - 0.5 - ox;
                        let a = d.sample(u, v);
                        let k = &mut tile[((y % SIDE) * SIDE + x % SIDE) as usize];
                        if keep {
                            k.alpha = k.alpha.max(a);
                            if let Some(mask) = &d.edge {
                                let (ix, iy) = (u.round() as i32, v.round() as i32);
                                if ix >= 0
                                    && iy >= 0
                                    && ix < rw as i32
                                    && iy < rh as i32
                                    && mask[(iy as u32 * rw + ix as u32) as usize] != 0
                                {
                                    k.snap = true
                                }
                            }
                        } else if a > 0. {
                            k.alpha *= 1. - a;
                            k.snap = false;
                        }
                    }
                }
            }
        }
    }
    fn alpha(&self, x: i32, y: i32) -> f32 {
        let (x, y) = (x as u32, y as u32);
        self.0.get(&(x / SIDE, y / SIDE)).map_or(0., |tile| {
            tile[((y % SIDE) * SIDE + x % SIDE) as usize].alpha
        })
    }
    fn pixels(&self) -> impl Iterator<Item = (u32, u32, f32)> + '_ {
        self.0.iter().flat_map(|(&(x, y), a)| {
            a.iter().enumerate().filter_map(move |(i, &v)| {
                (v.alpha > 0.).then_some((
                    x * SIDE + i as u32 % SIDE,
                    y * SIDE + i as u32 / SIDE,
                    v.alpha,
                ))
            })
        })
    }
}

fn field(p: &Project, c: &Clip, parent: &Clip, t: i64, im: &RgbaImage) -> Option<Field> {
    let s = c.shield.as_ref()?;
    if !supported(c) {
        return None;
    }
    let source = fingerprint(p.asset(&parent.asset).ok()?);
    let mut field = Field(BTreeMap::new());
    for stroke in &s.0 {
        if let Some(pose) = stroke.pose(parent, source, t) {
            field.push(
                &stroke.dab,
                pose.shift,
                stroke.keep,
                im.width(),
                im.height(),
            );
        }
    }
    (!field.0.is_empty()).then_some(field)
}
pub(crate) fn capture(
    p: &Project,
    c: &Clip,
    parent: &Clip,
    t: i64,
    im: &RgbaImage,
    film: Option<&Film>,
) -> Option<Guard> {
    let mask = field(p, c, parent, t, im)?;
    let mut contour = Vec::new();
    for (&(tx, ty), tile) in &mask.0 {
        for (i, cell) in tile.iter().enumerate() {
            // A projected design can carry a sharp new letter right
            // beside the silhouette. Never pull it across a fully exposed
            // pixel. Removed translucent marks still need fringe repair.
            if cell.snap && cell.alpha < 0.98 && (c.plane.is_none() || cell.alpha > 0.02) {
                let x = tx * SIDE + i as u32 % SIDE;
                let y = ty * SIDE + i as u32 / SIDE;
                if let Some(edge) = Edge::fit(im, film, &mask, x, y) {
                    contour.push(edge);
                }
            }
        }
    }
    Some(Guard {
        pixels: Occlusion::preserve(im, film, mask.pixels()),
        contour,
    })
}

type Rgb = [f32; 3];
fn code(im: &RgbaImage, film: Option<&Film>, x: u32, y: u32) -> Rgb {
    film.map_or_else(
        || std::array::from_fn(|i| im[(x, y)][i] as f32),
        |f| f.code(x, y),
    )
}
// At an anti-aliased silhouette the raw colour is a mixture of the
// occluder and the originally baked graphic. Inverting that mixture as
// pure ink produces a coloured fringe. Estimate coverage along the local
// normal and carry only the background edit across the mixed pixel.
struct Edge {
    x: u32,
    y: u32,
    u: u32,
    v: u32,
    raw: Rgb,
    outside: Rgb,
    inside: Rgb,
    coverage: f32,
}
impl Edge {
    fn fit(im: &RgbaImage, film: Option<&Film>, mask: &Field, x: u32, y: u32) -> Option<Self> {
        let at = |i, j| mask.alpha(x as i32 + i, y as i32 + j);
        let dx = at(2, 0) - at(-2, 0) + at(1, 0) - at(-1, 0);
        let dy = at(0, 2) - at(0, -2) + at(0, 1) - at(0, -1);
        let magnitude = dx.hypot(dy);
        if magnitude < 0.52 {
            return None;
        }
        let step = |d: f32| (d * 2.6 / magnitude).round() as i32;
        let (a, b) = (step(dx), step(dy));
        if at(a, b) < 0.82 || at(-a, -b) > 0.06 {
            return None;
        }
        let (u, v) = ((x as i32 - a) as u32, (y as i32 - b) as u32);
        if u >= im.width() || v >= im.height() {
            return None;
        }
        let inside = code(im, film, (x as i32 + a) as u32, (y as i32 + b) as u32);
        let outside = code(im, film, u, v);
        let raw = code(im, film, x, y);
        let mut length = 0.;
        let mut proj = 0.;
        for i in 0..3 {
            let d = inside[i] - outside[i];
            length += d * d;
            proj += d * (raw[i] - outside[i]);
        }
        if length < 2500. {
            return None;
        }
        let coverage = (proj / length).clamp(0., 1.);
        let err = (0..3)
            .map(|i| (raw[i] - outside[i] - coverage * (inside[i] - outside[i])).powi(2))
            .sum::<f32>();
        if err > 5200. {
            return None;
        }
        Some(Self {
            x,
            y,
            u,
            v,
            raw,
            inside,
            outside,
            coverage,
        })
    }
}

pub(crate) struct Guard {
    pixels: Occlusion,
    contour: Vec<Edge>,
}
impl Guard {
    pub(crate) fn restore(self, im: &mut RgbaImage, mut film: Option<&mut Film>) {
        let mut blend = Vec::with_capacity(self.contour.len());
        for e in self.contour {
            let target = code(im, film.as_deref(), e.x, e.y);
            if e.raw == target {
                continue;
            }
            let outer = code(im, film.as_deref(), e.u, e.v);
            let change = (0..3)
                .map(|i| (outer[i] - e.outside[i]).abs())
                .fold(0., f32::max);
            if change < 1. {
                continue;
            }
            let alpha = e.coverage;
            let color: Rgb = std::array::from_fn(|i| {
                let residual = e.raw[i] - e.outside[i] * (1. - alpha) - e.inside[i] * alpha;
                (e.inside[i] * alpha + outer[i] * (1. - alpha) + 0.32 * residual).clamp(0., 255.)
            });
            blend.push((e.x, e.y, color));
        }
        self.pixels.restore(im, film.as_deref_mut());
        for (x, y, rgb) in blend {
            let px = &mut im[(x, y)];
            if let Some(f) = film.as_deref_mut() {
                f.tint(x, y, px, f.space.light(rgb), 1.)
            } else {
                for i in 0..3 {
                    px[i] = rgb[i].round() as u8
                }
            }
        }
    }
}
pub(super) fn core(
    p: &Project,
    c: &Clip,
    parent: &Clip,
    t: i64,
    im: &RgbaImage,
) -> Vec<(u32, u32)> {
    field(p, c, parent, t, im).map_or_else(Vec::new, |m| {
        m.pixels()
            .filter_map(|(x, y, a)| (a >= 0.999999).then_some((x, y)))
            .collect()
    })
}
pub(super) fn tint(p: &Project, c: &Clip, parent: &Clip, t: i64, im: &mut RgbaImage) {
    if let Some(mask) = field(p, c, parent, t, im) {
        highlight(mask, im, [0, 0]);
    }
}

fn highlight(mask: Field, im: &mut RgbaImage, [ox, oy]: [u32; 2]) {
    for (x, y, a) in mask.pixels() {
        if let Some(px) = im.get_pixel_mut_checked(x.wrapping_sub(ox), y.wrapping_sub(oy)) {
            for (i, v) in [61., 240., 187.].into_iter().enumerate() {
                px[i] = (px[i] as f32 * (1. - 0.58 * a) + v * 0.58 * a).round() as u8
            }
        }
    }
}

/// The surface loupe renders only a tile. Fit the same edge in source
/// pixels, then restrict the writes to the tile. An outer sample beyond
/// the tile is unmodified so it cannot supply a colour correction.
pub(crate) fn preview(
    p: &Project,
    c: &Clip,
    t: i64,
    raw: &RgbaImage,
    im: &mut RgbaImage,
    origin: [u32; 2],
    mode: &str,
) -> Result<()> {
    if c.shield.is_none() {
        return Ok(());
    }
    let parent = p.clip(&c.parent)?;
    if mode == "occlusion" {
        if let Some(mask) = field(p, c, parent, t, raw) {
            highlight(mask, im, origin);
        }
    } else if matches!(mode, "" | "erase")
        && let Some(mut guard) = capture(p, c, parent, t, raw, None)
    {
        if im.dimensions() != raw.dimensions() {
            guard.pixels.crop(origin, im.dimensions());
            let [x, y] = origin;
            let inside =
                |u, v| (x..x + im.width()).contains(&u) && (y..y + im.height()).contains(&v);
            guard.contour.retain_mut(|e| {
                if !inside(e.x, e.y) || !inside(e.u, e.v) {
                    return false;
                }
                e.x -= x;
                e.y -= y;
                e.u -= x;
                e.v -= y;
                true
            });
        }
        guard.restore(im, None);
    }
    Ok(())
}
