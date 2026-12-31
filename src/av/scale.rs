//! Slice the *destination* in libswscale. All workers share the original
//! sampling grid and edge handling, including vertical chroma interpolation.
//! The array-based sws_scale entry point always runs only the first worker.
use super::{Api, P, Picture, Stream, field, null_mut};
use anyhow::{Result, ensure};
use std::sync::{Arc, OnceLock};

pub(super) struct Scaler {
    api: &'static Api,
    ctx: P,
    grid: [i32; 4],
}
impl Drop for Scaler {
    fn drop(&mut self) {
        unsafe { (self.api.release)(&mut self.ctx) }
    }
}

fn threads() -> i32 {
    static THREADS: OnceLock<i32> = OnceLock::new();
    *THREADS.get_or_init(|| {
        let available = std::thread::available_parallelism().map_or(1, |p| p.get() as i32);
        std::env::var("FRAMEWEFT_SCALE_THREADS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(available / 3)
            .clamp(1, 8)
    })
}

impl Scaler {
    fn new(api: &'static Api, grid: [i32; 4]) -> Result<Self> {
        let [iw, ih, w, h] = grid;
        unsafe {
            let ctx = (api.scale_alloc)();
            ensure!(!ctx.is_null(), "无法创建画面缩放器");
            let handle = Self { api, ctx, grid };
            for (key, value) in [
                (c"srcw", iw),
                (c"srch", ih),
                (c"dstw", w),
                (c"dsth", h),
                (c"src_format", 0),
                (c"dst_format", 26),
                (c"sws_flags", 4),
                (c"threads", threads()),
            ] {
                ensure!(
                    (api.set_int)(ctx, key.as_ptr(), value.into(), 0) >= 0,
                    "配置画面缩放失败"
                );
            }
            ensure!(
                (api.scale_init)(ctx, null_mut(), null_mut()) >= 0,
                "初始化画面缩放失败"
            );
            Ok(handle)
        }
    }

    fn rgba(&self, src: &Picture) -> Result<Vec<u8>> {
        let api = self.api;
        let [_, _, w, h] = self.grid;
        let size = w as usize * h as usize * 4;
        // The AVBuffer holds one reference until sws_frame_end and the
        // destination frame both release it. No full-frame readback copy.
        unsafe extern "C" fn release(opaque: P, _: P) {
            unsafe { drop(Arc::<Vec<u8>>::from_raw(opaque.cast())) }
        }
        unsafe {
            let table = (api.matrix)(super::matrix(src.raw));
            let full = field::<i32>(src.raw, 280) == 2;
            ensure!(
                (api.colors)(self.ctx, table, full as i32, table, 1, 0, 65536, 65536) >= 0,
                "色彩标记不支持"
            );
            let raw = (api.frame)();
            ensure!(!raw.is_null(), "无法创建画面缓冲区");
            let dst = Picture {
                api,
                raw,
                size,
                pts: src.pts,
            };
            let mut storage = vec![0u8; size + 64];
            let ptr = storage.as_mut_ptr().cast();
            let storage = Arc::new(storage);
            let owner = Arc::into_raw(storage.clone()).cast_mut().cast();
            let buffer = (api.buffer_create)(ptr, size + 64, release, owner, 0);
            if buffer.is_null() {
                release(owner, ptr);
                anyhow::bail!("分配画面缓冲区失败")
            }
            // Offsets checked in tools/av-layout.c for our pinned 64-bit ABI.
            let frame = raw.cast::<u8>();
            frame.add(184).cast::<P>().write_unaligned(buffer); // buf[0]
            frame.cast::<P>().write_unaligned(ptr); // data[0]
            for (at, value) in [(64, w * 4), (104, w), (108, h), (116, 26)] {
                frame.add(at).cast::<i32>().write_unaligned(value);
            }
            let rc = (api.scale_frame)(self.ctx, raw, src.raw);
            drop(dst);
            ensure!(rc >= 0, "转换画面失败 {rc}");
            let mut pixels =
                Arc::try_unwrap(storage).map_err(|_| anyhow::anyhow!("画面缓冲区尚未释放"))?;
            pixels.truncate(size);
            Ok(pixels)
        }
    }
}

/// Keep FFmpeg's allocation alive through the three synchronous D3D uploads.
/// Only the native, unscaled 8-bit path has the 2x2 chroma footprint below.
pub(crate) struct Canvas420 {
    _picture: std::rc::Rc<Picture>,
    planes: [(*const std::ffi::c_void, u32); 3],
    conversion: [i32; 8],
}
impl Canvas420 {
    pub fn planes(&self) -> [(*const std::ffi::c_void, u32); 3] {
        self.planes
    }
    pub fn conversion(&self) -> &[i32; 8] {
        &self.conversion
    }
    pub fn size(&self) -> (u32, u32) {
        (self.conversion[0] as u32, self.conversion[1] as u32)
    }
}

impl Stream {
    pub(crate) fn canvas_420(
        &mut self,
        t: i64,
        rate: crate::clock::Rate,
        w: u32,
        h: u32,
    ) -> Option<Canvas420> {
        // Wait for a real software conversion on this stream first. No
        // hardware transfer, resizing, high-bit-depth or proxy substitution.
        if !cfg!(target_arch = "x86_64")
            || w % 32 != 0
            || h % 2 != 0
            || self.bands.as_ref()?.grid != [w as i32, h as i32, w as i32, h as i32]
        {
            return None;
        }
        let picture = self.select(self.presentation(t, rate), false).ok()?;
        let frame = picture.raw;
        // Same pinned AVFrame layout and colour metadata as rgba().
        unsafe {
            if field::<i32>(frame, 116) != 0
                || field::<i32>(frame, 104) != w as i32
                || field::<i32>(frame, 108) != h as i32
            {
                return None;
            }
            let data = field::<[P; 3]>(frame, 0);
            let strides = field::<[i32; 3]>(frame, 64);
            if data.iter().any(|p| p.is_null())
                || strides[0] < w as i32
                || strides[1].min(strides[2]) < (w / 2) as i32
            {
                return None;
            }
            let full = field::<i32>(frame, 280) == 2;
            let [vr, ub, ug, vg] = (self.f.matrix)(super::matrix(frame))
                .cast::<[i32; 4]>()
                .read_unaligned();
            // Quantise each signed term separately as the x86 unscaled
            // converter does. A single matrix multiply rounds differently.
            let [vr, ub, ug, vg] = [vr, ub, -ug, -vg].map(|v| {
                let gain = if full { v * 224 / 255 } else { v };
                (gain + 4) >> 3
            });
            let (black, y) = if full {
                (0, 8192)
            } else {
                (16, (65536 * 255 / 219 + 4) >> 3)
            };
            Some(Canvas420 {
                _picture: picture,
                planes: std::array::from_fn(|i| (data[i].cast_const(), strides[i] as u32)),
                conversion: [w as i32, h as i32, black, y, vr, ub, ug, vg],
            })
        }
    }

    pub(super) fn packed_rgba(&mut self, pic: &Picture, w: u32, h: u32) -> Result<Vec<u8>> {
        // Only full-width, aligned SDR YUV420P pictures use this path.
        // Hardware transfers, other formats and high precision keep the
        // existing conversion (including the explicit NV12 deinterleave).
        if w % 16 == 0
            && h % 2 == 0
            && w as u64 * h as u64 >= 1_000_000
            && threads() > 1
            && unsafe { field::<i32>(pic.raw, 116) } == 0
        {
            let (iw, ih) = unsafe { (field::<i32>(pic.raw, 104), field::<i32>(pic.raw, 108)) };
            if (iw != w as i32 || ih != h as i32) || w as u64 * h as u64 >= 3_000_000 {
                let grid = [iw, ih, w as i32, h as i32];
                if self.bands.as_ref().is_none_or(|s| s.grid != grid) {
                    self.bands = Some(Scaler::new(self.f, grid)?);
                }
                return self.bands.as_ref().unwrap().rgba(pic);
            }
        }
        self.pixels::<u8>(pic, w, h, None)
    }
}
