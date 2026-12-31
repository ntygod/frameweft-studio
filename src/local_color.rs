//! Editable regions of a decoded plate. Analysis sees transfer-encoded
//! thumbnails, colour reconstruction sees the native samples. Store only
//! touched spans, straight FP32 in the compositor's linear primaries.
use super::*;
pub(crate) type Pixel = [f32; 4];
pub(crate) fn rgba(rgb: Color, alpha: f32) -> Pixel {
    [rgb[0], rgb[1], rgb[2], alpha]
}
#[inline]
pub(crate) fn rgb(p: Pixel) -> Color {
    [p[0], p[1], p[2]]
}

#[derive(Clone, Copy)]
pub(crate) struct Space {
    pub input: Input,
    table: &'static [f32],
}
impl Space {
    pub fn new(input: Input) -> Self {
        Self {
            input,
            table: decode_table(input),
        }
    }
    #[inline]
    pub fn light(self, c: Color) -> Color {
        // Registration, lighting biases and old plate metadata are expressed
        // in native code units (255 = nominal white), not display sRGB.
        let codes = c.map(|v| (v * 257.).round() as u16);
        let mut bits = 0;
        if matches!(self.input, Input::Bt709 | Input::Bt2020) {
            for (k, v) in c.into_iter().enumerate() {
                if v > 255. {
                    bits |= (((v / 255. - 1.) * 4096.).round() as u32).min(1023) << (10 * k)
                }
            }
        }
        decode_at(&codes, self.table, self.input, bits)
    }
    /// Inverse of decode_at. Never apply a display rolloff, key-space clamp
    /// or gamut mapping on the way back into the tracking/lighting domain.
    pub fn code(self, c: Color) -> Color {
        let v = match self.input {
            Input::Pq | Input::Bt2020 => rec2020(c),
            Input::Hlg => {
                let v = scale(rec2020(c), 203. / 1000.);
                scale(v, y20(v).max(1e-10).powf(-1. / 6.))
            }
            Input::P3 => [
                0.822462 * c[0] + 0.177538 * c[1],
                0.033194 * c[0] + 0.966806 * c[1],
                0.017083 * c[0] + 0.072397 * c[1] + 0.910520 * c[2],
            ],
            _ => c,
        };
        v.map(|q| {
            255. * match self.input {
                Input::Pq => pq_o(q.max(0.)),
                Input::Hlg => hlg_o(q.max(0.)),
                Input::Srgb | Input::P3 => s_encode(q.max(0.)),
                _ => q.max(0.).powf(1. / 2.4),
            }
        })
    }
    /// Project a sparse set of source locations without materializing
    /// unused RGB planes. Use the existing wide path for large regions.
    pub fn donor(self, source: &Native, count: usize) -> impl Fn(f32, f32) -> Color + Sync + '_ {
        let size = source.dimensions();
        let sparse = match source {
            Native::Yuv(y) if y.cold() && count < (size.0 as usize * size.1 as usize) / 32 => {
                Some(y)
            }
            _ => None,
        };
        let dense = sparse.is_none().then(|| self.frame(source));
        let extended = matches!(self.input, Input::Bt709 | Input::Bt2020);
        move |x: f32, y: f32| {
            let integer = x.fract() == 0.
                && y.fract() == 0.
                && x >= 0.
                && y >= 0.
                && x < size.0 as f32
                && y < size.1 as f32;
            if let Some(plane) = sparse {
                let get = |i, j| {
                    let (px, bits) = plane.texel(i, j);
                    (px, if extended { bits } else { 0 })
                };
                if integer {
                    let (px, bits) = get(x as u32, y as u32);
                    return native_code(&px, bits);
                }
                self.code(rgb(sample(size, x, y, |i, j| {
                    let (px, bits) = get(i, j);
                    rgba(decode_at(&px, self.table, self.input, bits), 1.)
                })))
            } else {
                let f = dense.unwrap();
                if integer {
                    f.code(x as u32, y as u32)
                } else {
                    self.code(rgb(f.sample(x, y)))
                }
            }
        }
    }
    pub fn frame(self, source: &Native) -> Frame<'_> {
        let im = source.rgb();
        Frame {
            im,
            space: self,
            extra: if matches!(self.input, Input::Bt709 | Input::Bt2020) {
                source.excess()
            } else {
                None
            },
        }
    }
}
#[derive(Clone, Copy)]
pub(crate) struct Frame<'a> {
    pub im: &'a Wide,
    pub space: Space,
    extra: Option<&'a [u32]>,
}
#[inline]
fn native_code(px: &[u16; 4], b: u32) -> Color {
    std::array::from_fn(|k| px[k] as f32 / 257. + ((b >> (10 * k)) & 1023) as f32 * (255. / 4096.))
}
impl Frame<'_> {
    #[inline]
    fn bits(self, x: u32, y: u32) -> u32 {
        self.extra
            .map_or(0, |e| e[(self.im.width() * y + x) as usize])
    }
    #[inline]
    pub fn at(self, x: u32, y: u32) -> Pixel {
        let px = self.im[(x, y)];
        rgba(
            decode_at(&px.0, self.space.table, self.space.input, self.bits(x, y)),
            px[3] as f32 / 65535.,
        )
    }
    #[inline]
    pub fn code(self, x: u32, y: u32) -> Color {
        native_code(&self.im[(x, y)].0, self.bits(x, y))
    }
    #[inline]
    pub fn sample(self, x: f32, y: f32) -> Pixel {
        sample(self.im.dimensions(), x, y, |u, v| self.at(u, v))
    }
}
/// Filtering colour before unpremultiplication prevents transparent
/// neighbours from adding their hidden RGB. Coordinates are texel centres.
#[inline]
pub(crate) fn sample((w, h): (u32, u32), x: f32, y: f32, get: impl Fn(u32, u32) -> Pixel) -> Pixel {
    let x = x.clamp(0., (w - 1) as f32);
    let y = y.clamp(0., (h - 1) as f32);
    let (i, j) = (x as u32, y as u32);
    let (a, b) = (x.fract(), y.fract());
    if a == 0. && b == 0. {
        return get(i, j);
    }
    let mut sum = [0.; 3];
    let mut weight = 0.;
    for (u, v, k) in [
        (i, j, (1. - a) * (1. - b)),
        (i + 1, j, a * (1. - b)),
        (i, j + 1, (1. - a) * b),
        (i + 1, j + 1, a * b),
    ] {
        if k <= 0. {
            continue;
        }
        let p = get(u, v);
        let q = k * p[3];
        for m in 0..3 {
            sum[m] += p[m] * q;
        }
        weight += q
    }
    rgba(scale(sum, 1. / weight.max(1e-12)), weight)
}

