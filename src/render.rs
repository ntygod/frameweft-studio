//! CPU reference compositor used for both playback and final RGB delivery.
use crate::{letters::Label, media::*, model::*, vision::pixels};
use anyhow::{Context, Result};
use image::{Rgba, RgbaImage, imageops};
use rayon::prelude::*;
use std::collections::HashMap;

#[path = "precision.rs"]
mod precision;
#[path = "render_stack.rs"]
mod stack;
pub use precision::{Reference, balance};
fn blend(dst: &mut [u8], src: [u8; 4], alpha: f64) {
    let a = (src[3] as f64 * alpha + 0.5) as u32;
    if a >= 255 {
        dst.copy_from_slice(&src);
        return;
    }
    if a == 0 {
        return;
    }
    let bg = dst[3] as u32 * (255 - a) / 255;
    for i in 0..3 {
        dst[i] = ((src[i] as u32 * a + dst[i] as u32 * bg) / (a + bg)) as u8
    }
    dst[3] = (a + bg) as u8;
}
/// Inverse map output pixel centers. Opaque, unit-scale base video takes a fast path.
pub(crate) fn draw(
    out: &mut RgbaImage,
    im: &RgbaImage,
    c: &Clip,
    t: i64,
    cx: f64,
    cy: f64,
    opaque: bool,
) {
    draw_to(out, im, c, t, cx, cy, opaque, None)
}
pub(crate) fn draw_to(
    out: &mut RgbaImage,
    im: &RgbaImage,
    c: &Clip,
    t: i64,
    cx: f64,
    cy: f64,
    opaque: bool,
    film: Option<&mut crate::linear::Film>,
) {
    draw_sampled(out, im, c, t, cx, cy, opaque, film, None)
}
pub(crate) enum Sampler<'a> {
    Native(
        (u32, u32),
        &'a (dyn Fn(f32, f32) -> crate::linear::local::Pixel + Sync),
    ),
    Recovered(&'a crate::template::unmix::Curve),
}
/// Geometry shared by the reference renderer and the display shader.
/// The right and bottom coordinates are exclusive project pixels.
pub(crate) struct Footprint {
    pub region: [u32; 4],
    pub sin: f64,
    pub cos: f64,
    pub scale: f64,
    pub alpha: f64,
    pub matte: bool,
    pub exact: bool,
}
pub(crate) fn footprint(
    c: &Clip,
    t: i64,
    (cx, cy): (f64, f64),
    (iw, ih): (u32, u32),
    (w, h): (u32, u32),
    linear: bool,
) -> Footprint {
    let matte = c.nested()
        || c.cue.is_some() && c.lettering()
        || c.kind == "cutout"
        || c.touch.as_ref().is_some_and(|s| s.clips());
    let scale = c.val("scale", t);
    let angle = c.val("angle", t).to_radians();
    let alpha = c.val("opacity", t) * c.fade(t);
    let (sin, cos) = angle.sin_cos();
    let rx = scale * (cos.abs() * iw as f64 + sin.abs() * ih as f64) / 2.;
    let ry = scale * (cos.abs() * ih as f64 + sin.abs() * iw as f64) / 2.;
    let (x0, x1) = (
        ((cx - rx).floor() as u32).min(w),
        ((cx + rx).ceil() as u32).min(w),
    );
    let (y0, y1) = (
        ((cy - ry).floor() as u32).min(h),
        ((cy + ry).ceil() as u32).min(h),
    );
    let exact = scale == 1.
        && angle == 0.
        && (!matte && !linear
            || ((cx - iw as f64 * 0.5).fract().abs() < 1e-7
                && (cy - ih as f64 * 0.5).fract().abs() < 1e-7));
    Footprint {
        region: [x0, y0, x1, y1],
        sin,
        cos,
        scale,
        alpha,
        matte,
        exact,
    }
}
pub(crate) fn draw_sampled(
    out: &mut RgbaImage,
    im: &RgbaImage,
    c: &Clip,
    t: i64,
    cx: f64,
    cy: f64,
    opaque: bool,
    film: Option<&mut crate::linear::Film>,
    sampler: Option<Sampler>,
) {
    let (sampler, curve) = match sampler {
        Some(Sampler::Native(size, read)) => (Some((size, read)), None),
        Some(Sampler::Recovered(curve)) => (None, Some(curve)),
        None => (None, None),
    };
    let (w, h) = out.dimensions();
    let (iw, ih) = sampler.map_or(im.dimensions(), |s| s.0);
    let Footprint {
        region: [x0, y0, x1, y1],
        sin,
        cos,
        scale,
        alpha,
        matte,
        exact,
    } = footprint(c, t, (cx, cy), (iw, ih), (w, h), film.is_some());
    if film.is_none()
        && exact
        && alpha >= 1.
        && opaque
        && w == iw
        && h == ih
        && cx == w as f64 * 0.5
        && cy == h as f64 * 0.5
    {
        out.as_mut().copy_from_slice(im.as_raw());
        return;
    }
    if x0 >= x1 || y0 >= y1 || alpha <= 0. {
        return;
    }
    let stride = w as usize * 4;
    let (frame, rows) = crate::linear::local::lines(film, y0..y1);
    let srgb = frame.map(|_| crate::linear::Space::new(crate::grade::Input::Srgb));
    let area = &mut out.as_mut()[y0 as usize * stride..y1 as usize * stride];
    area.par_chunks_mut(stride)
        .zip(rows)
        .enumerate()
        .with_min_len(48)
        .for_each(|(i, (line, mut changes))| {
            let dy = i as f64 + y0 as f64 + 0.5 - cy;
            for x in x0..x1 {
                let dx = x as f64 + 0.5 - cx;
                let u = (dx * cos + dy * sin) / scale + iw as f64 * 0.5;
                let v = (dy * cos - dx * sin) / scale + ih as f64 * 0.5;
                if u < 0. || u >= iw as f64 || v < 0. || v >= ih as f64 {
                    continue;
                }
                if let Some(curve) = curve {
                    use crate::linear::local::{rgba, sample};
                    let get = |x, y| {
                        let p = im[(x, y)];
                        rgba(
                            [curve.light(p[0]), curve.light(p[1]), curve.light(p[2])],
                            p[3] as f32 / 255.,
                        )
                    };
                    let ink = if exact {
                        get(u as u32, v as u32)
                    } else {
                        sample((iw, ih), u as f32 - 0.5, v as f32 - 0.5, get)
                    };
                    let a = (ink[3] * alpha as f32).min(1.);
                    if a <= 0. {
                        continue;
                    }
                    let low = &mut line[x as usize * 4..][..4];
                    let over = |base: [f32; 3], opacity: f32| {
                        let coverage = a + opacity * (1. - a);
                        let k = a / coverage;
                        let code: [f32; 3] = std::array::from_fn(|j| {
                            curve.code(curve.decode(base[j]) * (1. - k) + ink[j] * k)
                        });
                        (code, coverage)
                    };
                    if let (Some(f), Some(changes)) = (frame, changes.as_deref_mut()) {
                        let y = i as u32 + y0;
                        let (code, coverage) = over(changes.code(f, x, y), changes.at(f, x, y)[3]);
                        changes.put(f.space, x, low, rgba(f.space.light(code), coverage));
                    } else {
                        let (code, coverage) = over(
                            [low[0] as f32, low[1] as f32, low[2] as f32],
                            low[3] as f32 / 255.,
                        );
                        low[..3].copy_from_slice(&code.map(|v| v.round() as u8));
                        low[3] = (255. * coverage).round() as u8;
                    }
                    continue;
                }
                if let (Some(f), Some(changes), Some(s)) = (frame, changes.as_deref_mut(), srgb) {
                    use crate::linear::local::{rgba, sample};
                    let get = |x, y| {
                        let p = im[(x, y)];
                        rgba(
                            s.light([p[0] as f32, p[1] as f32, p[2] as f32]),
                            p[3] as f32 / 255.,
                        )
                    };
                    let ink = if let Some((_, sample)) = sampler {
                        sample(u as f32 - 0.5, v as f32 - 0.5)
                    } else if exact {
                        get(u as u32, v as u32)
                    } else {
                        sample((iw, ih), u as f32 - 0.5, v as f32 - 0.5, get)
                    };
                    changes.over(
                        f,
                        x,
                        i as u32 + y0,
                        &mut line[x as usize * 4..][..4],
                        ink,
                        alpha as f32,
                    );
                    continue;
                }
                let p = if exact {
                    im[(u as u32, v as u32)].0
                } else {
                    let u = (u - 0.5).max(0.);
                    let v = (v - 0.5).max(0.);
                    let (a, b) = (u as u32, v as u32);
                    let (r, d) = ((a + 1).min(iw - 1), (b + 1).min(ih - 1));
                    let fx = u.fract();
                    let fy = v.fract();
                    if matte {
                        // Interpolate associated colours. Interpolating straight RGB
                        // smears the old background across transformed outlines.
                        let mut rgba = [0f64; 4];
                        for (i, j, s) in [
                            (a, b, (1. - fx) * (1. - fy)),
                            (r, b, fx * (1. - fy)),
                            (a, d, (1. - fx) * fy),
                            (r, d, fx * fy),
                        ] {
                            let pix = im[(i, j)];
                            let weight = pix[3] as f64 * s;
                            rgba[3] += weight;
                            for k in 0..3 {
                                rgba[k] += pix[k] as f64 * weight;
                            }
                        }
                        let div = rgba[3].max(1e-6);
                        [
                            (rgba[0] / div).round() as u8,
                            (rgba[1] / div).round() as u8,
                            (rgba[2] / div).round() as u8,
                            rgba[3].round() as u8,
                        ]
                    } else {
                        std::array::from_fn(|k| {
                            mix(
                                mix(im[(a, b)][k] as f64, im[(r, b)][k] as f64, fx),
                                mix(im[(a, d)][k] as f64, im[(r, d)][k] as f64, fx),
                                fy,
                            )
                            .round() as u8
                        })
                    }
                };
                blend(&mut line[x as usize * 4..x as usize * 4 + 4], p, alpha)
            }
        })
}
/// Rebuild a masked foreground in layers from known neighbouring pixels.
/// The support mask expands by two pixels to include antialiasing halos; only
/// covered pixels are written back. Low-frequency regions work best.
pub(crate) fn heal(
    im: &mut RgbaImage,
    c: &Clip,
    t: i64,
    mut film: Option<&mut crate::linear::Film>,
    gate: Option<&dyn Fn(u32, u32) -> f32>,
    tilt: Option<crate::inscription::Axes>,
    opacity: f64,
) -> bool {
    let [x, y, w, h] = tilt.map_or_else(
        || pixels(im, c.region(t)),
        |g| g.bounds(im.width(), im.height(), 0.),
    );
    let width = w as usize;
    let n = width * h as usize;
    if film.is_none() && n > 4_000_000 {
        return false;
    }
    let ink = rgb(&c.ink_color);
    // Only the address grid covers the box. Unmasked samples stay on the
    // original plate. In particular, an oversized or rotated selection
    // must not turn sparse ink removal into a rectangular fill.
    const HOLE: u32 = u32::MAX;
    let mut index = vec![0u32; n];
    let inside = |i: u32, j: u32| {
        tilt.is_none_or(|g| g.contains((x + i) as f64 + 0.5, (y + j) as f64 + 0.5))
    };
    let tol = c.tolerance.powi(2);
    for j in 0..h {
        for i in 0..w {
            let px = im[(x + i, y + j)].0;
            let distance = (0..3)
                .map(|k| (ink[k] as f64 - px[k] as f64).powi(2))
                .sum::<f64>();
            if distance <= tol && inside(i, j) {
                for v in j.saturating_sub(2)..=(j + 2).min(h - 1) {
                    index[(v * w + i.saturating_sub(2)) as usize..(v * w + (i + 3).min(w)) as usize]
                        .fill(HOLE)
                }
            }
        }
    }
    let near = |i: usize| {
        [
            if i < width { i } else { i - width },
            if i + width >= n { i } else { i + width },
            if i % width == 0 { i } else { i - 1 },
            if i % width == width - 1 { i } else { i + 1 },
        ]
    };
    let mut q = std::collections::VecDeque::new();
    let mut active = Vec::new();
    for i in 0..n {
        if index[i] == HOLE {
            active.push(i as u32);
            if near(i).iter().any(|&j| index[j] == 0) {
                q.push_back(i)
            }
        }
    }
    if active.len() == n {
        return false;
    }
    let xy = |i: usize| (x + i as u32 % w, y + i as u32 / w);
    let base = film.as_ref().map(|f| f.space.frame(&f.base));
    let read = |data: &[[f32; 3]], id: u32, i: usize| {
        if id > 0 {
            return data[id as usize - 1];
        }
        let (u, v) = xy(i);
        if let (Some(dst), Some(frame)) = (&film, base) {
            dst.rows[v as usize].code(frame, u, v)
        } else {
            let px = im[(u, v)];
            [px[0] as f32, px[1] as f32, px[2] as f32]
        }
    };
    let rounding = |v: f32| if film.is_some() { v } else { v.round() };
    let mut data = Vec::with_capacity(active.len());
    while let Some(i) = q.pop_front() {
        if index[i] != HOLE {
            continue;
        }
        let mut sum = [0f32; 3];
        let mut count = 0.;
        for j in near(i) {
            if index[j] == HOLE {
                if i != j {
                    q.push_back(j)
                }
                continue;
            }
            let v = read(&data, index[j], j);
            count += 1.;
            for k in 0..3 {
                sum[k] += v[k]
            }
        }
        if count == 0. {
            continue;
        }
        data.push(sum.map(|v| rounding(v / count)));
        index[i] = data.len() as u32;
    }
    for _ in 0..4 {
        for &id in &active {
            let i = id as usize;
            let mut sum = [0f32; 3];
            for j in near(i) {
                let v = read(&data, index[j], j);
                for k in 0..3 {
                    sum[k] += v[k]
                }
            }
            data[index[i] as usize - 1] = sum.map(|v| rounding(v * 0.25));
        }
    }
    for i in active {
        let (u, v) = xy(i as usize);
        if !inside(u - x, v - y) {
            continue;
        }
        let px = &mut im[(u, v)];
        let val = data[index[i as usize] as usize - 1];
        if let Some(f) = film.as_deref_mut() {
            let k = opacity as f32 * gate.map_or(1., |g| g(u, v));
            f.tint(u, v, px, f.space.light(val), k)
        } else {
            let [r, g, b] = val.map(|v| v as u8);
            let a = px[3];
            blend(&mut px.0, [r, g, b, a], opacity);
        }
    }
    true
}
/// Reconstruct the background from four outside edges, with a smooth feather.
/// For a linear gradient, the Coons surface reproduces the plane exactly.
pub fn repair(im: &mut RgbaImage, c: &Clip, t: i64) {
    if c.repair == "ink" && heal(im, c, t, None, None, None, c.val("opacity", t) * c.fade(t)) {
        return;
    }
    let [x, y, w, h] = pixels(im, c.region(t));
    let (l, u, r, d) = (
        x.saturating_sub(1),
        y.saturating_sub(1),
        (x + w).min(im.width() - 1),
        (y + h).min(im.height() - 1),
    );
    let sample = |i: u32, j: u32, dx: i32, dy: i32| {
        let mut sum = [0u32; 4];
        let mut n = 0;
        for k in -6i32..=6 {
            let a = (i as i32 + dx * k).clamp(0, im.width() as i32 - 1) as u32;
            let b = (j as i32 + dy * k).clamp(0, im.height() as i32 - 1) as u32;
            for ch in 0..4 {
                sum[ch] += im[(a, b)][ch] as u32 * (7 - k.unsigned_abs())
            }
            n += 7 - k.unsigned_abs()
        }
        Rgba(sum.map(|v| ((v + n / 2) / n) as u8))
    };
    let top: Vec<_> = (x..x + w)
        .map(|i| (sample(i, u, 1, 0), sample(i, d, 1, 0)))
        .collect();
    let sides: Vec<_> = (y..y + h)
        .map(|j| (sample(l, j, 0, 1), sample(r, j, 0, 1)))
        .collect();
    let (tl, tr, bl, br) = (
        sample(l, u, 1, 0),
        sample(r, u, 1, 0),
        sample(l, d, 1, 0),
        sample(r, d, 1, 0),
    );
    let fill = rgb(&c.fill);
    let blur = if c.repair == "blur" {
        Some(imageops::blur(
            &imageops::crop_imm(im, x, y, w, h).to_image(),
            (h as f32 * 0.12).clamp(2., 20.),
        ))
    } else {
        None
    };
    let alpha = c.val("opacity", t) * c.fade(t);
    for j in 0..h {
        let fy = (j + 1) as f64 / (h + 1) as f64;
        let (left, right) = sides[j as usize];
        for i in 0..w {
            let fx = (i + 1) as f64 / (w + 1) as f64;
            let (a, b) = top[i as usize];
            let dst = &mut im[(x + i, y + j)].0;
            let edge = ((i.min(w - 1 - i).min(j.min(h - 1 - j)) + 1) as f64 / 3.).min(1.);
            let mut patch = [255; 4];
            for k in 0..3 {
                let horiz = mix(left[k] as f64, right[k] as f64, fx);
                let vert = mix(a[k] as f64, b[k] as f64, fy);
                let corner = mix(
                    mix(tl[k] as f64, tr[k] as f64, fx),
                    mix(bl[k] as f64, br[k] as f64, fx),
                    fy,
                );
                patch[k] = match c.repair.as_str() {
                    "flat" => fill[k],
                    "vertical" => vert as u8,
                    "horizontal" => horiz as u8,
                    "blur" => blur.as_ref().unwrap()[(i, j)][k],
                    _ => (horiz + vert - corner).round().clamp(0., 255.) as u8,
                };
            }
            blend(dst, patch, alpha * edge)
        }
    }
}
fn adjust(im: &mut RgbaImage, c: &Clip) {
    if c.brightness == 0. && c.contrast == 1. && c.saturation == 1. {
        return;
    }
    im.as_mut()
        .par_chunks_mut(4)
        .with_min_len(8000)
        .for_each(|px| {
            let l = px[0] as f64 * 0.2126 + px[1] as f64 * 0.7152 + px[2] as f64 * 0.0722;
            for v in &mut px[..3] {
                *v = ((mix(l, *v as f64, c.saturation) - 128.) * c.contrast
                    + 128.
                    + c.brightness * 255.)
                    .clamp(0., 255.) as u8
            }
        })
}
pub(crate) fn cut(im: &RgbaImage, c: &Clip, t: i64) -> RgbaImage {
    crate::touch::cut(im, c, t)
}
pub(crate) fn uncorrected(im: &RgbaImage, c: &Clip, t: i64) -> RgbaImage {
    if c.rig.is_some() {
        return crate::motion::warp(im, c, t).unwrap_or_else(|| RgbaImage::new(1, 1));
    }
    let [x, y, w, h] = pixels(im, c.base_region(t));
    let mut out = imageops::crop_imm(im, x, y, w, h).to_image();
    let k = rgb(&c.key_color);
    let matte = if c.mask == "subject" {
        c.matte.as_ref().map(|m| m.raster(w, h))
    } else {
        None
    };
    for (i, j, p) in out.enumerate_pixels_mut() {
        let alpha = match c.mask.as_str() {
            "subject" => matte.as_ref().map_or(0., |m| m[(i, j)][0] as f64 / 255.),
            "ellipse" => {
                let dx = (i as f64 + 0.5) * 2. / w as f64 - 1.;
                let dy = (j as f64 + 0.5) * 2. / h as f64 - 1.;
                (1. - dx * dx - dy * dy) * 40.
            }
            "chroma" => {
                let d = (0..3)
                    .map(|s| (k[s] as f64 - p[s] as f64).powi(2))
                    .sum::<f64>()
                    .sqrt();
                (d - c.tolerance) / 28.
            }
            _ => 1.,
        };
        p[3] = (p[3] as f64 * alpha.clamp(0., 1.)) as u8;
    }
    out
}
pub fn layer_png(p: &Project, id: &str, t: i64, path: &std::path::Path) -> Result<()> {
    p.protect(path)?;
    anyhow::ensure!(ext(path) == "png", "透明图层需要 PNG");
    let c = p.clip(id)?;
    if c.applies(t) && let Some(layer)=c.slot.as_ref().and_then(|s|s.recovered()) {
        let mut data=std::io::Cursor::new(vec![]);
        layer.artwork().write_to(&mut data,image::ImageFormat::Png)?;
        return atomic(path,&data.into_inner());
    }
    anyhow::ensure!(
        c.kind == "cutout" && c.applies(t),
        "选中的抠像层在此帧不可用"
    );
    if p.managed() {
        let im = Renderer::default().alpha16(p, c, t, false)?;
        let mut data = std::io::Cursor::new(vec![]);
        im.write_to(&mut data, image::ImageFormat::Png)?;
        return atomic(path, &data.into_inner());
    }
    let src = Media::default().source(p, c, t)?;
    let mut im = cut(&src, c, t);
    crate::lift::substitute(p, c, t, &mut im, &mut Media::default())?;
    crate::surface::Cache::default().mounted(p, c, t, &src, &mut im, None, None)?;
    adjust(&mut im, c);
    // Also remove the discarded RGB values from external PNGs.
    for px in im.pixels_mut() {
        if px[3] == 0 {
            *px = Rgba([0, 0, 0, 0])
        }
    }
    let mut data = std::io::Cursor::new(vec![]);
    im.write_to(&mut data, image::ImageFormat::Png)?;
    atomic(path, &data.into_inner())
}
/// A stable set of layers, with up to two independently decoded sources.
struct Inputs<'a> {
    layers: Vec<&'a Clip>,
    frames: std::vec::IntoIter<RgbaImage>,
    t: i64,
    original: bool,
}
fn layers(p: &Project, t: i64, original: bool) -> Vec<&Clip> {
    let mut layers = p
        .clips
        .iter()
        .filter(|c| {
            c.applies(t)
                && !c.hidden
                && !(original && c.kind == "cutout")
                && crate::lift::foreground(c, t)
        })
        .collect::<Vec<_>>();
    // The incoming layer dissolves over the outgoing plate, regardless
    // of import order. Do not mutate order in the editable project.
    layers.sort_by_key(|c| (c.track, !(c.mix_out > 0 && t >= c.end() - c.mix_out)));
    layers.retain(|c| !c.visual() || p.asset(&c.asset).is_ok_and(|a| a.online()));
    layers
}
fn prepare<'a>(media: &mut Media, p: &'a Project, t: i64, original: bool) -> Result<Inputs<'a>> {
    media.release_inactive(p, t);
    let layers = layers(p, t, original);
    let mut sources = layers.iter().copied().filter(|c| c.visual());
    let frames = match (sources.next(), sources.next()) {
        (Some(a), Some(b)) => Vec::from(media.pair(p, a, b, t)?),
        (Some(a), None) => vec![media.take_source(p, a, t)?],
        _ => vec![],
    };
    Ok(Inputs {
        layers,
        frames: frames.into_iter(),
        t,
        original,
    })
}
struct LabelEntry {
    text: Label,
    linear: Option<std::sync::Arc<crate::linear::Native>>,
}
type TypingKey = (
    String,
    i64,
    (u32, u32),
    String,
    Vec<Option<(u64, std::time::SystemTime)>>,
);
#[derive(Default)]
pub struct Renderer {
    pub(crate) proofs: crate::audit::ProofCache,
    typing: Option<(TypingKey, Option<RgbaImage>, Option<Work>)>,
    engine: crate::linear::Engine,
    nested: std::collections::VecDeque<precision::Tile>,
    layer_drag: Option<precision::Drag>,
    work: Option<Work>,
    gpu: crate::gpu::Accelerator,
    media: Media,
    plates: Media,
    inserts: crate::linear::Sources,
    canvas: Option<std::sync::Arc<crate::linear::Native>>,
    clean: crate::retouch::Reference,
    charts: crate::surface::Cache,
    relief: crate::lift::Cache,
    sequential: bool,
    erase_only: Option<String>,
    labels: HashMap<String, LabelEntry>,
}
impl Renderer {
    /// Reference for checking the SDR display path without sharing its
    /// transform shader. Colour-managed projects use their own engine.
    pub fn sdr_reference() -> Self {
        Self {
            gpu: crate::gpu::Accelerator::software(),
            ..Default::default()
        }
    }

