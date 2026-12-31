//! Colour-managed path. Decode native YUV or straight 16-bit RGB. Render into
//! extended linear Rec.709 (negative components keep 2020 primaries, 1 =
//! 203 cd/m²); apply a display transform only when leaving the compositor.
use crate::{av, grade::*, inbetween::Pair, media, model::*};
use anyhow::{Context, Result};
use image::{GrayImage, ImageBuffer, Rgba, RgbaImage};
use rayon::prelude::*;
use std::{
    collections::VecDeque,
    sync::{Arc, OnceLock},
};
pub(crate) type Wide = ImageBuffer<Rgba<u16>, Vec<u16>>;
type Color = [f32; 3];
#[path = "local_color.rs"]
pub(crate) mod local;
#[path = "planar.rs"]
mod planar;
pub(crate) use local::{Film, Space};
pub use planar::{Native, Planar};

#[derive(Default)]
pub(crate) struct Deck {
    rgb: VecDeque<(i64, Arc<Native>)>,
    field: Option<Pair>,
    sampled: Option<(u32, Arc<Native>)>,
}
impl Deck {
    // Going backwards, fetching the older endpoint first can evict the
    // later one that is about to be read. Retain the common endpoint.
    pub fn prefer(&mut self, key: i64) {
        if let Some(i) = self.rgb.iter().position(|v| v.0 == key) {
            let keep = self.rgb.remove(i).unwrap();
            self.rgb.push_back(keep);
        }
    }
    pub fn fetch(&mut self, t: i64, read: impl FnOnce() -> Result<Native>) -> Result<Arc<Native>> {
        if let Some((_, v)) = self.rgb.iter().find(|q| q.0 == t) {
            return Ok(v.clone());
        }
        let im = Arc::new(read()?);
        if self.rgb.len() >= 2 {
            self.rgb.pop_front();
        }
        self.rgb.push_back((t, im.clone()));
        Ok(im)
    }
    pub fn draw(
        &mut self,
        a: i64,
        b: i64,
        x: Arc<Native>,
        y: Arc<Native>,
        phase: f32,
    ) -> Arc<Native> {
        if self.field.as_ref().is_none_or(|f| f.frames != [a, b]) {
            let (left, right) = rayon::join(|| x.rgb(), || y.rgb());
            self.field = Some(Pair::between(self.field.take(), [a, b], left, right));
            self.sampled = None;
        }
        let motion = &self.field.as_ref().unwrap().motion;
        if motion.cut {
            return if phase < 0.5 { x } else { y };
        }
        if let Some((key, still)) = &self.sampled
            && *key == phase.to_bits()
        {
            return still.clone();
        }
        let still = Arc::new(Native::Rgb(motion.interpolate(x.rgb(), y.rgb(), phase)));
        self.sampled = Some((phase.to_bits(), still.clone()));
        still
    }
}
pub fn proxy(src: &Wide) -> RgbaImage {
    let mut dst = RgbaImage::new(src.width(), src.height());
    dst.as_mut()
        .par_iter_mut()
        .zip(src.as_raw().par_iter())
        .with_min_len(65536)
        .for_each(|(d, &s)| *d = ((s as u32 + 128) / 257) as u8);
    dst
}
pub fn widen(src: &RgbaImage) -> Wide {
    let (w, h) = src.dimensions();
    Wide::from_raw(w, h, src.as_raw().iter().map(|&x| x as u16 * 257).collect()).unwrap()
}
struct Cursor {
    owner: String,
    path: std::path::PathBuf,
    signature: Option<(u64, std::time::SystemTime)>,
    size: (u32, u32),
    stream: av::Stream,
    setup: Interpret,
    rotation: i64,
    deck: Deck,
    signal: Signal,
}
#[derive(Default)]
pub(crate) struct Sources {
    pub(crate) ticket: av::Ticket,
    cursors: VecDeque<Cursor>,
}
impl Sources {
    // Park a second cursor for a second timeline clock. A moved cutout and
    // its plate still refer to exactly the same decoded native planes.
    pub(super) fn pair(
        &mut self,
        p: &Project,
        left: &Clip,
        right: &Clip,
        t: i64,
        sequential: bool,
    ) -> Result<[(Arc<Native>, Input); 2]> {
        let a = p.asset(&left.asset)?;
        let b = p.asset(&right.asset)?;
        if a.path == b.path
            && left.picture_key(t) == right.picture_key(t)
            && left.interpretation() == right.interpretation()
            && a.display_rotation == b.display_rotation
            && a.signal == b.signal
        {
            let frame = self.get(p, left, t, sequential)?;
            return Ok([frame.clone(), frame]);
        }
        let mut spare = Self {
            ticket: self.ticket.clone(),
            ..Default::default()
        };
        if let Some(i) = self
            .cursors
            .iter()
            .position(|s| s.path == b.path && (s.owner == right.id || a.path != b.path))
        {
            spare.cursors.push_back(self.cursors.remove(i).unwrap());
        }
        let (x, y) = rayon::join(
            || self.get(p, left, t, sequential),
            || spare.get(p, right, t, sequential),
        );
        self.cursors.append(&mut spare.cursors);
        if let Some(v) = self.cursors.pop_back() {
            self.cursors.push_front(v)
        }
        self.trim();
        Ok([x?, y?])
    }
    pub fn get(
        &mut self,
        p: &Project,
        c: &Clip,
        t: i64,
        sequential: bool,
    ) -> Result<(Arc<Native>, Input)> {
        self.get_at(p, c, t, sequential, None)
    }
    pub fn reference(&mut self, p: &Project, c: &Clip, f: i64) -> Result<Arc<Native>> {
        anyhow::ensure!(
            f >= 0 && f < p.frames(p.asset(&c.asset)?),
            "背景帧超出原片，请重新选取"
        );
        self.get_at(p, c, f, false, Some(f)).map(|(x, _)| x)
    }
    fn get_at(
        &mut self,
        p: &Project,
        c: &Clip,
        t: i64,
        sequential: bool,
        reference: Option<i64>,
    ) -> Result<(Arc<Native>, Input)> {
        let a = p.asset(&c.asset)?;
        let size = media::fit(p, a);
        let setup = c.interpretation();
        let sig = media::signature(a);
        let requested = reference.unwrap_or_else(|| c.local(t));
        let i = self
            .cursors
            .iter()
            .enumerate()
            .filter(|(_, v)| {
                v.path == a.path
                    && v.signature == sig
                    && a.signal.as_ref().is_none_or(|s| s == &v.signal)
            })
            .max_by_key(|(_, v)| {
                (
                    v.stream.warm(requested, p.rate()),
                    v.owner == c.id,
                    v.size == size && v.setup == setup,
                )
            })
            .map(|(i, _)| i);
        let rotation = a.display_rotation.unwrap_or_default();
        let mut item = if let Some(i) = i {
            self.cursors.remove(i).unwrap()
        } else {
            let signal = if let Some(s) = &a.signal {
                s.clone()
            } else {
                media::probe(&a.path)?.signal.unwrap_or_default()
            };
            let stream = av::Stream::open(a, false, 96 << 20, size.0 < 480)
                .context("精密调色需随附的 FFmpeg 动态库")?;
            Cursor {
                owner: c.id.clone(),
                path: a.path.clone(),
                signature: sig,
                size,
                setup,
                rotation,
                deck: Deck::default(),
                signal,
                stream,
            }
        };
        if item.owner != c.id {
            item.owner.clone_from(&c.id)
        }
        if size != item.size || setup != item.setup || rotation != item.rotation {
            item.rotation = rotation;
            item.deck = Deck::default();
            item.size = size;
            item.setup = setup
        }
        let clock = if a.kind == "image" {
            (0., 0., false, false)
        } else if let Some(f) = reference {
            (p.rate().sec(f), 0., false, false)
        } else if let Some(pos) = c.read_at(t) {
            if pos.reverse {
                item.stream.rewind_buffer(100 << 20)
            } else if sequential {
                item.stream.linear()
            }
            (
                pos.time / p.rate().hz(),
                pos.end / p.rate().hz(),
                true,
                pos.sampling == crate::retime::Sampling::Flow,
            )
        } else {
            if sequential {
                item.stream.linear()
            }
            (p.rate().sec(c.local(t)), 0., false, false)
        };
        item.stream.ticket = self.ticket.clone();
        let im = item.stream.wide(
            clock,
            size,
            a.display_rotation.unwrap_or_default(),
            setup,
            &item.signal.chroma,
            &mut item.deck,
        );
        let input = setup.convert(&item.signal, a.kind == "image");
        self.cursors.push_front(item);
        self.trim();
        Ok((im?, input))
    }
    pub(crate) fn active_stream(&self, a: &Asset, c: &Clip) -> Option<&av::Stream> {
        let sig = media::signature(a);
        self.cursors
            .iter()
            .find(|item| item.path == a.path && item.signature == sig && item.owner == c.id)
            .map(|item| &item.stream)
    }
    pub(crate) fn backfill(&mut self, epoch: &std::sync::atomic::AtomicU64, id: u64) {
        self.cursors
            .make_contiguous()
            .par_iter_mut()
            .for_each(|c| c.stream.backfill(epoch, id));
    }
    fn trim(&mut self) {
        self.cursors.truncate(4);
        let mut room = 256usize << 20;
        let budget = (160 << 20) / self.cursors.len().max(1);
        for v in &mut self.cursors {
            v.stream.budget(budget);
            // Keep the decoder, timestamps and motion field even if a UHD
            // conversion exceeds the RGB budget. Dropping the cursor here
            // forces a long-GOP seek on every frame of the next layer.
            let cost = v.deck.sampled.as_ref().map_or(0, |(_, im)| im.bytes());
            if cost > room {
                v.deck.sampled = None;
            } else {
                room -= cost;
            }
            let mut bytes = v.deck.rgb.iter().map(|a| a.1.bytes()).sum::<usize>();
            while bytes > room && !v.deck.rgb.is_empty() {
                bytes -= v.deck.rgb.pop_front().unwrap().1.bytes();
            }
            room -= bytes;
        }
    }
}

