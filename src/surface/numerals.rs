//! Manually labelled tabular digits from the same source exposure. Only
//! coverage travels with the edit. The paint, lighting and visible parts of
//! the board still come from the target, including after a second change.
use super::*;
use crate::cue::Matte;
use serde_json::{Value, json};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DigitSample {
    digit: char,
    quad: Quad,
}

impl DigitSample {
    fn valid(&self) -> bool {
        self.digit.is_ascii_digit()
            && crate::plane::valid(self.quad)
            && self.quad.iter().flatten().all(|v| (0.0..=1.).contains(v))
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct Stamp {
    origin: DigitSample,
    width: u32,
    height: u32,
    aspect: f32,
    alpha: Matte,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Samples {
    frame: i64,
    stamps: Vec<Stamp>,
    #[serde(skip)]
    key: OnceLock<u64>,
}

impl Samples {
    pub(crate) fn valid(&self) -> bool {
        (1..=10).contains(&self.stamps.len())
            && self.stamps.iter().all(|s| {
                s.origin.valid()
                    && (5..=192).contains(&s.width)
                    && (7..=192).contains(&s.height)
                    && (0.08..=2.).contains(&s.aspect)
                    && s.alpha.len() == (s.width * s.height) as usize
            })
    }

    pub(super) fn key(&self) -> u64 {
        *self.key.get_or_init(|| {
            crate::soundstage::hash(
                self.stamps
                    .iter()
                    .map(|s| {
                        (
                            s.origin.digit,
                            s.width,
                            s.height,
                            s.aspect.to_bits(),
                            &s.alpha[..],
                        )
                    })
                    .collect::<Vec<_>>(),
            )
        })
    }

    fn stamp(&self, value: char) -> Option<&Stamp> {
        self.stamps.iter().find(|s| s.origin.digit == value)
    }

    pub(super) fn raster(
        &self,
        c: &Clip,
        index: usize,
        source: &imprint::Study<'_>,
        area: [f32; 2],
        size: &mut [f32; 2],
        position: &mut [f32; 2],
    ) -> Option<RgbaImage> {
        let s = self.stamp(*c.text.as_bytes().get(index)? as char)?;
        let scale = c.scale as f32;
        let h = area[1] / scale;
        let width = s.aspect * h;
        let stamp = center(s.width as usize, s.height as usize, [0., 1.], |i| {
            s.alpha[i] as f32 / 255.
        });
        let slot = bounds(c, index, area[0]);
        let point = source.position(slot);
        *size = [width, h];
        *position = [
            ((point[0] - 0.5) * area[0] - c.x as f32) / scale - (stamp[0] - 0.5) * width,
            (point[1] - stamp[1]) * h - c.y as f32 / scale,
        ];
        let [r, g, b] = source.face;
        let pixels = s.alpha.iter().flat_map(|&v| [r, g, b, v]).collect();
        RgbaImage::from_raw(s.width, s.height, pixels)
    }

    pub(super) fn applies(&self, c: &Clip) -> bool {
        tabular(c)
            && c.original
                .chars()
                .zip(c.text.chars())
                .any(|(a, b)| a != b && self.stamp(b).is_some())
    }

    pub(crate) fn report(&self, c: &Clip) -> Value {
        let mut changed = Vec::new();
        let mut missing = Vec::new();
        if tabular(c) {
            for (i, (a, b)) in c.original.chars().zip(c.text.chars()).enumerate() {
                if a != b {
                    if self.stamp(b).is_some() {
                        changed.push(i);
                    } else {
                        missing.push(i);
                    }
                }
            }
        }
        json!({"sourceFrame":self.frame,
            "samples":self.stamps.iter().map(|s| &s.origin).collect::<Vec<_>>(),
            "matchingCells":changed,"missingCells":missing})
    }
}

// Resolve ownership from the original gaps, regardless of the order of
// edits. At a centred seam, quantization can shift a measured gap by a
// fraction of a sensor pixel. Keep the physical halves disjoint.
pub(super) fn bounds(c: &Clip, index: usize, span: f32) -> [f32; 2] {
    let slots = &c.finish.as_ref().unwrap().print_cells;
    [index, index + 1].map(|i| {
        if i == 0 {
            return 0.;
        }
        if i == slots.len() {
            return 1.;
        }
        let seam = (slots[i - 1][1] + slots[i][0]) * 0.5;
        if 2 * i == slots.len() && seam.abs() <= 0.5 {
            0.5
        } else {
            0.5 + seam / span
        }
    })
}

// Register the projection of the strokes along each axis. Weighting by
// ink mass alone would pull a '1' down and a '7' towards the crossbar.
pub(super) fn center(w: usize, h: usize, [l, r]: [f32; 2], ink: impl Fn(usize) -> f32) -> [f32; 2] {
    let (left, right) = (l * w as f32, r * w as f32);
    let mut cols = vec![0f32; w];
    let mut rows = vec![0f32; h];
    for (x, col) in cols.iter_mut().enumerate() {
        let overlap = (right.min(x as f32 + 1.) - left.max(x as f32)).max(0.);
        if overlap == 0. {
            continue;
        }
        for (y, row) in rows.iter_mut().enumerate() {
            let v = ink(y * w + x);
            *col = col.max(v);
            *row = row.max(v * overlap);
        }
        *col = smooth((*col - 0.14) / 0.72) * overlap;
    }
    let mean = |p: &[f32], fallback| {
        let mass = p.iter().sum::<f32>();
        if mass < 1. {
            return fallback;
        }
        p.iter()
            .enumerate()
            .map(|(i, v)| (i as f32 + 0.5) * v)
            .sum::<f32>()
            / (mass * p.len() as f32)
    };
    for v in &mut rows {
        *v = smooth((*v - 0.14) / 0.72);
    }
    [mean(&cols, (l + r) * 0.5), mean(&rows, 0.5)]
}

// Transparent front view of the actual replacement masks. The ordinary
// page bitmap still contains the fallback font and its original bearings.
pub(super) fn draw(
    target: &mut RgbaImage,
    row: &Print,
    [w, h]: [f32; 2],
    [cx, cy]: [f32; 2],
    scale: f32,
    angle: f32,
    ramp: &[[u8; 3]],
) {
    let (width, height) = target.dimensions();
    let (si, co) = angle.to_radians().sin_cos();
    for (i, j, pixel) in target.enumerate_pixels_mut() {
        let u = (i as f32 + 0.5) / width as f32;
        let dx = (u * w - cx) / scale;
        let dy = ((j as f32 + 0.5) / height as f32 * h - cy) / scale;
        let x = co * dx + si * dy;
        let Some(cell) = row
            .cells
            .iter()
            .find(|c| c.limits[0] <= x && x < c.limits[1])
        else {
            continue;
        };
        let p = &cell.print;
        let y = co * dy - si * dx - cell.center[1];
        let s = (x - cell.center[0] - p.response.slope * y) / p.display[0] + 0.5;
        let t = y / p.display[1] + 0.5;
        if !(0.0..1.).contains(&s) || !(0.0..1.).contains(&t) {
            continue;
        }
        let mut rgba = p.sharp.sample(
            s * p.sharp.width() as f32 - 0.5,
            t * p.sharp.height() as f32 - 0.5,
        );
        let gain = p.response.factor(rgba[3] / 255.);
        if p.response.measured && !ramp.is_empty() {
            let ink = mul(imprint::ramp_at(ramp, u), rgba[3] / 255.);
            rgba[..3].copy_from_slice(&ink);
        }
        *pixel = Rgba(rgba.map(|v| (v * gain).round() as u8));
    }
}

fn tabular(c: &Clip) -> bool {
    c.align == "center"
        && c.original.len() == c.text.len()
        && c.finish
            .as_ref()
            .is_some_and(|s| s.print_cells.len() == c.original.len())
        && c.original
            .bytes()
            .chain(c.text.bytes())
            .all(|b| b.is_ascii_digit())
        && c.typeset
            .as_ref()
            .is_some_and(|s| s.restore == crate::compose::Restoration::Glyph)
}

fn capture(origin: &DigitSample, im: &RgbaImage, ink: Color, paper: Color) -> Result<Stamp> {
    ensure!(origin.valid(), "请给每个数字单独标记画内的四角");
    let q = sized(origin.quad, im.width() as f32, im.height() as f32);
    let dims = size(q);
    let aspect = dims[0] / dims[1];
    let [width, height] = dims.map(|v| v.round() as u32);
    ensure!(
        (5..=192).contains(&width) && (7..=192).contains(&height) && (0.08..=2.).contains(&aspect),
        "请框选一个可辨认的印刷数字"
    );
    let warp = H::new(q);
    let axis = d(ink, paper);
    ensure!(length(axis) > 42., "数字与底色对比不足");
    let mut values = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let [u, v] = warp.at(
                (2 * x + 1) as f32 / width as f32 - 1.,
                (2 * y + 1) as f32 / height as f32 - 1.,
            );
            let color = rgb4(read(im, u - 0.5, v - 0.5));
            values.push(dot(d(color, paper), axis) / dot(axis, axis));
        }
    }
    let black = quantile(values.clone(), 0.28);
    let peak = quantile(values.clone(), 0.96);
    ensure!(
        black.abs() < 0.32 && peak > 0.66 && peak - black > 0.55,
        "字样「{}」与目标底色或笔画反差不匹配",
        origin.digit
    );
    let alpha = values
        .into_iter()
        .map(|y| {
            let a = ((y - black) / (peak - black)).clamp(0., 1.);
            ((a + 0.6 * (smooth(a) - a)) * 255.).round() as u8
        })
        .collect();
    Ok(Stamp {
        origin: origin.clone(),
        width,
        height,
        aspect,
        alpha: Matte::new(alpha),
    })
}

// A labelled cell is a user's observation, not a reliable OCR result.
// Catch a clearly conflicting silhouette at capture, never at reopen.
fn inspect(s: &Stamp) -> Result<Value> {
    let rows = s.alpha.chunks_exact(s.width as usize);
    let ink = |row: &[u8]| row.iter().any(|&v| v >= 100);
    let top = rows.clone().position(ink).context("未找到笔画")?;
    let bottom = rows.len() - rows.rev().position(ink).unwrap();
    ensure!(bottom - top >= 5, "可见笔画太小，无法作为数字字样");
    let width = s.width as usize;
    let shape = image::GrayImage::from_raw(
        s.width,
        (bottom - top) as u32,
        s.alpha[top * width..bottom * width].to_vec(),
    )
    .unwrap();
    let declared = s.origin.digit;
    let score = |d| crate::typography::digit_evidence(&shape, d);
    let value = score(declared);
    let (other, rival) = ('0'..='9')
        .filter(|&d| d != declared)
        .map(|d| (d, score(d)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap();
    ensure!(
        rival < 0.65 || rival < value + 0.25,
        "字样「{declared}」的笔画更接近「{other}」，请核对数字与四角"
    );
    Ok(
        json!({"digit":declared, "score":value, "alternative":other, "alternativeScore":rival,
        "uncertain":value<0.5 || value-rival<0.08}),
    )
}

pub(crate) fn solve(
    p: &mut Project,
    id: &str,
    t: i64,
    change: &crate::solve::Change,
) -> Result<Value> {
    let c = p.clip(id)?;
    let plane = c.plane.as_ref().context("请选择已建层的数字平面")?;
    let (samples, info) = if change.remove {
        ensure!(change.digit_samples.is_empty(), "移除时请勿同时提供字样");
        (
            None,
            json!({"method":"digits","removed":plane.digits.is_some()}),
        )
    } else {
        ensure!(
            c.active(t)
                && c.align == "center"
                && c.original.bytes().all(|ch| ch.is_ascii_digit())
                && c.original.len() >= 2
                && imprint::eligible(c, plane)
                && c.finish
                    .as_ref()
                    .is_some_and(|s| s.print_cells.len() == c.original.len()),
            "请选择保留原片样式、已分出字位的居中数字平面"
        );
        let rows = &change.digit_samples;
        ensure!(
            (1..=10).contains(&rows.len())
                && rows
                    .iter()
                    .enumerate()
                    .all(|(i, r)| rows[..i].iter().all(|s| s.digit != r.digit)),
            "请提供一至十个不同数字的字样"
        );
        let src = p.clip(&c.parent)?;
        let asset = p.asset(&src.asset)?;
        let frame = src.local(t);
        let (w, h) = fit(p, asset);
        let im = Media::default().measured(asset, frame, p.rate(), w, h, false)?;
        let layers = plane.atlas.layers()?;
        let ink = rgb(&c.ink_color).map(f32::from);
        let paper = plane.atlas.substrate(&layers.paint);
        let stamps = rows
            .iter()
            .map(|s| capture(s, &im, ink, paper))
            .collect::<Result<Vec<_>>>()?;
        let checks = stamps.iter().map(inspect).collect::<Result<Vec<_>>>()?;
        let sheet = Arc::new(Samples {
            frame,
            stamps,
            key: OnceLock::new(),
        });
        let report = json!({"method":"digits","reference":t,"digitSamples":sheet.report(c),"shapeChecks":checks});
        (Some(sheet), report)
    };
    let layer = p.clips.iter_mut().find(|c| c.id == id).unwrap();
    Arc::make_mut(layer.plane.as_mut().unwrap()).digits = samples;
    Ok(info)
}
