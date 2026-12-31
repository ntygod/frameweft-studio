//! Keep native Y'CbCr planes resident through the compositor. An RGB plate is
//! materialized only for a CPU operator (e.g. inpainting, optical flow or a
//! fallback) and shared by all consumers at the same PTS.
use super::Wide;
use rayon::prelude::*;
use std::sync::OnceLock;

pub enum Native {
    Rgb(Wide),
    Edited(Box<super::Film>),
    // Only needed after a local edit to a high-depth, limited-range
    // plate with real luma above reference white. Normal pixels still
    // use all 16 bits. An auxiliary word stores positive excursions.
    Highlights(Wide, Vec<u32>),
    Yuv(Planar),
}
impl Native {
    pub fn base(&self) -> &Self {
        match self {
            Self::Edited(f) => &f.base,
            _ => self,
        }
    }
    pub fn local(&self) -> Option<&super::Film> {
        if let Self::Edited(f) = self {
            Some(f)
        } else {
            None
        }
    }
    pub fn dimensions(&self) -> (u32, u32) {
        match self {
            Self::Rgb(im) | Self::Highlights(im, _) => im.dimensions(),
            Self::Edited(f) => f.base.dimensions(),
            Self::Yuv(p) => p.size,
        }
    }
    pub fn bytes(&self) -> usize {
        match self {
            Self::Edited(f) => f.base.bytes() + f.bytes(),
            Self::Rgb(im) => im.as_raw().len() * 2,
            Self::Highlights(im, extra) => im.as_raw().len() * 2 + extra.len() * 4,
            Self::Yuv(p) => {
                p.buffer.len()
                    + p.rgb
                        .get()
                        .map_or(0, |v| v.0.as_raw().len() * 2 + v.1.len() * 4)
            }
        }
    }
    pub fn excess(&self) -> Option<&[u32]> {
        match self {
            Self::Rgb(_) | Self::Edited(_) => None,
            Self::Highlights(_, bits) => Some(bits),
            Self::Yuv(p) => p
                .rgb
                .get()
                .and_then(|(_, v)| (!v.is_empty()).then_some(v.as_slice())),
        }
    }
    pub fn painted(&self, im: Wide, offset: [u32; 2]) -> Self {
        let Some(extra) = self.excess() else {
            return Self::Rgb(im);
        };
        let source = self.rgb();
        let (w, h) = im.dimensions();
        let [x, y] = offset;
        if x + w > source.width() || y + h > source.height() {
            return Self::Rgb(im);
        }
        let mut copy = vec![0; w as usize * h as usize];
        let needed = copy
            .par_chunks_mut(w as usize)
            .enumerate()
            .map(|(j, line)| {
                let first = (y as usize + j) * source.width() as usize + x as usize;
                let mut any = false;
                for (i, &bits) in extra[first..first + line.len()].iter().enumerate() {
                    if bits != 0
                        && source.as_raw()[4 * (first + i)..][..3]
                            == im.as_raw()[4 * (j * w as usize + i)..][..3]
                    {
                        line[i] = bits;
                        any = true;
                    }
                }
                any
            })
            .reduce(|| false, |a, b| a || b);
        if needed {
            Self::Highlights(im, copy)
        } else {
            Self::Rgb(im)
        }
    }
    pub fn rgb(&self) -> &Wide {
        match self {
            Self::Rgb(im) | Self::Highlights(im, _) => im,
            Self::Edited(f) => f.flattened(),
            Self::Yuv(p) => &p.rgb.get_or_init(|| p.decode()).0,
        }
    }
}
pub struct Planar {
    size: (u32, u32),
    pub packed: (u32, u32),
    pub buffer: Vec<u8>,
    pub word: bool,
    // Plane width and height and the chroma siting offset in luma pixels.
    pub uv: [f32; 4],
    // Normalized texture sample -> signed chroma, normalized luma.
    pub levels: [f32; 4],
    // Cr to R,G and Cb to B,G.
    pub matrix: [f32; 4],
    rgb: OnceLock<(Wide, Vec<u32>)>,
}
type Taps = ([usize; 4], [f32; 4]);
#[inline]
fn taps(i: usize, n: usize, step: f32, phase: f32) -> Taps {
    let q = (i as f32 - phase) * step;
    let k = q.floor();
    let f = q - k;
    let idx = [-1, 0, 1, 2].map(|d| (k as i32 + d).clamp(0, n as i32 - 1) as usize);
    let f2 = f * f;
    let f3 = f2 * f;
    (
        idx,
        [
            -0.5 * f + f2 - 0.5 * f3,
            1. - 2.5 * f2 + 1.5 * f3,
            0.5 * f + 2. * f2 - 1.5 * f3,
            -0.5 * f2 + 0.5 * f3,
        ],
    )
}
#[inline]
fn filter((idx, f): Taps, read: impl Fn(usize) -> [f32; 2]) -> [f32; 2] {
    if f[1] == 1. {
        return read(idx[1]);
    }
    let a = idx.map(read);
    std::array::from_fn(|k| a[0][k] * f[0] + a[1][k] * f[1] + a[2][k] * f[2] + a[3][k] * f[3])
}