#[inline]
pub fn luma(c: Color) -> f32 {
    c[0] * 0.2126 + c[1] * 0.7152 + c[2] * 0.0722
}
#[inline]
fn y20(c: Color) -> f32 {
    c[0] * 0.2627 + c[1] * 0.6780 + c[2] * 0.0593
}
#[inline]
fn scale(c: Color, s: f32) -> Color {
    c.map(|x| x * s)
}
#[inline]
fn mix(a: Color, b: Color, t: f32) -> Color {
    if t == 1. {
        return b;
    }
    std::array::from_fn(|i| a[i] + t * (b[i] - a[i]))
}
#[inline]
fn ease(x: f32) -> f32 {
    let x = x.clamp(0., 1.);
    x * x * (3. - 2. * x)
}
#[inline]
pub fn s_decode(x: f32) -> f32 {
    if x <= 0.04045 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}
#[inline]
fn s_encode(x: f32) -> f32 {
    if x <= 0.0031308 {
        x * 12.92
    } else {
        1.055 * x.powf(1. / 2.4) - 0.055
    }
}
#[inline]
fn rec709([r, g, b]: Color) -> Color {
    [
        1.660491 * r - 0.587641 * g - 0.072850 * b,
        -0.124550 * r + 1.132900 * g - 0.008350 * b,
        -0.018151 * r - 0.100579 * g + 1.118730 * b,
    ]
}
#[inline]
fn rec2020([r, g, b]: Color) -> Color {
    [
        0.627404 * r + 0.329283 * g + 0.043313 * b,
        0.069097 * r + 0.919540 * g + 0.011363 * b,
        0.016391 * r + 0.088013 * g + 0.895596 * b,
    ]
}
fn pq_e(x: f32) -> f32 {
    let p = x.powf(32. / 2523.);
    ((p - 0.8359375).max(0.) / (18.8515625 - 18.6875 * p)).powf(16384. / 2610.) * (10000. / 203.)
}
fn pq_o(x: f32) -> f32 {
    let p = (x * 0.0203).powf(2610. / 16384.);
    ((0.8359375 + 18.8515625 * p) / (1. + 18.6875 * p)).powf(2523. / 32.)
}
fn hlg_e(x: f32) -> f32 {
    if x <= 0.5 {
        x * x / 3.
    } else {
        (((x - 0.55991073) / 0.17883277).exp() + 0.28466892) / 12.
    }
}
fn hlg_o(x: f32) -> f32 {
    if x <= 1. / 12. {
        (3. * x).sqrt()
    } else {
        0.17883277 * (12. * x - 0.28466892).ln() + 0.55991073
    }
}
// BT.709 is display-referred here: BT.1886 with a zero black pedestal.
// Per-code tables eliminate three exponentials per input and output pixel.
fn table(f: fn(f32) -> f32) -> Box<[f32]> {
    (0..65536).map(|i| f(i as f32 / 65535.)).collect()
}
fn decode_table(input: Input) -> &'static [f32] {
    static SDR: OnceLock<Box<[f32]>> = OnceLock::new();
    static SRGB: OnceLock<Box<[f32]>> = OnceLock::new();
    static PQ: OnceLock<Box<[f32]>> = OnceLock::new();
    static HLG: OnceLock<Box<[f32]>> = OnceLock::new();
    match input {
        Input::Pq => PQ.get_or_init(|| table(pq_e)),
        Input::Hlg => HLG.get_or_init(|| table(hlg_e)),
        Input::Srgb | Input::P3 => SRGB.get_or_init(|| table(s_decode)),
        _ => SDR.get_or_init(|| table(|x| x.powf(2.4))),
    }
}
#[inline]
#[cfg(test)]
fn decode(x: &[u16], tab: &[f32], i: Input) -> Color {
    decode_at(x, tab, i, 0)
}
#[inline]
fn decode_at(x: &[u16], tab: &[f32], i: Input, bits: u32) -> Color {
    let mut c = [tab[x[0] as usize], tab[x[1] as usize], tab[x[2] as usize]];
    if bits != 0 {
        for (k, channel) in c.iter_mut().enumerate() {
            let extra = (bits >> (10 * k)) & 1023;
            if extra != 0 {
                *channel = (1. + extra as f32 / 4096.).powf(2.4);
            }
        }
    }
    match i {
        Input::Pq | Input::Bt2020 => rec709(c),
        Input::Hlg => rec709(scale(c, 1000. / 203. * y20(c).powf(0.2))),
        Input::P3 => [
            1.22494 * c[0] - 0.22494 * c[1],
            -0.042057 * c[0] + 1.042057 * c[1],
            -0.019638 * c[0] - 0.078636 * c[1] + 1.098274 * c[2],
        ],
        _ => c,
    }
}
// Preserve the neutral axis and compress excursions toward grey, keeping hue.
#[inline]
fn gamut(c: Color, y: f32) -> Color {
    let low = c[0].min(c[1]).min(c[2]);
    let high = c[0].max(c[1]).max(c[2]);
    if low >= 0. && high <= 1. {
        return c;
    }
    let y = y.clamp(0., 1.);
    let mut k = 1f32;
    if low < 0. {
        k = k.min(y / (y - low).max(1e-8))
    }
    if high > 1. {
        k = k.min((1. - y) / (high - y).max(1e-8))
    }
    mix([y; 3], c, k)
}
#[inline]
fn key_space(c: Color) -> Color {
    // Preserve hue when sampling highlights brighter than diffuse white.
    let hi = c.into_iter().fold(1f32, f32::max);
    c.map(|v| v.max(0.) / hi)
}
fn map_sdr(mut c: Color, tone: bool) -> Color {
    let mut y = luma(c);
    if tone && y > 0.62 {
        let u = y - 0.62;
        let target = 0.62 + u / (1. + u / 0.38);
        c = scale(c, target / y);
        y = target;
    }
    gamut(c, y)
}
#[derive(Clone, Copy, PartialEq)]
#[repr(u32)]
pub enum Destination {
    Screen = 0,
    Sdr = 1,
    Pq = 2,
    Hlg = 3,
    Key = 4,
    // Signed working RGB + straight alpha for cached nested transforms.
    // Negative components are essential before the final gamut mapping.
    Reel = 5,
}
impl Destination {
    pub fn video(m: Master) -> Self {
        match m {
            Master::Pq => Self::Pq,
            Master::Hlg => Self::Hlg,
            _ => Self::Sdr,
        }
    }
    pub fn hdr(self) -> bool {
        matches!(self, Self::Pq | Self::Hlg)
    }
    fn lut(self) -> &'static [f32] {
        static SDR: OnceLock<Box<[f32]>> = OnceLock::new();
        static SRGB: OnceLock<Box<[f32]>> = OnceLock::new();
        static PQ: OnceLock<Box<[f32]>> = OnceLock::new();
        static HLG: OnceLock<Box<[f32]>> = OnceLock::new();
        match self {
            Self::Screen | Self::Key => SRGB.get_or_init(|| table(|x| s_encode(x * x))),
            Self::Sdr => SDR.get_or_init(|| table(|x| x.powf(2. / 2.4))),
            Self::Reel => &[],
            Self::Pq => PQ.get_or_init(|| table(|x| pq_o(x * x * x * x * (10000. / 203.)))),
            Self::Hlg => HLG.get_or_init(|| table(|x| hlg_o(x * x))),
        }
    }
    #[inline]
    fn encode(self, c: Color, tone: bool, tab: &[f32]) -> Color {
        match self {
            Self::Key => key_space(c).map(|v| tab[(v.sqrt() * 65535. + 0.5) as usize]),
            Self::Reel => c.map(|v| {
                let a = v.abs();
                (32768. + 32767. * v.signum() * (a / (a + 1.)).sqrt()) / 65535.
            }),
            Self::Pq => rec2020(c)
                .map(|v| tab[((v * 0.0203).clamp(0., 1.).sqrt().sqrt() * 65535. + 0.5) as usize]),
            Self::Hlg => {
                let x = scale(rec2020(c), 0.203);
                let k = y20(x).max(1e-8).powf(-1. / 6.);
                x.map(|v| tab[((v * k).clamp(0., 1.).sqrt() * 65535. + 0.5) as usize])
            }
            _ => map_sdr(c, tone).map(|v| tab[(v.clamp(0., 1.).sqrt() * 65535. + 0.5) as usize]),
        }
    }
}
// Stable interleaved gradient noise. No per-frame shimmer in a parked still.
#[inline]
fn noise(x: u32, y: u32) -> f32 {
    let p = (x.wrapping_mul(1125928).wrapping_add(y.wrapping_mul(97955))) & 0xffffff;
    ((p as f32 * (52.9829189 / 16777216.)).fract()) - 0.5
}
pub fn display(img: Wide) -> RgbaImage {
    let (w, h) = img.dimensions();
    let mut dst = RgbaImage::new(w, h);
    dst.as_mut()
        .par_chunks_mut(w as usize * 4)
        .enumerate()
        .with_min_len(12)
        .for_each(|(y, row)| {
            let start = y * w as usize * 4;
            for (x, (d, s)) in row
                .chunks_exact_mut(4)
                .zip(img.as_raw()[start..].chunks_exact(4))
                .enumerate()
            {
                let k = 0.5 + noise(x as u32, y as u32);
                for i in 0..3 {
                    d[i] = (s[i] as f32 * (1. / 257.) + k) as u8
                }
                d[3] = 255
            }
        });
    dst
}