    /// Graded straight alpha in source space for the edge inspector. Reuse
    /// the preview cursor, including the previously decoded image on sliders.
    pub fn lift_view(&mut self, p: &Project, c: &Clip, t: i64, view: &str) -> Result<RgbaImage> {
        crate::lift::inspect(p, c, t, view, &mut self.media)
    }
}
/// Lifetime of one mesh dialog. The full timeline renderer may be busy
/// compositing several layers when a user jumps directly to a weak frame.
#[derive(Default)]
pub struct SurfacePreview {
    media: Media,
    charts: crate::surface::Cache,
}
impl SurfacePreview {
    /// First response includes a lossless backdrop for pan and zoom.
    /// All subsequent gestures and compare modes send only this surface.
    pub fn surface_detail(
        &mut self,
        p: &Project,
        c: &Clip,
        t: i64,
        mode: &str,
        background: bool,
    ) -> Result<Vec<u8>> {
        let src = self.media.source(p, p.clip(&c.parent)?, t)?;
        let tile = self.charts.detail(p, c, &src, t, mode)?;
        let [x, y] = tile.xy;
        let mut raw =
            Vec::with_capacity(24 + tile.image.len() + if background { src.len() } else { 0 });
        for v in [
            src.width(),
            src.height(),
            x,
            y,
            tile.image.width(),
            tile.image.height(),
        ] {
            raw.extend(v.to_le_bytes());
        }
        raw.extend_from_slice(tile.image.as_raw());
        if background {
            raw.extend_from_slice(src.as_raw());
        }
        Ok(raw)
    }
}
impl Renderer {
    /// Source-space tools use the raw frame at the edit clock, not the
    /// rendered canvas or the nearest proxy. Retain the presentation cursor.
    pub fn source_view(
        &mut self,
        p: &Project,
        c: &Clip,
        t: i64,
    ) -> Result<std::sync::Arc<RgbaImage>> {
        let a = p.asset(&c.asset)?;
        let (w, h) = crate::media::fit(p, a);
        let k = (1280. / w.max(h) as f64).min(1.);
        self.media.get(
            &c.id,
            a,
            c.local(t),
            p.rate(),
            ((w as f64 * k).round() as u32).max(1),
            ((h as f64 * k).round() as u32).max(1),
        )
    }
    /// Isolate this particular repair before camera, grade and compositing.
    /// The brush and the preview share the very same exposure and UV space.
    pub(crate) fn patch_view(
        &mut self, p:&Project, c:&Clip, t:i64, raw:&RgbaImage,
    ) -> Result<RgbaImage> {
        let parent=p.clip(&c.parent)?;
        let mut out=raw.clone();
        if c.applies(t) {
            self.finish_source(p,parent,&[c],t,&mut out,&mut HashMap::new(),
                &mut Vec::new(),None,None)?;
        }
        Ok(out)
    }
    pub(crate) fn patch_plate(&mut self,p:&Project,c:&Clip,t:i64) -> Result<std::sync::Arc<RgbaImage>> {
        self.media.source(p,p.clip(&c.parent)?,t)
    }
    pub fn artboard(
        &mut self, p: &Project, c: &Clip, t: i64, mode: &str, bound: u32,
    ) -> Result<crate::surface::art::View> {
        anyhow::ensure!(c.plane.is_some() && c.applies(t), "这一帧没有四角跟踪结果");
        anyhow::ensure!((32..=2048).contains(&bound), "正视图长边范围为 32–2048 像素");
        if mode == "estimates" {
            return crate::surface::art::estimates(c, t, bound);
        }
        if mode == "layers" {
            return crate::surface::art::view(&mut self.charts, p, c, t, mode, bound, None);
        }
        if mode == "shotOcclusion" {
            let hit = c.plane.as_ref().and_then(|a| a.sample(c, t))
                .context("当前帧没有平面跟踪结果")?;
            let mut image = self.surface_view(p, c, t, "occlusion")?;
            let (w, h) = image.dimensions();
            let edge = w.max(h);
            if edge > bound {
                let size = |v: u32| ((v * bound + edge / 2) / edge).max(1);
                image = crate::preview::resize(&image, size(w), size(h));
            }
            let info = serde_json::json!({
                "id":c.id, "frame":t, "mode":mode, "size":image.dimensions(),
                "sourceSize":[w,h], "quad":hit.q, "score":hit.score
            });
            return Ok(crate::surface::art::View { info, image });
        }
        let raw = self.patch_plate(p, c, t)?;
        let picture = match mode {
            "source" => None,
            "result" if crate::bend::attachment(c).is_none() => Some(self.patch_view(p, c, t, &raw)?),
            "result" => Some(self.surface_view(p, c, t, "")?),
            "erase" | "mask" | "occlusion" => Some(self.surface_view(p, c, t, mode)?),
            _ => anyhow::bail!("未知正视图模式"),
        };
        crate::surface::art::view(&mut self.charts, p, c, t, mode, bound, Some(picture.as_ref().unwrap_or(&raw)))
    }
    pub fn surface_view(&mut self, p: &Project, c: &Clip, t: i64, mode: &str) -> Result<RgbaImage> {
        let src = self.media.source(p, p.clip(&c.parent)?, t)?;
        let mut out = (*src).clone();
        if mode != "source" {
            self.charts
                .apply(p, c, &mut out, t, mode, None, None, None)?;
            crate::shield::preview(p, c, t, &src, &mut out, [0, 0], mode)?;
        }
        Ok(out)
    }
    pub fn matte_view(&mut self, p: &Project, c: &Clip, t: i64) -> Result<RgbaImage> {
        anyhow::ensure!(c.kind == "cutout" && c.applies(t), "本帧没有主体轮廓");
        if p.managed() {
            return Ok(crate::linear::proxy(&self.alpha16(p, c, t, false)?));
        }
        let src = self.media.source(p, c, t)?;
        let mut im = cut(&src, c, t);
        crate::lift::substitute(p, c, t, &mut im, &mut self.plates)?;
        self.charts.mounted(p, c, t, &src, &mut im, None, None)?;
        adjust(&mut im, c);
        Ok(im)
    }
    /// Only while the pointer is moving. Prefer the requested sample; if
    /// cold, look a few ticks back along the gesture for a single *common*
    /// native presentation across all active cameras. Never cross a cut,
    /// change a retime or substitute an independently cached layer.
    pub fn scrub_time(&self, p: &Project, t: i64, from: i64) -> i64 {
        let distance = from.abs_diff(t);
        if distance < 2
            || p.clips
                .iter()
                .any(|c| c.nested() || c.kind == "patch" || c.kind == "cutout")
        {
            return t;
        }
        let mut active = Vec::new();
        let rate = p.rate();
        let managed = p.managed();
        for c in p
            .clips
            .iter()
            .filter(|c| c.visual() && c.kind == "video" && !c.hidden)
        {
            let Ok(a) = p.asset(&c.asset) else { return t };
            if c.read_at(t).is_some() || !c.applies(t) || crate::proxy::status(a) {
                return t;
            }
            let session = if managed {
                self.engine.sources.active_stream(a, c)
            } else {
                self.media.active_stream(a, c, rate)
            };
            let Some(session) = session else { return t };
            active.push((c, session));
        }
        if active.is_empty() {
            return t;
        }
        let n = (rate.hz() * 0.11).round().clamp(1., 4.) as i64;
        for i in 0..=n {
            if i as u64 >= distance {
                break;
            }
            let at = if from < t { t - i } else { t + i };
            if active
                .iter()
                .all(|(c, s)| c.applies(at) && s.scrub_ready(c.local(at), rate))
            {
                return at;
            }
        }
        t
    }
    pub fn backfill(&mut self, epoch: &std::sync::atomic::AtomicU64, id: u64) {
        self.media.backfill(epoch, id);
        self.engine.sources.backfill(epoch, id)
    }
    /// Ordinary timeline seeks only. Playback can resume from the native frames.
    pub fn timeline_frame(
        &mut self,
        p: &Project,
        t: i64,
        original: bool,
        size: (u32, u32),
        dragging: bool,
    ) -> Result<RgbaImage> {
        self.media.ticket.scrub(dragging);
        let image = self.display_frame(p, t, original, size.0, size.1)?;
        if !dragging && !p.managed() {
            self.media.prime_scrub(p, t);
        }
        Ok(image)
    }
    fn set_tickets(&mut self, live: crate::av::Ticket, auxiliary: crate::av::Ticket) {
        self.media.ticket = live.clone();
        self.engine.sources.ticket = live;
        // Reference positions are not playhead stops. Honour cancellation,
        // without collecting seek history for every donor or clean plate.
        self.plates.ticket = auxiliary.clone();
        self.clean.source.ticket = auxiliary.clone();
        self.inserts.ticket = auxiliary.clone();
        self.relief.1.ticket = auxiliary.clone();
        self.charts.artwork.decoders.media.ticket = auxiliary.clone();
        self.charts.artwork.decoders.native.ticket = auxiliary.clone();
        self.charts.plates.ticket = auxiliary;
    }
    pub fn interactive<T>(
        &mut self,
        watch: &crate::av::Superseded,
        id: u64,
        settled: bool,
        f: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<T> {
        self.set_tickets(watch.watch(id, settled), watch.auxiliary(id));
        let result = if self.media.ticket.expired() {
            Err(anyhow::anyhow!("画布已跳到新位置"))
        } else {
            f(self)
        };
        self.set_tickets(Default::default(), Default::default());
        result
    }
    pub(crate) fn linear() -> Self {
        Self {
            media: Media::linear(),
            sequential: true,
            ..Default::default()
        }
    }
    fn print(&mut self, dst: &mut RgbaImage, c: &Clip, t: i64, cx: f64, cy: f64) -> Result<()> {
        self.print_to(dst, c, c, t, cx, cy, None)
    }
    fn print_to(
        &mut self,
        dst: &mut RgbaImage,
        style: &Clip,
        c: &Clip,
        t: i64,
        cx: f64,
        cy: f64,
        film: Option<&mut crate::linear::Film>,
    ) -> Result<()> {
        if let Some((label, (x, y))) =
            self.label(style, c, t, cx, cy, dst.dimensions(), film.is_some())?
        {
            if film.is_some()
                && let Some(im) = &label.linear
            {
                let view = crate::linear::Space::new(crate::grade::Input::Srgb).frame(im);
                let read = |u, v| view.sample(u, v);
                draw_sampled(
                    dst,
                    &label.text.bitmap,
                    c,
                    t,
                    x,
                    y,
                    false,
                    film,
                    Some(Sampler::Native(im.dimensions(), &read)),
                )
            } else {
                draw_to(dst, &label.text.bitmap, c, t, x, y, false, film)
            }
        }
        Ok(())
    }
    fn label(
        &mut self,
        c: &Clip,
        pose: &Clip,
        t: i64,
        cx: f64,
        cy: f64,
        canvas: (u32, u32),
        managed: bool,
    ) -> Result<Option<(&mut LabelEntry, (f64, f64))>> {
        if c.text.is_empty() {
            return Ok(None);
        }
        if self.labels.len() > 60
            || self
                .labels
                .values()
                .map(|l| {
                    l.text.bitmap.as_raw().capacity() + l.linear.as_ref().map_or(0, |n| n.bytes())
                })
                .sum::<usize>()
                > 48 << 20
        {
            self.labels.clear();
        }
        let area = crate::compose::room(c, canvas);
        let mut key = crate::compose::canvas_key(c, area);
        let effect = crate::cue::effect_key(c, t);
        if let Some(k) = &effect {
            key.push_str(k);
            if managed {
                key.push_str(":scene")
            }
        }
        if !self.labels.contains_key(&key) {
            let mut text = crate::letters::on_canvas(c, area)?;
            let mut linear = None;
            if effect.is_some() {
                let page = crate::compose::canvas(c, area)?;
                if managed {
                    let motion =
                        crate::cue::Motion::new(c, t, Some(&page), 1., text.bitmap.dimensions());
                    linear = Some(std::sync::Arc::new(motion.title(&text.bitmap)));
                } else {
                    crate::cue::animate_bitmap(&mut text.bitmap, c, t, Some(&page), 1.)
                }
            }
            self.labels.insert(key.clone(), LabelEntry { text, linear });
        }
        let label = self.labels.get_mut(&key).unwrap();
        let anchor = match c.align.as_str() {
            "left" => -0.5,
            "right" => 0.5,
            _ => 0.0,
        };
        let delta = anchor * (c.width - label.text.advance) * pose.val("scale", t);
        let theta = pose.val("angle", t).to_radians();
        Ok(Some((
            label,
            (cx + delta * theta.cos(), cy + delta * theta.sin()),
        )))
    }
    pub fn frame(&mut self, p: &Project, t: i64, original: bool) -> Result<RgbaImage> {
        self.layer_drag = None;
        self.typing = None;
        if p.managed() {
            return self.monitor(p, t, original);
        }
        let input = prepare(&mut self.media, p, t, original)?;
        self.composite(p, input)
    }
    /// Show the actual repaired plate under one label in its normal stack.
    /// Keep its shaped page intact so a partial-word mask stays partial.
    pub fn erased_frame(&mut self, p: &Project, t: i64, id: &str) -> Result<RgbaImage> {
        self.erase_only = Some(id.to_owned());
        let frame = self.frame(p, t, false);
        self.erase_only = None;
        frame
    }
    /// Compare a patch against its own stack. The removed patch has no
    /// decoder, so all three SDR passes can share the same decoded inputs.
    /// Consume each canvas before composing the next one.
    pub(crate) fn inspect_patch<T>(
        &mut self,
        p: &Project,
        before: &Project,
        t: i64,
        id: &str,
        read: impl Fn(&RgbaImage) -> T,
    ) -> Result<[T; 3]> {
        if p.managed() {
            return Ok([
                read(&self.frame(before, t, false)?),
                read(&self.erased_frame(p, t, id)?),
                read(&self.frame(p, t, false)?),
            ]);
        }
        let input = prepare(&mut self.media, p, t, false)?;
        let copy = |layers| Inputs {
            layers,
            frames: input.frames.clone(),
            t,
            original: false,
        };
        let raw = read(&self.composite(before, copy(layers(before, t, false)))?);
        self.erase_only = Some(id.to_owned());
        let erased = self.composite(p, copy(input.layers.clone()));
        self.erase_only = None;
        let clean = read(&erased?);
        Ok([raw, clean, read(&self.composite(p, input)?)])
    }
    fn overlay(
        &mut self,
        p: &Project,
        a: &Clip,
        t: i64,
        im: &mut RgbaImage,
        tile: Option<crate::template::Piece>,
        film: Option<&mut crate::linear::Film>,
    ) -> Result<()> {
        if self.erase_only.as_deref() == Some(a.id.as_str()) {
            return Ok(());
        }
        if let Some(tile) = tile {
            crate::template::draw_original(im, a, t, &tile, film);
            return Ok(());
        }
        let slot = a.slot.as_ref();
        if a.captured() && slot.is_some_and(|s| s.role == "mark" && s.replacement.is_empty()) {
            return crate::cue::mark(a, t, im, film);
        }
        if slot.is_some_and(|s| s.window()) {
            crate::template::paint(p, a, t, im, &mut self.plates, film, &mut self.inserts)?;
            return Ok(());
        }
        let hit = a.word_pose(t);
        let dock = a.slot.as_ref().and_then(|s| s.dock);
        let [iw, ih] = dock.map_or([im.width(), im.height()], |d| d.size);
        let [cx, cy] =
            if a.finish.is_some() || a.type_track.is_some() || hit.tilt != 0. || dock.is_some() {
                hit.center(iw, ih)
            } else {
                let [l, u, w, h] = pixels(im, a.region(t));
                [l as f64 + w as f64 / 2., u as f64 + h as f64 / 2.]
            };
        if a.type_track.is_none() && hit.tilt == 0. && dock.is_none() {
            return self.print_to(im, a, a, t, cx + a.val("x", t), cy + a.val("y", t), film);
        }
        let (si, co) = hit.tilt.to_radians().sin_cos();
        let (x, y) = (a.val("x", t) * hit.zoom, a.val("y", t) * hit.zoom);
        let mut label = a.clone();
        label.angle = a.base_val("angle", t) + hit.tilt;
        label.scale = a.base_val("scale", t) * hit.zoom;
        label.keys.remove("angle");
        label.keys.remove("scale");
        let (mut x, mut y) = (cx + co * x - si * y, cy + si * x + co * y);
        if let Some(d) = dock {
            x = d.x + x * d.zoom;
            y = d.y + y * d.zoom;
            crate::compose::resize(&mut label, d.zoom);
        }
        // Fit and erase from the same authored text. A tracked tilt or
        // zoom only transforms the result, never the set of kept glyphs.
        let style = if dock.is_some() { &label } else { a };
        self.print_to(im, style, &label, t, x, y, film)
    }
    fn finish_source<'a>(
        &mut self,
        p: &'a Project,
        c: &'a Clip,
        layers: &[&'a Clip],
        t: i64,
        im: &mut RgbaImage,
        shades: &mut HashMap<&'a str, crate::lift::Shade>,
        docked: &mut Vec<(&'a Clip, Option<crate::template::Piece>)>,
        mut wide: Option<&mut crate::linear::Film>,
        native: Option<&crate::linear::Native>,
    ) -> Result<()> {
        // An earlier stamp, decal or lift must never feed the next sample.
        // Managed compositing borrows the original high-bit-depth plate.
        let raw = (native.is_none()
            && (c.touch.as_ref().is_some_and(|s| s.live())
                || layers
                    .iter()
                    .any(|q| q.parent == c.id && q.touch.as_ref().is_some_and(|s| s.live()))))
        .then(|| im.clone());
        if matches!(c.kind.as_str(), "video" | "image") {
            for item in &p.clips {
                if !item.hidden
                    && crate::lift::belongs(c, item, t)
                    && let Some(s) = crate::lift::apply(
                        p,
                        item,
                        t,
                        im,
                        "clean",
                        (wide.is_some() || !self.sequential || self.work.is_some())
                            .then_some(&mut self.relief),
                        wide.as_deref_mut().map(|f| (c, f)),
                    )?
                {
                    shades.insert(&item.id, s);
                }
            }
        }
        // Finish all source-space repairs before writing new ink.
        // A moved icon must not become a donor for the next line.
        let mut changed = crate::template::paint(
            p,
            c,
            t,
            im,
            &mut self.plates,
            wide.as_deref_mut(),
            &mut self.inserts,
        )?;
        if c.kind != "cutout" && c.touch.is_some() {
            self.charts
                .repair(p, c, t, im, wide.as_deref_mut(), raw.as_ref(), native)?
        }
        let mut post = Vec::new();
        let mut children = layers
            .iter()
            .copied()
            .filter(|a| a.parent == c.id && crate::bend::attachment(a).is_none())
            .collect::<Vec<_>>();
        children.sort_by_key(|a| {
            if a.slot.as_ref().is_some_and(|s| s.role == "shot") {
                (0, a.start)
            } else {
                (1, a.track)
            }
        });
        for a in children {
            if !changed && crate::template::uses_original(a) {
                continue;
            }
            // Read the current plate immediately before this repair. The
            // deferred artwork gets a fresh capture after lower artwork.
            let mut protected = if !changed && a.shield.is_some() {
                crate::shield::capture(p, a, c, t, im, wide.as_deref())
            } else {
                None
            };
            if a.captured() {
                if !changed
                    && a.slot.as_ref().is_some_and(|s| {
                        s.role == "mark"
                            && !s.suppressed
                            && s.replacement.is_empty()
                            && s.dock.is_none()
                    })
                    && a.cue.as_ref().is_some_and(|q| !q.touched)
                    && a.base_val("x", t) == 0.
                    && a.base_val("y", t) == 0.
                    && a.base_val("angle", t) == 0.
                    && a.base_val("opacity", t) == 1.
                    && a.base_val("scale", t) == 1.
                    && a.fade(t) == 1.
                {
                    continue;
                }
                if !changed {
                    self.restore(p, c, a, t, im, wide.as_deref_mut(), &[])?;
                    if let Some(mask) = protected {
                        mask.restore(im, wide.as_deref_mut());
                    }
                }
                if !a.slot.as_ref().is_some_and(|s| s.suppressed) && !crate::cue::occluded(a, t) {
                    post.push((a, None))
                }
                continue;
            }
            let mut tile = None;
            let guard = if !changed && a.ink_support.is_some() {
                crate::retouch::foreground::detect(im, a, t)
            } else {
                Default::default()
            };
            let foreground = guard.capture(im, wide.as_deref());
            if let Some(s) = &a.slot
                && s.window()
            {
                if s.role == "shot" {
                    changed |= crate::template::paint(
                        p,
                        a,
                        t,
                        im,
                        &mut self.plates,
                        wide.as_deref_mut(),
                        &mut self.inserts,
                    )?;
                    continue;
                }
                if !changed && s.bottom.is_some() {
                    tile = crate::template::recover(
                        p,
                        c,
                        a,
                        t,
                        im,
                        (wide.is_some() || !self.sequential || self.work.is_some())
                            .then_some(&mut self.relief),
                        wide.as_deref_mut(),
                    )?;
                }
                if let Some(layer) = s.recovered() {
                    let original = s.replacement.is_empty() && !s.suppressed;
                    if !changed {
                        if original && s.dock.is_none()
                            && a.val("x",t)==0. && a.val("y",t)==0.
                            && a.val("angle",t)==0. && a.val("scale",t)==1.
                            && a.val("opacity",t)*a.fade(t)==1. {
                            continue;
                        }
                        s.undo_ink(im,a,t,wide.as_deref_mut());
                    }
                    if original && a.val("opacity",t)*a.fade(t)>0. {
                        let size=s.dock.map_or(im.dimensions(),|d|(d.size[0],d.size[1]));
                        tile=Some(layer.piece(size,a,t));
                    }
                } else if !changed && s.role == "mark" && s.bottom.is_none() {
                    if s.replacement.is_empty() && !s.suppressed {
                        if s.dock.is_some()
                            || a.val("x", t) != 0.
                            || a.val("y", t) != 0.
                            || a.val("angle", t) != 0.
                            || a.val("scale", t) != 1.
                        {
                            tile =
                                Some(crate::template::extract_mark(im, a, t, wide.as_deref_mut()))
                        } else {
                            continue;
                        }
                    } else {
                        if !s.undo_ink(im, a, t, wide.as_deref_mut()) {
                            self.restore(p, c, a, t, im, wide.as_deref_mut(), &[])?;
                        }
                    }
                }
            } else if a.plane.is_some() {
                let view = if self.erase_only.as_deref() == Some(a.id.as_str()) { "erase" } else { "" };
                self.charts
                    .apply(p, a, im, t, view, wide.as_deref_mut(), raw.as_ref(), native)?;
                if let Some(mask) = protected {
                    mask.restore(im, wide.as_deref_mut());
                }
                continue;
            } else if !changed
                && !self.restore(p, c, a, t, im, wide.as_deref_mut(), &guard.pixels)?
            {
                continue;
            }
            if a.slot.is_some()
                && let Some(mask) = protected.take()
            {
                mask.restore(im, wide.as_deref_mut());
            }
            if a.slot.as_ref().is_some_and(|s| s.suppressed) {
                continue;
            }
            if a.slot.is_some() {
                post.push((a, tile))
            } else {
                self.overlay(p, a, t, im, None, wide.as_deref_mut())?;
                if let Some(guard) = foreground {
                    guard.restore(im, wide.as_deref_mut());
                }
                if let Some(mask) = protected {
                    mask.restore(im, wide.as_deref_mut());
                }
            }
        }
        for (a, tile) in post {
            if a.slot.as_ref().is_some_and(|s| s.dock.is_some()) {
                docked.push((a, tile))
            } else {
                let protected = if !changed && a.shield.is_some() {
                    crate::shield::capture(p, a, c, t, im, wide.as_deref())
                } else {
                    None
                };
                let fg = crate::cue::Occlusion::capture(im, a, t, wide.as_deref());
                self.overlay(p, a, t, im, tile, wide.as_deref_mut())?;
                if let Some(fg) = fg {
                    fg.restore(im, wide.as_deref_mut())
                }
                if let Some(mask) = protected {
                    mask.restore(im, wide.as_deref_mut());
                }
            }
        }
        if matches!(c.kind.as_str(), "video" | "image")
            && c.touch.as_ref().is_some_and(|s| s.clips())
        {
            let (w, h) = im.dimensions();
            if let Some(a) = crate::touch::mask(c, t, (w, h), [0, 0, w, h], None) {
                if let Some(v) = wide {
                    v.clip(im, |x, y| a.at(x, y))
                } else {
                    for (x, y, px) in im.enumerate_pixels_mut() {
                        px[3] = (px[3] as f32 * a.at(x, y) + 0.5) as u8
                    }
                }
            }
        }
        Ok(())
    }
    fn composite(&mut self, p: &Project, input: Inputs<'_>) -> Result<RgbaImage> {
        self.composite_onto(p, input, None, false, None)
    }
    fn composite_onto(
        &mut self,
        p: &Project,
        input: Inputs<'_>,
        mut output: Option<RgbaImage>,
        alpha: bool,
        display: Option<(u32, u32)>,
    ) -> Result<RgbaImage> {
        let Inputs {
            layers,
            mut frames,
            t,
            original,
        } = input;
        self.plates.release_inactive(p, t);
        let black = || {
            RgbaImage::from_pixel(
                p.width,
                p.height,
                Rgba([0, 0, 0, if alpha { 0 } else { 255 }]),
            )
        };
        let mut shades: HashMap<&str, crate::lift::Shade> = HashMap::new();
        // Patches are composited in source space and can be ordered above
        // their video. Only actual canvas draws require a full readback.
        let last_draw = display.and_then(|_| {
            layers.iter().rposition(|c| {
                c.visual() || c.nested() || (!original && c.lettering() && c.kind != "patch")
            })
        });
        for (index, c) in layers.iter().enumerate() {
            anyhow::ensure!(!self.media.ticket.expired(), "画布已跳到新位置");
            let (mut x, mut y) = (c.val("x", t), c.val("y", t));
            if c.nested() {
                if c.direct_reel(p, t, original) {
                    let (q, f) = p.local_frame(c, t)?;
                    let input = prepare(&mut self.media, &q, f, original)?;
                    output = Some(self.composite_onto(&q, input, output, alpha, None)?);
                } else {
                    let (precision::Surface::Byte(mut tile), _) =
                        self.submix_image(p, c, t, original, false)?
                    else {
                        unreachable!()
                    };
                    if !original {
                        if c.brightness != 0. || c.contrast != 1. || c.saturation != 1. {
                            adjust(std::sync::Arc::make_mut(&mut tile), c)
                        }
                        if c.halo > 0. || c.mask != "rect" || c.rect != [0., 0., 1., 1.] {
                            let (w, h) = tile.dimensions();
                            let [u, v, r, s] = c.rect;
                            let (rx, ry) = (w as f64 * r * 0.5, h as f64 * s * 0.5);
                            let (cx, cy) = (u * w as f64 + rx, v * h as f64 + ry);
                            std::sync::Arc::make_mut(&mut tile)
                                .as_mut()
                                .par_chunks_exact_mut(w as usize * 4)
                                .enumerate()
                                .for_each(|(j, line)| {
                                    for (i, pix) in line.chunks_exact_mut(4).enumerate() {
                                        let (dx, dy) = (
                                            (i as f64 + 0.5 - cx).abs(),
                                            (j as f64 + 0.5 - cy).abs(),
                                        );
                                        let d = if c.mask == "ellipse" {
                                            (1. - (dx / rx).hypot(dy / ry)) * rx.min(ry)
                                        } else {
                                            (rx - dx).min(ry - dy)
                                        };
                                        pix[3] = (pix[3] as f64
                                            * ((d + 0.5) / (1. + c.halo)).clamp(0., 1.)
                                            + 0.5)
                                            as u8;
                                    }
                                });
                        }
                    }
                    draw(output.get_or_insert_with(black), &tile, c, t, x, y, false);
                }
            } else if c.visual() {
                let src = if let Some(im) = frames.next() {
                    im
                } else {
                    self.media.take_source(p, c, t)?
                };
                let mut docked = Vec::new();
                let mut shield = None;
                let mut im = if c.kind == "cutout" {
                    (x, y) = crate::coords::subject_center(src.dimensions(), c, t);
                    shield = output
                        .as_ref()
                        .and_then(|bg| crate::lift::Shield::capture(p, c, t, &src, bg));
                    let mut matte = cut(&src, c, t);
                    crate::lift::substitute(p, c, t, &mut matte, &mut self.plates)?;
                    if !original {
                        self.charts.mounted(p, c, t, &src, &mut matte, None, None)?
                    }
                    if let (Some(shade), Some(background)) =
                        (shades.get(c.id.as_str()), output.as_mut())
                    {
                        shade.cast(background, c, t);
                    }
                    matte
                } else {
                    src
                };
                if !original {
                    self.finish_source(
                        p,
                        c,
                        &layers,
                        t,
                        &mut im,
                        &mut shades,
                        &mut docked,
                        None,
                        None,
                    )?;
                    adjust(&mut im, c)
                }
                if output.is_none()
                    && !original
                    && c.camera.as_ref().map_or_else(
                        || c.slot.as_ref().is_some_and(|s| s.adapt),
                        |a| a.padding(c.position(t)),
                    )
                    && im.dimensions() != (p.width, p.height)
                {
                    output = Some(crate::template::backdrop(&im, p.width, p.height));
                }
                let opaque =
                    c.kind == "video" && (original || !c.touch.as_ref().is_some_and(|s| s.clips()));
                if opaque
                    && im.dimensions() == (p.width, p.height)
                    && x == p.width as f64 * 0.5
                    && y == p.height as f64 * 0.5
                    && c.val("scale", t) == 1.
                    && c.val("angle", t) == 0.
                    && c.val("opacity", t) * c.fade(t) >= 1.
                {
                    output = Some(im);
                } else if !alpha
                    && self.gpu.draw(
                        &mut im,
                        output.as_mut(),
                        (p.width, p.height),
                        // Keep full-size pixels available until the last
                        // transform, including any pending CPU overlays.
                        display.filter(|_| {
                            Some(index) == last_draw && docked.is_empty() && shield.is_none()
                        }),
                        c,
                        t,
                        (x, y),
                        None,
                    )
                {
                    if output.is_none() {
                        output = Some(im)
                    }
                } else {
                    draw(output.get_or_insert_with(black), &im, c, t, x, y, opaque)
                }
                if let Some(dst) = output.as_mut() {
                    for (a, tile) in docked {
                        self.overlay(p, a, t, dst, tile, None)?
                    }
                }
                if let (Some(guard), Some(dest)) = (shield, output.as_mut()) {
                    guard.restore(dest)
                }
            } else if !original && c.lettering() && c.kind != "patch" {
                self.print(output.get_or_insert_with(black), c, t, x, y)?
            }
        }
        Ok(output.unwrap_or_else(black))
    }
}
// Lives for exactly one clock tick of a lockstep batch. A hit requires byte
// equality of the full input support, including the alignment and filter apron.
// This permits touching overlays without moving a layer earlier in z-order.
struct Support {
    pixels: RgbaImage,
    native: Option<Vec<crate::linear::local::Pixel>>,
}
impl Support {
    fn read(im: &RgbaImage, wide: Option<&crate::linear::Film>, [x, y, w, h]: [u32; 4]) -> Self {
        Self {
            pixels: imageops::crop_imm(im, x, y, w, h).to_image(),
            native: wide.map(|a| {
                (y..y + h)
                    .flat_map(|j| (x..x + w).map(move |i| a.at(i, j)))
                    .collect()
            }),
        }
    }
    fn matches(
        &self,
        im: &RgbaImage,
        wide: Option<&crate::linear::Film>,
        [x, y, w, h]: [u32; 4],
    ) -> bool {
        // Validate directly against the input rows. No ROI allocation on a hit.
        fn matches_rows<T: PartialEq>(
            src: &[T],
            stride: usize,
            tile: &[T],
            x: usize,
            y: usize,
            n: usize,
        ) -> bool {
            n > 0
                && tile.chunks_exact(n).enumerate().all(|(i, line)| {
                    let pos = (y + i) * stride + x;
                    src.get(pos..pos + n) == Some(line)
                })
        }
        let row = im.width() as usize * 4;
        let (x, y, n) = (x as usize * 4, y as usize, w as usize * 4);
        self.pixels.dimensions() == (w, h)
            && matches_rows(im.as_raw(), row, self.pixels.as_raw(), x, y, n)
            && match (&self.native, wide) {
                (None, None) => true,
                (Some(a), Some(b)) => a.chunks_exact(w as usize).enumerate().all(|(j, r)| {
                    r.iter()
                        .enumerate()
                        .all(|(i, p)| *p == b.at((x / 4 + i) as u32, (j + y) as u32))
                }),
                _ => false,
            }
    }
    fn bytes(&self) -> usize {
        self.pixels.len() + self.native.as_ref().map_or(0, |v| v.len() * 16)
    }
}
enum Restored {
    Tile(Support),
    Ink(crate::retouch::Samples),
}
impl Restored {
    fn bytes(&self) -> usize {
        match self {
            Self::Tile(t) => t.bytes(),
            Self::Ink(f) => f.bytes(),
        }
    }
}
struct Repair {
    before: Support,
    after: Restored,
    clock: (i64, i64, crate::grade::Interpret),
    area: [u32; 4],
    obstacles: Vec<String>,
    ok: bool,
    parent: String,
    clean: crate::retouch::plates::Plan,
    pose: ([f64; 4], f64, f64),
    ink: crate::retouch::EraseInk,
    stamp: Option<std::sync::Arc<crate::template::Stamp>>,
    cue: Option<std::sync::Arc<crate::cue::Cue>>,
}
fn same_ref<T>(a: Option<&std::sync::Arc<T>>, b: Option<&std::sync::Arc<T>>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => std::sync::Arc::ptr_eq(x, y),
        _ => false,
    }
}
#[derive(Default)]
struct Work {
    patches: HashMap<String, Repair>,
    bytes: usize,
    decoding: u128,
    copying: u128,
    composing: u128,
    waiting: u128,
    hits: usize,
    repairs: usize,
    frames: usize,
    sources: usize,
}
impl Renderer {
    fn restore(
        &mut self,
        p: &Project,
        parent: &Clip,
        c: &Clip,
        t: i64,
        im: &mut RgbaImage,
        mut wide: Option<&mut crate::linear::Film>,
        protected: &[(u32, u32, f32)],
    ) -> Result<bool> {
        let stamp = if let Some(cache) = self.work.as_mut()
            && (c.captured() || c.repair == "detail")
        {
            let [x, y, w, h] = if c.captured() {
                let Some(b) = crate::cue::bounds(c, t, im.width(), im.height()) else {
                    return Ok(true);
                };
                b
            } else {
                c.word_pose(t)
                    .axes(im.width(), im.height())
                    .bounds(im.width(), im.height(), 24.)
            };
            let bytes = if wide.is_some() { 20 } else { 4 };
            let cost = bytes + if c.captured() { bytes } else { 24 };
            if cache.bytes + cost * w as usize * h as usize <= (48 << 20) {
                let bounds = [x, y, w, h];
                let clock = (parent.local(t), c.local(t), parent.interpretation());
                let obstacles = if c.captured() {
                    p.clips
                        .iter()
                        .filter(|a| {
                            a.parent == parent.id && a.id != c.id && !a.hidden && a.active(t)
                        })
                        .map(|a| a.id.clone())
                        .collect()
                } else {
                    Vec::new()
                };
                let pose = c.word_pose(t);
                let pose = (pose.rect, pose.zoom, pose.tilt);
                let ink = crate::retouch::EraseInk::at(c, t);
                let clean = crate::retouch::plates::Plan::new(parent, c, t);
                let stamp = crate::template::ink_at(c, t);
                if let Some(hit) = cache.patches.get(&c.id)
                    && hit.area == bounds
                    && hit.clock == clock
                    && hit.obstacles == obstacles
                    && hit.parent == parent.asset
                    && hit.clean == clean
                    && hit.pose == pose
                    && hit.ink == ink
                    && same_ref(hit.stamp.as_ref(), stamp)
                    && same_ref(hit.cue.as_ref(), c.cue.as_ref())
                    && hit.before.matches(im, wide.as_deref(), bounds)
                {
                    match &hit.after {
                        Restored::Tile(tile) => {
                            imageops::replace(im, &tile.pixels, x.into(), y.into());
                            if let (Some(dst), Some(after)) = (wide, &tile.native) {
                                for (j, r) in after.chunks_exact(w as usize).enumerate() {
                                    for (i, &p) in r.iter().enumerate() {
                                        let (u, v) = (x + i as u32, y + j as u32);
                                        if dst.at(u, v) != p {
                                            dst.rows[v as usize].set(u, p)
                                        }
                                    }
                                }
                            }
                        }
                        Restored::Ink(samples) => samples.paint(c, t, im, wide),
                    }
                    cache.hits += 1;
                    return Ok(hit.ok);
                }
                let raw = Support::read(im, wide.as_deref(), bounds);
                Some((
                    bounds,
                    raw,
                    pose,
                    ink,
                    clean,
                    stamp.cloned(),
                    clock,
                    obstacles,
                ))
            } else {
                None
            }
        } else {
            None
        };
        let mut samples = (stamp.is_some() && !c.captured()).then(crate::retouch::Samples::default);
        let ok = if c.captured() {
            crate::cue::erase(
                p,
                parent,
                c,
                t,
                im,
                &mut self.plates,
                wide.as_deref_mut(),
                &mut self.clean.source,
            )?;
            true
        } else if let Some(dst) = wide.as_deref_mut() {
            self.clean
                .restore(p, parent, c, t, im, dst, protected, samples.as_mut())?
        } else {
            let plate = crate::retouch::plates::load(&mut self.plates, p, parent, c, t)?;
            crate::retouch::remember(im, c, t, &plate, protected, samples.as_mut())
        };
        if let Some(cache) = self.work.as_mut() {
            cache.repairs += 1;
            if let Some((bounds, before, pose, ink, clean, stamp, clock, obstacles)) = stamp {
                let after = if let Some(dabs) = samples {
                    Restored::Ink(dabs)
                } else {
                    Restored::Tile(Support::read(im, wide.as_deref(), bounds))
                };
                cache.bytes += before.bytes() + after.bytes();
                let saved = Repair {
                    area: bounds,
                    clock,
                    obstacles,
                    before,
                    after,
                    ok,
                    ink,
                    pose,
                    parent: parent.asset.clone(),
                    clean,
                    stamp,
                    cue: c.cue.clone(),
                };
                if let Some(prev) = cache.patches.insert(c.id.clone(), saved) {
                    cache.bytes -= prev.before.bytes() + prev.after.bytes();
                }
            }
        }
        Ok(ok)
    }
    pub(crate) fn stats(&self) -> serde_json::Value {
        let Some(c) = &self.work else {
            return serde_json::Value::Null;
        };
        serde_json::json!({"frames":c.frames,"sources":c.sources,"decodeUs":c.decoding,"copyUs":c.copying,"compositeUs":c.composing,"queueUs":c.waiting,"repairs":c.repairs,"sharedRepairs":c.hits})
    }
    pub(crate) fn batch_frame(&mut self) {
        let c = self.work.get_or_insert_with(Default::default);
        c.patches.clear();
        c.bytes = 0;
    }
    pub(crate) fn bundle(
        &mut self,
        ps: &[&Project],
        t: i64,
        base: Option<(String, std::sync::Arc<RgbaImage>)>,
        mut push: impl FnMut(usize, Result<std::sync::Arc<RgbaImage>>),
    ) {
        use std::sync::Arc;
        let mut frames: HashMap<_, Arc<RgbaImage>> = HashMap::new();
        for (i, &p) in ps.iter().enumerate() {
            let result = (|| -> Result<Arc<RgbaImage>> {
                let layers = layers(p, t, false);
                let mut inputs = vec![];
                for c in layers.iter().copied().filter(|c| c.visual()) {
                    let key = (&c.asset, c.picture_key(t));
                    let src = if let Some((id, f)) = &base
                        && id == &c.id
                        && ps[0].clip(id).is_ok_and(|a| {
                            a.asset == c.asset && a.picture_key(t) == c.picture_key(t)
                        }) {
                        f.clone()
                    } else if let Some(f) = frames.get(&key) {
                        f.clone()
                    } else {
                        let clock = std::time::Instant::now();
                        let f = self.media.source(p, c, t)?;
                        self.work.as_mut().unwrap().decoding += clock.elapsed().as_micros();
                        self.work.as_mut().unwrap().sources += 1;
                        if frames.len() < 3 {
                            frames.insert(key, f.clone());
                        }
                        f
                    };
                    let clock = std::time::Instant::now();
                    inputs.push((*src).clone());
                    self.work.as_mut().unwrap().copying += clock.elapsed().as_micros();
                }
                let clock = std::time::Instant::now();
                let frame = Arc::new(self.composite(
                    p,
                    Inputs {
                        layers,
                        frames: inputs.into_iter(),
                        t,
                        original: false,
                    },
                )?);
                self.work.as_mut().unwrap().composing += clock.elapsed().as_micros();
                self.work.as_mut().unwrap().frames += 1;
                Ok(frame)
            })();
            let clock = std::time::Instant::now();
            push(i, result);
            self.work.as_mut().unwrap().waiting += clock.elapsed().as_micros();
        }
    }
}

/// A transparent frame has exactly the same scale, centre, fades and grading
/// as the project preview. Gaps consume a blank PNG to preserve timing.
pub fn transparent_frame(p: &Project, c: &Clip, t: i64, media: &mut Media) -> Result<RgbaImage> {
    transparent_cached(p, c, t, media, &mut crate::surface::Cache::default())
}
fn transparent_cached(
    p: &Project,
    c: &Clip,
    t: i64,
    media: &mut Media,
    charts: &mut crate::surface::Cache,
) -> Result<RgbaImage> {
    if p.managed() {
        return Ok(crate::linear::proxy(
            &Renderer::default().alpha16(p, c, t, true)?,
        ));
    }
    let mut out = RgbaImage::new(p.width, p.height);
    if c.applies(t) {
        let src = media.source(p, c, t)?;
        let (x, y) = crate::coords::subject_center(src.dimensions(), c, t);
        let mut im = cut(&src, c, t);
        crate::lift::substitute(p, c, t, &mut im, media)?;
        charts.mounted(p, c, t, &src, &mut im, None, None)?;
        adjust(&mut im, c);
        draw(&mut out, &im, c, t, x, y, false);
    }
    Ok(out)
}
pub fn sequence(
    p: &Project,
    id: &str,
    range: Option<[i64; 2]>,
    dir: &std::path::Path,
    mut update: impl FnMut(f64) -> Result<()>,
) -> Result<serde_json::Value> {
    use anyhow::{Context, ensure};
    use image::{ImageEncoder, codecs::png::*};
    use std::{
        fs,
        io::{BufWriter, Write},
    };
    let c = p.clip(id)?;
    let [start, end] = range.unwrap_or([c.start, c.end()]);
    ensure!(
        c.kind == "cutout" && start < end && start >= c.start && end <= c.end(),
        "请在抠像层内选择有效区间"
    );
    let dir = canonical(dir)?;
    ensure!(!dir.try_exists()?, "序列需要一个新的目录，请更换名称");
    let tmp = dir.with_file_name(format!(".fw-{}.partial", uid()));
    fs::create_dir(&tmp).context("无法创建临时序列目录")?;
    let mut media = Media::default();
    let mut precision = p.managed().then(Renderer::linear);
    let mut charts = crate::surface::Cache::default();
    let result = (|| {
        for t in start..end {
            update((t - start) as f64 / (end - start) as f64)?;
            let mut out = BufWriter::new(fs::File::create_new(tmp.join(format!("{t:06}.png")))?);
            let enc =
                PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::Sub);
            if let Some(r) = &mut precision {
                use image::EncodableLayout;
                let im = r.alpha16(p, c, t, true)?;
                enc.write_image(
                    im.as_raw().as_bytes(),
                    p.width,
                    p.height,
                    image::ExtendedColorType::Rgba16,
                )?;
            } else {
                let frame = transparent_cached(p, c, t, &mut media, &mut charts)?;
                enc.write_image(
                    frame.as_raw(),
                    p.width,
                    p.height,
                    image::ExtendedColorType::Rgba8,
                )?;
            }
            out.flush()?;
        }
        let info = serde_json::json!({"start":start,"end":end,"frames":end-start,"fps":p.fps,"frameRate":p.rate(),"width":p.width,"height":p.height,"pattern":"%06d.png","alpha":"straight","depth":if precision.is_some(){16}else{8},"id":c.id});
        fs::write(tmp.join("sequence.json"), serde_json::to_vec_pretty(&info)?)?;
        update(1.)?;
        fs::rename(&tmp, &dir).context("保存透明序列失败")?;
        Ok(info)
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&tmp);
    }
    result
}

