//! D3D11 layer chain. Each layer samples the previous linear-light surface.
//! Only the last shader performs display/output conversion and readback.
use crate::{
    gpu::{Device, Texture, texture},
    grade::Cube,
    linear::{Destination, Layer, Native, Params},
};
use anyhow::{Result, bail};
use std::sync::{Arc, Weak};
use windows::Win32::Graphics::{Direct3D11::*, Dxgi::Common::*};
type Size = (u32, u32);
#[derive(Clone, Copy)]
pub(crate) enum Transfer {
    Pixels,
    Monitor(Size),
    Planar,
}
#[derive(Default)]
struct Repairs {
    owner: Weak<Native>,
    spans: Option<Texture>,
    pixels: Option<Texture>,
}
impl Repairs {
    fn put(
        &mut self,
        d: &Device,
        im: Option<&Arc<Native>>,
    ) -> Result<[Option<ID3D11ShaderResourceView>; 2]> {
        let Some(im) = im else {
            return Ok([None, None]);
        };
        let Some(f) = im.local() else {
            return Ok([None, None]);
        };
        let key = Arc::downgrade(im);
        if !self.owner.ptr_eq(&key) {
            let (w, h) = im.dimensions();
            let size = (w.div_ceil(crate::linear::local::SPAN as u32), h);
            let (indices, pixels) = f.atlas();
            let rows = (pixels.len() / 1024) as u32;
            if rows == 0 || rows > 16384 {
                bail!("local colour atlas exceeds device limits")
            }
            if self.spans.as_ref().is_none_or(|t| t.size != size) {
                self.spans = Some(texture(d, size, DXGI_FORMAT_R32_UINT, true, false)?);
            }
            if self
                .pixels
                .as_ref()
                .is_none_or(|t| t.size.1 < rows || t.size.1 > rows.max(64) * 4)
            {
                self.pixels = Some(texture(
                    d,
                    (1024, rows.next_multiple_of(32)),
                    DXGI_FORMAT_R32G32B32A32_FLOAT,
                    true,
                    false,
                )?);
            }
            unsafe {
                d.ctx.UpdateSubresource(
                    &self.spans.as_ref().unwrap().tex,
                    0,
                    None,
                    indices.as_ptr().cast(),
                    size.0 * 4,
                    0,
                );
                let bound = D3D11_BOX {
                    left: 0,
                    top: 0,
                    front: 0,
                    right: 1024,
                    bottom: rows,
                    back: 1,
                };
                d.ctx.UpdateSubresource(
                    &self.pixels.as_ref().unwrap().tex,
                    0,
                    Some(&bound),
                    pixels.as_ptr().cast(),
                    1024 * 16,
                    0,
                );
            }
            self.owner = key;
        }
        Ok([
            self.spans.as_ref().unwrap().read.clone(),
            self.pixels.as_ref().unwrap().read.clone(),
        ])
    }
}
#[derive(Default)]
struct Upload {
    tex: Option<Texture>,
    owner: Weak<Native>,
    format: i32,
}
impl Upload {
    fn put(&mut self, d: &Device, image: &Arc<Native>) -> Result<Option<ID3D11ShaderResourceView>> {
        let (size, format, bytes, stride) = match &**image {
            Native::Edited(f) => return self.put(d, &f.base),
            Native::Rgb(im) | Native::Highlights(im, _) => (
                im.dimensions(),
                DXGI_FORMAT_R16G16B16A16_UNORM,
                im.as_raw().as_ptr().cast(),
                im.width() * 8,
            ),
            Native::Yuv(y) => (
                y.packed,
                if y.word {
                    DXGI_FORMAT_R16_UNORM
                } else {
                    DXGI_FORMAT_R8_UNORM
                },
                y.buffer.as_ptr().cast::<std::ffi::c_void>(),
                y.packed.0 * if y.word { 2 } else { 1 },
            ),
        };
        if self.format != format.0 || self.tex.as_ref().is_none_or(|s| s.size != size) {
            self.format = format.0;
            self.tex = Some(texture(d, size, format, true, false)?);
            self.owner = Weak::new();
        }
        let t = self.tex.as_ref().unwrap();
        if !self.owner.ptr_eq(&Arc::downgrade(image)) {
            unsafe { d.ctx.UpdateSubresource(&t.tex, 0, None, bytes, stride, 0) }
            self.owner = Arc::downgrade(image);
        }
        Ok(t.read.clone())
    }
}
fn mask(
    d: &Device,
    t: &mut Option<Texture>,
    v: &Option<image::GrayImage>,
) -> Result<Option<ID3D11ShaderResourceView>> {
    let Some(im) = v else { return Ok(None) };
    let size = im.dimensions();
    if t.as_ref().is_none_or(|s| s.size != size) {
        *t = Some(texture(d, size, DXGI_FORMAT_R8_UNORM, true, false)?)
    }
    let q = t.as_ref().unwrap();
    unsafe {
        d.ctx
            .UpdateSubresource(&q.tex, 0, None, im.as_raw().as_ptr().cast(), size.0, 0)
    }
    Ok(q.read.clone())
}
// Amount transferred over PCIe is determined only by the consumer.
// The working textures in the shader remain FP32 for both paths.
pub(crate) trait Readback: Copy {
    const FORMAT: DXGI_FORMAT;
}
impl Readback for u8 {
    const FORMAT: DXGI_FORMAT = DXGI_FORMAT_R8G8B8A8_UNORM;
}
impl Readback for u16 {
    const FORMAT: DXGI_FORMAT = DXGI_FORMAT_R16G16B16A16_UNORM;
}
// Own a staging slot until the consumer actually needs its pixels. A newer
// dispatch may change output size or render a nested clip in the meantime.
pub(crate) struct Pending<T: Readback> {
    read: Texture,
    marker: std::marker::PhantomData<T>,
}
// The last two FP32 ping-pong surfaces survive readback. On a text
// edit, a grade slider or a variant change, resume at the last matching
// prefix still resident. A changed mask always forces its own pass.
struct Pass {
    source: Option<Weak<Native>>,
    cube: Option<Weak<Cube>>,
    params: Params,
}
impl Pass {
    fn matches(&self, l: &Layer) -> bool {
        fn same<T>(old: &Option<Weak<T>>, now: &Option<Arc<T>>) -> bool {
            match (old, now) {
                (None, None) => true,
                (Some(old), Some(now)) => old.ptr_eq(&Arc::downgrade(now)),
                _ => false,
            }
        }
        l.mask.is_none()
            && l.guard.is_none()
            && self.params == l.params
            && same(&self.source, &l.im)
            && same(&self.cube, &l.lut)
    }
}
#[derive(Default)]
struct Resident {
    stack: Vec<Pass>,
    count: usize,
    output: Option<(Destination, bool)>,
}
impl Resident {
    fn resume(&mut self, layers: &[Layer], dest: Destination, tone: bool) -> usize {
        let n = layers.len() - 1;
        let common = if self.output == Some((dest, tone)) {
            self.stack
                .iter()
                .zip(&layers[..n])
                .take_while(|(p, l)| p.matches(l))
                .count()
        } else {
            0
        };
        let start = if common + 1 >= self.count { common } else { 0 };
        self.stack.truncate(common);
        self.stack.extend(
            layers[common..n]
                .iter()
                .take_while(|l| l.mask.is_none() && l.guard.is_none())
                .map(|l| Pass {
                    source: l.im.as_ref().map(Arc::downgrade),
                    cube: l.lut.as_ref().map(Arc::downgrade),
                    params: l.params,
                }),
        );
        // Drawing just the output does not change the two intermediate
        // surfaces. Removing another top layer must not resurrect a prefix
        // which was overwritten two passes ago.
        if start < n || n == 0 {
            self.count = n;
        }
        self.output = Some((dest, tone));
        start
    }
}
#[derive(Default)]
pub struct Gpu {
    resident: Resident,
    device: Option<Device>,
    failed: bool,
    working: Vec<Texture>,
    screen: Option<Texture>,
    filter: Option<ID3D11ComputeShader>,
    planes: Option<Texture>,
    pack: Option<ID3D11ComputeShader>,
    result: Option<(Texture, DXGI_FORMAT)>,
    staging: Vec<(Texture, DXGI_FORMAT)>,
    sources: [Upload; 6],
    edits: Repairs,
    matte: Option<(Weak<crate::linear::Coverage>, Texture)>,
    guard: Option<Texture>,
    highlights: Option<(Weak<Native>, Texture)>,
    lut: Option<(Weak<Cube>, Texture)>,
}
impl Gpu {
    pub fn render<T: Readback>(
        &mut self,
        w: u32,
        h: u32,
        layers: &[Layer],
        dest: Destination,
        tone: bool,
    ) -> Option<Vec<T>> {
        let ticket = self.submit::<T>((w, h), layers, dest, tone, Transfer::Pixels)?;
        self.finish(ticket)
    }
    pub fn submit<T: Readback>(
        &mut self,
        (w, h): Size,
        layers: &[Layer],
        dest: Destination,
        tone: bool,
        target: Transfer,
    ) -> Option<Pending<T>> {
        let mode = std::env::var("FRAMEWEFT_COMPOSITE").unwrap_or_default();
        if self.failed || layers.is_empty() || mode == "cpu" || mode != "gpu" && w * h < 250000 {
            return None;
        }
        let trace = std::env::var_os("FRAMEWEFT_PROFILE").is_some();
        let first = self.device.is_none();
        match self.run((w, h), layers, dest, tone, target) {
            Ok(im) => {
                if first && trace {
                    eprintln!("D3D11 linear FP32 · {} passes", layers.len())
                }
                Some(im)
            }
            Err(e) => {
                if trace {
                    eprintln!("D3D11 linear → CPU: {e:#}")
                }
                *self = Self {
                    failed: true,
                    ..Default::default()
                };
                None
            }
        }
    }
    fn run<T: Readback>(
        &mut self,
        size: Size,
        layers: &[Layer],
        dest: Destination,
        tone: bool,
        target: Transfer,
    ) -> Result<Pending<T>> {
        if self.device.is_none() {
            self.device = Some(Device::kernel(
                include_bytes!(concat!(env!("OUT_DIR"), "/linear.dxbc")),
                std::mem::size_of::<Params>() as u32,
            )?)
        }
        let d = self.device.as_ref().unwrap();
        let (w, h) = size;
        if self
            .result
            .as_ref()
            .is_none_or(|x| x.0.size != size || x.1 != T::FORMAT)
        {
            if self.working.first().is_some_and(|x| x.size != size) {
                self.resident = Default::default();
                self.working.clear();
            }
            self.result = Some((texture(d, size, T::FORMAT, true, true)?, T::FORMAT))
        }
        while self.working.len() < layers.len().saturating_sub(1).min(2) {
            self.working.push(texture(
                d,
                size,
                DXGI_FORMAT_R32G32B32A32_FLOAT,
                true,
                true,
            )?)
        }
        let (output, _) = self.result.as_ref().unwrap();
        let transfer = match target {
            Transfer::Monitor(size) => size,
            Transfer::Planar => (size.0 / 4, size.1 * 3),
            Transfer::Pixels => size,
        };
        let read = match self
            .staging
            .iter()
            .position(|(t, fmt)| t.size == transfer && *fmt == T::FORMAT)
        {
            Some(i) => self.staging.swap_remove(i).0,
            None => texture(d, transfer, T::FORMAT, false, false)?,
        };
        let ctx = &d.ctx;
        unsafe {
            ctx.CSSetShader(&d.shader, None);
            ctx.CSSetConstantBuffers(0, Some(&[Some(d.constants.clone())]));
            let start = self.resident.resume(layers, dest, tone);
            for (i, l) in layers.iter().enumerate().skip(start) {
                let last = i == layers.len() - 1;
                let dst = if last { output } else { &self.working[i % 2] };
                let previous = if i == 0 {
                    None
                } else {
                    self.working[(i - 1) % 2].read.clone()
                };
                let base = l.im.as_ref().map(|im| im.local().map_or(im, |f| &f.base));
                let source = if let Some(im) = base {
                    let k = self
                        .sources
                        .iter()
                        .position(|u| u.owner.ptr_eq(&Arc::downgrade(im)))
                        .unwrap_or_else(|| {
                            if im.bytes() > 2160 * 4096 * 2 {
                                i.min(2)
                            } else {
                                i.min(self.sources.len() - 1)
                            }
                        });
                    self.sources[k].put(d, im)?
                } else {
                    None
                };
                let table = if let Some(lut) = &l.lut {
                    if self
                        .lut
                        .as_ref()
                        .is_none_or(|e| !e.0.ptr_eq(&Arc::downgrade(lut)))
                    {
                        let n = lut.n as u32;
                        let tex =
                            texture(d, (n * n, n), DXGI_FORMAT_R32G32B32A32_FLOAT, true, false)?;
                        let f: Vec<_> = lut.data.iter().map(|p| [p[0], p[1], p[2], 1.]).collect();
                        ctx.UpdateSubresource(&tex.tex, 0, None, f.as_ptr().cast(), 16 * n * n, 0);
                        self.lut = Some((Arc::downgrade(lut), tex));
                    }
                    self.lut.as_ref().unwrap().1.read.clone()
                } else {
                    None
                };
                let high = if l.params.whites[0] == 2.
                    && let Some(im) = base
                    && let Native::Highlights(buf, bits) = im.as_ref()
                {
                    let dims = buf.dimensions();
                    if self.highlights.as_ref().is_none_or(|(_, a)| a.size != dims) {
                        self.highlights = Some((
                            Weak::new(),
                            texture(d, dims, DXGI_FORMAT_R32_UINT, true, false)?,
                        ));
                    }
                    let (owner, tex) = self.highlights.as_mut().unwrap();
                    let key = Arc::downgrade(im);
                    if !owner.ptr_eq(&key) {
                        ctx.UpdateSubresource(
                            &tex.tex,
                            0,
                            None,
                            bits.as_ptr().cast(),
                            dims.0 * 4,
                            0,
                        );
                        *owner = key;
                    }
                    tex.read.clone()
                } else {
                    None
                };
                let matte = if let Some(m) = &l.mask {
                    if self.matte.as_ref().is_none_or(|(_, t)| t.size != m.dims) {
                        self.matte = Some((
                            Weak::new(),
                            texture(d, m.dims, DXGI_FORMAT_R16_UNORM, true, false)?,
                        ));
                    }
                    let (owner, t) = self.matte.as_mut().unwrap();
                    let key = Arc::downgrade(m);
                    if !owner.ptr_eq(&key) {
                        ctx.UpdateSubresource(
                            &t.tex,
                            0,
                            None,
                            m.samples.as_ptr().cast(),
                            m.dims.0 * 2,
                            0,
                        );
                        *owner = key;
                    }
                    t.read.clone()
                } else {
                    None
                };
                let [spans, edits] = self.edits.put(d, l.im.as_ref())?;
                let srvs = [
                    source,
                    previous,
                    matte,
                    mask(d, &mut self.guard, &l.guard)?,
                    table,
                    high,
                    spans,
                    edits,
                ];
                let mut q = l.params;
                q.finish = [
                    (i == 0) as u8 as f32,
                    if last {
                        if T::FORMAT == DXGI_FORMAT_R8G8B8A8_UNORM {
                            2.
                        } else {
                            1.
                        }
                    } else {
                        0.
                    },
                    dest as u32 as f32,
                    tone as u8 as f32,
                ];
                ctx.UpdateSubresource(&d.constants, 0, None, (&q as *const Params).cast(), 0, 0);
                ctx.CSSetShaderResources(0, Some(&srvs));
                ctx.CSSetUnorderedAccessViews(0, 1, Some(&dst.write), None);
                ctx.Dispatch(w.div_ceil(16), h.div_ceil(16), 1);
                ctx.CSSetShaderResources(
                    0,
                    Some(&[None, None, None, None, None, None, None, None]),
                );
                ctx.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
            }
            if let Transfer::Monitor((tw, th)) = target {
                if self.filter.is_none() {
                    self.filter = Some(Device::program(
                        &d.dev,
                        include_bytes!(concat!(env!("OUT_DIR"), "/monitor.dxbc")),
                    )?);
                }
                if self.screen.as_ref().is_none_or(|s| s.size != transfer) {
                    self.screen = Some(texture(d, transfer, T::FORMAT, false, true)?)
                }
                let thumbnail = self.screen.as_ref().unwrap();
                let grid = Params {
                    sizes: [w as f32, h as f32, tw as f32, th as f32],
                    ..Params::default()
                };
                ctx.UpdateSubresource(&d.constants, 0, None, (&grid as *const Params).cast(), 0, 0);
                ctx.CSSetShader(self.filter.as_ref(), None);
                ctx.CSSetShaderResources(0, Some(std::slice::from_ref(&output.read)));
                ctx.CSSetUnorderedAccessViews(0, 1, Some(&thumbnail.write), None);
                ctx.Dispatch(tw.div_ceil(16), th.div_ceil(16), 1);
                ctx.CSSetShaderResources(0, Some(&[None]));
                ctx.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
                ctx.CopyResource(&read.tex, &thumbnail.tex);
            } else if let Transfer::Planar = target {
                if self.pack.is_none() {
                    self.pack = Some(Device::program(
                        &d.dev,
                        include_bytes!(concat!(env!("OUT_DIR"), "/pack.dxbc")),
                    )?);
                }
                if self.planes.as_ref().is_none_or(|t| t.size != transfer) {
                    self.planes = Some(texture(d, transfer, T::FORMAT, false, true)?);
                }
                let planes = self.planes.as_ref().unwrap();
                ctx.CSSetShader(self.pack.as_ref(), None);
                ctx.CSSetShaderResources(0, Some(std::slice::from_ref(&output.read)));
                ctx.CSSetUnorderedAccessViews(0, 1, Some(&planes.write), None);
                ctx.Dispatch(transfer.0.div_ceil(16), h.div_ceil(16), 1);
                ctx.CSSetShaderResources(0, Some(&[None]));
                ctx.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
                ctx.CopyResource(&read.tex, &planes.tex);
            } else {
                ctx.CopyResource(&read.tex, &output.tex);
            }
            if matches!(target, Transfer::Planar) {
                ctx.Flush()
            }
        }
        Ok(Pending {
            read,
            marker: std::marker::PhantomData,
        })
    }
    pub fn finish<T: Readback>(&mut self, ticket: Pending<T>) -> Option<Vec<T>> {
        let d = self.device.as_ref()?;
        let Pending { read, .. } = ticket;
        match Self::map::<T>(&d.ctx, &read) {
            Ok(pixels) => {
                if self.staging.len() >= 2 {
                    self.staging.remove(0);
                }
                self.staging.push((read, T::FORMAT));
                Some(pixels)
            }
            Err(e) => {
                if std::env::var_os("FRAMEWEFT_PROFILE").is_some() {
                    eprintln!("D3D11 readback → CPU: {e:#}")
                }
                *self = Self {
                    failed: true,
                    ..Default::default()
                };
                None
            }
        }
    }
    fn map<T: Readback>(ctx: &ID3D11DeviceContext, read: &Texture) -> Result<Vec<T>> {
        let (w, h) = read.size;
        unsafe {
            let stride = w as usize * 4;
            let pitch = stride * std::mem::size_of::<T>();
            let n = stride * h as usize;
            let mut out = Vec::<T>::with_capacity(n);
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(&read.tex, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            if map.pData.is_null() || (map.RowPitch as usize) < pitch {
                ctx.Unmap(&read.tex, 0);
                bail!("颜色输出行长度无效")
            }
            // Both sealed readback types are integers. Initialize every row before
            // exposing length. The driver may return a padded pitch.
            if map.RowPitch as usize == pitch {
                std::ptr::copy_nonoverlapping(
                    map.pData.cast::<u8>(),
                    out.as_mut_ptr().cast(),
                    pitch * h as usize,
                );
            } else {
                for y in 0..h as usize {
                    std::ptr::copy_nonoverlapping(
                        map.pData.cast::<u8>().add(y * map.RowPitch as usize),
                        out.as_mut_ptr().add(y * stride).cast(),
                        pitch,
                    );
                }
            }
            out.set_len(n);
            ctx.Unmap(&read.tex, 0);
            Ok(out)
        }
    }
}
