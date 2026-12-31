//! Display resampling. Independent of the project render grid. One scanline
//! of floats per worker instead of an entire intermediate RGBA32F image.
use image::RgbaImage;
use rayon::prelude::*;
use std::sync::{Arc, Mutex};

struct Kernel {
    source: u32,
    // Span: first input pixel, start and end in the shared weight buffer.
    spans: Vec<[usize; 3]>,
    weights: Vec<f32>,
}
impl Kernel {
    fn new(src: u32, dst: u32) -> Self {
        let step = src as f32 / dst as f32;
        let radius = step.max(1.);
        let mut spans = Vec::with_capacity(dst as usize);
        let mut weights = Vec::with_capacity(src.max(dst) as usize * 3);
        for n in 0..dst {
            let middle = (n as f32 + 0.5) * step;
            let mut left = (middle - radius).floor() as usize;
            let end = ((middle + radius).ceil() as usize).min(src as usize);
            let start = weights.len();
            for k in left..end {
                let wt = 1. - ((k as f32 - (middle - 0.5)) / radius).abs();
                if wt > 0. {
                    weights.push(wt);
                } else if weights.len() == start {
                    left += 1;
                }
            }
            let row = &mut weights[start..];
            let norm = row.iter().sum::<f32>();
            for wt in row {
                *wt /= norm;
            }
            spans.push([left, start, weights.len()])
        }
        Self {
            source: src,
            spans,
            weights,
        }
    }
}
// Workers are short lived. Share only scalar filter coefficients, never
// pixels, between requests at the same project, monitor and proxy sizes.
fn coefficients(src: u32, dst: u32) -> Arc<Kernel> {
    static CACHE: Mutex<Vec<Arc<Kernel>>> = Mutex::new(Vec::new());
    let mut cache = CACHE.lock().unwrap();
    if let Some(i) = cache
        .iter()
        .position(|v| v.source == src && v.spans.len() == dst as usize)
    {
        let hit = cache.remove(i);
        cache.push(hit.clone());
        return hit;
    }
    let plan = Arc::new(Kernel::new(src, dst));
    if src.max(dst) <= 16384 {
        if cache.len() == 12 {
            cache.remove(0);
        }
        cache.push(plan.clone());
    }
    plan
}

// The compute pass reads these exact weights. Recomputing ratios in a
// shader can move a sample across a rounding boundary on some GPUs.
pub(crate) fn filter_table((w, h): (u32, u32), (dw, dh): (u32, u32)) -> Vec<u32> {
    let x = coefficients(w, dw);
    let y = coefficients(h, dh);
    let header = 3 * (dw + dh);
    let mut table = Vec::with_capacity(header as usize + x.weights.len() + y.weights.len());
    let mut offset = header;
    for kernel in [&x, &y] {
        for &[first, lo, hi] in &kernel.spans {
            table.extend([first as u32, offset + lo as u32, offset + hi as u32]);
        }
        offset += kernel.weights.len() as u32;
    }
    table.extend(x.weights.iter().chain(&y.weights).map(|k| k.to_bits()));
    table
}

