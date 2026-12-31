//! In-process demux, decode and presentation-time selection. A session owns
//! the demuxer, codec, scale context and a bounded deque of referenced YUV
//! frames. No COM object or raw AV pointer crosses the scripting boundary.
use crate::{clock::Rate, model::Asset};
use anyhow::{Context, Result, ensure};
use image::RgbaImage;
use libloading::os::windows::Library;
use std::{
    collections::VecDeque,
    ffi::{CString, c_char, c_void},
    path::PathBuf,
    ptr::null_mut,
    sync::OnceLock,
};
#[path = "pcm.rs"]
pub(crate) mod pcm;
mod scale;
pub(crate) use scale::Canvas420;
#[path = "shuttle.rs"]
mod shuttle;
mod window;
type P = *mut c_void;
type S = *const c_char;
#[repr(C)]
#[derive(Copy, Clone)]
struct TimeBase {
    n: i32,
    d: i32,
}

// Public structure offsets on Windows x64, generated against the pinned
// FFmpeg 9.1 release by tools/av-layout.c. Before reading a field check
// all four runtime versions. Other versions use the executable backend.
#[inline]
unsafe fn field<T: Copy>(p: P, offset: usize) -> T {
    unsafe { std::ptr::read_unaligned(p.cast::<u8>().add(offset).cast::<T>()) }
}
fn library(dir: &std::path::Path, name: &str) -> Result<Library> {
    let prefix = format!("{name}-");
    let file = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .find(|p| {
            p.file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.starts_with(&prefix) && s.ends_with(".dll"))
        })
        .context("缺少视频运行库")?;
    // Dependency lookup is limited to the DLL's own directory and System32.
    Ok(unsafe { Library::load_with_flags(file, 0x100 | 0x800) }?)
}
macro_rules! imports {
    ( $( $module:literal $api:ident $symbol:literal ( $($arg:ty),* ) -> $res:ty; )+ ) => {
        struct Api {
            _keep:[Library;4],
            $($api:unsafe extern "C" fn($($arg),*)->$res,)+
        }
        impl Api {
            fn bind(libs:[Library;4])->Result<Self>{

                unsafe{Ok(Self{
                    $($api:* libs[$module].get(concat!($symbol,"\0").as_bytes())?,)+
                    _keep:libs,
                })}
            }
        }
    };
}
imports! {
    0 set_int "av_opt_set_int"(P,S,i64,i32)->i32;
    2 index_of "av_index_search_timestamp"(P,i64,i32)->i32;
    2 count "avformat_index_get_entries_count"(P)->i32;
    0 dict "av_dict_set"(*mut P,S,S,i32)->i32;
    0 dict_free "av_dict_free"(*mut P)->();
    0 frame "av_frame_alloc"()->P;
    0 frame_buffer "av_frame_get_buffer"(P,i32)->i32;
    0 frame_clone "av_frame_clone"(P)->P;
    0 free "av_frame_free"(*mut P)->();
    0 name "av_get_pix_fmt_name"(i32)->S;
    0 pixel "av_get_pix_fmt"(S)->i32;
    0 pix_size "av_image_get_buffer_size"(i32,i32,i32,i32)->i32;
    0 av_version "avutil_version"()->u32;
    1 codec_version "avcodec_version"()->u32;
    1 alloc "avcodec_alloc_context3"(P)->P;
    1 context_free "avcodec_free_context"(*mut P)->();
    1 find "avcodec_find_decoder"(i32)->P;
    0 hw "av_hwdevice_ctx_create"(*mut P,i32,S,P,i32)->i32;
    0 buffer_ref "av_buffer_ref"(P)->P;
    0 buffer_create "av_buffer_create"(P,usize,unsafe extern "C" fn(P,P),P,i32)->P;
    0 download "av_hwframe_transfer_data"(P,P,i32)->i32;
    1 params "avcodec_parameters_to_context"(P,P)->i32;
    1 start "avcodec_open2"(P,P,*mut P)->i32;
    1 send "avcodec_send_packet"(P,P)->i32;
    1 recv "avcodec_receive_frame"(P,P)->i32;
    1 flush "avcodec_flush_buffers"(P)->();
    1 packet "av_packet_alloc"()->P;
    1 unref "av_packet_unref"(P)->();
    1 packet_free "av_packet_free"(*mut P)->();
    2 fmt_version "avformat_version"()->u32;
    2 open "avformat_open_input"(*mut P,S,P,*mut P)->i32;
    2 info "avformat_find_stream_info"(P,*mut P)->i32;
    2 close "avformat_close_input"(*mut P)->();
    2 read "av_read_frame"(P,P)->i32;
    2 seek "av_seek_frame"(P,i32,i64,i32)->i32;
    3 matrix "sws_getCoefficients"(i32)->*const i32;
    3 colors "sws_setColorspaceDetails"(P,*const i32,i32,*const i32,i32,i32,i32,i32)->i32;
    3 scale_version "swscale_version"()->u32;
    3 scale_alloc "sws_alloc_context"()->P;
    3 scale_init "sws_init_context"(P,P,P)->i32;
    3 scale_frame "sws_scale_frame"(P,P,P)->i32;
    3 scaler "sws_getCachedContext"(P,i32,i32,i32,i32,i32,i32,i32,P,P,P)->P;
    3 blit "sws_scale"(P,*const P,*const i32,i32,i32,*const P,*const i32)->i32;
    3 release "sws_free_context"(*mut P)->();
}
#[inline]
fn unpack_uv(src: &[u8], u: &mut [u8], v: &mut [u8]) {
    for ((pair, cb), cr) in src.chunks_exact(2).zip(u).zip(v) {
        *cb = pair[0];
        *cr = pair[1];
    }
}
const CUDA: i32 = 117;
// AVCodecContext owns a reference to the one device shared by the app.
// Keeping it warm avoids creating a CUDA context for each timeline cut.
fn device(f: &'static Api) -> Result<P> {
    static CUDA_CTX: OnceLock<usize> = OnceLock::new();
    let raw = *CUDA_CTX.get_or_init(|| unsafe {
        let mut dev = null_mut();
        if (f.hw)(&mut dev, 2, std::ptr::null(), null_mut(), 0) < 0 {
            0
        } else {
            dev as usize
        }
    }) as P;
    ensure!(!raw.is_null(), "无法初始化 NVIDIA 解码");
    let r = unsafe { (f.buffer_ref)(raw) };
    ensure!(!r.is_null(), "无法引用 GPU 设备");
    Ok(r)
}
unsafe extern "C" fn select_cuda(_ctx: P, mut list: *const i32) -> i32 {
    unsafe {
        while *list != -1 {
            if *list == CUDA {
                return CUDA;
            }
            list = list.add(1)
        }
    }
    -1
}
fn loaded() -> Option<&'static Api> {
    static BINDING: OnceLock<Option<Api>> = OnceLock::new();
    BINDING
        .get_or_init(|| {
            let path = folder();
            let bind = || -> Result<Api> {
                let f = Api::bind([
                    library(&path, "avutil")?,
                    library(&path, "avcodec")?,
                    library(&path, "avformat")?,
                    library(&path, "swscale")?,
                ])?;
                let versions = unsafe {
                    [
                        (f.av_version)(),
                        (f.codec_version)(),
                        (f.fmt_version)(),
                        (f.scale_version)(),
                    ]
                };
                ensure!(
                    versions == [0x3d1364, 0x3f1864, 0x3f1064, 0x0a0564]
                        && std::mem::size_of::<P>() == 8,
                    "运行库版本不符"
                );
                Ok(f)
            };
            bind().ok()
        })
        .as_ref()
}
fn folder() -> PathBuf {
    let root = crate::media::root();
    let bin = if root.ends_with("examples") || root.ends_with("deps") {
        root.parent().unwrap_or(&root).join("bin")
    } else {
        root.join("bin")
    };
    // The portable distribution shares the exact same DLLs with ffmpeg and
    // ffprobe. Keep the separate legacy ABI directory as a development option.
    if bin.join("avcodec-63.dll").is_file() {
        bin
    } else {
        bin.join("av")
    }
}
pub fn available() -> bool {
    loaded().is_some()
}
const EOF: i32 = -541478725;
const AGAIN: i32 = -11;
const UNKNOWN: i64 = i64::MIN;
unsafe fn matrix(raw: P) -> i32 {
    match unsafe { field::<i32>(raw, 292) } {
        1 => 1,
        4 => 4,
        7 => 7,
        9 | 10 => 9,
        _ => 5,
    }
}
struct Picture {
    api: &'static Api,
    raw: P,
    pts: i64,
    size: usize,
}
impl Drop for Picture {
    fn drop(&mut self) {
        unsafe { (self.api.free)(&mut self.raw) }
    }
}
/// Only the interactive canvas owns a cancellation ticket. Exports,
/// analysis, assistant evidence and other viewers are never interrupted.
#[derive(Clone, Default)]
pub struct Superseded(std::sync::Arc<std::sync::atomic::AtomicU64>);
impl Superseded {
    pub fn cancel(&self, id: u64) {
        self.0.store(id, std::sync::atomic::Ordering::Relaxed)
    }
    pub(crate) fn watch(&self, id: u64, settled: bool) -> Ticket {
        let mode = if id == 0 {
            Cursor::Auxiliary
        } else if settled {
            Cursor::Stopped
        } else {
            Cursor::Playing
        };
        Ticket(Some((self.clone(), id)), mode)
    }
    pub(crate) fn auxiliary(&self, id: u64) -> Ticket {
        Ticket(Some((self.clone(), id)), Cursor::Auxiliary)
    }
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Cursor {
    #[default]
    Auxiliary,
    Playing,
    Scrubbing,
    TimelineStop,
    Stopped,
}
#[derive(Clone, Default)]
pub(crate) struct Ticket(Option<(Superseded, u64)>, Cursor);
impl Ticket {
    pub(crate) fn canvas(&self) -> bool {
        self.1 != Cursor::Auxiliary
    }
    pub(crate) fn watching(&self) -> bool {
        matches!(self.1, Cursor::Stopped | Cursor::TimelineStop)
    }
    fn timeline(&self) -> bool {
        matches!(self.1, Cursor::Scrubbing | Cursor::TimelineStop)
    }
    pub(crate) fn scrub(&mut self, dragging: bool) {
        if self.canvas() {
            self.1 = if dragging {
                Cursor::Scrubbing
            } else {
                Cursor::TimelineStop
            };
        }
    }
    pub fn expired(&self) -> bool {
        self.0.as_ref().is_some_and(|(cancel, id)| {
            *id != 0 && cancel.0.load(std::sync::atomic::Ordering::Relaxed) == *id
        })
    }
}
// Restore the fractional tick lost when a non-zero first display time
// was stored on a coarse clock. Only align origins that lie on the
// nominal frame grid to within its one quantization half-step.
pub(crate) fn origin_phase(start: i64, hz: f64, nominal: f64) -> f64 {
    if start == 0 || nominal <= 0. || hz < 500. || hz < nominal * 8. {
        return 0.;
    }
    let frame = (start as f64 * nominal / hz).round();
    let shift = frame * hz / nominal - start as f64;
    if shift.abs() <= 0.500001 { shift } else { 0. }
}

pub struct Stream {
    pub(crate) ticket: Ticket,
    interrupted_preroll: Option<(i64, i64)>,
    neighbors: VecDeque<(i64, std::rc::Rc<Picture>)>,
    side_bytes: usize,
    reverse_step: bool,
    history: shuttle::History,
    window: Option<window::Window>,
    packet_pts: VecDeque<i64>,
    last_request: Option<i64>,
    last_stop: Option<i64>,
    f: &'static Api,
    fmt: P,
    codec: P,
    pkt: P,
    scaler: P,
    bands: Option<scale::Scaler>,
    chroma: Vec<u8>,
    index: i32,
    track: P,
    h264: bool,
    time: TimeBase,
    nominal: f64,
    start: i64,
    // Before the first decoded output, a turn back from this seek still
    // needs to reposition the demuxer even though the raw queue is empty.
    seek_pts: i64,
    draining: bool,
    ended: bool,
    backend: &'static str,
    pictures: VecDeque<std::rc::Rc<Picture>>,
    // As for neighbors, key by the *end* of the known PTS interval, not
    // the timeline tick. Several ticks may legitimately hold one picture.
    bookmarks: VecDeque<(i64, std::rc::Rc<Picture>)>,
    mark_bytes: usize,
    bytes: usize,
    limit: usize,
    pub(crate) seek_weight: usize,
    lent: usize,
    steps: u64,
    seeks: u64,
    cache_hits: u64,
}
// Each context has a single owner. On desktop it is moved between rendering
// threads only under the renderer lock. FFmpeg manages internal worker threads.
unsafe impl Send for Stream {}
impl Drop for Stream {
    fn drop(&mut self) {
        self.pictures.clear();
        self.bookmarks.clear();
        self.neighbors.clear();
        unsafe {
            (self.f.release)(&mut self.scaler);
            (self.f.packet_free)(&mut self.pkt);
            (self.f.context_free)(&mut self.codec);
            (self.f.close)(&mut self.fmt);
        }
        if std::env::var_os("FRAMEWEFT_PROFILE").is_some() {
            eprintln!(
                "{} decoded {} seeks {} hits {} retained {}",
                self.backend, self.steps, self.seeks, self.cache_hits, self.history.hits
            )
        }
    }
}
impl Stream {
    pub fn open(a: &Asset, gpu: bool, limit: usize, thumbnail: bool) -> Result<Self> {
        Self::open_kind(a, gpu, limit, thumbnail, false)
    }
    fn open_kind(a: &Asset, gpu: bool, limit: usize, thumbnail: bool, audio: bool) -> Result<Self> {
        anyhow::ensure!(a.online(), "请重新定位 {}", a.name);
        let f = loaded().context("未安装原生解码库")?;
        let path = CString::new(a.path.to_str().context("无效媒体路径")?)?;
        let mut s = Self {
            f,
            fmt: null_mut(),
            codec: null_mut(),
            pkt: null_mut(),
            scaler: null_mut(),
            bands: None,
            chroma: vec![],
            index: -1,
            track: null_mut(),
            h264: false,
            time: TimeBase { n: 0, d: 1 },
            nominal: a.rate,
            start: 0,
            seek_pts: 0,
            draining: false,
            ended: false,
            backend: if audio {
                "pcm"
            } else if gpu {
                "nvdec"
            } else {
                "cpu"
            },
            pictures: VecDeque::new(),
            bookmarks: VecDeque::new(),
            mark_bytes: 0,
            bytes: 0,
            limit,
            // The undecorated source determines the cost of one retained
            // picture, even if the canvas asks for a tiny scrub proxy.
            seek_weight: a.w.max(a.h).clamp(960, 3840) as usize,
            lent: 0,
            steps: 0,
            seeks: 0,
            ticket: Default::default(),
            interrupted_preroll: None,
            neighbors: Default::default(),
            side_bytes: 0,
            reverse_step: false,
            history: Default::default(),
            window: None,
            packet_pts: Default::default(),
            last_request: None,
            last_stop: None,
            cache_hits: 0,
        };
        unsafe {
            let mut opts = null_mut();
            (f.dict)(
                &mut opts,
                c"protocol_whitelist".as_ptr(),
                c"file".as_ptr(),
                0,
            );
            let code = (f.open)(&mut s.fmt, path.as_ptr(), null_mut(), &mut opts);
            (f.dict_free)(&mut opts);
            ensure!(code >= 0, "原生解封装失败 {code}");
            ensure!((f.info)(s.fmt, null_mut()) >= 0, "无法读取视频信息");
            let n = field::<u32>(s.fmt, 44);
            let streams = field::<*const P>(s.fmt, 48);
            let mut st = null_mut();
            let mut par = null_mut();
            for i in 0..n as usize {
                let stream = *streams.add(i);
                let params = field::<P>(stream, 16);
                if !params.is_null()
                    && field::<i32>(params, 0) == i32::from(audio)
                    && field::<i32>(stream, 64) & 0x400 == 0
                {
                    s.index = i as i32;
                    st = stream;
                    par = params;
                    break;
                }
            }
            ensure!(s.index >= 0, "没有画面");
            let width = field::<i32>(par, 72);
            let height = field::<i32>(par, 76);
            ensure!(
                audio
                    || (width == a.w as i32 && height == a.h as i32)
                    || (a.display_rotation.unwrap_or(0).abs() % 180 == 90
                        && width == a.h as i32
                        && height == a.w as i32),
                "旋转媒体使用系统解码通道"
            );
            s.time = field(st, 32);
            ensure!(s.time.n > 0 && s.time.d > 0, "媒体时基无效");
            let start = field::<i64>(st, 40);
            s.start = if start == UNKNOWN { 0 } else { start };
            s.seek_pts = s.start;
            let id = field::<i32>(par, 4);
            s.track = st;
            s.h264 = !audio && id == 27;
            if gpu {
                ensure!(matches!(id, 27 | 172), "不支持此硬解格式");
            }
            let codec = (f.find)(id);
            ensure!(!codec.is_null(), "缺少解码器");
            s.codec = (f.alloc)(codec);
            s.pkt = (f.packet)();
            ensure!(!s.codec.is_null() && !s.pkt.is_null(), "无法分配解码器");
            ensure!((f.params)(s.codec, par) >= 0, "视频参数异常");
            s.codec
                .cast::<u8>()
                .add(92)
                .cast::<TimeBase>()
                .write_unaligned(s.time);
            if gpu {
                let c = s.codec.cast::<u8>();
                c.add(560).cast::<P>().write_unaligned(device(f)?);
                c.add(192)
                    .cast::<unsafe extern "C" fn(P, *const i32) -> i32>()
                    .write_unaligned(select_cuda);
                c.add(572).cast::<i32>().write_unaligned(8);
            }
            let threads = if gpu || audio {
                1
            } else if thumbnail {
                3
            } else if width.max(height) >= 2560 {
                10
            } else if width.max(height) >= 1280 {
                6
            } else if height >= 960 && width >= 480 {
                5
            } else {
                3
            };
            s.codec
                .cast::<u8>()
                .add(656)
                .cast::<i32>()
                .write_unaligned(threads);
            let rc = (f.start)(s.codec, codec, null_mut());
            ensure!(rc >= 0, "解码器初始化失败 {rc}");
        }
        Ok(s)
    }