#[cfg(test)]
mod lift_tests {
    use super::*;
    // Compares complete rendering of an interactive drag, excluding
    // terminal IO and JPEG encode. Supply a local, analyzed test fixture.
    #[test]
    #[ignore]
    fn stationary_playhead_drag() -> Result<()> {
        use std::time::Instant;
        let path = std::path::PathBuf::from(std::env::var("FW_LIFT_TEST")?);
        let mut p = Project::load(&path)?;
        let i = p.clips.iter().position(|c| c.lift.is_some()).unwrap();
        let mut fresh = Renderer {
            sequential: true,
            ..Default::default()
        };
        let mut reuse = Renderer::default();
        let (mut base, mut ms) = (vec![], vec![]);
        let t = p.clips[i].start + p.clips[i].len / 2;
        for k in 0..36 {
            let c = &mut p.clips[i];
            c.keys.clear();
            c.x = 320. + k as f64 * 4.;
            c.angle = k as f64 * 0.16;
            let l = c.lift.as_mut().unwrap();
            l.strength = (k % 11) as f32 * 0.1;
            l.shift = [k as f32 * 0.3, -1.];
            // Force one invalidation and a seek after the timed drag.
            if k == 33 {
                l.expand += 2.
            }
            let f = if k == 34 { t + 1 } else { t };
            let a = Instant::now();
            let expected = fresh.frame(&p, f, false)?;
            let b = Instant::now();
            let got = reuse.frame(&p, f, false)?;
            let d = b.elapsed();
            assert!(expected == got, "different frame at step {k}");
            if (3..33).contains(&k) {
                base.push((b - a).as_micros());
                ms.push(d.as_micros());
            }
        }
        base.sort_unstable();
        ms.sort_unstable();
        println!(
            "Drag full frame, us (median/p95): recompute {}/{}, cache {}/{}",
            base[15], base[28], ms[15], ms[28]
        );
        Ok(())
    }
}
