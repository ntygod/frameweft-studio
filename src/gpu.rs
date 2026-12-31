//! Accelerator for full-frame geometric transforms. The renderer owns one
//! immediate context. Persistent textures are replaced on grid changes only.
//! All failures return to the original CPU rasterizer with the input intact.
#[path = "hlsl.rs"]
mod hlsl;
mod planar;
use crate::av::Canvas420;
use crate::model::Clip;
use anyhow::{Context, Result, bail};
use image::RgbaImage;
use windows::Win32::{
    Foundation::HMODULE,
    Graphics::{
        Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0},
        Direct3D11::*,
        Dxgi::Common::*,
    },
};
#[derive(Default)]
pub struct Accelerator {
    device: Option<Device>,
    startup: Option<std::thread::JoinHandle<Result<Device>>>,
    disabled: bool,
}
pub(crate) struct Device {
    pub(crate) dev: ID3D11Device,
    pub(crate) ctx: ID3D11DeviceContext,
    pub(crate) shader: ID3D11ComputeShader,
    pub(crate) constants: ID3D11Buffer,
    textures: Option<Textures>,
    reduce: Option<ID3D11ComputeShader>,
}
pub(crate) struct Texture {
    pub(crate) tex: ID3D11Texture2D,
    pub(crate) size: (u32, u32),
    pub(crate) read: Option<ID3D11ShaderResourceView>,
    pub(crate) write: Option<ID3D11UnorderedAccessView>,
}
type Size = (u32, u32);
pub(crate) fn texture(
    d: &Device,
    size: Size,
    format: DXGI_FORMAT,
    srv: bool,
    uav: bool,
) -> Result<Texture> {
    let (w, h) = size;
    let staging = !srv && !uav;
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: if staging {
            D3D11_USAGE_STAGING
        } else {
            D3D11_USAGE_DEFAULT
        },
        BindFlags: (if srv { D3D11_BIND_SHADER_RESOURCE.0 } else { 0 }
            | if uav {
                D3D11_BIND_UNORDERED_ACCESS.0
            } else {
                0
            }) as u32,
        CPUAccessFlags: if staging {
            D3D11_CPU_ACCESS_READ.0 as u32
        } else {
            0
        },
        MiscFlags: 0,
    };
    let mut tex = None;
    let (mut read, mut write) = (None, None);
    unsafe {
        d.dev.CreateTexture2D(&desc, None, Some(&mut tex))?;
        let tex = tex.context("创建线性纹理失败")?;
        if srv {
            d.dev
                .CreateShaderResourceView(&tex, None, Some(&mut read))?;
        }
        if uav {
            d.dev
                .CreateUnorderedAccessView(&tex, None, Some(&mut write))?;
        }
        Ok(Texture {
            tex,
            size,
            read,
            write,
        })
    }
}
struct Filter {
    taps: ID3D11ShaderResourceView,
    output: Texture,
}
struct Textures {
    size: [u32; 4],
    src: Texture,
    dst: Texture,
    read: Texture,
    filter: Option<Filter>,
    unpack: Option<planar::Unpack>,
}
#[repr(C)]
struct Transform {
    geometry: [f64; 6],
    size: [u32; 4],
    mode: [u32; 4],
    region: [u32; 4],
}
const PARAM_BYTES: usize = std::mem::size_of::<Transform>();
const _: () = assert!(PARAM_BYTES == 96);

#[derive(Clone, Copy)]
pub(crate) enum Source<'a> {
    Rgba(&'a RgbaImage),
    Native(&'a Canvas420),
}
impl Source<'_> {
    fn size(self) -> Size {
        match self {
            Self::Rgba(im) => im.dimensions(),
            Self::Native(p) => p.size(),
        }
    }
}