    fn next(&mut self) -> Result<Option<Picture>> {
        self.decode(None)
    }
    fn decode(&mut self, preroll: Option<i64>) -> Result<Option<Picture>> {
        let mut packets = usize::MAX;
        self.pump(preroll, &mut packets)
    }
    // A cached display picture can cover the codec's initial frame delay.
    // Yield on a packet boundary while priming. Only a normal, unbounded
    // read treats a missing output as the end of the stream.
    fn pump(&mut self, preroll: Option<i64>, packets: &mut usize) -> Result<Option<Picture>> {
        let f = self.f;
        unsafe {
            let mut frame = Picture {
                api: f,
                raw: (f.frame)(),
                pts: 0,
                size: 0,
            };
            ensure!(!frame.raw.is_null(), "无法分配视频帧");
            loop {
                let r = (f.recv)(self.codec, frame.raw);
                if r == 0 {
                    let mut pts = field::<i64>(frame.raw, 304);
                    if pts == UNKNOWN {
                        pts = field(frame.raw, 136)
                    }
                    ensure!(pts != UNKNOWN, "源帧缺少时间戳");
                    frame.pts = pts;
                    if self.backend == "pcm" {
                        return Ok(Some(frame));
                    }
                    let w = field(frame.raw, 104);
                    let h = field(frame.raw, 108);
                    let fmt = field(frame.raw, 116);
                    ensure!(w > 0 && h > 0 && w <= 32768 && h <= 32768, "异常画面尺寸");
                    if self.backend == "nvdec" {
                        ensure!(fmt == CUDA, "无法启用硬件解码");
                    }
                    frame.size = if fmt == CUDA {
                        w as usize * h as usize * 3
                    } else {
                        (f.pix_size)(fmt, w, h, 64).max(1) as usize
                    };
                    self.steps += 1;
                    return Ok(Some(frame));
                }
                if r == EOF {
                    return Ok(None);
                }
                ensure!(r == AGAIN && !self.draining, "解码错误 {r}");
                if *packets == 0 {
                    return Ok(None);
                }
                *packets -= 1;
                loop {
                    let rc = (f.read)(self.fmt, self.pkt);
                    if rc == EOF {
                        self.draining = true;
                        let end = (f.send)(self.codec, null_mut());
                        ensure!(end == 0 || end == EOF, "无法完成解码");
                        break;
                    }
                    ensure!(rc >= 0, "读取视频包失败 {rc}");
                    if field::<i32>(self.pkt, 36) != self.index {
                        (f.unref)(self.pkt);
                        continue;
                    }
                    if self.ticket.watching() {
                        if self.packet_pts.len() == 96 {
                            self.packet_pts.pop_front();
                        }
                        self.packet_pts.push_back(field::<i64>(self.pkt, 8));
                    }
                    // Only during distant H.264 pre-roll. libavcodec snapshots
                    // skip_frame on packet submission; it alone decides which
                    // pictures are disposable. Never discard by decode order.
                    let skip = preroll.is_some_and(|cut| {
                        let pts = field::<i64>(self.pkt, 8);
                        pts != UNKNOWN && pts < cut
                    });
                    if skip {
                        (f.set_int)(self.codec, c"skip_frame".as_ptr(), 8, 0);
                    }
                    let rc = (f.send)(self.codec, self.pkt);
                    if skip {
                        (f.set_int)(self.codec, c"skip_frame".as_ptr(), 0, 0);
                    }
                    (f.unref)(self.pkt);
                    ensure!(rc >= 0, "发送视频包失败 {rc}");
                    break;
                }
            }
        }
    }
    fn seek(&mut self, pts: i64) -> Result<()> {
        unsafe {
            let r = (self.f.seek)(self.fmt, self.index, pts, 1);
            ensure!(r >= 0, "源帧定位失败 {r}");
            self.pictures.clear();
            self.bytes = 0;
            (self.f.flush)(self.codec);
        }
        self.draining = false;
        self.ended = false;
        self.packet_pts.clear();
        self.interrupted_preroll = None;
        self.seek_pts = pts;
        self.seeks += 1;
        Ok(())
    }
    pub fn budget(&mut self, bytes: usize) {
        if self.window.as_ref().is_some_and(window::Window::active) {
            self.limit = self.limit.min(48 << 20);
        }
        self.limit = self.limit.min(bytes);
        self.trim_marks();
        self.trim_neighbors();
        while self.pictures.len() > 2 && self.bytes + self.side_bytes > self.raw_limit() {
            self.bytes -= self.pictures.pop_front().unwrap().size;
        }
    }
    fn raw_limit(&self) -> usize {
        self.limit.saturating_sub(self.lent)
    }
    fn trim_neighbors(&mut self) {
        while self.side_bytes > self.raw_limit() / 2 || self.neighbors.len() > 40 {
            self.side_bytes -= self.neighbors.pop_back().unwrap().1.size;
        }
    }
    // Pin the last few real panning/stepping neighbours of an expensive stop.
    // Take them from the old decode window, never add another decoder budget.
    fn shelter(&mut self, until: i64, count: usize) {
        let Some(last) = self.pictures.back() else {
            return;
        };
        let mut right = last.pts.saturating_add(1);
        // A previous asynchronous pack may now cover an entire VFR hold.
        // Reclaim its redundant raw reference before reserving more.
        if self.history.uses {
            self.neighbors.retain(|(end, p)| {
                let used = self.history.covers(p.pts, *end);
                if used {
                    self.side_bytes -= p.size
                }
                !used
            })
        }
        let mut remaining = count;
        for p in self.pictures.iter().rev() {
            let end = std::mem::replace(&mut right, p.pts);
            if p.pts >= until {
                continue;
            }
            if end <= p.pts || remaining == 0 {
                break;
            }
            remaining -= 1;
            if self.history.lead(p.pts, end) {
                continue;
            }
            if let Some((bound, _)) = self.neighbors.iter_mut().find(|(_, q)| q.pts == p.pts) {
                *bound = (*bound).max(end);
            } else {
                self.neighbors.push_front((end, p.clone()));
                self.side_bytes += p.size;
            }
        }
        self.trim_neighbors();
    }
    fn trim_marks(&mut self) {
        // The rewind shelf and isolated stops share the old bookmark budget.
        // Prefer releases and remove their redundant raw copies first.
        let cap = self.limit * 2 / 3;
        while self.mark_bytes > cap || self.bookmarks.len() > 16 {
            self.mark_bytes -= self.bookmarks.pop_back().unwrap().1.size;
        }
        if self.history.uses || self.ticket.1 != Cursor::Auxiliary {
            let frame = self.pictures.back().map_or(0, |p| p.size);
            self.lent = self
                .history
                .budget(cap - self.mark_bytes, self.limit, frame);
        }
    }
    // A sparse H.264 decode may have discarded a B picture in a VFR gap.
    // Only trust its own signalled duration, bounded by all intervening
    // packet timestamps. An unknown duration covers the exact PTS only.
    fn sparse_end(&self, p: &Picture) -> i64 {
        let stamp = unsafe { field::<i64>(p.raw, 136) };
        let duration = unsafe { field::<i64>(p.raw, 408) };
        if stamp != p.pts
            || duration <= 1
            || self.packet_pts.contains(&UNKNOWN)
            || !self.packet_pts.contains(&stamp)
        {
            return p.pts.saturating_add(1);
        }
        let next = self
            .packet_pts
            .iter()
            .filter(|&&t| t > stamp)
            .min()
            .copied();
        next.map_or(stamp.saturating_add(1), |n| {
            n.min(stamp.saturating_add(duration))
        })
    }
    pub fn linear(&mut self) {
        self.limit = 0;
    }
    pub fn gpu(&self) -> bool {
        self.backend == "nvdec"
    }
    // Matroska commonly timestamps 24p pictures at 0, 42, 83, 125,
    // 167 ... ms. Flooring the presentation clock at those nominal frame
    // boundaries repeats every third picture. Snap to the container tick
    // only at an exact nominal frame. Between frames, including VFR gaps,
    // selection still holds the last picture and uses its actual PTS.
    fn position(&self, seconds: f64) -> f64 {
        let hz = self.time.d as f64 / self.time.n as f64;
        let ticks = seconds * hz;
        let index = seconds * self.nominal;
        let snap = self.nominal > 0.
            && hz >= 500.
            && hz >= 8. * self.nominal
            && (index - index.round()).abs() < 1e-6;
        if snap {
            // Round the absolute presentation point once. Rounding the
            // start and the elapsed interval separately can lose a picture.
            let origin = self.start as f64 + origin_phase(self.start, hz, self.nominal);
            let target = origin + ticks;
            (target + target.signum() * 1e-8).round()
        } else {
            self.start as f64 + ticks
        }
    }
    fn presentation(&self, t: i64, rate: Rate) -> i64 {
        (self.position(rate.sec(t)) + 1e-6).floor() as i64
    }
    pub(crate) fn warm(&self, t: i64, rate: Rate) -> bool {
        self.cached_pts(self.presentation(t, rate)).is_some()
    }
    pub(crate) fn scrub_ready(&self, t: i64, rate: Rate) -> bool {
        let wanted = self.presentation(t, rate);
        self.cached_pts(wanted).is_some() || self.window.as_ref().is_some_and(|s| s.has(wanted))
    }
    pub fn read(&mut self, t: i64, rate: Rate, w: u32, h: u32) -> Result<RgbaImage> {
        // Hold the last presented picture, including inside variable-rate gaps.
        let wanted = self.presentation(t, rate);
        let pic = self.select(wanted, false)?;
        self.convert(&pic, w, h)
    }
    pub(crate) fn sample(
        &mut self,
        pos: crate::retime::ReadAt,
        rate: Rate,
        w: u32,
        h: u32,
        deck: &mut crate::inbetween::Deck,
    ) -> Result<std::sync::Arc<RgbaImage>> {
        // Fractional requests are bracketed by the true presentation timestamps,
        // not adjacent project frame numbers (important for 60p in 24p projects).
        let hz = self.time.d as f64 / self.time.n as f64;
        let quality = pos.sampling;
        let pts = self.position(pos.time / rate.hz());
        let end = self.position(pos.end / rate.hz());
        let a = self.select((pts + 1e-6).floor() as i64, true)?;
        let next = self.pictures.iter().find(|p| p.pts > a.pts).cloned();
        if let Some(b) = next.filter(|b| {
            (b.pts as f64) < end - 1e-6
                && pts - a.pts as f64 > 1e-5
                && (b.pts - a.pts) as f64 <= hz * 0.22
        }) {
            let phase = ((pts - a.pts as f64) / (b.pts - a.pts) as f64).clamp(0., 1.) as f32;
            if phase > 0.998 || quality == crate::retime::Sampling::Nearest && phase >= 0.5 {
                return deck.fetch(b.pts, || self.convert(&b, w, h));
            }
            if phase >= 0.002 && quality == crate::retime::Sampling::Flow {
                // Moving back from B-C to A-B must not evict B before we read it.
                let cached = deck.recall(b.pts);
                let first = deck.fetch(a.pts, || self.convert(&a, w, h))?;
                let second = if let Some(im) = cached {
                    im
                } else {
                    deck.fetch(b.pts, || self.convert(&b, w, h))?
                };
                return Ok(deck.between(a.pts, b.pts, first, second, phase, pos.hold));
            }
        }
        deck.fetch(a.pts, || self.convert(&a, w, h))
    }
    pub fn rewind_buffer(&mut self, bytes: usize) {
        self.limit = bytes;
    }
    fn select(&mut self, wanted: i64, retimed: bool) -> Result<std::rc::Rc<Picture>> {
        ensure!(!self.ticket.expired(), "画布已跳到新位置");
        let near = (self.time.d as i64) / (self.time.n as i64 * 2);
        let playing = self.ticket.1 == Cursor::Playing;
        if !retimed
            && let Some(window) = &self.window
            && (self.ticket.timeline() || playing && !self.resident(wanted))
            && let Some(pic) = window.get(wanted, self.f)
        {
            // A scrub may have landed entirely in the background run.
            // Bridge playback back to the live cursor a few packets at a time.
            if playing && !window.whole {
                self.follow_playback(wanted, near)?;
            }
            self.cache_hits += 1;
            return Ok(std::rc::Rc::new(pic));
        }
        let previous = self.last_request.replace(wanted);
        self.reverse_step =
            !retimed && previous.is_some_and(|u| u > wanted && u - wanted <= near / 4);
        let recalled = self.history.hits;
        let picture = self.locate(wanted, retimed, previous, None)?;
        if self.history.hits > recalled {
            self.extend_run(wanted, near);
        }
        Ok(picture)
    }
    fn append(&mut self, p: Picture, collect: bool, lead: Option<i64>) {
        let interactive = self.ticket.canvas() && self.limit > 0;
        // Small software-decoded frames can span several seconds in the
        // existing canvas budget. Keeping the dense run avoids re-decoding
        // its GOP on each turn of the playhead.
        let window = if self.gpu() {
            8
        } else if interactive {
            160
        } else {
            40
        };
        if collect && let Some(q) = self.pictures.back() {
            self.history.offer(q, p.pts);
        }
        self.bytes += p.size;
        self.pictures.push_back(std::rc::Rc::new(p));
        while self.pictures.len() > 2
            && (self.bytes + self.side_bytes > self.raw_limit()
                || self.pictures.len() > window
                // Keep the near decoder run, but don't pin a second raw
                // copy of an older picture already stored losslessly.
                || collect && self.pictures.len() > 24
                    && self.history.covers(self.pictures[0].pts, self.pictures[1].pts))
        {
            let old = self.pictures.pop_front().unwrap();
            self.bytes -= old.size;
            if lead.is_some_and(|floor| old.pts >= floor) {
                self.history.complete(&old, self.pictures[0].pts);
            } else if collect && self.lent > 0 && self.history.headroom() {
                // A cancelled drag can deliver a burst faster than the
                // packing workers. Retry any missed interval just before
                // dropping its last raw picture, without waiting on a job.
                self.history.offer(&old, self.pictures[0].pts);
            }
        }
    }
    // Revisiting cached frames leaves the forward decoder idle. Finish a
    // nearby indexed H.264 run in small steps, reusing the current codec.
    // Stop at the next keyframe or when the rewind shelf is nearly full.
    fn extend_run(&mut self, wanted: i64, near: i64) {
        if !self.h264
            || self.lent == 0
            || !self.ticket.watching()
            || self.ended
            || self.interrupted_preroll.is_some()
            || !self.history.headroom()
        {
            return;
        }
        let start = std::time::Instant::now();
        for _ in 0..2 {
            let Some(last) = self.pictures.back() else {
                return;
            };
            let tail = last.pts;
            if tail <= wanted
                || tail - wanted > near * 10
                || !self.same_key(tail, wanted)
                || self.ticket.expired()
                || start.elapsed().as_millis() >= 2
            {
                return;
            }
            match self.next() {
                Ok(Some(p)) => self.append(p, true, None),
                Ok(None) => {
                    self.ended = true;
                    return;
                }
                Err(_) => {
                    // The requested picture was already decoded. Reset at
                    // the last good point before another foreground read.
                    let _ = self.seek(tail);
                    return;
                }
            }
        }
    }
    fn recall(
        &mut self,
        wanted: i64,
        resident: bool,
        stopped: bool,
    ) -> Option<std::rc::Rc<Picture>> {
        if !resident {
            if let Some((_, pic)) = self
                .neighbors
                .iter()
                .find(|(end, p)| p.pts <= wanted && wanted < *end)
            {
                return Some(pic.clone());
            }
            if self.history.uses
                && let Some(pic) = self.history.get(wanted, self.f)
            {
                if stopped {
                    self.history.protect(&pic, wanted);
                }
                return Some(std::rc::Rc::new(pic));
            }
        }
        let pos = self
            .bookmarks
            .iter()
            .position(|(end, p)| p.pts <= wanted && wanted < *end)?;
        let hit = self.bookmarks.remove(pos)?;
        let pic = hit.1.clone();
        self.bookmarks.push_front(hit);
        Some(pic)
    }
    // Restarting play after scrubbing can leave the decoder far behind
    // the packed run. Catch up a few packets at a time, instead of decoding
    // an entire GOP on the first hole. Never extend past the requested PTS.
    fn follow_playback(&mut self, wanted: i64, near: i64) -> Result<()> {
        let tail = self.pictures.back().map_or(self.seek_pts, |q| q.pts);
        if self.ended
            || self.interrupted_preroll.is_some()
            || tail > wanted
            || wanted - tail > near && !self.same_key(tail, wanted)
        {
            self.seek(wanted)?;
        }
        // If playback begins at the very end of the run there may be only
        // one frame to hide decoder startup. Spend up to half a frame on it.
        let hurry = self
            .window
            .as_ref()
            .is_some_and(|s| s.near_end(wanted, near / 2));
        let until = hurry.then(|| {
            std::time::Instant::now()
                + std::time::Duration::from_secs_f64((0.5 / self.nominal).min(0.016))
        });
        let mut packets = if hurry { 24 } else { 4 };
        for _ in 0..packets {
            if self.ticket.expired()
                || self.pictures.back().is_some_and(|p| p.pts >= wanted)
                || until.is_some_and(|t| std::time::Instant::now() >= t)
            {
                break;
            }
            let Some(p) = self.pump(None, &mut packets)? else {
                break;
            };
            self.append(p, false, None);
        }
        Ok(())
    }
    fn resident(&self, wanted: i64) -> bool {
        self.pictures.front().is_some_and(|p| p.pts <= wanted)
            && self.pictures.back().is_some_and(|p| p.pts >= wanted)
    }
    fn locate(
        &mut self,
        wanted: i64,
        retimed: bool,
        previous: Option<i64>,
        idle: Option<(&std::sync::atomic::AtomicU64, u64)>,
    ) -> Result<std::rc::Rc<Picture>> {
        let near = (self.time.d as i64) / (self.time.n as i64 * 2);
        let since = idle.map(|_| std::time::Instant::now());
        let interactive = self.ticket.canvas() && !self.gpu() && self.limit > 0;
        let watching = interactive && self.ticket.watching();
        // A drag often reaches the desired PTS just before mouse-up. Compare
        // settled positions, not the last lower-resolution request.
        let stopped = watching
            && idle.is_none()
            && !retimed
            && self
                .last_stop
                .replace(wanted)
                .is_none_or(|n| (n - wanted).abs() > near / 8);
        // Recalled samples must not move or perforate the live decode run.
        let resident = self.resident(wanted);
        // A short advance from an already-running decoder can bridge
        // holes in a sparse run. Jumping straight to an isolated stop here
        // leaves a B-frame hole that costs a whole GOP on the way back.
        let rolling = interactive
            && !watching
            && !retimed
            && self.h264
            && self.history.uses
            && previous.is_some_and(|v| v < wanted && wanted - v <= near / 4);
        let bridge = (rolling
            || stopped && previous.is_some_and(|v| v < wanted && wanted - v <= near / 3))
            && !retimed
            && !self.ended
            && self.interrupted_preroll.is_none()
            && self
                .pictures
                .back()
                .is_some_and(|q| q.pts < wanted && wanted - q.pts <= near / 3);
        if !retimed
            && !bridge
            && let Some(hit) = self.recall(wanted, resident, stopped)
        {
            self.cache_hits += 1;
            if rolling && !resident {
                self.follow_playback(wanted, near)?;
            }
            return Ok(hit);
        }
        // Resume a cancelled seek only when the new position can still be
        // decoded densely. Discarded B frames forbid resume before the cut.
        let mut resume = None;
        let mut restarted = false;
        if let Some((floor, target)) = self.interrupted_preroll.take() {
            if !retimed
                && wanted >= floor
                && (wanted == target
                    || (wanted - target).abs() <= near * 3 && self.same_key(target, wanted))
            {
                resume = Some(floor)
            } else {
                self.seek(wanted)?;
                restarted = true;
            }
        }
        let mark = self
            .pictures
            .back()
            .is_none_or(|p| (p.pts - wanted).abs() > near / 3);
        let left = self.pictures.front().map_or(self.seek_pts, |p| p.pts) > wanted;
        // Sparse chronological analysis samples often fall just over half
        // a second apart. A seek would decode the same long GOP again.
        let horizon = if self.limit == 0 && !self.pictures.is_empty() {
            near * 4
        } else {
            near
        };
        let right = wanted - self.pictures.back().map_or(self.seek_pts, |p| p.pts) > horizon;
        // The forward decoder may already have crossed the last available
        // random access point. Seeking then repeats the entire GOP. Consult
        // the demuxer's existing index, never build a second full-file index.
        let tail = self.pictures.back().map_or(self.seek_pts, |p| p.pts);
        let within = right
            && !self.ended
            && !self.pictures.is_empty()
            && wanted - tail <= near * 24
            && self.same_key(tail, wanted);
        if !restarted && resume.is_none() && (left || right && !within && !self.ended) {
            let prior = if left && retimed {
                let slots = self.pictures.len().saturating_sub(2) as i64;
                let step = self
                    .pictures
                    .get(1)
                    .zip(self.pictures.front())
                    .map_or(0, |(b, a)| b.pts - a.pts);
                (slots * step).clamp(0, near * 2)
            } else {
                0
            };
            self.seek((wanted - prior).max(self.start))?
        }
        let rewind = watching && previous.is_some_and(|last| wanted < last && last - wanted < near);
        // A playback reversal should see the preceding pictures before the
        // first seek. Offer only dense, adjacent advances to the same bounded
        // lossless cache. Never warm a speculative seek or a delivery render.
        let advance = interactive
            && !watching
            && !left
            && !right
            && (wanted > tail
                || previous.is_some_and(|last| last < wanted && wanted - last <= near / 4));
        // An intermediate drag can run ahead, get cancelled and settle
        // a few ticks earlier. Preserve the intervening B pictures in a
        // short, compressible same-GOP run to avoid a seek to its keyframe.
        let dense = interactive
            && !retimed
            && within
            && self.lent > 0
            && wanted - tail <= near * 6
            && self.history.headroom();
        let collect =
            dense || !retimed && (advance || watching && (left || right || mark || stopped));
        if collect && !self.history.uses {
            self.trim_marks();
        }
        // On a real stop, keep a third of a second of adjacent PTS when
        // recent pictures proved compact. A single skipped B frame here can
        // make a short backwards drag decode an entire GOP again.
        let lead = (stopped && collect && self.lent > 0).then_some(wanted - near * 2 / 3);
        // No cached intervals may span holes in discarded pre-roll.
        let mut preroll = (self.h264
            && (!self.gpu() || self.ticket.canvas())
            && !dense
            && !retimed
            && (left || right)
            && self.pictures.back().is_none_or(|q| q.pts < wanted - near))
        .then_some(if self.gpu() {
            // Device frames do not populate the packed seek history.
            // Keep a short lead for fine steps when the pointer stops.
            wanted - near / 6
        } else if rewind {
            wanted - near * 2
        } else {
            lead.unwrap_or(wanted - near / 2)
        });
        if let Some(floor) = resume {
            preroll = Some(floor);
        }
        let mut retried = false;
        if self.pictures.back().is_some_and(|p| p.pts >= wanted) {
            self.cache_hits += 1
        }
        while !self.ended
            && self
                .pictures
                .back()
                .is_none_or(|p| p.pts < wanted || retimed && p.pts == wanted)
        {
            if self.ticket.expired()
                || since.is_some_and(|start| start.elapsed().as_millis() >= 260)
                || idle.is_some_and(|(epoch, id)| {
                    epoch.load(std::sync::atomic::Ordering::Relaxed) != id
                })
            {
                self.interrupted_preroll = preroll.map(|floor| (floor, wanted));
                anyhow::bail!("画布已跳到新位置")
            }
            // The independent reader can reach the target sooner than
            // a long GOP seek. Resume any sparse lead as on cancellation.
            if !retimed
                && idle.is_none()
                && self.ticket.timeline()
                && let Some(pic) = self.window.as_ref().and_then(|s| s.get(wanted, self.f))
            {
                self.interrupted_preroll = preroll.map(|floor| (floor, wanted));
                self.cache_hits += 1;
                return Ok(std::rc::Rc::new(pic));
            }
            let Some(p) = self.decode(preroll)? else {
                if preroll.take().is_some() {
                    self.seek(wanted)?;
                    continue;
                }
                self.ended = true;
                break;
            };
            if let Some(cut) = preroll {
                self.pictures.clear();
                self.bytes = 0;
                if p.pts < cut {
                    if collect {
                        self.history.offer(&p, self.sparse_end(&p))
                    }
                    continue;
                }
                preroll = None;
                if p.pts > wanted {
                    // Long presentation gap: recover the real preceding picture.
                    self.seek(wanted)?;
                    continue;
                }
            }
            if p.pts > wanted && self.pictures.is_empty() && wanted > self.start && !retried {
                retried = true;
                self.seek(self.start.max(wanted - near.max(1)))?;
                continue;
            }
            self.append(p, collect, lead);
        }
        let picture = self
            .pictures
            .iter()
            .rev()
            .find(|p| p.pts <= wanted)
            .or_else(|| self.pictures.front())
            .context("没有可显示的视频帧")?
            .clone();
        if !retimed
            && idle.is_none()
            && (stopped || mark && self.ticket.0.is_none())
            && !self.gpu()
            && picture.size <= self.limit
        {
            let packed = watching && self.history.protect(&picture, wanted);
            if stopped {
                // Keep a short dense lead-in to amortise the first backwards
                // GOP miss. On smaller noisy clips keep the two preceding
                // pictures for a fine adjustment after a distant seek.
                let keep = if packed {
                    5
                } else if self.seek_weight < 2560 {
                    2
                } else {
                    1
                };
                self.shelter(picture.pts, keep);
                // At fractional frame rates the look-ahead picture is often
                // the next requested tick. Save it before the next seek can
                // flush it, using only the real packet's known duration.
                if packed && let Some(right) = self.pictures.iter().find(|p| p.pts > picture.pts) {
                    let end = self.sparse_end(right);
                    if !self.history.lead(right.pts, end) {
                        self.history.offer(right, end);
                    }
                }
            }
            if !packed {
                let until = self
                    .pictures
                    .iter()
                    .find(|p| p.pts > picture.pts)
                    .map_or(wanted.saturating_add(1), |p| p.pts);
                self.mark_bytes += picture.size;
                self.bookmarks.push_front((until, picture.clone()));
                self.trim_marks();
            }
        }
        Ok(picture)
    }
    fn same_key(&self, a: i64, b: i64) -> bool {
        unsafe {
            let key = (self.f.index_of)(self.track, b, 1);
            key >= 0 && (self.f.count)(self.track) > 1 && key == (self.f.index_of)(self.track, a, 1)
        }
    }
    /// The requested frame is already on screen. Reuse the same decoder
    /// for adjacent steps and yield as soon as another operation arrives.
    pub(crate) fn backfill(&mut self, epoch: &std::sync::atomic::AtomicU64, id: u64) {
        use std::sync::atomic::Ordering::Relaxed;
        if self.gpu()
            || self.ticket.expired()
            || self.ticket.timeline() && self.window.as_ref().is_some_and(window::Window::active)
            || !self.ticket.0.as_ref().is_some_and(|v| v.1 == id)
            || epoch.load(Relaxed) != id
        {
            return;
        }
        let Some(t) = self.last_request else { return };
        if !self.reverse_step {
            // Film grain can defeat lossless history compression. Preserve
            // two actual successor PTS in the existing neighbour budget. No
            // speculative seek and no change to a retimed or UHD cursor.
            if self.h264
                && self.seek_weight < 2560
                && self.lent == 0
                && !self.ended
                && self.last_stop == Some(t)
                && self.interrupted_preroll.is_none()
                && self.pictures.back().is_some_and(|p| p.pts == t)
            {
                let mut packets = 4;
                let mut count = 0;
                for _ in 0..2 {
                    if epoch.load(Relaxed) != id || self.ticket.expired() {
                        break;
                    }
                    match self.pump(None, &mut packets) {
                        Ok(Some(pic)) => {
                            self.append(pic, false, None);
                            count += 1;
                        }
                        Ok(None) => break,
                        Err(_) => {
                            let _ = self.seek(t);
                            return;
                        }
                    }
                }
                if count > 0 {
                    self.shelter(i64::MAX, count);
                }
            }
            return;
        }
        self.reverse_step = false;
        let Some(current) = self.cached_pts(t) else {
            return;
        };
        let mut oldest = current;
        // If already covered, do not prefetch a new section. Count presentation
        // intervals rather than nominal frames, including variable-rate holds.
        for _ in 0..7 {
            if oldest <= self.start {
                return;
            }
            let Some(before) = self.cached_pts(oldest - 1) else {
                break;
            };
            oldest = before;
        }
        if oldest <= self.start || current - oldest >= self.time.d as i64 / (self.time.n as i64 * 5)
        {
            return;
        }
        // Preserve the visible and remaining part of this run when the codec
        // must seek back. The old ring can still answer during a partial fill.
        if self.pictures.front().is_some_and(|p| p.pts > oldest - 1)
            && self.pictures.front().is_some_and(|p| p.pts <= current)
        {
            self.shelter(current + 1, 7);
        }
        let _ = self.locate(oldest - 1, false, Some(current), Some((epoch, id)));
    }
    fn cached_pts(&self, t: i64) -> Option<i64> {
        if self.pictures.back().is_some_and(|q| q.pts >= t)
            && let Some(q) = self.pictures.iter().rev().find(|q| q.pts <= t)
        {
            return Some(q.pts);
        }
        if let Some((_, q)) = self
            .neighbors
            .iter()
            .chain(&self.bookmarks)
            .find(|(end, q)| q.pts <= t && t < *end)
        {
            return Some(q.pts);
        }
        self.history.uses.then(|| self.history.start(t)).flatten()
    }
    // Copy only the native code planes. Unsupported layouts, negative pitch,
    // rotated or rescaled sources continue through the scalar conversion path.
    fn native(
        &self,
        pic: &Picture,
        size: (u32, u32),
        setup: crate::grade::Interpret,
        siting: &str,
    ) -> Option<crate::linear::Native> {
        let (w, h) = size;
        unsafe {
            let frame = pic.raw;
            if w == 0
                || h == 0
                || field::<i32>(frame, 104) != w as i32
                || field::<i32>(frame, 108) != h as i32
            {
                return None;
            }
            let name = (self.f.name)(field::<i32>(frame, 116));
            if name.is_null() {
                return None;
            }
            let fmt = std::ffi::CStr::from_ptr(name).to_str().ok()?;
            let tail = fmt
                .strip_prefix("yuvj")
                .or_else(|| fmt.strip_prefix("yuv"))?;
            let (base, depth) = tail.split_once('p')?;
            let sub = match base {
                "420" => (2, 2),
                "422" => (2, 1),
                "444" => (1, 1),
                _ => return None,
            };
            let bits = match depth {
                "" => 8,
                "9le" => 9,
                "10le" => 10,
                "12le" => 12,
                "14le" => 14,
                "16le" => 16,
                _ => return None,
            };
            if w % sub.0 != 0 || h % sub.1 != 0 {
                return None;
            }
            let steps = field::<[i32; 8]>(frame, 64);
            let data = field::<[P; 8]>(frame, 0);
            for k in 0..3 {
                let cw = if k == 0 { w } else { w / sub.0 };
                let n = cw as usize * if bits == 8 { 1 } else { 2 };
                if steps[k] < (n as i32) || data[k].is_null() {
                    return None;
                }
            }
            let matrix = setup.coefficients(field::<i32>(frame, 292), w >= 1280 || h > 576);
            let full = match setup.range {
                crate::grade::Range::Full => true,
                crate::grade::Range::Limited => false,
                _ => field::<i32>(frame, 280) == 2 || fmt.starts_with("yuvj"),
            };
            Some(crate::linear::Planar::pack(
                w,
                h,
                bits,
                sub,
                siting,
                matrix,
                full,
                [0, 1, 2].map(|k| steps[k] as usize),
                |k, offset, dst| {
                    let bytes = data[k].cast::<u8>().add(offset);
                    dst.copy_from_slice(std::slice::from_raw_parts(bytes, dst.len()));
                },
            ))
        }
    }
    pub(crate) fn wide(
        &mut self,
        clock: (f64, f64, bool, bool),
        size: (u32, u32),
        orientation: i64,
        setup: crate::grade::Interpret,
        siting: &str,
        cache: &mut crate::linear::Deck,
    ) -> Result<std::sync::Arc<crate::linear::Native>> {
        let (time, end, retimed, flow) = clock;
        let hz = self.time.d as f64 / self.time.n as f64;
        let pts = self.position(time);
        let a = self.select((pts + 1e-6).floor() as i64, retimed)?;
        let next = self.pictures.iter().find(|p| p.pts > a.pts).cloned();
        let last = self.position(end);
        let mut fetch = |deck: &mut crate::linear::Deck, pic: &Picture| {
            deck.fetch(pic.pts, || {
                if orientation == 0
                    && let Some(im) = self.native(pic, size, setup, siting)
                {
                    return Ok(im);
                }
                let (w, h) = if orientation.abs() % 180 == 90 {
                    (size.1, size.0)
                } else {
                    size
                };
                let raw = self.pixels::<u16>(pic, w, h, Some(setup))?;
                let data =
                    crate::linear::Wide::from_raw(w, h, raw).context("高位画面解码长度错误")?;
                use image::imageops::*;
                Ok(crate::linear::Native::Rgb(
                    match orientation.rem_euclid(360) {
                        90 => rotate270(&data),
                        180 => rotate180(&data),
                        270 => rotate90(&data),
                        _ => data,
                    },
                ))
            })
        };
        if retimed
            && let Some(b) = next.filter(|b| {
                (b.pts as f64) < last - 1e-6
                    && pts - a.pts as f64 > 1e-5
                    && (b.pts - a.pts) as f64 <= hz * 0.22
            })
        {
            let phase = ((pts - a.pts as f64) / (b.pts - a.pts) as f64) as f32;
            if phase > 0.998 || !flow && phase >= 0.5 {
                return fetch(cache, &b);
            }
            if phase >= 0.002 && flow {
                cache.prefer(b.pts);
                let x = fetch(cache, &a)?;
                let y = fetch(cache, &b)?;
                return Ok(cache.draw(a.pts, b.pts, x, y, phase));
            }
        }
        fetch(cache, &a)
    }
    fn convert(&mut self, picture: &Picture, w: u32, h: u32) -> Result<RgbaImage> {
        RgbaImage::from_raw(w, h, self.packed_rgba(picture, w, h)?).context("画面缓冲区大小不符")
    }
    fn pixels<T: Default + Copy + Send + FromCode>(
        &mut self,
        picture: &Picture,
        w: u32,
        h: u32,
        setup: Option<crate::grade::Interpret>,
    ) -> Result<Vec<T>> {
        ensure!(
            std::mem::size_of::<T>() == if setup.is_some() { 2 } else { 1 },
            "像素格式无效"
        );
        let f = self.f;
        unsafe {
            let transfer;
            let pic = if field::<i32>(picture.raw, 116) == CUDA {
                transfer = Picture {
                    api: f,
                    raw: (f.frame)(),
                    pts: 0,
                    size: 0,
                };
                ensure!(
                    !transfer.raw.is_null() && (f.download)(transfer.raw, picture.raw, 0) >= 0,
                    "读取 GPU 画面失败"
                );
                transfer.raw
            } else {
                picture.raw
            };
            let iw = field::<i32>(pic, 104);
            let ih = field::<i32>(pic, 108);
            let mut format = field::<i32>(pic, 116);
            let mut data_planes = field::<[P; 8]>(pic, 0);
            let mut steps = field::<[i32; 8]>(pic, 64);
            // NVDEC delivers NV12. swscale uses a different chroma kernel
            // on packed UV input. Deinterleave without a lossy resample so
            // CPU and GPU feed the identical planar 4:2:0 converter.
            if format == 23 {
                let cols = (iw as usize).div_ceil(2);
                let rows = (ih as usize).div_ceil(2);
                let pitch = cols.next_multiple_of(64);
                ensure!(
                    !data_planes[1].is_null() && steps[1] as isize >= (cols * 2) as isize,
                    "NV12 色度平面无效"
                );
                self.chroma.resize(2 * pitch * rows + 128, 0);
                let (u, v) = self.chroma.split_at_mut(pitch * rows + 64);
                for row in 0..rows {
                    let src = std::slice::from_raw_parts(
                        data_planes[1].cast::<u8>().add(row * steps[1] as usize),
                        cols * 2,
                    );
                    unpack_uv(
                        src,
                        &mut u[row * pitch..row * pitch + cols],
                        &mut v[row * pitch..row * pitch + cols],
                    );
                }
                data_planes[1] = u.as_mut_ptr().cast();
                data_planes[2] = v.as_mut_ptr().cast();
                steps[1] = pitch as i32;
                steps[2] = pitch as i32;
                format = 0;
            }
            let name = (f.name)(format);
            let fmt = if name.is_null() {
                b"".as_slice()
            } else {
                std::ffi::CStr::from_ptr(name).to_bytes()
            };
            // The packed swscale YUV->RGB64 path maps legal white to ~0.996
            // and collapses some adjacent source codes. Preserve planar codes
            // for scaling and apply the signal range/matrix exactly once.
            let planar = setup.is_some() && (fmt.starts_with(b"yuv4") || fmt.starts_with(b"yuvj"));
            self.scaler = (f.scaler)(
                self.scaler,
                iw,
                ih,
                format,
                w as i32,
                h as i32,
                if planar {
                    (f.pixel)(c"yuv444p16le".as_ptr())
                } else if setup.is_some() {
                    (f.pixel)(c"rgba64le".as_ptr())
                } else {
                    26
                },
                if setup.is_some() {
                    4 | 0x2000 | 0x40000
                } else {
                    4
                },
                null_mut(),
                null_mut(),
                null_mut(),
            );
            ensure!(!self.scaler.is_null(), "色彩转换初始化失败");
            // Read metadata from the original picture. Device transfer copies
            // pixel planes only. Reset explicitly on a tagged matrix change.
            let matrix = matrix(picture.raw);
            let matrix = setup.map_or(matrix, |i| {
                i.coefficients(field::<i32>(picture.raw, 292), iw >= 1280 || ih > 576)
            });
            let full = match setup.unwrap_or_default().range {
                crate::grade::Range::Full => true,
                crate::grade::Range::Limited => false,
                _ => field::<i32>(picture.raw, 280) == 2 || fmt.starts_with(b"yuvj"),
            };
            let table = (f.matrix)(matrix);
            ensure!(
                (f.colors)(
                    self.scaler,
                    table,
                    full as i32,
                    table,
                    (full || !planar) as i32,
                    0,
                    65536,
                    65536
                ) >= 0,
                "色彩标记不支持"
            );
            let size = w as usize * h as usize * 4;
            if planar {
                let width = (w as usize).next_multiple_of(32);
                let area = width * h as usize + 64;
                let mut planar = vec![0u16; area * 3];
                let ptr = planar.as_mut_ptr();
                let planes = [
                    ptr.cast(),
                    ptr.add(area).cast(),
                    ptr.add(area * 2).cast(),
                    null_mut(),
                ];
                let stride = [width as i32 * 2; 4];
                ensure!(
                    (f.blit)(
                        self.scaler,
                        data_planes.as_ptr(),
                        steps.as_ptr(),
                        0,
                        ih,
                        planes.as_ptr(),
                        stride.as_ptr()
                    ) == h as i32,
                    "高位色度上采样失败"
                );
                return Ok(yuv(
                    &planar, width, w as usize, h as usize, area, matrix, full,
                ));
            }
            // SIMD converters can overstore a few pixels on odd widths.
            let mut data = vec![T::default(); size + 64];
            let planes = [data.as_mut_ptr().cast(), null_mut(), null_mut(), null_mut()];
            let stride = [w as i32 * 4 * std::mem::size_of::<T>() as i32, 0, 0, 0];
            let n = (f.blit)(
                self.scaler,
                data_planes.as_ptr(),
                steps.as_ptr(),
                0,
                ih,
                planes.as_ptr(),
                stride.as_ptr(),
            );
            ensure!(n == h as i32, "颜色转换失败 {n}");
            data.truncate(size);
            Ok(data)
        }
    }
}

trait FromCode {
    fn word(v: f32) -> Self;
}
impl FromCode for u8 {
    fn word(v: f32) -> Self {
        (v * (1. / 257.) + 0.5) as u8
    }
}
impl FromCode for u16 {
    fn word(v: f32) -> Self {
        (v + 0.5) as u16
    }
}
fn yuv<T: FromCode + Default + Copy + Send>(
    planes: &[u16],
    pitch: usize,
    w: usize,
    h: usize,
    n: usize,
    matrix: i32,
    full: bool,
) -> Vec<T> {
    use rayon::prelude::*;
    let (kr, kb) = match matrix {
        1 => (0.2126, 0.0722),
        9 => (0.2627, 0.0593),
        7 => (0.212, 0.087),
        _ => (0.299, 0.114),
    };
    let kg = 1. - kr - kb;
    let (scale, offset, chroma) = if full {
        (1., 0., 1.)
    } else {
        (65535. / 56064., 4096., 65535. / 57344.)
    };
    let rv = 2. * (1. - kr) * chroma;
    let bu = 2. * (1. - kb) * chroma;
    let (gu, gv) = (-bu * kb / kg, -rv * kr / kg);
    let mut dst = vec![T::default(); w * h * 4];
    dst.par_chunks_exact_mut(w * 4)
        .with_min_len(8)
        .enumerate()
        .for_each(|(j, row)| {
            let start = j * pitch;
            let y = &planes[start..start + w];
            let u = &planes[n + start..n + start + w];
            let v = &planes[n * 2 + start..n * 2 + start + w];
            for (i, pix) in row.chunks_exact_mut(4).enumerate() {
                let l = (y[i] as f32 - offset) * scale;
                let cb = u[i] as f32 - 32768.;
                let cr = v[i] as f32 - 32768.;
                pix[0] = T::word(l + rv * cr);
                pix[1] = T::word(l + gu * cb + gv * cr);
                pix[2] = T::word(l + bu * cb);
                pix[3] = T::word(65535.);
            }
        });
    dst
}