// SSE2 belongs to the x86-64 baseline. Keep the exact accumulation order
// of the scalar reference, operating on all four channels of one pixel.
#[cfg(target_arch = "x86_64")]
#[inline]
fn filter_pixel(row: &[[f32; 4]], weights: &[f32]) -> [u8; 4] {
    use std::arch::x86_64::*;
    // Each load comes from one four-float pixel, with no alignment required.
    unsafe {
        let mut sum = _mm_setzero_ps();
        for (px, &k) in row.iter().zip(weights) {
            sum = _mm_add_ps(sum, _mm_mul_ps(_mm_loadu_ps(px.as_ptr()), _mm_set1_ps(k)));
        }
        let half = _mm_set1_ps(0.5);
        let rounded = _mm_and_ps(_mm_cmpge_ps(sum, half), _mm_add_ps(sum, half));
        let packed = _mm_packs_epi32(_mm_cvttps_epi32(rounded), _mm_setzero_si128());
        _mm_cvtsi128_si32(_mm_packus_epi16(packed, packed)).to_le_bytes()
    }
}
#[cfg(not(target_arch = "x86_64"))]
#[inline]
fn filter_pixel(row: &[[f32; 4]], weights: &[f32]) -> [u8; 4] {
    let mut sum = [0f32; 4];
    for (px, &k) in row.iter().zip(weights) {
        for c in 0..4 {
            sum[c] += px[c] * k
        }
    }
    sum.map(|v| v.round() as u8)
}
pub fn resize(img: &RgbaImage, width: u32, height: u32) -> RgbaImage {
    region(img, [0, 0, img.width(), img.height()], width, height)
}
/// Taps are clamped to the authorised crop, even when the input has
/// a larger stride. Never filter across a disclosure boundary.
pub(crate) fn region(
    img: &RgbaImage,
    [x, y, w, h]: [u32; 4],
    width: u32,
    height: u32,
) -> RgbaImage {
    if w == 0 || h == 0 || width == 0 || height == 0 {
        return RgbaImage::new(width, height);
    }
    if (w, h) == (width, height) {
        return image::imageops::crop_imm(img, x, y, w, h).to_image();
    }
    let mut dest = RgbaImage::new(width, height);
    resample(
        img.as_raw(),
        img.width(),
        [x, y, w, h],
        dest.as_mut(),
        [width, height],
        filter_pixel,
    );
    dest
}

pub(crate) fn resize_wide(
    img: &crate::linear::Wide,
    width: u32,
    height: u32,
) -> crate::linear::Wide {
    let mut dest = crate::linear::Wide::new(width, height);
    resample(
        img.as_raw(),
        img.width(),
        [0, 0, img.width(), img.height()],
        dest.as_mut(),
        [width, height],
        |row, weights| {
            let mut sum = [0f32; 4];
            for (px, &k) in row.iter().zip(weights) {
                for c in 0..4 {
                    sum[c] += px[c] * k;
                }
            }
            sum.map(|v| v.round() as u16)
        },
    );
    dest
}

// A changing video texture needs fresh premultiplied levels every frame.
// Both bit depths share the same triangle and one scratch row per worker.
fn resample<T: Copy + Into<f32> + Send + Sync>(
    img: &[T],
    pitch: u32,
    [x, y, w, h]: [u32; 4],
    dest: &mut [T],
    [width, height]: [u32; 2],
    pack: impl Fn(&[[f32; 4]], &[f32]) -> [T; 4] + Sync,
) {
    let pitch = pitch as usize * 4;
    let start = y as usize * pitch + x as usize * 4;
    let stride = w as usize * 4;
    let horizontal = coefficients(w, width);
    let vertical = coefficients(h, height);
    dest.par_chunks_mut(width as usize * 4)
        .zip(vertical.spans.par_iter())
        .with_min_len(8)
        .for_each_init(
            || vec![0f32; stride],
            |row, (line, &[first, lo, hi])| {
                let weights = &vertical.weights[lo..hi];
                let base = start + first * pitch;
                for (elem, b) in row.iter_mut().zip(&img[base..base + stride]) {
                    *elem = (*b).into() * weights[0]
                }
                for (j, &k) in weights.iter().enumerate().skip(1) {
                    let base = base + j * pitch;
                    let source = &img[base..base + stride];
                    for (elem, b) in row.iter_mut().zip(source) {
                        *elem += (*b).into() * k
                    }
                }
                let (pixels, _) = row.as_chunks::<4>();
                for (pixel, &[first, lo, hi]) in line
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(&horizontal.spans)
                {
                    *pixel = pack(&pixels[first..], &horizontal.weights[lo..hi]);
                }
            },
        );
}

#[test]
fn preview_uses_identical_sample_locations_and_kernel() {
    for (iw, ih, w, h) in [
        (1920, 1080, 1440, 810),
        (107, 319, 63, 115),
        (112, 19, 88, 9),
    ] {
        let input = RgbaImage::from_fn(iw, ih, |x, y| {
            image::Rgba([x as u8, (x ^ y) as u8, (y * x) as u8, 255])
        });
        let a = resize(&input, w, h);
        let b = image::imageops::resize(&input, w, h, image::imageops::FilterType::Triangle);
        assert_eq!(
            a.as_raw()
                .iter()
                .zip(b.as_raw())
                .filter(|(v, q)| v != q)
                .count(),
            0
        )
    }
}
