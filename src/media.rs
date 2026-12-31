//! External FFmpeg is always invoked with argv, never through a shell.
use crate::{av::Stream, clock::Rate, model::*};
pub fn signature(a: &Asset) -> Option<(u64, std::time::SystemTime)> {
    let m = a.path.metadata().ok()?;
    Some((m.len(), m.modified().ok()?))
}
use anyhow::{Context, Result, bail, ensure};
use image::{RgbaImage, imageops};
use serde_json::Value;
use std::{
    collections::HashMap,
    io::Read,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Arc,
};

pub fn root() -> PathBuf {
    let base = std::env::current_exe()
        .unwrap_or_default()
        .parent()
        .unwrap_or(Path::new("."))
        .to_owned();
    base
}
pub fn tool(name: &str) -> Command {
    let file = format!("{name}.exe");
    let path = std::iter::once(root().join("bin"))
        .chain(std::env::var_os("FRAMEWEFT_FFMPEG_DIR").map(PathBuf::from))
        .map(|dir| dir.join(&file))
        .find(|p| p.is_file())
        .unwrap_or_else(|| file.into());
    let mut cmd = Command::new(path);
    cmd.creation_flags(0x08000000).stdin(Stdio::null());
    cmd.args(["-hide_banner", "-loglevel", "error"]);
    cmd
}
pub fn err(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .trim()
        .chars()
        .take(900)
        .collect()
}
fn rate(v: &Value) -> f64 {
    let a = v.as_str().unwrap_or("0");
    let (n, d) = a.split_once('/').unwrap_or((a, "1"));
    n.parse::<f64>().unwrap_or(0.) / d.parse::<f64>().unwrap_or(1.).max(1.)
}
pub const VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "m4v", "mkv", "mov", "avi", "ts", "m2ts", "mts", "mpg", "mpeg", "3gp", "mxf", "webm",
    "wmv", "flv",
];

/// Opening a movie creates a document on the source grid. Importing into
/// an existing document continues to follow the chosen project settings.
pub fn from_video(path: &Path, check: impl FnMut() -> Result<()>) -> Result<Project> {
    let a = crate::relink::identify(path, check)?;
    ensure!(a.kind == "video", "请选择包含画面的视频文件");
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    let rate = if a.rate > 0. {
        crate::clock::Rate::infer(a.rate)
    } else {
        30.into()
    };
    let mut project = Project::new(
        &name,
        a.w.next_multiple_of(2),
        a.h.next_multiple_of(2),
        rate.nominal(),
    )
    .with_rate(rate);
    attach_media(&mut project, a, true)?;
    project.check()?;
    Ok(project)
}

