//! Work in the colour space of one real exposure. Normalise each observation
//! before donor selection, then apply the destination exposure exactly once.
//! The image stays sharp; the only low resolution data are lighting changes.
use super::{Col, Frame, H, Pose, color, length, rgb, sub};
use image::{Rgba, RgbaImage};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

// Four sub-samples per axis suppress texture aliasing in colour measurements.
pub(super) fn thumbnail(im: &RgbaImage) -> RgbaImage {
    let (w, h) = im.dimensions();
    let ratio = (144. / w.max(h) as f32).min(1.);
    let nx = ((w as f32 * ratio).round() as u32).max(1);
    let ny = ((h as f32 * ratio).round() as u32).max(1);
    let taps = |i: u32, n: u32, size: u32| -> [u32; 4] {
        std::array::from_fn(|j| (8 * i + 2 * j as u32 + 1) * size / (8 * n))
    };
    let xs = (0..nx).map(|i| taps(i, nx, w)).collect::<Vec<_>>();
    let ys = (0..ny).map(|i| taps(i, ny, h)).collect::<Vec<_>>();
    RgbaImage::from_fn(nx, ny, |i, j| {
        let mut sum = [0u32; 3];
        for y in ys[j as usize] {
            for x in xs[i as usize] {
                let q = im[(x, y)];
                for k in 0..3 {
                    sum[k] += q[k] as u32;
                }
            }
        }
        let [r, g, b] = sum.map(|v| ((v + 8) / 16) as u8);
        Rgba([r, g, b, 255])
    })
}

type Affine = [Col; 4];
const W: usize = 15;
const HGT: usize = 9;
const N: usize = W * HGT;
const BAND: usize = 4 * W + 1;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Transfer {
    // Per channel gain, offset and the two gradients of the light ramp.
    rgb: Affine,
    // Luma residual at 128 in sixteenths, and a gain delta in 1/4096.
    #[serde(default, skip_serializing_if = "Vec::is_empty", with = "packed")]
    field: Vec<[i16; 2]>,
}

// A field is a fixed 540-byte lattice. Encoding every pair as a JSON
// subarray would dwarf the colour coefficients on long takes.
mod packed {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};
    pub fn serialize<S: Serializer>(field: &[[i16; 2]], s: S) -> Result<S::Ok, S::Error> {
        let data: Vec<_> = field
            .iter()
            .flatten()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        let text = crate::mcp::base64(&data).map_err(serde::ser::Error::custom)?;
        s.serialize_str(&text)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<[i16; 2]>, D::Error> {
        let text = String::deserialize(d)?;
        let data = super::super::unpack(&text).map_err(D::Error::custom)?;
        if data.len() != 4 * super::N {
            return Err(D::Error::custom("局部光照数据长度不符"));
        }
        Ok(data
            .chunks_exact(4)
            .map(|b| {
                [
                    i16::from_le_bytes([b[0], b[1]]),
                    i16::from_le_bytes([b[2], b[3]]),
                ]
            })
            .collect())
    }
}

fn nodes(u: f32, v: f32) -> [(usize, f32); 4] {
    let x = u.clamp(0., 1.) * (W - 1) as f32;
    let y = v.clamp(0., 1.) * (HGT - 1) as f32;
    let (i, j) = ((x as usize).min(W - 2), (y as usize).min(HGT - 2));
    let (dx, dy) = (x - i as f32, y - j as f32);
    let z = j * W + i;
    [
        (z, (1. - dx) * (1. - dy)),
        (z + 1, dx * (1. - dy)),
        (z + W, (1. - dx) * dy),
        (z + W + 1, dx * dy),
    ]
}

impl Transfer {
    pub fn valid(&self) -> bool {
        (self.field.is_empty() || self.field.len() == N)
            && self.rgb.iter().flatten().all(|v| v.abs() <= 256.)
            && self.rgb[0].iter().all(|v| (0.35..=2.2).contains(v))
    }
    pub fn bytes(&self) -> usize {
        size_of::<Self>() + self.field.capacity() * size_of::<[i16; 2]>()
    }
    #[inline]
    pub fn at(&self, u: f32, v: f32) -> (Col, Col) {
        let (mut bias, mut gain) = (0., 0.);
        if !self.field.is_empty() {
            for (i, w) in nodes(u, v) {
                bias += self.field[i][0] as f32 * w;
                gain += self.field[i][1] as f32 * w;
            }
            bias /= 16.;
            gain /= 4096.;
        }
        let [base, offset, dx, dy] = self.rgb;
        let mult = base.map(|a| (a + gain).clamp(0.35, 2.2));
        let add = std::array::from_fn(|k| {
            offset[k] + (u - 0.5) * dx[k] + (v - 0.5) * dy[k] + bias - (mult[k] - base[k]) * 128.
        });
        (mult, add)
    }
}