/// Immutable cropped plate in source code coordinates, shared across
/// rerenders. Only the source decisions are part of the project.
pub(crate) struct Chart {
    pub w: usize,
    pub h: usize,
    pub raw: Vec<Color>,
}
impl Chart {
    pub fn sample(&self, x: f32, y: f32) -> Color {
        let x = x.clamp(0., (self.w - 1) as f32);
        let y = y.clamp(0., (self.h - 1) as f32);
        let i = x as usize;
        let j = y as usize;
        let line = |j: usize| {
            mix(
                self.raw[j * self.w + i],
                self.raw[j * self.w + (i + 1).min(self.w - 1)],
                x.fract(),
            )
        };
        mix(line(j), line((j + 1).min(self.h - 1)), y.fract())
    }
}
#[derive(PartialEq)]
struct Key {
    path: std::path::PathBuf,
    stamp: Option<(u64, std::time::SystemTime)>,
    size: (u32, u32),
    rate: crate::clock::Rate,
    setup: Interpret,
    input: Input,
    anchor: i64,
}
pub(crate) struct Plates<T> {
    pub(crate) ticket: crate::av::Ticket,
    lru: VecDeque<(std::sync::Weak<T>, Key, Arc<Chart>)>,
}
impl<T> Default for Plates<T> {
    fn default() -> Self {
        Self {
            ticket: Default::default(),
            lru: VecDeque::new(),
        }
    }
}
impl<T> Plates<T> {
    pub fn get(
        &mut self,
        p: &Project,
        c: &Clip,
        token: &Arc<T>,
        s: Space,
        anchor: i64,
        bake: impl FnOnce(&mut Sources) -> Result<Chart>,
    ) -> Result<Arc<Chart>> {
        let a = p.asset(&c.asset)?;
        let key = Key {
            path: a.path.clone(),
            stamp: media::signature(a),
            size: media::fit(p, a),
            rate: p.rate(),
            setup: c.interpretation(),
            input: s.input,
            anchor,
        };
        let weak = Arc::downgrade(token);
        if let Some(i) = self
            .lru
            .iter()
            .position(|(w, k, _)| w.ptr_eq(&weak) && *k == key)
        {
            let data = self.lru.remove(i).unwrap();
            let out = data.2.clone();
            self.lru.push_front(data);
            return Ok(out);
        }
        // The full-size donor deck is scratch for this bake only. Keep
        // its cropped reconstruction, not a decoder per cached tool.
        let mut donors = Sources::default();
        donors.ticket = self.ticket.clone();
        let result = Arc::new(bake(&mut donors)?);
        self.lru.push_front((weak, key, result.clone()));
        let mut bytes = 0;
        self.lru.retain(|(w, _, c)| {
            if w.strong_count() == 0 {
                return false;
            }
            bytes += c.raw.capacity() * 12;
            bytes <= 96 << 20 || Arc::ptr_eq(c, &result)
        });
        Ok(result)
    }
}