// Some WebM files declare a one-tick or sub-tick default duration.
// When the format duration includes an audio tail, seek near the end
// and count presentation time, not packets (VP8 also carries hidden frames).
fn video_end(path: &Path, stream: &Value, duration: f64, tick: f64, hz: f64) -> Option<f64> {
    let index = stream["index"].as_u64()?;
    let out = tool("ffprobe")
        .args([
            "-protocol_whitelist",
            "file,pipe",
            "-select_streams",
            &index.to_string(),
            "-read_intervals",
            &format!("{:.6}%+#512", (duration - 1.).max(0.)),
            "-show_entries",
            "packet=pts",
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let mut pts = std::str::from_utf8(&out.stdout)
        .ok()?
        .lines()
        .filter_map(|s| s.split(',').next()?.parse::<i64>().ok())
        .collect::<Vec<_>>();
    if pts.len() >= 512 {
        return None;
    }
    pts.sort_unstable();
    pts.dedup();
    let tail = &pts[pts.len().saturating_sub(8)..];
    if tail.len() < 2
        || tail
            .windows(2)
            .any(|v| ((v[1] - v[0]) as f64 * tick - 1. / hz).abs() > tick + 1e-8)
    {
        return None;
    }
    Some(*tail.last()? as f64 * tick + 1. / hz)
}

pub fn probe(path: &Path) -> Result<Asset> {
    probe_with_count(path).map(|(asset, _)| asset)
}

/// MP4 exports have an indexed frame count. Keep it separate from the project
/// clock and from imported VFR media, which may have no such count.
pub(crate) fn probe_with_count(path: &Path) -> Result<(Asset, Option<i64>)> {
    let path = canonical(path)?;
    ensure!(path.is_file(), "素材不存在 {}", path.display());
    let name = path.file_name().unwrap().to_string_lossy().to_string();
    ensure!(
        VIDEO_EXTENSIONS.contains(&ext(&path).as_str())
            || matches!(
                ext(&path).as_str(),
                "wav"
                    | "aif"
                    | "aiff"
                    | "mp3"
                    | "m4a"
                    | "aac"
                    | "flac"
                    | "opus"
                    | "ogg"
                    | "wma"
                    | "jpg"
                    | "jpeg"
                    | "png"
                    | "bmp"
                    | "webp"
                    | "gif"
                    | "tif"
                    | "tiff"
                    | "avif"
                    | "heic"
            ),
        "不支持的媒体类型 {name}"
    );
    let out = tool("ffprobe")
        .args([
            "-protocol_whitelist",
            "file,pipe",
            "-of",
            "json",
            "-show_streams",
            "-show_format",
        ])
        .arg(&path)
        .output()
        .context("找不到 ffprobe.exe")?;
    ensure!(out.status.success(), "{name} 探测失败 {}", err(&out.stderr));
    let doc: Value = serde_json::from_slice(&out.stdout)?;
    let streams = doc["streams"].as_array().context("找不到媒体流")?;
    let audio = streams.iter().any(|s| s["codec_type"] == "audio");
    let video = streams
        .iter()
        .find(|s| s["codec_type"] == "video" && s["disposition"]["attached_pic"] != 1);
    let mut seconds = rate(&doc["format"]["duration"]);
    let (kind, w, h, rate) = if let Some(s) = video {
        let mut w = s["width"].as_u64().unwrap_or(0) as u32;
        let mut h = s["height"].as_u64().unwrap_or(0) as u32;
        let rot = s["side_data_list"]
            .as_array()
            .and_then(|a| a.iter().find_map(|e| e["rotation"].as_i64()))
            .unwrap_or(0);
        if rot.abs() % 180 == 90 {
            std::mem::swap(&mut w, &mut h)
        }
        let still = matches!(
            ext(&path).as_str(),
            "jpg" | "jpeg" | "png" | "webp" | "bmp" | "tif" | "tiff" | "avif" | "heic"
        ) || (ext(&path) == "gif" && seconds <= 0.);
        let avg = rate(&s["avg_frame_rate"]);
        let grid = rate(&s["r_frame_rate"]);
        let tick = rate(&s["time_base"]);
        // A VP8 file can report 30000/1 for pictures 33–34 ms apart.
        // Prefer the presentation grid when that average would require
        // multiple distinct pictures within a single timestamp tick.
        let bad_duration = avg * tick >= 1. - 1e-8 && grid > 0. && grid * 2. <= avg;
        let nominal = if bad_duration || avg == 0. { grid } else { avg };
        let start = s["start_pts"].as_i64().unwrap_or(0);
        if still {
            seconds = 0.;
        } else if rate(&s["duration"]) > 0. {
            seconds = rate(&s["duration"]);
        } else if doc["format"]["format_name"]
            .as_str()
            .is_some_and(|s| s.split(',').any(|v| v == "matroska"))
        {
            // Matroska track tags from FFmpeg give the end timestamp.
            // The first picture need not start at segment time zero.
            let end = s["tags"]["DURATION"]
                .as_str()
                .and_then(|tag| {
                    let mut parts = tag.split(':');
                    Some(
                        parts.next()?.parse::<u64>().ok()? as f64 * 3600.
                            + parts.next()?.parse::<u64>().ok()? as f64 * 60.
                            + parts.next()?.parse::<f64>().ok()?,
                    )
                })
                .or_else(|| {
                    if bad_duration {
                        video_end(&path, s, seconds, tick, nominal)
                    } else {
                        None
                    }
                })
                .unwrap_or(seconds);
            let span = end - start as f64 * tick;
            if span > 0. {
                let samples = (span * nominal).round();
                seconds = if samples > 0. && (samples / nominal - span).abs() <= tick + 1e-8 {
                    samples / nominal
                } else {
                    span
                };
            }
        }
        (if still { "image" } else { "video" }, w, h, nominal)
    } else if audio {
        ("audio", 0, 0, 0.)
    } else {
        bail!("无可用的画面或声音")
    };
    ensure!(
        kind == "image" || seconds > 0.,
        "无法读取时长，请先将素材转码"
    );
    let offset = video.and_then(|video| {
        let sound = streams.iter().find(|s| s["codec_type"] == "audio")?;
        let dt =
            crate::media::rate(&sound["start_time"]) - crate::media::rate(&video["start_time"]);
        (dt.is_finite() && dt.abs() >= 0.00001).then_some(dt)
    });
    let frames = video.and_then(|s| s["nb_frames"].as_str()?.parse().ok());
    let asset = Asset {
        digest: String::new(),
        preview: false,
        signal: video.map(crate::grade::Signal::probe),
        audio_offset: offset,
        audio_duration: video
            .and_then(|_| streams.iter().find(|s| s["codec_type"] == "audio"))
            .map(|s| crate::media::rate(&s["duration"]))
            .filter(|d| d.is_finite() && *d > 0.),
        display_rotation: video
            .and_then(|s| {
                s["side_data_list"]
                    .as_array()?
                    .iter()
                    .find_map(|i| i["rotation"].as_i64())
            })
            .filter(|d| d % 360 != 0),
        id: uid(),
        path,
        name,
        kind: kind.into(),
        seconds,
        w,
        h,
        audio,
        rate,
    };
    Ok((asset, frames))
}
pub fn import(p: &mut Project, path: &Path, append: bool) -> Result<String> {
    let a = crate::relink::identify(path, || Ok(()))?;
    attach_media(p, a, append)
}
pub fn attach_media(p: &mut Project, a: Asset, append: bool) -> Result<String> {
    let a = if let Some(old) = p.assets.iter_mut().find(|x| x.path == a.path) {
        ensure!(
            old.digest == a.digest
                || old.digest.is_empty()
                    && (old.kind.as_str(), old.w, old.h) == (a.kind.as_str(), a.w, a.h)
                    && (old.seconds - a.seconds).abs() < 0.002,
            "同名文件内容已变，请从素材库重新定位"
        );
        old.digest = a.digest;
        old.clone()
    } else {
        // Preserve saved 8-bit projects. New high-depth/HDR media must not
        // silently go through legacy byte conversion, even after a title card.
        if p.master.legacy()
            && let Some(s) = &a.signal
        {
            if s.hdr() || s.depth > 8 {
                p.master = crate::grade::Master::Sdr10;
            } else if !p.assets.iter().any(|a| a.kind != "audio")
                && a.kind == "video"
                && matches!(
                    s.transfer.as_str(),
                    "bt709" | "iec61966-2-1" | "bt2020-10" | "bt2020-12"
                )
            {
                p.master = crate::grade::Master::Sdr;
            }
        }
        p.assets.push(a.clone());
        a
    };
    if append {
        let track = if a.kind == "audio" { 0 } else { 1 };
        let t = p
            .clips
            .iter()
            .filter(|c| c.track == track)
            .map(Clip::end)
            .max()
            .unwrap_or_default();
        p.place(&a.id, t, track)
    } else {
        Ok(a.id)
    }
}
/// Decode up to the real source detail needed at full bleed. This working
/// size is shared by masks, colour, type repair, hit tests and both renderers.
pub(crate) fn working_ratio(w: u32, h: u32, a: &Asset, overscan: bool) -> f64 {
    let (x, y) = (w as f64 / a.w as f64, h as f64 / a.h as f64);
    if !overscan {
        return x.min(y);
    }
    let cap = (16_777_216. / (a.w as f64 * a.h as f64))
        .sqrt()
        .min(8192. / a.w.max(a.h) as f64);
    x.min(y).max(x.max(y).min(1.).min(cap))
}
pub fn fit(p: &Project, a: &Asset) -> (u32, u32) {
    let r = working_ratio(p.width, p.height, a, p.overscan);
    (
        (a.w as f64 * r).round().max(1.) as u32,
        (a.h as f64 * r).round().max(1.) as u32,
    )
}
// The pipe backend loses the absolute video origin at -start_at_zero.
// Read it from the source, including for older projects. Cache the two
// stream clock fields across seeks without adding them to the document.
fn pipe_phase(a: &Asset) -> Option<f64> {
    use std::sync::{LazyLock, Mutex};
    type Times = HashMap<crate::memo::Identity, (i64, f64)>;
    static TIMES: LazyLock<Mutex<Times>> = LazyLock::new(Default::default);
    let key = crate::memo::identity(&a.path).ok()?;
    let cached = TIMES.lock().unwrap().get(&key).copied();
    let (start, tick) = if let Some(time) = cached {
        time
    } else {
        let out = tool("ffprobe")
            .args([
                "-protocol_whitelist",
                "file,pipe",
                "-select_streams",
                "V:0",
                "-show_entries",
                "stream=start_pts,time_base",
                "-of",
                "json",
            ])
            .arg(&a.path)
            .output()
            .ok()?;
        let doc: Value = serde_json::from_slice(&out.stdout).ok()?;
        let s = doc["streams"].get(0)?;
        let time = (s["start_pts"].as_i64().unwrap_or(0), rate(&s["time_base"]));
        let mut times = TIMES.lock().unwrap();
        if times.len() >= 512 {
            times.clear();
        }
        times.insert(key, time);
        time
    };
    (tick > 0.).then(|| crate::av::origin_phase(start, tick.recip(), a.rate))
}

struct Decoder {
    stream: Option<Stream>,
    signature: Option<(u64, std::time::SystemTime)>,
    child: Option<Child>,
    last: i64,
    img: Arc<RgbaImage>,
    path: PathBuf,
    w: u32,
    h: u32,
    fps: Rate,
    stamp: u64,
    deck: crate::inbetween::Deck,
}
impl Drop for Decoder {
    fn drop(&mut self) {
        if let Some(c) = &mut self.child {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}
impl Decoder {
    fn new(a: &Asset, w: u32, h: u32, t: i64, fps: Rate, backend: &str) -> Result<Self> {
        ensure!(a.online(), "请重新定位 {}", a.name);
        let signature = signature(a);
        if a.kind == "video"
            && a.display_rotation.is_none()
            && backend != "pipe"
            && crate::av::available()
        {
            let gpu = backend == "nvdec" && a.w >= 1280;
            let limit = if a.w >= 3000 {
                168
            } else if a.w >= 1200 {
                64
            } else {
                24
            } << 20;
            match Stream::open(a, gpu, limit, w <= 320 && h <= 560) {
                Ok(s) => {
                    return Ok(Self {
                        stream: Some(s),
                        signature,
                        child: None,
                        last: -1,
                        img: Arc::new(RgbaImage::new(0, 0)),
                        path: a.path.clone(),
                        w,
                        h,
                        fps,
                        stamp: 0,
                        deck: Default::default(),
                    });
                }
                Err(e) => {
                    if std::env::var_os("FRAMEWEFT_PROFILE").is_some() {
                        eprintln!("decoder init {e}");
                    }
                    if gpu {
                        return Self::new(a, w, h, t, fps, "cpu");
                    }
                }
            }
        }
        if a.kind == "image" {
            if let Ok(img) = image::open(&a.path) {
                return Ok(Self {
                    stream: None,
                    signature,
                    child: None,
                    last: 0,
                    img: Arc::new(
                        img.resize_exact(w, h, imageops::FilterType::Lanczos3)
                            .into_rgba8(),
                    ),
                    path: a.path.clone(),
                    w,
                    h,
                    fps,
                    stamp: 0,
                    deck: Default::default(),
                });
            }
        }
        let mut cmd = tool("ffmpeg");
        cmd.args([
            "-nostdin",
            "-threads",
            "3",
            "-protocol_whitelist",
            "file,pipe",
        ]);
        // Keep the absolute presentation clock, including the previous
        // VFR picture. A local seek followed by fps=start_time=0 can
        // synthesize the next frame inside a gap. Trim *after* mapping.
        let start = t;
        let origin = (-a.audio_offset.unwrap_or_default()).max(0.);
        cmd.args(["-copyts", "-start_at_zero"]);
        if start > 0 {
            cmd.args([
                "-noaccurate_seek",
                "-ss",
                &format!("{:.9}", fps.sec((start - 2).max(0)) + origin),
            ]);
        }
        let shift = if origin > 0. {
            format!("setpts=PTS-round({origin:.9}/TB),")
        } else {
            String::new()
        };
        // Mirror av::Stream::position for integer nominal frame positions
        // in millisecond containers. The fps filter rounds *up* to retain
        // the previous picture in a real gap. Account for the half-tick
        // rounding error and the fractional origin lost to -start_at_zero.
        let ticks = if (fps.hz() - a.rate).abs() < 1e-6 {
            let tolerance = 0.50001 + pipe_phase(a).unwrap_or_default().clamp(-0.5, 0.5);
            format!(
                "setpts='PTS-if(lte(TB,0.002)*lte(TB*({fps}),0.125)*between(PTS-round(PTS*TB*({fps}))/(TB*({fps})),0.00001,{tolerance:.9}),1,0)',"
            )
        } else {
            String::new()
        };
        cmd.arg("-i").arg(&a.path).args([
            "-map",
            "0:V:0",
            "-an",
            "-sn",
            "-filter_threads",
            "2",
            "-vf",
            &format!("{shift}{ticks}fps={fps}:round=up,trim=start_pts={start},setpts=PTS-STARTPTS,scale={w}:{h}:flags=bicubic,format=rgba"),
            "-fps_mode","passthrough",
            "-f",
            "rawvideo",
            "pipe:1",
        ]);
        let child = cmd
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("无法启动 FFmpeg 解码")?;
        Ok(Self {
            stream: None,
            signature,
            child: Some(child),
            last: start - 1,
            img: Arc::new(RgbaImage::new(w, h)),
            path: a.path.clone(),
            w,
            h,
            fps,
            stamp: 0,
            deck: Default::default(),
        })
    }
    fn advance(&mut self, t: i64) -> Result<Arc<RgbaImage>> {
        if let Some(stream) = &mut self.stream {
            if self.last != t || self.img.width() == 0 {
                self.img = Arc::new(stream.read(t, self.fps, self.w, self.h)?);
                self.last = t;
            }
            return Ok(self.img.clone());
        }
        while self.last < t {
            let ch = self.child.as_mut().context("无图像")?;
            let out = ch.stdout.as_mut().unwrap();
            let buf = Arc::make_mut(&mut self.img);
            // End-of-stream can hold the last frame. Never present a
            // partially filled buffer when a decoder has failed.
            let first = out.read(&mut buf.as_mut()[..1])?;
            if first == 0 {
                if self.last >= 0 && t - self.last <= 2 && ch.wait()?.success() {
                    self.last = t;
                    break;
                }
                bail!("视频解码失败 {} / {}", self.path.display(), t)
            }
            out.read_exact(&mut buf.as_mut()[1..])
                .context("解码输出中断")?;
            self.last += 1;
        }
        Ok(self.img.clone())
    }
}
#[derive(Default)]
pub struct Media {
    pub(crate) ticket: crate::av::Ticket,
    sequential: bool,
    streams: HashMap<String, Decoder>,
    tick: u64,
}
impl Media {
    fn cursor<'a>(a: &Asset, c: &'a Clip) -> std::borrow::Cow<'a, str> {
        // A short-GOP proxy must never displace the original clip's live
        // decode cursor. Both still count against the same stream budget.
        if a.preview {
            std::borrow::Cow::Owned(format!("\0proxy:{}", c.id))
        } else {
            std::borrow::Cow::Borrowed(&c.id)
        }
    }
    pub(crate) fn active_stream(&self, a: &Asset, c: &Clip, rate: Rate) -> Option<&Stream> {
        let d = self.streams.get(Self::cursor(a, c).as_ref())?;
        (d.path == a.path && d.fps == rate && d.signature == signature(a))
            .then_some(d.stream.as_ref()?)
    }
    pub(crate) fn prime_scrub(&mut self, p: &Project, t: i64) {
        if self.sequential || !self.ticket.watching() {
            return;
        }
        // One active camera can keep a window even with a separate proxy
        // cursor or decoders parked on other cuts.
        let mut shots = p
            .clips
            .iter()
            .filter(|c| c.kind == "video" && !c.hidden && c.applies(t));
        let active = shots
            .next()
            .filter(|c| shots.next().is_none() && c.read_at(t).is_none());
        for (key, d) in &mut self.streams {
            if active.is_none_or(|c| key != &c.id)
                && let Some(stream) = &mut d.stream
            {
                stream.clear_scrub();
            }
        }
        let Some(c) = active else { return };
        let Ok(a) = p.asset(&c.asset) else { return };
        if let Some(d) = self.streams.get_mut(Self::cursor(a, c).as_ref())
            && d.path == a.path
            && d.fps == p.rate()
            && let Some(key) = d.signature
            && Some(key) == signature(a)
            && let Some(stream) = &mut d.stream
        {
            stream.prime(a, c.local(t), p.rate(), key);
        }
    }
    pub(crate) fn linear() -> Self {
        Self {
            sequential: true,
            ..Self::default()
        }
    }
    pub(crate) fn backfill(&mut self, epoch: &std::sync::atomic::AtomicU64, id: u64) {
        use rayon::prelude::*;
        self.streams.par_iter_mut().for_each(|(_, d)| {
            if let Some(stream) = &mut d.stream {
                stream.backfill(epoch, id)
            }
        });
    }
    fn retire_to(&mut self, count: usize) {
        while self.streams.len() > count {
            let oldest = self
                .streams
                .iter()
                .min_by_key(|(_, s)| s.stamp)
                .unwrap()
                .0
                .clone();
            self.streams.remove(&oldest);
        }
    }
    fn balance(&mut self) {
        // A parallel pair may return a new cursor even when the main
        // decoder was already parked. Bound the merged pool as well.
        self.retire_to(4);
        let interactive = self.ticket.canvas() && !self.sequential;
        // Split by source edge length, between an equal split and a pure
        // pixel ratio. A small inset still keeps a useful seek window,
        // while the UHD stream has room for its compressed history.
        let mut weight = self.streams.len().max(1);
        if interactive {
            weight = self
                .streams
                .values()
                .filter_map(|d| d.stream.as_ref())
                .map(|s| s.seek_weight)
                .sum();
        }
        for video in self.streams.values_mut().filter_map(|d| d.stream.as_mut()) {
            let units = if interactive { video.seek_weight } else { 1 };
            let share = (168 << 20) * units / weight;
            if interactive && !video.gpu() {
                let cap = if units < 3000 { 144 << 20 } else { 168 << 20 };
                video.rewind_buffer(share.min(cap));
            }
            video.budget(share);
        }
    }
    /// A cut changes the clip ID, but the presentation clock and lossless
    /// seek history belong to the file. Rebind an idle cursor even on a
    /// distant jump. Simultaneous views still need independent decoders.
    fn route_sessions(&mut self, p: &Project, t: i64) {
        let visible = |c: &&Clip| c.visual() && !c.hidden && c.active(t);
        for c in p.clips.iter().filter(visible) {
            let Ok(a) = p.asset(&c.asset) else { continue };
            if a.kind != "video" || a.display_rotation.is_some() {
                continue;
            }
            let k = Self::cursor(a, c);
            if self.streams.contains_key(k.as_ref()) {
                continue;
            }
            let local = c.local(t);
            let idle = self
                .streams
                .iter()
                .filter(|(id, d)| {
                    d.path == a.path
                        && d.stream.is_some()
                        && d.fps == p.rate()
                        && id.starts_with("\0proxy:") == a.preview
                        && !p
                            .clips
                            .iter()
                            .filter(visible)
                            .any(|v| Self::cursor(a, v) == id.as_str())
                })
                .max_by_key(|(_, d)| {
                    (
                        d.last + 1 == local,
                        d.stream.as_ref().is_some_and(|s| s.warm(local, d.fps)),
                        d.stamp,
                    )
                })
                .map(|(id, _)| id.clone());
            if let Some(id) = idle {
                let d = self.streams.remove(&id).unwrap();
                self.streams.insert(k.into_owned(), d);
            }
        }
    }
    pub fn release_inactive(&mut self, p: &Project, t: i64) {
        if self.ticket.canvas() && !self.streams.is_empty() {
            self.route_sessions(p, t);
        }
        // Keep native sessions on short visits to other cuts. Stop inactive
        // subprocesses because a blocked stdout pipe holds decoder threads.
        self.streams.retain(|id, d| {
            d.stream.is_some()
                || d.child.is_none()
                || p.clips.iter().any(|c| {
                    c.active(t)
                        && !c.hidden
                        && (&c.id == id
                            || c.lift
                                .as_ref()
                                .is_some_and(|l| l.mode == "replace" && &l.replace == id)
                            || (c.visual()
                                && d.last + 1 == c.local(t)
                                && p.asset(&c.asset).is_ok_and(|a| a.path == d.path)))
                })
        });
    }
    fn inherit(
        &mut self,
        key: &str,
        a: &Asset,
        t: i64,
        fps: Rate,
        w: u32,
        h: u32,
        keep: Option<&str>,
    ) {
        // A previously visited clip ID can point to a distant GOP. Prefer
        // the cursor that just rendered the adjacent source sample, even
        // when another decoder is already parked under the destination ID.
        let parked = self.streams.get(key);
        if parked.is_some_and(|d| {
            d.path == a.path
                && (d.last == t
                    || d.last + 1 == t
                    || d.stream.as_ref().is_some_and(|s| s.warm(t, fps)))
        }) {
            return;
        }
        let reuse = self
            .streams
            .iter()
            .filter(|(id, s)| {
                id.as_str() != key
                    && keep != Some(id.as_str())
                    && s.path == a.path
                    && (s.stream.is_some() || s.w == w && s.h == h)
                    && s.fps == fps
                    && (s.stream.as_ref().is_some_and(|v| v.warm(t, fps))
                        || (s.last + 1 == t && (s.stream.is_some() || s.child.is_some()))
                        || (parked.is_none() && s.stream.is_some() && (s.last - t).abs() <= 1))
            })
            .max_by_key(|(_, s)| (s.last + 1 == t, s.stamp))
            .map(|(k, _)| k.clone());
        if let Some(k) = reuse {
            let stream = self.streams.remove(&k).unwrap();
            if let Some(old) = self.streams.insert(key.to_owned(), stream) {
                self.streams.insert(k, old);
            }
        }
    }
    pub fn get(
        &mut self,
        key: &str,
        a: &Asset,
        t: i64,
        fps: impl Into<Rate>,
        w: u32,
        h: u32,
    ) -> Result<Arc<RgbaImage>> {
        self.sample(key, a, t, fps.into(), w, h, None)
    }
    #[allow(clippy::too_many_arguments)]
    fn sample(
        &mut self,
        key: &str,
        a: &Asset,
        t: i64,
        fps: Rate,
        w: u32,
        h: u32,
        request: Option<crate::retime::ReadAt>,
    ) -> Result<Arc<RgbaImage>> {
        ensure!(!self.ticket.expired(), "画布已跳到新位置");
        let current = signature(a);
        let t = if a.kind == "image" { 0 } else { t.max(0) };
        self.inherit(key, a, t, fps, w, h, None);
        if let Some(s) = self.streams.get_mut(key)
            && s.stream.is_some()
            && (s.w != w || s.h != h)
        {
            s.deck = Default::default();
            s.w = w;
            s.h = h;
            s.last = -1;
        }
        if !self.streams.get(key).is_some_and(|s| {
            s.path == a.path
                && s.w == w
                && s.h == h
                && s.fps == fps
                && s.signature == current
                && (s.stream.is_some()
                    || (t >= s.last && t <= s.last + 8)
                    || request.is_some() && s.deck.has(t))
        }) {
            self.streams.remove(key);
            self.retire_to(3);
            self.streams.insert(
                key.into(),
                Decoder::new(
                    a,
                    w,
                    h,
                    if request.is_some_and(|r| r.reverse) {
                        (t - crate::inbetween::span(w, h)).max(0)
                    } else {
                        t
                    },
                    fps,
                    &std::env::var("FRAMEWEFT_VIDEO").unwrap_or_default(),
                )?,
            );
        }
        self.tick += 1;
        self.balance();
        let allowance = (144 << 20) / self.streams.len().max(1);
        let d = self.streams.get_mut(key).unwrap();
        d.stamp = self.tick;
        if let Some(stream) = &mut d.stream {
            stream.ticket = self.ticket.clone();
            if request.is_some_and(|r| r.reverse)
                && (!self.ticket.canvas() || self.sequential || stream.gpu())
            {
                stream.rewind_buffer(allowance)
            } else if self.sequential {
                stream.linear()
            }
        }
        loop {
            let read = if let Some(pos) = request {
                if let Some(stream) = &mut d.stream {
                    d.last = t;
                    d.img = Arc::new(RgbaImage::new(0, 0));
                    stream.sample(pos, fps, w, h, &mut d.deck)
                } else {
                    let mut deck = std::mem::take(&mut d.deck);
                    let result = (|| -> Result<Arc<RgbaImage>> {
                        if pos.reverse {
                            for i in d.last + 1..t {
                                let v = d.advance(i)?;
                                deck.keep(i, v, crate::inbetween::span(w, h) as usize + 2)
                            }
                        }
                        let f = deck.fetch(t, || Ok((*d.advance(t)?).clone()))?;
                        let quality = pos.sampling;
                        let phase = (pos.time - t as f64) as f32;
                        if (t + 1) as f64 >= pos.end - 1e-7
                            || phase < 0.002
                            || quality == crate::retime::Sampling::Nearest && phase < 0.5
                        {
                            return Ok(f);
                        }
                        let g = deck.fetch(t + 1, || Ok((*d.advance(t + 1)?).clone()))?;
                        if quality == crate::retime::Sampling::Nearest {
                            return Ok(g);
                        }
                        Ok(deck.between(t, t + 1, f, g, phase, pos.hold))
                    })();
                    d.deck = deck;
                    result
                }
            } else {
                d.advance(t)
            };
            match read {
                Ok(frame) => return Ok(frame),
                Err(e) if self.ticket.expired() => return Err(e),
                Err(e) => {
                    if std::env::var_os("FRAMEWEFT_PROFILE").is_some() {
                        eprintln!("{e}");
                    }
                    let Some(s) = &d.stream else {
                        self.streams.remove(key);
                        return Err(e);
                    };
                    *d = Decoder::new(a, w, h, t, fps, if s.gpu() { "cpu" } else { "pipe" })?;
                    d.stamp = self.tick;
                }
            }
        }
    }
    /// Borrow the native canvas only from an established decoder. Opening,
    /// format changes, proxy switches and failures use the normal media path.
    pub(crate) fn canvas_420(
        &mut self,
        p: &Project,
        c: &Clip,
        t: i64,
    ) -> Option<crate::av::Canvas420> {
        let asset = p.asset(&c.asset).ok()?;
        let size = (p.width, p.height);
        if !asset.online()
            || fit(p, asset) != size
            || (asset.w, asset.h) != size
            || c.read_at(t).is_some()
        {
            return None;
        }
        self.release_inactive(p, t);
        self.balance();
        let cursor = self.streams.get_mut(Self::cursor(asset, c).as_ref())?;
        // cursor.w/h describe the last RGBA request (often a small scrub
        // image). The decoder still holds the native planes. canvas_420
        // checks their actual dimensions and format before borrowing them.
        if cursor.path != asset.path
            || cursor.fps != p.rate()
            || cursor.signature != signature(asset)
        {
            return None;
        }
        let stream = cursor.stream.as_mut()?;
        stream.ticket = self.ticket.clone();
        let f = c.local(t).max(0);
        let planes = stream.canvas_420(f, cursor.fps, p.width, p.height)?;
        self.tick += 1;
        cursor.stamp = self.tick;
        cursor.last = f;
        if cursor.img.width() != 0 {
            cursor.img = Arc::new(RgbaImage::default());
        }
        Some(planes)
    }

    /// Move the RGBA buffer to the compositor. The frame deque keeps
    /// original YUV references, so revisiting the frame is still cheap.
    pub fn take_source(&mut self, p: &Project, c: &Clip, t: i64) -> Result<RgbaImage> {
        let frame = self.source(p, c, t)?;
        if let Some(d) = self
            .streams
            .get_mut(Self::cursor(p.asset(&c.asset)?, c).as_ref())
            && d.stream.is_some()
        {
            // Only the RGB ownership changed. Keep the presentation cursor
            // so the following slice can inherit this decoder at the cut.
            d.img = Arc::new(RgbaImage::new(0, 0));
        }
        Ok(Arc::unwrap_or_clone(frame))
    }
    /// Two independent GOPs can seek concurrently. Never split a codec
    /// context across workers or create a thread pool per clip.
    pub fn pair(&mut self, p: &Project, c: &Clip, b: &Clip, t: i64) -> Result<[RgbaImage; 2]> {
        // A cut-out and the underlying plate share the very same raw
        // frame. Avoid a second decoder and seek while keeping private pixels.
        let (a, asset) = (p.asset(&c.asset)?, p.asset(&b.asset)?);
        if a.path == asset.path
            && a.display_rotation == asset.display_rotation
            && fit(p, a) == fit(p, asset)
            && c.picture_key(t) == b.picture_key(t)
        {
            let im = self.take_source(p, c, t)?;
            return Ok([im.clone(), im]);
        }
        let mut other = Media {
            sequential: self.sequential,
            ticket: self.ticket.clone(),
            ..Default::default()
        };
        let cb = Self::cursor(asset, b);
        let (w, h) = fit(p, asset);
        self.inherit(
            &cb,
            asset,
            b.local(t),
            p.rate(),
            w,
            h,
            Some(&Self::cursor(a, c)),
        );
        if let Some((key, d)) = self.streams.remove_entry(cb.as_ref()) {
            other.streams.insert(key, d);
        }
        let (one, two) = rayon::join(|| self.take_source(p, c, t), || other.take_source(p, b, t));
        if let Some((key, mut d)) = other.streams.remove_entry(cb.as_ref()) {
            self.tick += 1;
            d.stamp = self.tick;
            self.streams.insert(key, d);
        }
        self.balance();
        Ok([one?, two?])
    }
    pub(crate) fn insert(
        &mut self, a: &Asset, f: i64, rate: Rate, w: u32, h: u32, reverse: bool,
    ) -> Result<Arc<RgbaImage>> {
        self.sample(&a.id, a, f, rate, w, h, Self::source_request(f, reverse))
    }

    pub(crate) fn measured(
        &mut self,
        a: &Asset,
        f: i64,
        rate: crate::clock::Rate,
        w: u32,
        h: u32,
        reverse: bool,
    ) -> Result<Arc<RgbaImage>> {
        self.sample("roto", a, f, rate, w, h, Self::source_request(f, reverse))
    }

    fn source_request(f: i64, reverse: bool) -> Option<crate::retime::ReadAt> {
        // Restrict the reverse decoder to the picture displayed *at* this
        // instant. Advancing to the closest VFR picture can use a future frame.
        reverse.then_some(crate::retime::ReadAt {
            time: f as f64,
            reverse: true,
            end: f as f64,
            sampling: crate::retime::Sampling::Nearest,
            hold: false,
        })
    }
    /// Source measurements use real frames only. Backward analysis uses
    /// the same bounded decoder window as reverse playback.
    pub fn observation(
        &mut self,
        c: &Clip,
        a: &Asset,
        t: i64,
        rate: Rate,
        w: u32,
        h: u32,
    ) -> Result<Arc<RgbaImage>> {
        let f = c.local(t);
        let mode = Self::source_request(f, c.reversed());
        self.sample(&c.id, a, f, rate, w, h, mode)
    }
    /// Source-sized still for pen/snapping; use the same PTS and optical
    /// interpolation as the player even if the canvas is a smaller proxy.
    pub(crate) fn pixels_for_tools(
        &mut self,
        p: &Project,
        c: &Clip,
        t: i64,
    ) -> Result<Arc<RgbaImage>> {
        let a = p.asset(&c.asset)?;
        let read = if a.kind == "video" {
            c.read_at(t)
        } else {
            None
        };
        let f = read.as_ref().map_or(c.local(t), |s| s.time.floor() as i64);
        self.sample(&c.id, a, f, p.rate(), a.w, a.h, read)
    }
    pub fn source(&mut self, p: &Project, c: &Clip, t: i64) -> Result<Arc<RgbaImage>> {
        let a = p.asset(&c.asset)?;
        let (w, h) = fit(p, a);
        self.source_at_size(c, a, t, p.rate(), w, h)
    }
    /// The native decoder keeps the selected exposure. Convert that same
    /// frame for both the bounded layout pass and the fine local read.
    /// A pipe can't change size in place, so don't seek through its GOP
    /// a second time on every click.
    pub(crate) fn overview(
        &mut self,
        p: &Project,
        c: &Clip,
        t: i64,
        limit: u32,
    ) -> Result<(Arc<RgbaImage>, Arc<RgbaImage>)> {
        let a = p.asset(&c.asset)?;
        let (w, h) = fit(p, a);
        let k = (limit as f64 / w.max(h) as f64).min(1.);
        let (tw, th) = ((k * w as f64).round() as u32, (k * h as f64).round() as u32);
        ensure!(tw >= 16 && th >= 16, "原片过小，无法分析");
        let small = self.source_at_size(c, a, t, p.rate(), tw, th)?;
        let detail = if tw != w
            && self
                .streams
                .get(Self::cursor(a, c).as_ref())
                .is_some_and(|s| s.stream.is_some())
        {
            self.source_at_size(c, a, t, p.rate(), w, h)?
        } else {
            small.clone()
        };
        Ok((small, detail))
    }

    pub(crate) fn source_at_size(
        &mut self,
        c: &Clip,
        a: &Asset,
        t: i64,
        rate: Rate,
        w: u32,
        h: u32,
    ) -> Result<Arc<RgbaImage>> {
        if let Some(pos) = c.read_at(t)
            && a.kind == "video"
        {
            let f = pos.time;
            return self.sample(
                &Self::cursor(a, c),
                a,
                f.floor() as i64,
                rate,
                w,
                h,
                Some(pos),
            );
        }
        self.get(&Self::cursor(a, c), a, c.local(t), rate, w, h)
    }
}
pub fn jpeg(img: &RgbaImage, q: u8) -> Result<Vec<u8>> {
    let mut bytes = vec![];
    let rgb: image::RgbImage = image::buffer::ConvertBuffer::convert(img);
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, q).encode_image(&rgb)?;
    Ok(bytes)
}
pub fn thumb(a: &Asset, n: i64) -> Result<Vec<u8>> {
    Filmstrip::default().read(a, n)
}
/// The strip asks for successive thumbnails ~0.6 seconds apart. Reuse the
/// decoder between them instead of seeking back through the GOP each time.
/// A single decoder also bounds background work while adjusting the viewer.
#[derive(Default)]
pub struct Filmstrip(Media);
impl Filmstrip {
    pub fn read(&mut self, a: &Asset, n: i64) -> Result<Vec<u8>> {
        self.at(a, n, 24.into())
    }
    pub fn at(&mut self, a: &Asset, n: i64, rate: Rate) -> Result<Vec<u8>> {
        self.thumbnail(a, n, rate, false)
    }
    pub fn thumbnail(&mut self, a: &Asset, n: i64, rate: Rate, poster: bool) -> Result<Vec<u8>> {
        ensure!(a.kind != "audio", "音频无缩略图");
        let w = 240;
        let h = (w * a.h / a.w.max(1)).clamp(1, 560);
        if a.kind == "image" {
            return jpeg(Media::linear().get("photo", a, 0, 24, w, h)?.as_ref(), 85);
        }
        self.0.sequential = true;
        let mut frame = self.0.get("thumb", a, n, rate, w, h)?;
        // Only the bin may look beyond a black leader. Filmstrip times are exact.
        if poster && n == 0 {
            let mut last = 0;
            for secs in [0.72_f64, 2.3] {
                if frame
                    .pixels()
                    .step_by(11)
                    .filter(|p| p[0].max(p[1]).max(p[2]) > 32)
                    .take(20)
                    .count()
                    >= 20
                {
                    break;
                }
                let f = (secs.min(a.seconds * 0.45) * rate.hz()).floor() as i64;
                if f <= last {
                    break;
                }
                let Ok(next) = self.0.get("thumb", a, f, rate, w, h) else {
                    break;
                };
                frame = next;
                last = f;
            }
        }
        // Never park a pipe or a child process between requests.
        self.0.streams.retain(|_, d| d.stream.is_some());
        jpeg(&frame, 85)
    }
}
pub fn waveform(a: &Asset) -> Result<Vec<u8>> {
    a.require_original()?;
    let key = (!a.digest.is_empty())
        .then(|| crate::memo::key(&format!("bin-wave-1|{}|{}", a.digest, a.seconds)));
    if let Some(data) = key
        .as_deref()
        .and_then(crate::memo::get)
        .filter(|v| v.len() == 1600)
    {
        return Ok(data);
    }
    // Sample to time buckets while decoding. Neither RAM nor request size
    // grows with duration, and no one-hour crop stretches a short envelope.
    let mut proc = tool("ffmpeg")
        .args(["-vn", "-protocol_whitelist", "file,pipe", "-i"])
        .arg(&a.path)
        .args(["-ac", "1", "-ar", "8000", "-f", "s16le", "pipe:1"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut reader = proc.stdout.take().context("音频分析不可用")?;
    let mut block = [0u8; 16384];
    let mut carry = 0;
    let mut i = (a.audio_offset.unwrap_or_default() * 8000.).round() as i64;
    let n = (a.seconds * 8000.).round().max(1.) as i64;
    let mut peaks = [0u16; 1600];
    let result = (|| -> Result<()> {
        loop {
            let count = reader.read(&mut block[carry..])?;
            if count == 0 {
                break;
            }
            let bytes = count + carry;
            for pair in block[..bytes].chunks_exact(2) {
                if i >= 0 && i < n {
                    let j = (i * 1600 / n) as usize;
                    peaks[j] = peaks[j].max(i16::from_le_bytes([pair[0], pair[1]]).unsigned_abs())
                }
                i += 1;
            }
            carry = bytes % 2;
            block[0] = block[bytes - 1];
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = proc.kill();
    }
    let status = proc.wait()?;
    result?;
    ensure!(status.success(), "音频分析失败");
    let max = peaks.iter().copied().max().unwrap_or(1).max(1) as u32;
    let bytes: Vec<u8> = peaks
        .iter()
        .map(|v| (*v as u32 * 255 / max) as u8)
        .collect();
    if let Some(k) = key {
        a.require_original()?;
        crate::memo::put(&k, &bytes);
    }
    Ok(bytes)
}