impl Transform {
    fn new(
        grid: Size,
        source: Source<'_>,
        c: &Clip,
        t: i64,
        at: (f64, f64),
        background: bool,
    ) -> Self {
        let (w, h) = grid;
        let (iw, ih) = source.size();
        let f = crate::render::footprint(c, t, at, (iw, ih), grid, false);
        // Opaque native planes can use Q26 tile offsets. Keep projected
        // centres in range and preserve point sampling at unit scale.
        let tiled = matches!(source, Source::Native(_))
            && !f.exact
            && f.alpha == 1.
            && f.scale >= 0.5
            && at.0.abs().max(at.1.abs()) <= 65536.;
        Self {
            geometry: [at.0, at.1, f.sin, f.cos, f.scale, f.alpha],
            size: [iw, ih, w, h],
            mode: [
                background as u32,
                f.exact as u32,
                f.matte as u32,
                tiled as u32,
            ],
            // The first draw also has to clear every uncovered pixel.
            region: if background { f.region } else { [0, 0, w, h] },
        }
    }
}
impl Device {
    fn new() -> Result<Self> {
        Self::kernel(
            include_bytes!(concat!(env!("OUT_DIR"), "/affine.dxbc")),
            PARAM_BYTES as u32,
        )
    }
    pub(crate) fn program(dev: &ID3D11Device, source: &[u8]) -> Result<ID3D11ComputeShader> {
        let raw;
        let compiled = if source.starts_with(b"DXBC") {
            source
        } else {
            // Hosts without the Windows shader compiler package the source.
            raw = hlsl::compile(source)?;
            &raw
        };
        let mut shader = None;
        unsafe {
            dev.CreateComputeShader(compiled, None, Some(&mut shader))?;
        }
        shader.context("compute shader")
    }
    pub fn kernel(source: &'static [u8], size: u32) -> Result<Self> {
        let (mut device, mut ctx, mut constants) = (None, None, None);
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_FLAG(0),
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut ctx),
            )?;
            let dev = device.context("D3D11 device")?;
            let shader = Self::program(&dev, source)?;
            dev.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: size,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut constants),
            )?;
            Ok(Self {
                dev,
                ctx: ctx.context("D3D11 immediate context")?,
                constants: constants.context("constant buffer")?,
                shader,
                textures: None,
                reduce: None,
            })
        }
    }
    fn filter(&self, source: Size, target: Size) -> Result<Filter> {
        let table = crate::preview::filter_table(source, target);
        let mut buffer = None;
        let mut taps = None;
        unsafe {
            self.dev.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: (table.len() * 4) as u32,
                    BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                    Usage: D3D11_USAGE_IMMUTABLE,
                    ..Default::default()
                },
                Some(&D3D11_SUBRESOURCE_DATA {
                    pSysMem: table.as_ptr().cast(),
                    ..Default::default()
                }),
                Some(&mut buffer),
            )?;
            let buffer = buffer.context("display coefficients")?;
            self.dev.CreateShaderResourceView(
                &buffer,
                Some(&D3D11_SHADER_RESOURCE_VIEW_DESC {
                    Format: DXGI_FORMAT_R32_UINT,
                    ViewDimension: windows::Win32::Graphics::Direct3D::D3D_SRV_DIMENSION_BUFFER,
                    Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                        Buffer: D3D11_BUFFER_SRV {
                            Anonymous2: D3D11_BUFFER_SRV_1 {
                                NumElements: table.len() as u32,
                            },
                            ..Default::default()
                        },
                    },
                }),
                Some(&mut taps),
            )?;
        }
        Ok(Filter {
            taps: taps.context("display weights")?,
            output: texture(self, target, DXGI_FORMAT_R32_UINT, false, true)?,
        })
    }
    fn surfaces(&mut self, size: [u32; 4], grid: Size) -> Result<()> {
        let [iw, ih, w, h] = size;
        if self.textures.as_ref().is_none_or(|tex| tex.size != size) {
            self.textures = Some(Textures {
                size,
                src: texture(self, (iw, ih), DXGI_FORMAT_R8G8B8A8_UINT, true, false)?,
                dst: texture(self, (w, h), DXGI_FORMAT_R32_UINT, false, true)?,
                read: texture(self, grid, DXGI_FORMAT_R32_UINT, false, false)?,
                filter: None,
                unpack: None,
            });
        }
        let tiles = self.textures.as_ref().unwrap();
        if tiles.read.size != grid {
            self.textures.as_mut().unwrap().read =
                texture(self, grid, DXGI_FORMAT_R32_UINT, false, false)?;
        }
        if grid != (w, h) {
            if self.reduce.is_none() {
                self.reduce = Some(Self::program(
                    &self.dev,
                    include_bytes!(concat!(env!("OUT_DIR"), "/display.dxbc")),
                )?);
            }
            if self
                .textures
                .as_ref()
                .unwrap()
                .filter
                .as_ref()
                .is_none_or(|f| f.output.size != grid)
            {
                self.textures.as_mut().unwrap().filter = Some(self.filter((w, h), grid)?);
            }
        }
        Ok(())
    }
    /// Queue a layer at its position on the project grid. Upload only the
    /// populated rectangle of the shared texture, especially for lettering.
    fn dispatch(
        &mut self,
        params: Transform,
        source: Source<'_>,
        background: Option<&RgbaImage>,
    ) -> Result<()> {
        let [x, y, right, bottom] = params.region;
        if x >= right || y >= bottom {
            return Ok(());
        }
        let [iw, ih, w, _] = params.size;
        if let Source::Native(planes) = source {
            if self.textures.as_ref().unwrap().unpack.is_none() {
                let unpack = planar::Unpack::new(self, (iw, ih))?;
                let src = texture(self, (iw, ih), DXGI_FORMAT_R8G8B8A8_UINT, true, true)?;
                let tiles = self.textures.as_mut().unwrap();
                tiles.src = src;
                tiles.unpack = Some(unpack);
            }
            let tiles = self.textures.as_ref().unwrap();
            tiles
                .unpack
                .as_ref()
                .unwrap()
                .upload(self, planes, &tiles.src);
        }
        let tiles = self.textures.as_ref().unwrap();
        let c = &self.ctx;
        unsafe {
            if let Source::Rgba(im) = source {
                let area = D3D11_BOX {
                    right: iw,
                    bottom: ih,
                    back: 1,
                    ..Default::default()
                };
                c.UpdateSubresource(
                    &tiles.src.tex,
                    0,
                    Some(&area),
                    im.as_raw().as_ptr().cast(),
                    iw * 4,
                    0,
                );
            }
            if let Some(bg) = background {
                c.UpdateSubresource(
                    &tiles.dst.tex,
                    0,
                    None,
                    bg.as_raw().as_ptr().cast(),
                    w * 4,
                    0,
                );
            }
            c.UpdateSubresource(
                &self.constants,
                0,
                None,
                (&params as *const Transform).cast(),
                0,
                0,
            );
            c.CSSetShader(&self.shader, None);
            c.CSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
            c.CSSetShaderResources(0, Some(std::slice::from_ref(&tiles.src.read)));
            c.CSSetUnorderedAccessViews(0, 1, Some(&tiles.dst.write), None);
            c.Dispatch((right - x).div_ceil(16), (bottom - y).div_ceil(16), 1);
            c.CSSetShaderResources(0, Some(&[None]));
            c.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
        }
        Ok(())
    }

    /// Resolve once after the final layer. A failed map leaves the input
    /// intact so the caller can take the ordinary software path.
    fn readback(&self, buf: &mut RgbaImage) -> Result<()> {
        let tiles = self.textures.as_ref().unwrap();
        let c = &self.ctx;
        let grid = tiles.read.size;
        unsafe {
            let result = if grid != tiles.dst.size {
                let filter = tiles.filter.as_ref().unwrap();
                c.CSSetShader(self.reduce.as_ref(), None);
                c.CSSetShaderResources(0, Some(&[Some(filter.taps.clone())]));
                c.CSSetUnorderedAccessViews(0, 1, Some(&tiles.dst.write), None);
                c.CSSetUnorderedAccessViews(1, 1, Some(&filter.output.write), None);
                c.Dispatch(grid.0.div_ceil(16), grid.1.div_ceil(16), 1);
                c.CSSetUnorderedAccessViews(1, 1, Some(&None), None);
                c.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
                c.CSSetShaderResources(0, Some(&[None]));
                &filter.output.tex
            } else {
                &tiles.dst.tex
            };
            let (w, h) = grid;
            let read = &tiles.read.tex;
            c.CopyResource(read, result);
            let mut data = D3D11_MAPPED_SUBRESOURCE::default();
            c.Map(read, 0, D3D11_MAP_READ, 0, Some(&mut data))?;
            if data.pData.is_null() || data.RowPitch < w * 4 {
                c.Unmap(read, 0);
                bail!("GPU readback stride");
            }
            if buf.dimensions() != grid {
                *buf = RgbaImage::new(w, h);
            }
            let row = w as usize * 4;
            for (i, line) in buf.as_mut().chunks_exact_mut(row).enumerate() {
                std::ptr::copy_nonoverlapping(
                    data.pData.cast::<u8>().add(i * data.RowPitch as usize),
                    line.as_mut_ptr(),
                    row,
                );
            }
            c.Unmap(read, 0);
        }
        Ok(())
    }
}
pub(crate) fn available() -> bool {
    static STATUS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *STATUS.get_or_init(|| Device::new().is_ok())
}
impl Accelerator {
    pub(crate) fn software() -> Self {
        Self {
            disabled: true,
            ..Default::default()
        }
    }