impl Planar {
    pub(super) fn cold(&self) -> bool {
        self.rgb.get().is_none()
    }
    // A donor sometimes contributes only a few hundred texels. Avoid
    // allocating a Wide per donor. Same siting, separable filter order,
    // matrix, rounding and white excursions as dense CPU reconstruction.
    pub(super) fn texel(&self, x: u32, y: u32) -> ([u16; 4], u32) {
        let (x, y) = (x as usize, y as usize);
        let (w, h) = (self.size.0 as usize, self.size.1 as usize);
        let (cw, ch) = (self.uv[0] as usize, self.uv[1] as usize);
        let v = if cw == w { w * ch } else { cw };
        let read = |i: usize| {
            if self.word {
                u16::from_le_bytes([self.buffer[2 * i], self.buffer[2 * i + 1]]) as f32 / 65535.
            } else {
                self.buffer[i] as f32 / 255.
            }
        };
        let u = taps(x, cw, self.uv[0] / w as f32, self.uv[2]);
        let t = taps(y, ch, self.uv[1] / h as f32, self.uv[3]);
        let uv = filter(u, |i| {
            filter(t, |j| {
                let k = (h + j) * w + i;
                [read(k), read(k + v)]
            })
        });
        self.pixel(read(y * w + x), uv)
    }
    #[inline]
    fn pixel(&self, y: f32, [u, v]: [f32; 2]) -> ([u16; 4], u32) {
        let [y_gain, y0, c_gain, c0] = self.levels;
        let [rv, gv, bu, gu] = self.matrix;
        let (l, u, v) = (y * y_gain - y0, u * c_gain - c0, v * c_gain - c0);
        let code = |r: f32| (r * 65535. + 0.5) as u16;
        let (r, g, b) = (l + rv * v, l + gv * v + gu * u, l + bu * u);
        let bits = if self.word && y0 > 0. && l > 1.00001 {
            let high = |c: f32| (((c - 1.) * 4096.).round() as u32).min(1023);
            high(r) | high(g) << 10 | high(b) << 20
        } else {
            0
        };
        ([code(r), code(g), code(b), 65535], bits)
    }
    // Read a contiguous plane or one active row at a time. The decoder
    // owns the gaps between rows and may leave them uninitialized.
    pub(crate) fn pack(
        w: u32,
        h: u32,
        bits: u32,
        sub: (u32, u32),
        siting: &str,
        space: i32,
        full: bool,
        steps: [usize; 3],
        copy: impl Fn(usize, usize, &mut [u8]),
    ) -> Native {
        let (cw, ch) = (w / sub.0, h / sub.1);
        let word = bits > 8;
        // 4:2:0 and 4:2:2 store Cb and Cr side by side under Y.
        // 4:4:4 stacks three full size planes vertically.
        let packed = (w, h + ch * (2 / sub.0));
        let stride = w as usize * if word { 2 } else { 1 };
        let half = stride / sub.0 as usize;
        let mut buffer = vec![0u8; stride * packed.1 as usize];
        for k in 0..3 {
            let (start, len, rows) = if k == 0 {
                (0, stride, h)
            } else {
                (
                    h as usize * stride
                        + if k == 1 {
                            0
                        } else if sub.0 == 1 {
                            ch as usize * stride
                        } else {
                            half
                        },
                    half,
                    ch,
                )
            };
            if len == stride && steps[k] == len {
                let n = rows as usize * stride;
                copy(k, 0, &mut buffer[start..start + n]);
            } else {
                for j in 0..rows as usize {
                    let i = start + j * stride;
                    copy(k, j * steps[k], &mut buffer[i..i + len]);
                }
            }
        }
        let left = matches!(siting, "left" | "topleft" | "bottomleft");
        let sy = match siting {
            "top" | "topleft" => 0.,
            "bottom" | "bottomleft" => 1.,
            _ => 0.5,
        };
        let (kr, kb) = match space {
            1 => (0.2126, 0.0722),
            9 => (0.2627, 0.0593),
            7 => (0.212, 0.087),
            _ => (0.299, 0.114),
        };
        let kg = 1. - kr - kb;
        let rv = 2. * (1. - kr);
        let bu = 2. * (1. - kb);
        let max = if word { 65535. } else { 255. };
        let shift = (1 << (bits - 8)) as f32;
        let (ys, black, cs) = if full {
            (256. * shift - 1., 0., 256. * shift - 1.)
        } else {
            (219. * shift, 16. * shift, 224. * shift)
        };
        Native::Yuv(Self {
            size: (w, h),
            packed,
            buffer,
            word,
            uv: [
                cw as f32,
                ch as f32,
                if sub.0 == 1 || left { 0. } else { 0.5 },
                if sub.1 == 1 { 0. } else { sy },
            ],
            levels: [max / ys, black / ys, max / cs, 128. * shift / cs],
            matrix: [rv, -kr * rv / kg, bu, -kb * bu / kg],
            rgb: OnceLock::new(),
        })
    }
    fn decode(&self) -> (Wide, Vec<u32>) {
        if self.word {
            self.expand(|i| {
                u16::from_le_bytes([self.buffer[i * 2], self.buffer[i * 2 + 1]]) as f32 / 65535.
            })
        } else {
            self.expand(|i| self.buffer[i] as f32 / 255.)
        }
    }
    fn expand(&self, sample: impl Fn(usize) -> f32 + Sync) -> (Wide, Vec<u32>) {
        let (w, h) = self.size;
        let mut out = Wide::new(w, h);
        let (w, h) = (w as usize, h as usize);
        let (cw, ch) = (self.uv[0] as usize, self.uv[1] as usize);
        let v = if w == cw { w * ch } else { cw };
        let chroma = |i| [sample(w * h + i), sample(w * h + i + v)];
        let cols: Vec<_> = (0..w)
            .map(|i| taps(i, cw, cw as f32 / w as f32, self.uv[2]))
            .collect();
        let mut bright = vec![Vec::<u32>::new(); h];
        out.as_mut()
            .par_chunks_exact_mut(w * 4)
            .zip(bright.par_iter_mut())
            .enumerate()
            .with_min_len(8)
            .for_each_init(
                || vec![[0f32; 2]; cw],
                |line, (y, (row, excess))| {
                    let t = taps(y, ch, ch as f32 / h as f32, self.uv[3]);
                    for (x, q) in line.iter_mut().enumerate() {
                        *q = filter(t, |i| chroma(i * w + x))
                    }
                    for (x, p) in row.chunks_exact_mut(4).enumerate() {
                        let (px, bits) =
                            self.pixel(sample(y * w + x), filter(cols[x], |i| line[i]));
                        p.copy_from_slice(&px);
                        if bits != 0 {
                            if excess.is_empty() {
                                excess.resize(w, 0)
                            }
                            excess[x] = bits;
                        }
                    }
                },
            );
        let mut extra = Vec::new();
        if bright.iter().any(|v| !v.is_empty()) {
            extra.reserve_exact(w * h);
            for row in bright {
                if row.is_empty() {
                    extra.resize(extra.len() + w, 0)
                } else {
                    extra.extend(row)
                }
            }
        }
        (out, extra)
    }
}
