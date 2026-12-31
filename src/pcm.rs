//! Companion to Stream's packet pump. A small lease pool retains audio codecs
//! across adjacent mix blocks. No decoder lock during I/O, filtering or seeks.
use super::*;
use crate::soundstage::HZ;
use std::sync::{LazyLock, Mutex};
struct Swr {
    _keep: Library,
    setup: unsafe extern "C" fn(*mut P, P, i32, i32, P, i32, i32, i32, P) -> i32,
    init: unsafe extern "C" fn(P) -> i32,
    inject: unsafe extern "C" fn(P, i32) -> i32,
    convert: unsafe extern "C" fn(P, *mut P, i32, *const P, i32) -> i32,
    free: unsafe extern "C" fn(*mut P),
}
impl Swr {
    fn get() -> Result<&'static Self> {
        static API: OnceLock<Option<Swr>> = OnceLock::new();
        API.get_or_init(|| {
            let lib = library(&folder(), "swresample").ok()?;
            unsafe {
                let version = *lib
                    .get::<unsafe extern "C" fn() -> u32>(b"swresample_version\0")
                    .ok()?;
                if version() >> 16 != 7 {
                    return None;
                }
                Some(Swr {
                    setup: *lib.get(b"swr_alloc_set_opts2\0").ok()?,
                    init: *lib.get(b"swr_init\0").ok()?,
                    inject: *lib.get(b"swr_inject_silence\0").ok()?,
                    convert: *lib.get(b"swr_convert\0").ok()?,
                    free: *lib.get(b"swr_free\0").ok()?,
                    _keep: lib,
                })
            }
        })
        .as_ref()
        .context("缺少音频转换库")
    }
}
struct Reader {
    source: PathBuf,
    stream: Stream,
    swr: &'static Swr,
    ctx: P,
    offset: i64, // audio start relative to picture
    begin: i64,  // absolute position of first buffered output frame
    buf: Vec<f32>,
    expected: Option<i64>,
    shape: [i32; 3],
    eof: bool,
}
// FFmpeg contexts are never shared. Decoder and converter are leased as a pair.
unsafe impl Send for Reader {}
impl Drop for Reader {
    fn drop(&mut self) {
        unsafe { (self.swr.free)(&mut self.ctx) }
    }
}
impl Reader {
    fn new(a: &Asset) -> Result<Self> {
        Ok(Self {
            source: a.path.clone(),
            stream: Stream::open_kind(a, false, 0, false, true)?,
            swr: Swr::get()?,
            ctx: null_mut(),
            offset: (a.audio_offset.unwrap_or_default() * HZ as f64).round() as i64,
            begin: 0,
            buf: vec![],
            expected: None,
            shape: [0; 3],
            eof: false,
        })
    }
    fn pts_scale(&self) -> f64 {
        HZ as f64 * self.stream.time.n as f64 / self.stream.time.d as f64
    }
    fn position(&mut self, start: i64) -> Result<()> {
        if !self.eof && self.begin <= start && start <= self.begin + HZ as i64 {
            return Ok(());
        }
        let pos = ((start - self.offset - 14400).max(0) as f64 / self.pts_scale()).floor() as i64;
        self.stream.seek(pos + self.stream.start)?;
        self.expected = None;
        self.eof = false;
        self.buf.clear();
        unsafe { (self.swr.free)(&mut self.ctx) };
        Ok(())
    }
    fn decode(&mut self) -> Result<()> {
        self.begin += (self.buf.len() / 2) as i64;
        self.buf.clear();
        let frame = self.stream.next()?;
        // Frame and channel layout live through the entire swr_convert call.
        unsafe {
            let (src, n, rate) = if let Some(q) = frame.as_ref() {
                let raw = q.raw;
                let layout = raw.cast::<u8>().add(384).cast();
                let typ = field::<i32>(raw, 116);
                let rate = field::<i32>(raw, 180);
                let channels = field::<i32>(raw, 388);
                let n = field::<i32>(raw, 112);
                let data = field::<*const P>(raw, 96);
                ensure!(
                    !data.is_null()
                        && (4000..=384000).contains(&rate)
                        && (1..=32).contains(&channels)
                        && (1..=1_048_576).contains(&n),
                    "无效 PCM 帧"
                );
                let start = ((q.pts - self.stream.start) as f64 * self.pts_scale()).round() as i64
                    + self.offset;
                // Coarsely timestamped containers can alternate 21 and 22 ms packets.
                // Do not quantise their samples a second time. Honour true PTS gaps.
                let tolerance = (self.pts_scale().ceil() as i64 + 1).clamp(2, 256);
                if self
                    .expected
                    .is_none_or(|t| t.abs_diff(start) > tolerance as u64)
                    || self.shape != [rate, typ, channels]
                {
                    (self.swr.free)(&mut self.ctx);
                    // AV_CHANNEL_ORDER_NATIVE, stereo mask, no opaque pointer (Windows x64).
                    let mut stereo = [(2u64 << 32) | 1, 3, 0];
                    let rc = (self.swr.setup)(
                        &mut self.ctx,
                        stereo.as_mut_ptr().cast(),
                        3,
                        48000,
                        layout,
                        typ,
                        rate,
                        0,
                        null_mut(),
                    );
                    ensure!(
                        rc >= 0 && !self.ctx.is_null() && (self.swr.init)(self.ctx) >= 0,
                        "音频格式不支持"
                    );
                    self.shape = [rate, typ, channels];
                    self.begin = start;
                    // An arbitrary seek at 44.1 kHz must land on the same
                    // fractional phase as decoding from sample zero. Restart
                    // on the preceding common grid (147 inputs = 160 outputs).
                    // The synthetic prefix always precedes the seek preroll.
                    if self.expected.is_none() && rate != 48000 && q.pts > self.stream.start {
                        let (mut x, mut y) = (rate, 48000);
                        while y > 0 {
                            (x, y) = (y, x % y)
                        }
                        let period = rate / x;
                        let ticks = (q.pts - self.stream.start) as i128
                            * self.stream.time.n as i128
                            * rate as i128;
                        let den = self.stream.time.d as i128;
                        let pad = ((ticks / den) % period as i128) as i32;
                        if ticks % den == 0 && pad > 0 && (pad as i64) * 48000 <= 3072 * rate as i64
                        {
                            ensure!((self.swr.inject)(self.ctx, pad) >= 0, "无法校正采样相位");
                            self.begin -= (pad as f64 * 48000. / rate as f64).round() as i64;
                        }
                    }
                }
                self.expected = Some(start + (n as f64 * 48000. / rate as f64).round() as i64);
                (data, n, rate)
            } else {
                self.eof = true;
                if self.ctx.is_null() {
                    return Ok(());
                }
                (std::ptr::null(), 0, 48000)
            };
            let size = (n as f64 * 48000. / rate as f64).ceil() as usize + 4096;
            self.buf.resize(size * 2, 0.);
            let mut dest = self.buf.as_mut_ptr().cast();
            let wrote = (self.swr.convert)(self.ctx, &mut dest, size as i32, src, n);
            ensure!(wrote >= 0 && (wrote as usize) <= size, "PCM 重采样失败");
            self.buf.truncate(wrote as usize * 2);
        }
        Ok(())
    }
    fn read(&mut self, start: i64, n: i64) -> Result<Vec<f32>> {
        let mut out = vec![0.; n as usize * 2];
        if start + n <= self.offset {
            return Ok(out);
        }
        self.position(start)?;
        let mut at = start;
        loop {
            if !self.buf.is_empty() {
                let end = self.begin + self.buf.len() as i64 / 2;
                let a = at.max(self.begin);
                let b = end.min(start + n);
                if a < b {
                    out[((a - start) * 2) as usize..((b - start) * 2) as usize].copy_from_slice(
                        &self.buf[((a - self.begin) * 2) as usize..((b - self.begin) * 2) as usize],
                    )
                }
                at = at.max(end);
                if at >= start + n {
                    break;
                }
            }
            if self.eof {
                break;
            }
            self.decode()?;
        }
        Ok(out)
    }
}
static POOL: LazyLock<Mutex<VecDeque<(u64, Reader)>>> = LazyLock::new(Default::default);
pub(crate) fn pcm(a: &Asset, key: u64, start: i64, n: i64) -> Result<Vec<f32>> {
    let prev = {
        let mut pool = POOL.lock().unwrap();
        pool.iter()
            .position(|(k, _)| *k == key)
            .and_then(|i| pool.remove(i))
    };
    let mut reader = if let Some((_, p)) = prev {
        p
    } else {
        Reader::new(a)?
    };
    let data = reader.read(start, n)?;
    let mut pool = POOL.lock().unwrap();
    pool.retain(|(k, _)| *k != key);
    if pool.len() >= 12 {
        pool.pop_front();
    }
    pool.push_back((key, reader));
    Ok(data)
}
/// Staged media must be movable on Windows as soon as the mix finishes.
/// Keep readers for other projects alive and close codecs outside the lock.
pub(crate) fn release_in(root: &std::path::Path) {
    let mut retired = Vec::new();
    let mut pool = POOL.lock().unwrap();
    for i in (0..pool.len()).rev() {
        if pool[i].1.source.starts_with(root) {
            retired.push(pool.remove(i));
        }
    }
    drop(pool);
}

pub(crate) fn reset() {
    POOL.lock().unwrap().clear()
}