// Packed C layout shared with linear.hlsl, one upload per layer. No model,
// filesystem or UI options cross this boundary.
#[repr(C)]
#[derive(Copy, Clone, Default, PartialEq)]
pub struct Params {
    pub sizes: [f32; 4],
    pub geo: [f32; 4],
    pub flags: [f32; 4],
    pub old: [f32; 4],
    pub gain: [f32; 4],
    pub zones: [f32; 4],
    pub hue: [f32; 4],
    pub window: [f32; 4],
    pub select: [f32; 4],
    pub key: [f32; 4],
    pub lutlo: [f32; 4],
    pub lutscale: [f32; 4],
    pub finish: [f32; 4],
    pub uv: [f32; 4],
    pub levels: [f32; 4],
    pub matrix: [f32; 4],
    pub crop: [f32; 4],
    pub border: [f32; 4],
    pub whites: [f32; 4],
    pub mask_pose: [f32; 4],
    pub mask_size: [f32; 4],
}
/// Same source texel centres and inverse pose as the selected object.
/// Only coverage travels to the adjustment layer, never the underlying RGB.
pub(crate) struct Coverage {
    pub dims: (u32, u32),
    pub samples: Vec<u16>,
    pub pose: [f32; 4],
    pub opacity: f32,
}
impl Coverage {
    #[inline]
    fn at(&self, x: f32, y: f32) -> f32 {
        let [cx, cy, c, s] = self.pose;
        let (dx, dy) = (x - cx, y - cy);
        let (w, h) = self.dims;
        let (x, y) = (
            dx * c + dy * s + w as f32 * 0.5,
            dy * c - dx * s + h as f32 * 0.5,
        );
        if x < 0. || y < 0. || x >= w as f32 || y >= h as f32 {
            return 0.;
        }
        let (x, y) = ((x - 0.5).max(0.), (y - 0.5).max(0.));
        let (i, j) = (x as u32, y as u32);
        let at = |a: u32, b: u32| self.samples[(a + b * w) as usize] as f32;
        let row = |b| {
            let v = at(i, b);
            v + (at((i + 1).min(w - 1), b) - v) * x.fract()
        };
        let v = row(j);
        (v + (row((j + 1).min(h - 1)) - v) * y.fract()) * (self.opacity / 65535.)
    }
}
pub struct Layer {
    pub id: String,
    pub im: Option<Arc<Native>>,
    pub(crate) mask: Option<Arc<Coverage>>,
    pub guard: Option<GrayImage>,
    pub lut: Option<Arc<Cube>>,
    pub params: Params,
    pub input: Input,
    pub blend: Blend,
}
pub(crate) fn inverse_pose(c: &Clip, t: i64, center: (f64, f64)) -> [f32; 4] {
    let (si, co) = c.val("angle", t).to_radians().sin_cos();
    let f = c.val("scale", t);
    [
        center.0 as f32,
        center.1 as f32,
        (co / f) as f32,
        (si / f) as f32,
    ]
}
impl Layer {
    pub fn new(
        p: &Project,
        c: &Clip,
        t: i64,
        raw: bool,
        im: Option<Arc<Native>>,
        input: Input,
        center: (f64, f64),
    ) -> Self {
        use Knob::*;
        let (iw, ih) = im
            .as_ref()
            .map_or((p.width, p.height), |im| im.dimensions());
        let mut q = Params::default();
        if c.nested() && !raw && (c.rect != [0., 0., 1., 1.] || c.mask == "ellipse" || c.halo > 0.)
        {
            q.crop = c.rect.map(|v| v as f32);
            q.border = [
                if c.mask == "ellipse" { 2. } else { 1. },
                c.halo as f32,
                0.,
                0.,
            ];
        }
        q.sizes = [iw as f32, ih as f32, p.width as f32, p.height as f32];
        let base = im.as_deref().map(Native::base);
        q.whites[1] = matches!(im.as_deref(), Some(Native::Edited(_))) as u8 as f32;
        if let Some(Native::Yuv(y)) = base {
            q.uv = y.uv;
            q.levels = y.levels;
            q.matrix = y.matrix;
        }
        if matches!(input, Input::Bt709 | Input::Bt2020) && !c.nested() {
            q.whites[0] = match base {
                Some(Native::Yuv(v)) if v.word && v.levels[1] > 0. => 1.,
                Some(Native::Highlights(..)) => 2.,
                _ => 0.,
            }
        }
        q.geo = inverse_pose(c, t, center);
        let alpha = (c.val("opacity", t) * c.fade(t)) as f32;
        let empty = Grade::default();
        let g = c.grade.as_ref().filter(|g| !raw && !g.bypass);
        let lut = g.and(c.cube.clone());
        let g = g.unwrap_or(&empty);
        let v = |k| g.at(c, t, k);
        let blend = g.blend;
        q.flags = [
            alpha,
            blend as u8 as f32,
            if im.is_none() { 1. } else { 0. },
            if c.nested() { 7. } else { input as u8 as f32 },
        ];
        if !raw {
            q.old = [
                c.brightness as f32,
                c.contrast as f32,
                c.saturation as f32,
                if c.brightness == 0. && c.contrast == 1. && c.saturation == 1. {
                    0.
                } else {
                    1.
                },
            ]
        }
        let (temp, tint) = (v(Temperature), v(Tint));
        let wb = [
            (temp * 0.65 + tint * 0.22).exp2(),
            (-0.50 * tint).exp2(),
            (-temp * 0.8 + tint * 0.18).exp2(),
        ];
        let a = scale(wb, v(Exposure).exp2() / luma(wb));
        q.gain = [a[0], a[1], a[2], v(Contrast) - 1.];
        q.zones = [v(Shadows), v(Midtones), v(Highlights), v(Saturation)];
        let (s, h) = v(Hue).to_radians().sin_cos();
        q.hue = [
            h,
            s,
            v(Skin),
            if c.grade.as_ref().is_some_and(|g| g.bypass) || raw {
                0.
            } else {
                v(Strength)
            },
        ];
        if let Some([x, y, w, h]) = g.ellipse {
            q.window = [x + w / 2., y + h / 2., 2. / w, 2. / h]
        }
        q.select = [
            g.feather.max(0.0001),
            if g.inverse { 1. } else { 0. },
            0.,
            0.,
        ];
        if !g.key.is_empty() {
            let [r, gc, b] = rgb(&g.key).map(|c| s_decode(c as f32 / 255.).sqrt());
            q.key = [r, gc, b, g.radius.max(0.015)];
        }
        if let Some(l) = &lut {
            for k in 0..3 {
                q.lutlo[k] = l.lo[k];
                q.lutscale[k] = (l.n - 1) as f32 / (l.hi[k] - l.lo[k]);
            }
            q.lutlo[3] = l.n as f32;
            q.lutscale[3] = v(LutMix);
        }
        let changing = blend != Blend::Normal
            || g.values.iter().any(|(k, x)| *x != k.neutral())
            || lut.is_some()
            || c.keys.keys().any(|k| k.starts_with("grade."));
        if !changing || raw || c.grade.as_ref().is_none_or(|g| g.bypass) {
            q.hue[3] = 0.
        }
        Self {
            id: c.id.clone(),
            im,
            mask: None,
            guard: None,
            lut,
            params: q,
            input,
            blend,
        }
    }
    pub fn guard(&mut self, im: GrayImage) {
        self.guard = Some(im);
        self.params.select[3] = 1.
    }
    pub fn show_matte(&mut self) {
        self.params.flags[1] = -1.;
        self.params.hue[3] = 1.;
    }
    pub(crate) fn mask(&mut self, im: Option<Arc<Coverage>>) {
        if let Some(m) = &im {
            self.params.select[2] = 1.;
            self.params.mask_pose = m.pose;
            self.params.mask_size = [m.dims.0 as f32, m.dims.1 as f32, m.opacity, 0.];
        } else {
            self.params.select[2] = 0.;
            self.params.hue[3] = 0.;
        }
        self.mask = im;
    }
    pub fn flat(p: &Project, im: Wide, input: Input, blend: Blend) -> Self {
        let mut layer = Self::new(
            p,
            &Clip::default(),
            0,
            false,
            Some(Arc::new(Native::Rgb(im))),
            input,
            (p.width as f64 / 2., p.height as f64 / 2.),
        );
        layer.params.flags[1] = blend as u8 as f32;
        layer.blend = blend;
        if blend != Blend::Normal {
            layer.params.hue[3] = 1.;
        }
        layer
    }
    #[inline]
    fn grade(&self, mut c: Color, uv: [f32; 2], background: Color) -> Color {
        let q = &self.params;
        if q.old[3] > 0. {
            let y = luma(c);
            c = c.map(|x| (y + (x - y) * q.old[2] - 0.18) * q.old[1] + 0.18 + q.old[0])
        }
        if q.hue[3] <= 0. {
            return if q.flags[1] < 0. { [0.; 3] } else { c };
        }
        let mut m = 1.;
        if q.window[2] > 0. {
            let dx = (uv[0] - q.window[0]) * q.window[2];
            let dy = (uv[1] - q.window[1]) * q.window[3];
            m = ease((1. - (dx * dx + dy * dy).sqrt()) / q.select[0])
        }
        if let Some(mask) = &self.mask {
            m *= mask.at(uv[0] * q.sizes[0], uv[1] * q.sizes[1])
        }
        if q.key[3] > 0. {
            let s = key_space(c);
            let d = std::array::from_fn::<_, 3, _>(|i| s[i].sqrt() - q.key[i]);
            let d = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() / q.key[3];
            m *= 1. - ease((d - 0.45) / 0.55);
        }
        if q.select[1] > 0. {
            m = 1. - m
        }
        if q.flags[1] < 0. {
            return [s_decode(m); 3];
        }
        m *= q.hue[3];
        if m <= 0. {
            return c;
        }
        if q.hue[2] > 0. {
            let [r, g, b] = c.map(|v| v.max(0.).sqrt());
            let d = r - b;
            let k = ease((d - 0.02) * 14.)
                * ease(1. - ((g - b) / d.max(0.001) - 0.39).abs() * 3.2)
                * ease((b - 0.035) * 10.);
            m *= 1. - k * q.hue[2] * 0.78;
        }
        let mut v: Color = std::array::from_fn(|i| c[i] * q.gain[i]);
        let y = luma(v).max(0.00001526);
        let mut l = 1.;
        if q.gain[3] != 0. {
            l = (y / 0.18).powf(q.gain[3]);
        }
        if q.zones[0] != 0. || q.zones[1] != 0. || q.zones[2] != 0. {
            let mid = y / (y + 0.18);
            let low = (1. - mid) * (1. - mid);
            let high = mid * mid;
            l *= (q.zones[0] * low + q.zones[1] * (1. - low - high) + q.zones[2] * high).exp2()
        }
        if q.hue[1] != 0. || q.zones[3] != 1. {
            let (x, z) = (v[0] - y, v[2] - y);
            let a = q.zones[3] * (x * q.hue[0] - z * q.hue[1]);
            let b = q.zones[3] * (x * q.hue[1] + z * q.hue[0]);
            v = [a + y, y - (a * 0.2126 + b * 0.0722) / 0.7152, b + y]
        }
        v = scale(v, l);
        if let Some(lut) = &self.lut {
            let x = v.map(|r| r.clamp(0., 1.).powf(1. / 2.4));
            let mapped = lookup(lut, x, q);
            for i in 0..3 {
                let val = mapped[i].max(0.).powf(2.4);
                v[i] += (val - v[i].clamp(0., 1.)) * q.lutscale[3]
            }
        }
        // Blend is an operation inside the grade. A masked-out adjustment,
        // including a missing tracker frame, must remain an identity.
        mix(c, blend(background, v, self.blend), m)
    }
}
fn lookup(l: &Cube, x: Color, p: &Params) -> Color {
    let a: Color =
        std::array::from_fn(|i| ((x[i] - p.lutlo[i]) * p.lutscale[i]).clamp(0., (l.n - 1) as f32));
    let [r, g, b] = a.map(|x| (x as usize).min(l.n - 2));
    let i = (b * l.n + g) * l.n + r;
    let red = |j: usize| mix(l.data[i + j], l.data[i + j + 1], a[0] - r as f32);
    let green = |j| mix(red(j), red(j + l.n), a[1] - g as f32);
    mix(green(0), green(l.n * l.n), a[2] - b as f32)
}
#[inline]
fn blend(a: Color, b: Color, mode: Blend) -> Color {
    if mode == Blend::Normal {
        return b;
    }
    std::array::from_fn(|i| {
        let (x, y) = (a[i], b[i]);
        match mode {
            Blend::Normal => y,
            Blend::Multiply => x * y,
            Blend::Screen => x + y - x * y,
            Blend::Add => x + y,
            Blend::Difference => (x - y).abs(),
            Blend::Overlay => {
                if x < 0.5 {
                    2. * x * y
                } else {
                    1. - 2. * (1. - x) * (1. - y)
                }
            }
            Blend::Softlight => {
                if y < 0.5 {
                    x - (1. - 2. * y) * x * (1. - x)
                } else {
                    x + (2. * y - 1.)
                        * ((if x < 0.25 {
                            ((16. * x - 12.) * x + 4.) * x
                        } else {
                            x.max(0.).sqrt()
                        }) - x)
                }
            }
        }
    })
}
pub fn transparent(w: u32, h: u32, mut layer: Layer, tone: bool) -> Wide {
    // The blend operator requires a destination. Export straight, unblended RGB.
    layer.blend = Blend::Normal;
    cpu::<true>(w, h, &[layer], Destination::Screen, tone)
}
fn cpu<const STRAIGHT: bool>(
    w: u32,
    h: u32,
    layers: &[Layer],
    dest: Destination,
    tone: bool,
) -> Wide {
    let mut out = Wide::new(w, h);
    let end = dest.lut();
    let tables: Vec<_> = layers
        .iter()
        .map(|l| {
            let lut = if l.params.flags[3] == 7. {
                static SIGNED: OnceLock<Box<[f32]>> = OnceLock::new();
                SIGNED
                    .get_or_init(|| {
                        table(|v| {
                            let x = (v * 65535. - 32768.) / 32767.;
                            x.abs() * x / (1. - x * x).max(1e-6)
                        })
                    })
                    .as_ref()
            } else {
                decode_table(l.input)
            };
            let base = l.im.as_deref().map(Native::base);
            let rgb = base.map(|s| s.rgb());
            let levels = if l.params.whites[0] > 0. {
                base.and_then(|v| v.excess())
            } else {
                None
            };
            (lut, rgb, levels, l.im.as_deref().and_then(Native::local))
        })
        .collect();
    out.as_mut()
        .par_chunks_mut(w as usize * 4)
        .with_min_len(6)
        .enumerate()
        .for_each(|(y, row)| {
            for (x, z) in row.chunks_exact_mut(4).enumerate() {
                let mut bg = [0.; 3];
                let mut coverage = 0f32;
                for (layer, (table, image, levels, local)) in layers.iter().zip(&tables) {
                    let q = &layer.params;
                    let mut alpha = q.flags[0];
                    if let Some(g) = &layer.guard {
                        alpha *= 1. - g[(x as u32, y as u32)][0] as f32 / 255.;
                    }
                    if alpha <= 0. {
                        continue;
                    }
                    let (v, uv) = if let Some(s) = image {
                        let dx = x as f32 + 0.5 - q.geo[0];
                        let dy = y as f32 + 0.5 - q.geo[1];
                        let px = dx * q.geo[2] + dy * q.geo[3] + q.sizes[0] * 0.5;
                        let py = dy * q.geo[2] - dx * q.geo[3] + q.sizes[1] * 0.5;
                        if px < 0. || py < 0. || px >= q.sizes[0] || py >= q.sizes[1] {
                            continue;
                        }
                        let uv = [px / q.sizes[0], py / q.sizes[1]];
                        let ox = (px - 0.5).max(0.);
                        let oy = (py - 0.5).max(0.);
                        let (i, j) = (ox as usize, oy as usize);
                        let (u, v) = (ox - i as f32, oy - j as f32);
                        let pitch = s.width() as usize;
                        let n = (i + j * pitch) * 4;
                        let d = &s.as_raw()[n..];
                        // A repaired texel overrides the source in linear light.
                        // Keep native alpha weights and the same four taps even
                        // outside the patch, including under a fractional transform.
                        let read = |x: usize, y: usize, offset: usize| {
                            if let Some(film) = local
                                && let Some(p) = film.rows[y].get(x as u32)
                            {
                                return (local::rgb(p), p[3] * 65535.);
                            }
                            let p = &d[offset..];
                            (
                                decode_at(
                                    p,
                                    table,
                                    layer.input,
                                    levels.map_or(0, |v| v[(n + offset) / 4]),
                                ),
                                p[3] as f32,
                            )
                        };
                        if u == 0. && v == 0. {
                            let (c, a) = read(i, j, 0);
                            alpha *= a / 65535.;
                            (c, uv)
                        } else {
                            let x1 = (i + 1).min(pitch - 1);
                            let y1 = (j + 1).min(s.height() as usize - 1);
                            let right = (x1 - i) * 4;
                            let down = (y1 - j) * pitch * 4;
                            let mut sum = [0.; 3];
                            let mut weight = 0.;
                            for (x, y, offset, f) in [
                                (i, j, 0, (1. - u) * (1. - v)),
                                (x1, j, right, u * (1. - v)),
                                (i, y1, down, (1. - u) * v),
                                (x1, y1, down + right, u * v),
                            ] {
                                let (c, a) = read(x, y, offset);
                                let a = f * a;
                                for k in 0..3 {
                                    sum[k] += a * c[k]
                                }
                                weight += a;
                            }
                            alpha *= weight / 65535.;
                            (scale(sum, 1. / weight.max(1e-10)), uv)
                        }
                    } else {
                        (
                            bg,
                            [(x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32],
                        )
                    };
                    if alpha <= 0. {
                        continue;
                    }
                    if q.border[0] > 0. {
                        let d =
                            |i: usize| (uv[i] - q.crop[i] - q.crop[i + 2] * 0.5).abs() * q.sizes[i];
                        let (a, b) = (q.crop[2] * q.sizes[0] * 0.5, q.crop[3] * q.sizes[1] * 0.5);
                        let sd = if q.border[0] > 1. {
                            (1. - (d(0) / a).hypot(d(1) / b)) * a.min(b)
                        } else {
                            (a - d(0)).min(b - d(1))
                        };
                        alpha *= ((sd + 0.5) / (1. + q.border[1])).clamp(0., 1.);
                    }
                    let c = layer.grade(v, uv, bg);
                    if STRAIGHT || dest == Destination::Reel {
                        if image.is_some() {
                            coverage += alpha * (1. - coverage);
                            bg = mix(bg, c, alpha / coverage.max(1e-10));
                        } else {
                            bg = mix(bg, c, alpha)
                        }
                    } else {
                        bg = mix(bg, c, alpha);
                    }
                }
                let c = dest.encode(bg, tone, end);
                for i in 0..3 {
                    z[i] = (c[i] * 65535. + 0.5) as u16
                }
                if STRAIGHT || dest == Destination::Reel {
                    z[3] = (coverage * 65535. + 0.5) as u16;
                    if z[3] == 0 {
                        z[..3].fill(0)
                    }
                } else {
                    z[3] = 65535;
                }
            }
        });
    out
}
#[derive(Default)]
pub struct Engine {
    pub sources: Sources,
    gpu: crate::prism::Gpu,
}
pub(crate) struct Exposure {
    size: (u32, u32),
    layers: Vec<Layer>,
    dest: Destination,
    tone: bool,
    pending: Option<crate::prism::Pending<u16>>,
}
impl Engine {
    pub fn queue(
        &mut self,
        w: u32,
        h: u32,
        layers: Vec<Layer>,
        dest: Destination,
        tone: bool,
    ) -> Exposure {
        let pending = self.gpu.submit(
            (w, h),
            &layers,
            dest,
            tone,
            if w % 4 == 0 && h <= 16384 / 3 {
                crate::prism::Transfer::Planar
            } else {
                crate::prism::Transfer::Pixels
            },
        );
        Exposure {
            size: (w, h),
            layers,
            dest,
            tone,
            pending,
        }
    }
    pub fn resolve(&mut self, x: Exposure) -> Vec<u16> {
        let (w, h) = x.size;
        let image = if let Some(v) = x.pending.and_then(|p| self.gpu.finish(p)) {
            if v.len() == w as usize * h as usize * 3 {
                return v;
            }
            Wide::from_raw(w, h, v).unwrap()
        } else {
            cpu::<false>(w, h, &x.layers, x.dest, x.tone)
        };
        // Same planar wire format on a device failure or non-aligned canvas.
        let n = w as usize * h as usize;
        let mut rgb = vec![0u16; 3 * n];
        let (g, br) = rgb.split_at_mut(n);
        let (b, r) = br.split_at_mut(n);
        g.par_chunks_mut(8192)
            .zip(b.par_chunks_mut(8192))
            .zip(r.par_chunks_mut(8192))
            .zip(image.as_raw().par_chunks(8192 * 4))
            .for_each(|(((g, b), r), rgba)| {
                for (i, pixel) in rgba.chunks_exact(4).enumerate() {
                    (g[i], b[i], r[i]) = (pixel[1], pixel[2], pixel[0]);
                }
            });
        rgb
    }
    pub fn monitor(&mut self, w: u32, h: u32, layers: &[Layer], tone: bool) -> RgbaImage {
        self.screen((w, h), layers, tone, (w, h))
    }
    pub fn screen(
        &mut self,
        size: (u32, u32),
        layers: &[Layer],
        tone: bool,
        target: (u32, u32),
    ) -> RgbaImage {
        let resize = (size != target).then_some(target);
        self.gpu
            .submit(
                size,
                layers,
                Destination::Screen,
                tone,
                resize.map_or(
                    crate::prism::Transfer::Pixels,
                    crate::prism::Transfer::Monitor,
                ),
            )
            .and_then(|pending| self.gpu.finish(pending))
            .and_then(|v| RgbaImage::from_raw(target.0, target.1, v))
            .unwrap_or_else(|| {
                let im = display(cpu::<false>(
                    size.0,
                    size.1,
                    layers,
                    Destination::Screen,
                    tone,
                ));
                if let Some((w, h)) = resize {
                    crate::preview::resize(&im, w, h)
                } else {
                    im
                }
            })
    }
    pub fn draw(
        &mut self,
        w: u32,
        h: u32,
        layers: &[Layer],
        dest: Destination,
        tone: bool,
    ) -> Wide {
        self.gpu
            .render(w, h, layers, dest, tone)
            .and_then(|v| Wide::from_raw(w, h, v))
            .unwrap_or_else(|| cpu::<false>(w, h, layers, dest, tone))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn ramp(w: u32, h: u32, space: i32, y: &[u8], uv: &[u8]) -> Native {
        let planes = [y, uv, uv];
        Planar::pack(
            w,
            h,
            10,
            (1, 1),
            "",
            space,
            false,
            [w as usize * 2; 3],
            |k, offset, dst| dst.copy_from_slice(&planes[k][offset..offset + dst.len()]),
        )
    }

    #[test]
    fn local_repair_native_ramp() {
        // A lost horizontal band on a ten-bit ramp. Compare inside the
        // repaired strokes and outside the write support, before encoding.
        let (w, h) = (768u32, 40u32);
        let p = Project::new("", w, h, 24);
        let layer = Clip {
            kind: "patch".into(),
            rect: [0.125, 0.25, 0.75, 0.5],
            repair: "vertical".into(),
            ..Default::default()
        };
        let code = |x: u32| 100 + x as u16;
        let y: Vec<_> = (0..h)
            .flat_map(|j| {
                (0..w).flat_map(move |i| {
                    (if (10..30).contains(&j) && (96..672).contains(&i) {
                        940
                    } else {
                        code(i)
                    })
                    .to_le_bytes()
                })
            })
            .collect();
        let uv: Vec<_> = vec![512u16; (w * h) as usize]
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect();
        let native = Arc::new(ramp(w, h, 9, &y, &uv));
        let mut bytes = proxy(native.rgb());
        let mut old = bytes.clone();
        crate::render::repair(&mut old, &layer, 0);
        let mut gpu = crate::prism::Gpu::default();
        for (input, dest) in [(Input::Pq, Destination::Pq), (Input::Hlg, Destination::Hlg)] {
            bytes = proxy(native.rgb());
            let mut out = Film::new(native.clone(), input);
            crate::retouch::Reference::default()
                .restore(
                    &p,
                    &Clip::default(),
                    &layer,
                    0,
                    &mut bytes,
                    &mut out,
                    &[],
                    None,
                )
                .unwrap();
            let mut glyph = RgbaImage::from_pixel(3, 1, Rgba([255; 4]));
            glyph[(1, 0)][3] = 128;
            let prior = out.at(181, 20);
            crate::render::draw_to(
                &mut bytes,
                &glyph,
                &Clip::default(),
                0,
                181.5,
                20.5,
                false,
                Some(&mut out),
            );
            assert!((out.at(180, 20)[0] - 1.).abs() < 1e-6);
            assert!((out.at(181, 20)[0] - (prior[0] * 127. + 128.) / 255.).abs() < 1e-6);
            // Exercise a whole clipped span and a fractional matte alongside
            // colour edits in the same sparse atlas.
            out.clip(&mut bytes, |x, y| match (x, y) {
                (128..=191, 23) => 0.,
                (200, 23) => 0.375,
                _ => 1.,
            });
            assert_eq!(out.at(145, 23)[3], 0.);
            assert_eq!(out.at(200, 23)[3], 0.375);
            let build = |im| {
                [Layer::new(
                    &p,
                    &Clip::default(),
                    0,
                    false,
                    Some(im),
                    input,
                    (w as f64 / 2., h as f64 / 2.),
                )]
            };
            let edited = build(out.finish());
            let reference = build(native.clone());
            let a = cpu::<false>(w, h, &edited, dest, false);
            let b = cpu::<false>(w, h, &reference, dest, false);
            for (x, y, p) in a.enumerate_pixels() {
                if !(10..30).contains(&y) || !(96..672).contains(&x) {
                    assert_eq!(p, &b[(x, y)])
                }
            }
            let recovered = |v: u16| (v as f32 * 876. / 65535. + 64.).round() as u16;
            let mut error = 0;
            let mut levels = std::collections::HashSet::new();
            let mut before = std::collections::HashSet::new();
            for i in 100..668 {
                let result = recovered(a[(i, 18)][0]);
                before.insert(old[(i, 18)][0]);
                levels.insert(result);
                error = error.max(code(i).abs_diff(result));
            }
            eprintln!(
                "{input:?}: repaired {} -> {} distinct codes; max error {error}",
                before.len(),
                levels.len()
            );
            assert_eq!(error, 0);
            assert!(levels.len() > before.len());
            if let Some(g) = gpu.render::<u16>(w, h, &edited, dest, false) {
                let original = gpu.render::<u16>(w, h, &reference, dest, false).unwrap();
                let mut drift = 0;
                for (i, px) in g.chunks_exact(4).enumerate() {
                    let (x, y) = (i as u32 % w, i as u32 / w);
                    if !(10..30).contains(&y) || !(96..672).contains(&x) {
                        assert_eq!(px, &original[4 * i..4 * i + 4])
                    }
                    drift = drift.max(recovered(px[0]).abs_diff(recovered(a[(x, y)][0])));
                }
                eprintln!("device max difference {drift} codes");
                assert!(drift <= 1);
            }
        }
    }
    // Check the full limited-range code ladder before chroma reduction and
    // compression. Earlier packed conversion merged codes before the grade.
    #[test]
    fn ten_bit_roundtrip() {
        let y: Vec<_> = (64u16..=940).flat_map(u16::to_le_bytes).collect();
        let uv: Vec<_> = vec![512u16; 877]
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect();
        let native = ramp(877, 1, 1, &y, &uv);
        for (input, out) in [
            (Input::Bt709, Destination::Sdr),
            (Input::Pq, Destination::Pq),
            (Input::Hlg, Destination::Hlg),
        ] {
            let from = decode_table(input);
            let to = out.lut();
            for (n, p) in native.rgb().pixels().enumerate() {
                let rgb = out.encode(decode(&p.0, from, input), false, to);
                for v in rgb {
                    assert_eq!(
                        (v * 876.).round() as usize,
                        n,
                        "{input:?} mismatch at {}",
                        n + 64
                    )
                }
            }
        }
    }
    #[test]
    fn white_headroom_after_repair() {
        let p = Project::new("", 4, 2, 24);
        let y: Vec<_> = [940u16, 960, 980, 1000]
            .repeat(2)
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect();
        let uv: Vec<_> = vec![512u16; 8]
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect();
        let source = ramp(4, 2, 1, &y, &uv);
        let mut tile = source.rgb().clone();
        tile[(2, 1)] = Rgba([8192, 8192, 8192, 65535]);
        let edited = source.painted(tile, [0, 0]);
        let mut gpu = crate::prism::Gpu::default();
        for image in [source, edited] {
            let mut layer = Layer::new(
                &p,
                &Clip::default(),
                0,
                false,
                Some(Arc::new(image)),
                Input::Bt709,
                (2., 1.),
            );
            layer.params.old = [-0.32, 1., 1., 1.];
            let stack = [layer];
            let reference = cpu::<false>(4, 2, &stack, Destination::Sdr, false);
            for i in 1..4 {
                assert!(reference[(i, 0)][0] > reference[(i - 1, 0)][0] + 500)
            }
            if let Some(device) = gpu.render::<u16>(4, 2, &stack, Destination::Sdr, false) {
                for (a, b) in reference.as_raw().iter().zip(device) {
                    assert!(a.abs_diff(b) <= 6, "{a} / {b}")
                }
            }
        }
    }
    #[test]
    fn adjustment_blend_cannot_escape_selection() {
        let p = Project::new("", 4, 2, 24);
        let mut c = Clip::default();
        c.grade = Some(Grade {
            blend: Blend::Multiply,
            ..Grade::default()
        });
        let mut l = Layer::new(&p, &c, 0, false, None, Input::Srgb, (0., 0.));
        let src = [0.5f32; 3];
        l.mask(Some(Arc::new(Coverage {
            dims: (2, 1),
            samples: vec![0, 65535],
            pose: [2., 1., 0.5, 0.],
            opacity: 1.,
        })));
        assert_eq!(l.grade(src, [0.25, 0.5], src), src);
        assert_eq!(l.grade(src, [0.75, 0.5], src), [0.25; 3]);
        l.mask(None);
        assert_eq!(l.grade(src, [0.75, 0.5], src), src);
    }
}
