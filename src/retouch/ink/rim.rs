//! Measure antialiased edges separately from the binary mask used for
//! selection and alignment. The same correction can have both clear and
//! fading frames, so all measurements are local to its own span.
use super::*;
use crate::cue::Matte;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Rim {
    pub alpha: Matte,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub luma: Option<Luma>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Luma {
    matrix: Matrix,
    pub uncertainty: Matte,
}

impl Luma {
    pub fn value(&self, c: Color) -> f32 {
        self.matrix.value(c)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
enum Matrix {
    Bt601,
    Bt709,
    Bt2020,
}

impl Matrix {
    fn value(self, c: Color) -> f32 {
        let [r, g, b] = c;
        match self {
            Self::Bt601 => r * 0.299 + g * 0.587 + b * 0.114,
            Self::Bt709 => crate::linear::luma(c),
            Self::Bt2020 => r * 0.2627 + g * 0.6780 + b * 0.0593,
        }
    }
}

pub(super) struct Clear {
    matrix: Option<Matrix>,
    count: usize,
    sum: f32,
    distance: Vec<f32>,
}

impl Clear {
    pub fn new(asset: &Asset) -> Self {
        let matrix = asset
            .signal
            .as_ref()
            .filter(|s| s.chroma_subsampled())
            .map(|s| match s.matrix.as_str() {
                "bt709" => Matrix::Bt709,
                "bt2020nc" | "bt2020c" => Matrix::Bt2020,
                _ => Matrix::Bt601,
            });
        Self {
            matrix,
            count: 0,
            sum: 0.,
            distance: Vec::new(),
        }
    }

    // Contrast to the ink is attenuated by (1 - a*s). Sum before dividing
    // so a high-contrast view contributes more than a passing highlight.
    pub fn add(&mut self, c: &Clip, im: &RgbaImage, level: f32, rgb_distance: &[u8]) {
        if level < 0.96 {
            return;
        }
        self.count += 1;
        self.sum += level;
        if self.distance.is_empty() {
            self.distance.resize(rgb_distance.len(), 0.);
        }
        if let Some(matrix) = self.matrix {
            let tone = matrix.value(rgb(&c.ink_color).map(f32::from));
            let [x, y, w, h] = crate::coords::pixel_rect(im.dimensions(), c.rect);
            for j in 0..h {
                for i in 0..w {
                    self.distance[(j * w + i) as usize] +=
                        (matrix.value(color(&im[(x + i, y + j)])) - tone).abs();
                }
            }
        } else {
            for (sum, &distance) in self.distance.iter_mut().zip(rgb_distance) {
                *sum += distance as f32;
            }
        }
    }

    pub fn fit(mut self, mask: &[u8], w: usize) -> Option<Rim> {
        let h = mask.len() / w;
        if self.count < 4 || w < 7 || h < 7 {
            return None;
        }
        let n = self.count as f32;
        let exposure = self.sum / n;
        for v in &mut self.distance {
            *v /= n;
        }
        let distance = self.distance;
        let mut edge = mask.to_vec();
        let mut error = if self.matrix.is_some() {
            vec![255; mask.len()]
        } else {
            vec![]
        };
        let smooth = [1, 4, 6, 4, 1];
        let slope = [-1, -2, 0, 2, 1];
        let pad = if self.matrix.is_some() { 3 } else { 2 };
        for y in pad..h - pad {
            for x in pad..w - pad {
                let i = y * w + x;
                if mask[i] >= 250 && self.matrix.is_none() {
                    continue;
                }
                let (mut dx, mut dy) = (0, 0);
                let mut solid = true;
                for j in 0..5 {
                    let row = (y + j - 2) * w + x - 2;
                    for k in 0..5 {
                        if mask[row + k] >= 128 {
                            dx += slope[k] * smooth[j];
                            dy += slope[j] * smooth[k];
                        } else if (1..4).contains(&j) && (1..4).contains(&k) {
                            solid = false;
                        }
                    }
                }
                let length = ((dx * dx + dy * dy) as f32).sqrt();
                if self.matrix.is_some() && solid {
                    edge[i] = 255;
                    error[i] = 6;
                    continue;
                }
                if length < 4. {
                    continue;
                }
                // Sample just outside the stroke along its outward normal.
                let index = |radius: f32| {
                    let step = |v: i32| (v as f32 * radius / length).round() as isize;
                    (i as isize - step(dy) * w as isize - step(dx)) as usize
                };
                if self.matrix.is_some() {
                    // In 4:2:x the chroma footprint does not coincide with
                    // luma. Measure luma separately and propagate variation
                    // in the background estimate as uncertainty in alpha.
                    let j = index(2.);
                    let bg = distance[j];
                    if bg < 20. || mask[j] >= 128 {
                        continue;
                    }
                    let a = ((1. - distance[i] / bg) / exposure).clamp(0., 1.);
                    let variation = (distance[index(1.5)] - distance[index(3.)]).abs();
                    let risk = ((3. + 0.4 * variation) * (1. - a) + 2.) / bg;
                    edge[i] = (255. * a).round() as u8;
                    error[i] = (255. * risk).round() as u8;
                } else {
                    let j = index(1.25);
                    if mask[j] < 128 && distance[j] > 24. {
                        edge[i] =
                            ((1. - distance[i] / distance[j]) * 255. / exposure).round() as u8;
                    }
                }
            }
        }
        Some(Rim {
            alpha: Matte::new(edge),
            luma: self.matrix.map(|matrix| Luma {
                matrix,
                uncertainty: Matte::new(error),
            }),
        })
    }
}