    /// Start the driver alongside the first real decode. Until the device
    /// is ready, draw on the same CPU pixel grid as a software-only host.
    pub(crate) fn prepare(&mut self, p: &crate::model::Project, t: i64) {
        if self.disabled
            || self.device.is_some()
            || self.startup.is_some()
            || u64::from(p.width) * u64::from(p.height) < 1_600_000
            || p.managed()
            || std::env::var_os("FRAMEWEFT_COMPOSITE").is_some_and(|m| m == "cpu")
        {
            return;
        }
        let mut video = false;
        let mut draws = 0;
        let useful = p
            .clips
            .iter()
            .filter(|c| !c.hidden && c.active(t))
            .any(|c| {
                if c.kind == "video" {
                    video = true;
                    if c.val("scale", t) != 1. || c.val("angle", t) != 0. {
                        return true;
                    }
                }
                draws += usize::from(c.visual() || c.lettering() && c.kind != "patch");
                video && draws > 1
            });
        if !useful {
            return;
        }
        self.startup = std::thread::Builder::new()
            .name("frameweft-d3d".into())
            .spawn(Device::new)
            .ok();
    }
    fn run(&mut self, task: impl FnOnce(&mut Device) -> Result<()>) -> bool {
        if self.disabled {
            return false;
        }
        if self
            .startup
            .as_ref()
            .is_some_and(|task| !task.is_finished())
        {
            return false;
        }
        let result = (|| -> Result<()> {
            if self.device.is_none() {
                self.device = Some(match self.startup.take() {
                    Some(task) => task
                        .join()
                        .map_err(|_| anyhow::anyhow!("D3D11 startup failed"))??,
                    None => Device::new()?,
                });
                if std::env::var_os("FRAMEWEFT_PROFILE").is_some() {
                    eprintln!("D3D11 shader ready");
                }
            }
            task(self.device.as_mut().unwrap())
        })();
        if let Err(e) = result {
            if std::env::var_os("FRAMEWEFT_PROFILE").is_some() {
                eprintln!("D3D11 disabled: {e:#}");
            }
            self.disabled = true;
            self.device = None;
            return false;
        }
        true
    }

