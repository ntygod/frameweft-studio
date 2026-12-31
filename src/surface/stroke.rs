//! Rasterize each pen gesture once, at a resolution independent of the
//! displayed frame. Overlapping segments form a union, so lifting the pen
//! is the only way to build opacity with multiple strokes.
use super::*;

pub(super) fn texture(
    color: &str,
    diameter: f32,
    path: &[[f32; 2]],
) -> (image::DynamicImage, [f32; 2]) {
    let mut low = path[0];
    let mut high = path[0];
    for p in path {
        for j in 0..2 {
            low[j] = low[j].min(p[j]);
            high[j] = high[j].max(p[j]);
        }
    }
    let size: [f32; 2] = std::array::from_fn(|i| high[i] - low[i] + diameter);
    let longest = size[0].max(size[1]);
    let density = (longest * 3.).clamp(96., 1536.) / longest;
    let [w, h] = size.map(|v| (v * density).ceil().max(1.) as u32);
    let radius = diameter * density * 0.5;
    let [r, g, b] = rgb(color);
    let mut bitmap = RgbaImage::new(w, h);
    let point = |v: [f32; 2]| {
        [
            radius + (v[0] - low[0]) * density,
            radius + (v[1] - low[1]) * density,
        ]
    };
    let mut prev = point(path[0]);
    for &next in path {
        let end = point(next);
        let ([x0, y0], [x1, y1]) = if prev[1] <= end[1] {
            (prev, end)
        } else {
            (end, prev)
        };
        prev = end;
        let (dx, dy) = (x1 - x0, y1 - y0);
        let inv = 1. / (dx * dx + dy * dy).max(1e-10);
        let pad = radius + 0.5;
        for y in (y0 - pad) as u32..((y1 + pad).ceil() as u32).min(h) {
            // Bound each scan line by the part of the capsule it touches.
            // Even a long diagonal only visits a narrow strip of texels.
            let sy = y as f32 + 0.5 - y0;
            let (lo, hi) = if dy > 1e-6 {
                let at = |q: f32| x0 + dx * (q / dy).clamp(0., 1.);
                let (a, b) = (at(sy - pad), at(sy + pad));
                (a.min(b), a.max(b))
            } else {
                (x0.min(x1), x0.max(x1))
            };
            for x in (lo - pad) as u32..((hi + pad).ceil() as u32).min(w) {
                let pixel = &mut bitmap[(x, y)];
                if pixel[3] == 255 {
                    continue;
                }
                let sx = x as f32 + 0.5 - x0;
                let along = ((sx * dx + sy * dy) * inv).clamp(0., 1.);
                let (u, v) = (sx - along * dx, sy - along * dy);
                let coverage = (pad - (u * u + v * v).sqrt()).clamp(0., (2. * radius).min(1.));
                let alpha = (coverage * 255. + 0.5) as u8;
                if alpha > pixel[3] {
                    *pixel = Rgba([r, g, b, alpha]);
                }
            }
        }
    }
    (image::DynamicImage::ImageRgba8(bitmap), size)
}
