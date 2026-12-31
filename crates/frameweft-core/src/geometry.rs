//! Linear keyframes and normalized source geometry.
pub fn bracket<T>(points: &[(i64, T)], f: i64) -> Option<(&T, &T, f64)> {
    if points.is_empty() {
        return None;
    }
    let i = points.partition_point(|a| a.0 < f);
    let a = &points[i.saturating_sub(1)];
    let b = &points[i.min(points.len() - 1)];
    Some((&a.1, &b.1, (f - a.0) as f64 / (b.0 - a.0).max(1) as f64))
}
pub fn mix(a: f64, b: f64, k: f64) -> f64 {
    a + (b - a) * k
}

pub fn valid_rect(r: [f64; 4]) -> bool {
    let [x, y, w, h] = r;
    x >= 0. && y >= 0. && w > 0. && h > 0. && x + w <= 1.00001 && y + h <= 1.00001
}

/// Pixel edges for both the rasterizer and commands that anchor a transform.
/// Rounding the two motion rectangles differently shifts fine cutouts by a pixel.
pub fn pixel_rect((w, h): (u32, u32), r: [f64; 4]) -> [u32; 4] {
    if w == 0 || h == 0 {
        return [0; 4];
    }
    let x = ((w as f64 * r[0]).round() as u32).min(w - 1);
    let y = ((h as f64 * r[1]).round() as u32).min(h - 1);
    [
        x,
        y,
        ((w as f64 * r[2]).round() as u32).clamp(1, w - x),
        ((h as f64 * r[3]).round() as u32).clamp(1, h - y),
    ]
}
