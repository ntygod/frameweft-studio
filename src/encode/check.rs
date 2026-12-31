//! Compare image content across the actual muxer boundary. Work in display
//! code values, without a second render or a monitor transform for HDR.
use super::*;

// A box mean avoids matching individual DCT pixels or flagging chroma
// subsampling as displaced artwork. Only three small grids survive a render.
fn grid(w: u32, h: u32, rgb: impl Fn(usize) -> [u8; 3]) -> Vec<[u8; 3]> {
    let (w, h) = (w as usize, h as usize);
    let (nx, ny) = (w.min(96), h.min(54));
    let mut blocks = Vec::with_capacity(nx * ny);
    for by in 0..ny {
        let (top, bottom) = (by * h / ny, (by + 1) * h / ny);
        for bx in 0..nx {
            let (left, right) = (bx * w / nx, (bx + 1) * w / nx);
            let mut sum = [0u32; 3];
            for y in top..bottom {
                for x in left..right {
                    let px = rgb(y * w + x);
                    for i in 0..3 {
                        sum[i] += u32::from(px[i]);
                    }
                }
            }
            let area = ((right - left) * (bottom - top)) as u32;
            blocks.push(sum.map(|v| ((v + area / 2) / area) as u8));
        }
    }
    blocks
}
fn rgba(image: &image::RgbaImage) -> Vec<[u8; 3]> {
    let raw = image.as_raw();
    grid(image.width(), image.height(), |i| {
        [raw[4 * i], raw[4 * i + 1], raw[4 * i + 2]]
    })
}

pub(super) struct Sample {
    t: i64,
    pixels: Vec<[u8; 3]>,
}
impl Sample {
    pub(super) fn new(t: i64, frame: &Pixels, p: &Project) -> Self {
        let pixels = match frame {
            Pixels::Byte(im) => rgba(im),
            Pixels::Word(v) => {
                // gbrp16le is planar in G, B, R order.
                let n = v.len() / 3;
                grid(p.width, p.height, |i| {
                    [v[2 * n + i], v[i], v[n + i]].map(|x| (x >> 8) as u8)
                })
            }
        };
        Self { t, pixels }
    }
}

pub(super) fn read_back(
    samples: &[Sample],
    asset: &Asset,
    p: &Project,
    [first, end]: [i64; 2],
    stop: &AtomicBool,
) -> Result<Value> {
    let mut media = Media::default();
    let mut rows = vec![];
    for sample in samples {
        ensure!(!stop.load(Ordering::Relaxed), "已取消");
        let frame = media
            .get(&asset.id, asset, sample.t, p.rate(), asset.w, asset.h)
            .with_context(|| format!("无法解码输出视频第 {} 帧", sample.t))?;
        let actual = rgba(&frame);
        ensure!(actual.len() == sample.pixels.len(), "输出抽帧尺寸不符");
        let mut sum = 0u64;
        let mut peak = 0;
        for (a, b) in actual.iter().zip(&sample.pixels) {
            let delta = a
                .iter()
                .zip(b)
                .map(|(&a, &b)| u32::from(a.abs_diff(b)))
                .sum::<u32>();
            sum += u64::from(delta);
            peak = peak.max(delta);
        }
        let mae = sum as f64 / (actual.len() * 3) as f64;
        rows.push(
            json!({"frame":sample.t,"timeline":first+sample.t,"mean":mae,"peak":peak as f64/3.}),
        );
    }
    Ok(json!({
        "grid":[asset.w.min(96),asset.h.min(54)],
        "metric":"block-rgb-mae-8",
        "samples":rows,"unchecked":end-first-rows.len() as i64,
    }))
}