impl Pose {
    fn affine(&self) -> Affine {
        self.transfer.as_ref().map_or_else(
            || {
                let [scale, r, g, b, x, y] = self.light;
                [[scale; 3], [r, g, b], [x; 3], [y; 3]]
            },
            |t| t.rgb,
        )
    }
    pub(super) fn blend_transfer(a: &Self, b: &Self, k: f32) -> Option<Arc<Transfer>> {
        if a.transfer.is_none() && b.transfer.is_none() {
            return None;
        }
        let (left, right) = (a.affine(), b.affine());
        let rgb = std::array::from_fn(|i| super::mix(left[i], right[i], k));
        fn table(p: &Pose) -> &[[i16; 2]] {
            p.transfer
                .as_ref()
                .map(|q| q.field.as_slice())
                .unwrap_or_default()
        }
        let (a, b) = (table(a), table(b));
        let field = (0..a.len().max(b.len()))
            .map(|i| {
                let x = a.get(i).copied().unwrap_or_default();
                let y = b.get(i).copied().unwrap_or_default();
                std::array::from_fn(|j| ((1. - k) * x[j] as f32 + k * y[j] as f32).round() as i16)
            })
            .collect();
        Some(Arc::new(Transfer { rgb, field }))
    }
    #[inline]
    pub(super) fn to_chart(&self, c: Col, u: f32, v: f32) -> Col {
        match &self.transfer {
            Some(map) => {
                let (scale, offset) = map.at(u, v);
                std::array::from_fn(|k| (c[k] - offset[k]) / scale[k])
            }
            None => super::mul(sub(c, self.offset(u, v)), 1. / self.light[0].max(0.1)),
        }
    }
    #[inline]
    pub(super) fn expose(&self, c: Col, u: f32, v: f32) -> Col {
        match &self.transfer {
            Some(map) => {
                let (scale, offset) = map.at(u, v);
                std::array::from_fn(|k| c[k] * scale[k] + offset[k])
            }
            None => super::add(super::mul(c, self.light[0]), self.offset(u, v)),
        }
    }
}

struct Pair {
    from: Col,
    to: Col,
    x: f32,
    y: f32,
}
impl Pair {
    fn error(&self, [g, a, x, y]: Affine) -> Col {
        std::array::from_fn(|k| {
            self.to[k] - (self.from[k] * g[k] + a[k] + self.x * x[k] + self.y * y[k])
        })
    }
}

fn measurements(a: &Frame, b: &Frame, warp: H) -> Vec<Pair> {
    let (w, h) = a.color.dimensions();
    let (sw, sh) = a.skip.dimensions();
    let mut pairs = Vec::with_capacity((w * h) as usize);
    let hidden = |f: &Frame, x: f32, y: f32| {
        f.skip[((x * sw as f32) as u32, (y * sh as f32) as u32)][0] != 0
    };
    for (i, j, p) in a.color.enumerate_pixels() {
        let (u, v) = ((i as f32 + 0.5) / w as f32, (j as f32 + 0.5) / h as f32);
        let [s, t] = warp.at(u, v);
        let (x, y) = (s * w as f32 - 0.5, t * h as f32 - 0.5);
        if !(x >= 0. && y >= 0. && x < (w - 1) as f32 && y < (h - 1) as f32)
            || hidden(a, u, v)
            || hidden(b, s, t)
        {
            continue;
        }
        pairs.push(Pair {
            from: color(p),
            to: rgb(&b.color, x, y),
            x: u - 0.5,
            y: v - 0.5,
        });
    }
    pairs
}

fn channel(pairs: &[Pair], k: usize, base: Affine) -> [f32; 4] {
    let mut fit = [
        (base[0][k] - 1.) * 64.,
        base[1][k] + 128. * (base[0][k] - 1.),
        base[2][k],
        base[3][k],
    ];
    let prior = fit;
    for scale in [48., 14., 5.] {
        let mut m = [[0f32; 9]; 8];
        for p in pairs {
            let input = p.from[k];
            let delta = p.to[k] - input;
            let row = [(input - 128.) / 64., 1., p.x, p.y];
            let e = (delta - (0..4).map(|i| row[i] * fit[i]).sum::<f32>()) / scale;
            let weight = 1. / (1. + e * e);
            for i in 0..4 {
                let w = weight * row[i];
                m[i][8] += w * delta;
                for j in i..4 {
                    m[i][j] += w * row[j];
                }
            }
        }
        for i in 0..8 {
            let w = if i == 0 {
                0.0015 * pairs.len() as f32
            } else {
                1.
            };
            m[i][i] += w;
            if i < 4 {
                m[i][8] += w * prior[i]
            }
        }
        if let Some(solution) = crate::homography::solve(m) {
            fit.copy_from_slice(&solution[..4]);
        }
    }
    let g = (fit[0] / 64.).clamp(-0.48, 0.92);
    [
        1. + g,
        (fit[1] - 128. * g).clamp(-128., 128.),
        fit[2].clamp(-106., 106.),
        fit[3].clamp(-106., 106.),
    ]
}

fn error(pairs: &[Pair], model: Affine) -> f32 {
    pairs
        .iter()
        .map(|p| length(p.error(model)).min(90.))
        .sum::<f32>()
        / (3 * pairs.len()) as f32
}

// Each observation constrains four neighbouring grid nodes. Second
// differences constrain the first derivative through an occlusion. The
// resulting positive-definite system has a fixed, narrow upper band.
struct System {
    rows: Vec<[f32; BAND]>,
    rhs: Vec<f32>,
}