// Soft mattes in existing projects may contain a compact RGB565
// foreground hint. Use it to rank local samples, not as the render texture.
pub(crate) fn edge_foreground(
    f: Frame,
    matte: &RgbaImage,
    [ox, oy]: [u32; 2],
    x: u32,
    y: u32,
    spill: f32,
) -> Option<Color> {
    let q = matte[(x, y)];
    if spill <= 0. || q[3] == 0 || q[3] == 255 {
        return None;
    }
    let src = f.code(x + ox, y + oy);
    let a = q[3] as f32 / 255.;
    // The byte inspector has already applied the spill slider. Remove
    // that interpolation before ranking candidates, then apply its actual
    // strength exactly once in scene light. A path-only edge has no hint.
    let proxy = src.map(|v| v.round().clamp(0., 255.));
    let measured = std::array::from_fn(|k| q[k] as f32);
    if measured == proxy {
        return None;
    }
    let hint = mix(proxy, measured, 1. / spill.max(1. / 64.)).map(|v| v.clamp(0., 255.));
    let distance = |a: Color, b: Color| (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>();
    let mut bg = [0.; 3];
    let mut fg = [0.; 3];
    let mut wb = 0.;
    let mut wf = 0.;
    for (dx, dy) in [
        (1, 0),
        (-1, 0),
        (0, 1),
        (0, -1),
        (-1, -1),
        (1, -1),
        (-1, 1),
        (1, 1),
    ] {
        for r in [1, 2, 3, 5, 8, 12] {
            let (i, j) = ((x as i32 + dx * r) as u32, (y as i32 + dy * r) as u32);
            let Some(px) = matte.get_pixel_checked(i, j) else {
                break;
            };
            if (10..=245).contains(&px[3]) {
                continue;
            }
            let code = f.code(i + ox, j + oy);
            let wt = 1. / (1. + r as f32);
            if px[3] > 245 {
                let k = wt / (1. + distance(hint, code) / 700.);
                fg = mix(fg, code, k / (wf + k));
                wf += k;
            } else {
                let k = wt / (1. + distance(src, mix(code, hint, a)) / 1000.);
                bg = mix(bg, code, k / (wb + k));
                wb += k;
            }
            break;
        }
    }
    let guide = mix(hint, fg, wf / (wf + 0.22));
    let orig = rgb(f.at(x + ox, y + oy));
    let reference = f.space.light(guide);
    let mut target = reference;
    if wb > 0. {
        // Some source edges are sensor integrations, others were composited
        // in transfer space. Test both forward mixtures on this fringe.
        let b = f.space.light(bg);
        let err = distance(src, f.space.code(mix(b, reference, a)));
        let code_err = distance(src, mix(bg, guide, a));
        let recover = if err < code_err {
            mix(b, orig, 1. / a.max(0.12))
        } else {
            f.space.light(mix(bg, src, 1. / a.max(0.12)))
        };
        let trust = (a / 0.45).min(1.) * wb / (wb + 0.08) / (1. + err.min(code_err) / 400.);
        let bounded = std::array::from_fn(|k| {
            let tolerance = (reference[k].abs() + orig[k].abs()) * 0.35 + 0.008;
            recover[k].clamp(reference[k] - tolerance, reference[k] + tolerance)
        });
        target = mix(reference, bounded, trust);
    }
    let evidence = (distance(proxy, hint) / 20.).min(1.);
    if evidence < 0.025 {
        return None;
    }
    Some(mix(
        orig,
        target,
        spill.min(1.) * evidence * (1. - a.powi(12)),
    ))
}

pub(crate) const SPAN: usize = 64;
const VOID: Pixel = [0., 0., 0., -1.];
const CLEAR: u32 = u32::MAX;
#[inline]
fn coverage_mix(a: Color, b: Color, k: f32) -> Color {
    // Avoid subtracting near-black from a specular highlight at full coverage.
    std::array::from_fn(|i| (1. - k) * a[i] + k * b[i])
}
#[derive(Default)]
pub(crate) struct Line {
    map: Vec<u32>,
    values: Vec<Pixel>,
}
impl Line {
    #[inline]
    pub fn get(&self, x: u32) -> Option<Pixel> {
        let block = *self.map.get(x as usize / SPAN)?;
        if block == 0 {
            return None;
        }
        if block == CLEAR {
            return Some([0.; 4]);
        }
        let p = self.values[(block as usize - 1) * SPAN + x as usize % SPAN];
        (p[3] >= 0.).then_some(p)
    }
    #[inline]
    pub fn at(&self, f: Frame, x: u32, y: u32) -> Pixel {
        self.get(x).unwrap_or_else(|| f.at(x, y))
    }
    #[inline]
    pub fn code(&self, f: Frame, x: u32, y: u32) -> Color {
        self.get(x)
            .map_or_else(|| f.code(x, y), |p| f.space.code(rgb(p)))
    }
    #[inline]
    pub fn set(&mut self, x: u32, p: Pixel) {
        let block = x as usize / SPAN;
        if self.map.len() <= block {
            self.map.resize(block + 1, 0)
        }
        let id = &mut self.map[block];
        if *id == 0 || *id == CLEAR {
            let fill = if *id == CLEAR { [0.; 4] } else { VOID };
            self.values.resize(self.values.len() + SPAN, fill);
            *id = (self.values.len() / SPAN) as u32;
        }
        self.values[(*id as usize - 1) * SPAN + x as usize % SPAN] = p;
    }
    #[inline]
    pub fn put(&mut self, s: Space, x: u32, low: &mut [u8], p: Pixel) {
        self.set(x, p);
        low[..3].copy_from_slice(&s.code(rgb(p)).map(|v| v.round() as u8));
        if low.len() > 3 {
            low[3] = (p[3] * 255.).round() as u8
        }
    }
    #[inline]
    pub fn tint(&mut self, f: Frame, x: u32, y: u32, low: &mut [u8], light: Color, k: f32) {
        if k <= 0. {
            return;
        }
        let p = self.at(f, x, y);
        self.put(
            f.space,
            x,
            low,
            rgba(coverage_mix(rgb(p), light, k.min(1.)), p[3]),
        )
    }
    #[inline]
    pub fn over(&mut self, f: Frame, x: u32, y: u32, low: &mut [u8], ink: Pixel, k: f32) {
        let a = (ink[3] * k).clamp(0., 1.);
        if a <= 0. {
            return;
        }
        let p = self.at(f, x, y);
        let coverage = a + p[3] * (1. - a);
        self.put(
            f.space,
            x,
            low,
            rgba(coverage_mix(rgb(p), rgb(ink), a / coverage), coverage),
        )
    }
}

pub(crate) fn lines(
    film: Option<&mut Film>,
    range: std::ops::Range<u32>,
) -> (Option<Frame<'_>>, Vec<Option<&mut Line>>) {
    if let Some(f) = film {
        let view = f.space.frame(&f.base);
        (
            Some(view),
            f.rows[range.start as usize..range.end as usize]
                .iter_mut()
                .map(Some)
                .collect(),
        )
    } else {
        (None, range.map(|_| None).collect())
    }
}
pub(crate) struct Film {
    pub base: Arc<Native>,
    pub space: Space,
    pub rows: Vec<Line>,
    // Only older byte consumers (e.g. a blurred backdrop) need this view.
    flattened: OnceLock<Wide>,
}
impl Film {
    pub fn new(base: Arc<Native>, input: Input) -> Self {
        let h = base.dimensions().1;
        Self {
            space: Space::new(input),
            base,
            rows: (0..h).map(|_| Line::default()).collect(),
            flattened: OnceLock::new(),
        }
    }
    /// Path matte at source resolution. Fully transparent spans need a
    /// marker only. No transfer conversion, colour copy or GPU page.
    pub fn clip(&mut self, im: &mut RgbaImage, mask: impl Fn(u32, u32) -> f32 + Sync) {
        let pitch = im.width() as usize * 4;
        let frame = self.space.frame(&self.base);
        self.rows
            .par_iter_mut()
            .zip(im.as_mut().par_chunks_mut(pitch))
            .enumerate()
            .for_each(|(j, (row, bytes))| {
                let y = j as u32;
                for (n, span) in bytes.chunks_mut(4 * SPAN).enumerate() {
                    let start = n * SPAN;
                    let mut gates = [0.; SPAN];
                    let mut seen = false;
                    let mut cut = false;
                    for (i, px) in span.chunks_exact_mut(4).enumerate() {
                        let g = mask((start + i) as u32, y).clamp(0., 1.);
                        seen |= g > 0.;
                        cut |= g < 1.;
                        gates[i] = g;
                        px[3] = (px[3] as f32 * g + 0.5) as u8;
                    }
                    if !cut {
                        continue;
                    }
                    if !seen {
                        if row.map.len() <= n {
                            row.map.resize(n + 1, 0)
                        }
                        row.map[n] = CLEAR;
                        continue;
                    }
                    for (i, &g) in gates[..span.len() / 4].iter().enumerate() {
                        if g >= 1. {
                            continue;
                        }
                        let x = (start + i) as u32;
                        let mut q = row.at(frame, x, y);
                        q[3] *= g;
                        row.set(x, q);
                        span[i * 4 + 3] = (q[3] * 255. + 0.5) as u8;
                    }
                }
            });
    }
    pub fn finish(self) -> Arc<Native> {
        if self.rows.iter().all(|r| r.map.is_empty()) {
            return self.base;
        }
        Arc::new(Native::Edited(Box::new(self)))
    }
    #[inline]
    pub fn at(&self, x: u32, y: u32) -> Pixel {
        self.rows[y as usize].at(self.space.frame(&self.base), x, y)
    }
    #[inline]
    pub fn code(&self, x: u32, y: u32) -> Color {
        self.rows[y as usize].code(self.space.frame(&self.base), x, y)
    }
    #[inline]
    pub fn put(&mut self, x: u32, y: u32, low: &mut Rgba<u8>, p: Pixel) {
        self.rows[y as usize].put(self.space, x, &mut low.0, p)
    }
    #[inline]
    pub fn tint(&mut self, x: u32, y: u32, low: &mut Rgba<u8>, light: Color, k: f32) {
        self.rows[y as usize].tint(self.space.frame(&self.base), x, y, &mut low.0, light, k)
    }
    pub(super) fn flattened(&self) -> &Wide {
        self.flattened.get_or_init(|| {
            let mut rgb_view = self.base.rgb().clone();
            for (x, y, p) in rgb_view.enumerate_pixels_mut() {
                if let Some(q) = self.rows[y as usize].get(x) {
                    p.0[..3].copy_from_slice(
                        &self.space.code(rgb(q)).map(|v| (v * 257.).round() as u16),
                    );
                    p[3] = (q[3] * 65535.).round() as u16
                }
            }
            rgb_view
        })
    }
    pub fn bytes(&self) -> usize {
        self.rows
            .iter()
            .map(|r| r.values.capacity() * 16 + r.map.capacity() * 4)
            .sum::<usize>()
            + self.flattened.get().map_or(0, |a| a.len() * 2)
    }
    pub fn atlas(&self) -> (Vec<u32>, Vec<Pixel>) {
        let pitch = (self.base.dimensions().0 as usize).div_ceil(SPAN);
        let mut map = vec![0; pitch * self.rows.len()];
        let n = self
            .rows
            .iter()
            .map(|r| r.values.len())
            .sum::<usize>()
            .max(1)
            .next_multiple_of(1024);
        let mut pixels = Vec::with_capacity(n);
        for (row, idx) in self.rows.iter().zip(map.chunks_mut(pitch)) {
            let start = (pixels.len() / SPAN) as u32;
            for (d, &i) in idx.iter_mut().zip(&row.map) {
                if i == CLEAR {
                    *d = CLEAR
                } else if i > 0 {
                    *d = start + i
                }
            }
            pixels.extend_from_slice(&row.values)
        }
        pixels.resize(n, VOID);
        (map, pixels)
    }
}