    pub(crate) fn ready(&mut self) -> bool {
        self.device.is_some() || self.startup.is_some() && self.run(|_| Ok(()))
    }

    pub(crate) fn stack(&mut self, grid: Size, display: Size) -> Option<Stack<'_>> {
        let (w, h) = grid;
        if !self.run(|d| d.surfaces([w, h, w, h], display)) {
            return None;
        }
        Some(Stack {
            gpu: self,
            grid,
            drawn: false,
        })
    }

    pub fn draw(
        &mut self,
        im: &mut RgbaImage,
        background: Option<&mut RgbaImage>,
        grid: Size,
        display: Option<Size>,
        c: &Clip,
        t: i64,
        at: (f64, f64),
        native: Option<&Canvas420>,
    ) -> bool {
        if self.disabled {
            return false;
        }
        let (w, h) = grid;
        let (iw, ih) = native.map_or_else(|| im.dimensions(), Canvas420::size);
        let scale = c.val("scale", t);
        let angle = c.val("angle", t).to_radians();
        let opacity = c.val("opacity", t) * c.fade(t);
        if (background.is_none() && (iw, ih) != grid) || scale <= 0. || opacity <= 0. {
            return false;
        }
        let mode = std::env::var("FRAMEWEFT_COMPOSITE").unwrap_or_default();
        let area = (iw as f64 * ih as f64 * scale * scale).min(w as f64 * h as f64);
        if mode == "cpu" || (mode != "gpu" && (area < 1_600_000. || scale == 1. && angle == 0.)) {
            return false;
        }
        self.run(|d| {
            let source = native.map_or(Source::Rgba(im), Source::Native);
            let params = Transform::new(grid, source, c, t, at, background.is_some());
            d.surfaces(params.size, display.unwrap_or(grid))?;
            d.dispatch(params, source, background.as_deref())?;
            d.readback(background.unwrap_or(im))
        })
    }
}

/// A frame in progress on the immediate context. No reads or CPU canvas
/// uploads between layers. An abandoned frame is cleared by the next base.
pub(crate) struct Stack<'a> {
    gpu: &'a mut Accelerator,
    grid: Size,
    drawn: bool,
}
impl Stack<'_> {
    pub fn push(&mut self, input: Source<'_>, c: &Clip, t: i64, at: (f64, f64)) -> bool {
        let (w, h) = input.size();
        if w > self.grid.0
            || h > self.grid.1
            || matches!(input, Source::Native(_)) && (w, h) != self.grid
        {
            return false;
        }
        let params = Transform::new(self.grid, input, c, t, at, self.drawn);
        if w == 0 || h == 0 || params.geometry[4] <= 0. || params.geometry[5] <= 0. {
            return true;
        }
        self.drawn = true;
        self.gpu.run(|d| d.dispatch(params, input, None))
    }

    pub fn finish(self) -> Option<RgbaImage> {
        let mut out = RgbaImage::default();
        (self.drawn && self.gpu.run(|d| d.readback(&mut out))).then_some(out)
    }
}