impl System {
    fn new(density: f32) -> Self {
        let mut s = Self {
            rows: vec![[0.; BAND]; 2 * N],
            rhs: vec![0.; 2 * N],
        };
        for i in 0..N {
            for k in 0..2 {
                let j = 2 * i + k;
                // Earlier second differences also constrain this diagonal.
                s.rows[j][0] += density * [0.0005, 0.009][k];
                for d in [1, W] {
                    if (d == 1 && i % W + 2 >= W) || i + 2 * d >= N {
                        continue;
                    }
                    s.accumulate(
                        &[(j, 1.), (j + 2 * d, -2.), (j + 4 * d, 1.)],
                        0.,
                        density * [0.012, 0.035][k],
                    );
                }
            }
        }
        s
    }
    fn accumulate(&mut self, row: &[(usize, f32)], value: f32, weight: f32) {
        for (at, &(j, v)) in row.iter().enumerate() {
            let f = v * weight;
            self.rhs[j] += f * value;
            for &(i, q) in &row[at..] {
                self.rows[j][i - j] += f * q;
            }
        }
    }
    fn solve(mut self) -> Vec<f32> {
        for j in 0..2 * N {
            let len = BAND.min(2 * N - j);
            let inv = 1. / self.rows[j][0];
            let (pivot, below) = self.rows[j..].split_first_mut().unwrap();
            for k in 1..len {
                let q = pivot[k] * inv;
                if q == 0. {
                    continue;
                }
                let tail = &mut below[k - 1];
                for i in k..len {
                    tail[i - k] -= pivot[i] * q;
                }
                self.rhs[j + k] -= q * self.rhs[j];
            }
        }
        for j in (0..2 * N).rev() {
            let row = &self.rows[j];
            let mut x = self.rhs[j];
            for i in 1..BAND.min(2 * N - j) {
                x -= row[i] * self.rhs[j + i];
            }
            self.rhs[j] = x / row[0];
        }
        self.rhs
    }
}

fn residual(pairs: &[Pair], model: Affine) -> (Transfer, f32) {
    let density = pairs.len() as f32 / N as f32;
    let mut fit = vec![0.; 2 * N];
    for scale in [48., 8.] {
        let mut system = System::new(density);
        for p in pairs {
            let corners = nodes(p.x + 0.5, p.y + 0.5);
            let delta = p.error(model);
            for k in 0..3 {
                let l = (p.from[k] - 128.) / 64.;
                let row: [(usize, f32); 8] = std::array::from_fn(|j| {
                    let (i, w) = corners[j / 2];
                    (2 * i + j % 2, if j % 2 == 0 { w } else { w * l })
                });
                let prediction = row.iter().map(|&(j, v)| fit[j] * v).sum::<f32>();
                let error = delta[k] - prediction;
                let weight = 1. / (1. + (error / scale).powi(2));
                system.accumulate(&row, delta[k], weight / 3.);
            }
        }
        fit = system.solve();
    }
    let field = fit
        .chunks_exact(2)
        .map(|q| {
            [
                (q[0].clamp(-96., 96.) * 16.).round() as i16,
                (q[1].clamp(-30., 36.) * 64.).round() as i16,
            ]
        })
        .collect();
    let map = Transfer { rgb: model, field };
    let cost = pairs
        .iter()
        .map(|p| {
            let (scale, add) = map.at(p.x + 0.5, p.y + 0.5);
            let residual = std::array::from_fn(|k| p.to[k] - p.from[k] * scale[k] - add[k]);
            length(residual).min(90.)
        })
        .sum::<f32>()
        / (pairs.len() * 3) as f32;
    (map, cost)
}

pub(super) fn estimate(a: &Frame, b: &Frame, pose: &Pose) -> Option<Arc<Transfer>> {
    let pairs = measurements(a, b, H(pose.m));
    if pairs.len() < 100 {
        return None;
    }
    let coarse = pose.affine();
    let baseline = error(&pairs, coarse);
    if baseline < 1.1 {
        return None;
    }
    let fits: [[f32; 4]; 3] = std::array::from_fn(|k| channel(&pairs, k, coarse));
    let calibrated = std::array::from_fn(|i| std::array::from_fn(|k| fits[k][i]));
    let corrected = error(&pairs, calibrated);
    let better = corrected + 0.45 < baseline;
    let rgb = if better { calibrated } else { coarse };
    let cost = if better { corrected } else { baseline };
    if cost >= 2.8 {
        // A patch of moving light can bias a global regression towards
        // the local material's colour. Also test an achromatic field.
        let neutral = [[1.; 3], [0.; 3], [0.; 3], [0.; 3]];
        let (mut best, mut score) = residual(&pairs, neutral);
        if score > 2.5 {
            let (alt, value) = residual(&pairs, rgb);
            if value + 0.15 < score {
                best = alt;
                score = value;
            }
        }
        if score + 0.65 < cost && score < cost * 0.86 {
            return Some(Arc::new(best));
        }
    }
    better.then(|| Arc::new(Transfer { rgb, field: vec![] }))
}
