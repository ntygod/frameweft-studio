mod check;
mod versions;
use crate::{media::*, model::*, render::Renderer};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Stdio,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
pub use versions::{BatchOptions, batch_with_options};

// Mix every interval on the same 48 kHz clock as the interactive mixer.
pub fn mix_block(p: &Project, from: i64, to: i64) -> Result<Vec<u8>> {
    if crate::dub::has(p) {
        crate::dub::mix(p, crate::dub::active(p), from, to, "mix")
    } else {
        plain_mix(p, from, to)
    }
}
pub(crate) fn plain_mix(p: &Project, from: i64, to: i64) -> Result<Vec<u8>> {
    if !crate::mixer::any(p) {
        return Ok(vec![]);
    }
    Ok(crate::soundstage::bytes(&crate::mixer::bed(
        p, from, to, -1, true,
    )?))
}
pub fn sound(p: &Project, t: i64) -> Result<Vec<u8>> {
    let to = (t + p.rate().frames(5)).min(p.duration());
    if to <= t {
        return Ok(vec![]);
    }
    mix_block(p, t, to)
}
pub fn dense(p: &Project) -> bool {
    crate::mixer::any(p)
}
/// On large edits pre-encode audio only once, in bounded windows. No
/// uncompressed project-length buffer and no second lossy encode.
pub fn mix_to_file(
    p: &Project,
    path: &Path,
    speech: bool,
    cancel: &AtomicBool,
    progress: impl FnMut(f64),
) -> Result<()> {
    mix_range(p, path, [0, p.duration()], speech, cancel, progress)
}
fn mix_range(
    p: &Project,
    path: &Path,
    [first, end]: [i64; 2],
    speech: bool,
    cancel: &AtomicBool,
    mut progress: impl FnMut(f64),
) -> Result<()> {
    let mut cmd = tool("ffmpeg");
    cmd.args(["-f", "f32le", "-ar", "48000", "-ac", "2", "-i", "pipe:0"]);
    if speech {
        cmd.args(["-ar", "16000", "-ac", "1", "-c:a", "pcm_s16le"]);
    } else {
        if ext(path) == "wav" {
            cmd.args(["-c:a", "pcm_f32le", "-rf64", "auto"]);
        } else {
            cmd.args(["-c:a", "aac", "-b:a", "192k"]);
        }
    }
    let mut audio = cmd
        .arg(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let work = (|| -> Result<()> {
        let mut input = audio.stdin.take().context("混音器不可用")?;
        let mut dub =
            crate::dub::has(p).then(|| crate::dub::Mixdown::new(p, crate::dub::active(p), "mix"));
        let mut t = first;
        while t < end {
            ensure!(!cancel.load(Ordering::Relaxed), "已取消");
            let next = (t + p.rate().frames(5)).min(end);
            let mut block = if let Some(pass) = &mut dub {
                crate::soundstage::bytes(&pass.block(t, next)?)
            } else {
                plain_mix(p, t, next)?
            };
            if block.is_empty() {
                block.resize(
                    ((p.rate().samples(next) - p.rate().samples(t)) * 8) as usize,
                    0,
                )
            }
            input.write_all(&block)?;
            t = next;
            progress((t - first) as f64 / (end - first) as f64);
        }
        Ok(())
    })();
    if work.is_err() {
        let _ = audio.kill();
    }
    let status = audio.wait()?;
    work?;
    ensure!(status.success(), "无法写入混音");
    Ok(())
}
pub fn issues(p: &Project) -> Vec<String> {
    crate::quality::inspect(p).warnings
}
// Follow the selected version, nested overrides and the actual mix. Missing
// alternates in the library must not silence an otherwise exportable row.
pub(crate) fn inputs(p: &Project) -> Result<std::collections::HashSet<String>> {
    required(p, true)
}
pub(crate) fn required(p: &Project, picture: bool) -> Result<std::collections::HashSet<String>> {
    fn collect(
        p: &Project,
        image: bool,
        sound: bool,
        ids: &mut std::collections::HashSet<String>,
    ) -> Result<()> {
        use crate::mixer;
        let solo = sound && mixer::program_solo(p);
        for c in &p.clips {
            let video = image && !c.hidden && c.kind != "audio";
            let audio = sound && mixer::included(p, c, solo) && mixer::is_sound(p, c);
            if !video && !audio {
                continue;
            }
            if c.nested() {
                collect(&p.materialize(c, None)?, video, audio, ids)?;
            } else {
                if video {
                    ids.extend(c.picture_inputs().map(str::to_owned));
                }
                if audio {
                    ids.extend(mixer::recordings(c).map(str::to_owned));
                }
            }
        }
        if sound {
            for e in crate::dub::layout(p, crate::dub::active(p)) {
                if e.take.mix.muted {
                    continue;
                }
                ensure!(
                    e.issue.is_empty(),
                    "配音 · 第 {} 帧 · {}，可手动静音后继续",
                    e.cue.start,
                    e.issue
                );
                for part in &e.take.parts {
                    let a = p.asset(&part.asset)?;
                    ensure!(a.audio, "请重新定位配音 {}", a.name);
                    ids.insert(a.id.clone());
                }
            }
        }
        Ok(())
    }
    let mut ids = std::collections::HashSet::new();
    collect(p, picture, true, &mut ids)?;
    Ok(ids)
}
pub fn ready(p: &Project) -> Result<()> {
    p.check()?;
    ensure!(p.duration() > 0, "时间线为空");
    ensure!(!p.assets.iter().any(|a| a.preview), "预览代理不能用于导出");
    let ids = inputs(p)?;
    for a in &p.assets {
        if ids.contains(&a.id) {
            a.require_original()?
        }
    }
    Ok(())
}
#[derive(Clone)]
enum Pixels {
    Byte(std::sync::Arc<image::RgbaImage>),
    Word(std::sync::Arc<Vec<u16>>),
}
impl Pixels {
    fn frame(r: &mut Renderer, p: &Project, t: i64) -> Result<Self> {
        if p.managed() {
            r.deliver(p, t, t + 1, &mut None)
                .map(|v| Self::Word(v.into()))
        } else {
            r.frame(p, t, false)
                .map(|x| Self::Byte(std::sync::Arc::new(x)))
        }
    }
    fn bytes(&self) -> &[u8] {
        match self {
            Self::Byte(im) => im.as_raw(),
            // RGB code values are still full-width here. Windows targets
            // are little-endian and the borrow cannot outlive the image.
            Self::Word(im) => unsafe {
                std::slice::from_raw_parts(im.as_ptr().cast(), im.len() * 2)
            },
        }
    }
}
/// Resolve the device *before* launching a muxer or recording a batch
/// receipt. CRF and CQ are different controls, never change a master.
#[derive(Clone, Copy)]
pub struct Encoding {
    pub hardware: bool,
    pub(crate) quality: i64,
}
impl Encoding {
    pub fn select(p: &Project, quality: i64, fast: bool) -> Self {
        let mut plan = Self {
            hardware: fast && quality != 0,
            quality,
        };
        if plan.hardware {
            // The list of compiled encoders is not a capability check.
            // Ask the actual driver for this size, rate and bit depth.
            let mut test = tool("ffmpeg");
            let probe = format!("color=s={}x{}:r={}", p.width, p.height, p.rate());
            test.args([
                "-nostdin",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                &probe,
                "-frames:v",
                "1",
                "-an",
            ]);
            plan.args(p, &mut test);
            plan.hardware = test
                .args(["-f", "null", "-"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|v| v.success());
        }
        plan
    }
    pub fn name(self, p: &Project) -> &'static str {
        match (self.hardware, p.delivery().ten()) {
            (true, true) => "hevc_nvenc",
            (true, false) => "h264_nvenc",
            (false, true) => "libx265",
            (false, false) => "libx264",
        }
    }
    fn args(self, p: &Project, cmd: &mut std::process::Command) {
        let ten = p.delivery().ten();
        let lossless = ten && self.quality == 0;
        let q = self.quality.clamp(14, 32).to_string();
        cmd.args(["-c:v", self.name(p)]);
        if ten {
            cmd.args(["-tag:v", "hvc1"]);
        }
        if self.hardware {
            cmd.args([
                "-preset",
                "p4",
                "-tune",
                "hq",
                "-rc",
                "vbr",
                "-cq",
                &q,
                "-b:v",
                "0",
                "-profile:v",
                if ten { "main10" } else { "high" },
                "-pix_fmt",
                if ten { "p010le" } else { "yuv420p" },
            ]);
        } else {
            if ten {
                cmd.args([
                    "-x265-params",
                    if lossless {
                        "pools=6:frame-threads=3:log-level=error:repeat-headers=1:lossless=1"
                    } else {
                        "pools=6:frame-threads=3:log-level=error:repeat-headers=1"
                    },
                ]);
            }
            cmd.args([
                "-threads",
                "6",
                "-preset",
                "veryfast",
                "-pix_fmt",
                if lossless {
                    "yuv444p10le"
                } else if ten {
                    "yuv420p10le"
                } else {
                    "yuv420p"
                },
            ]);
            if !lossless {
                cmd.args(["-crf", &q]);
            }
        }
    }
}
pub fn export(
    p: &Project,
    path: &Path,
    crf: i64,
    cancel: &AtomicBool,
    progress: impl FnMut(f64),
) -> Result<()> {
    export_encoded(p, path, Encoding::select(p, crf, false), cancel, progress)
}
pub fn export_encoded(
    p: &Project,
    path: &Path,
    encoding: Encoding,
    cancel: &AtomicBool,
    progress: impl FnMut(f64),
) -> Result<()> {
    export_with_report(
        p,
        path,
        encoding,
        Delivery {
            range: [0, p.duration()],
            replace: true,
        },
        cancel,
        progress,
    )
    .map(|_| ())
}

#[derive(Clone, Copy)]
pub struct Delivery {
    pub range: [i64; 2],
    pub replace: bool,
}

/// Reuse the muxed file check for the delivery receipt in Studio and fw.
pub fn export_with_report(
    p: &Project,
    path: &Path,
    encoding: Encoding,
    output: Delivery,
    cancel: &AtomicBool,
    progress: impl FnMut(f64),
) -> Result<Value> {
    render_to(p, Sink::File(path), encoding, output, cancel, progress)
}

/// Mux only the caller's cropped frames. The blank time base has no tracks
/// from which the exporter could select audio, subtitles or other sources.
pub(crate) fn silent_preview(
    path: &Path,
    size: [u32; 2],
    rate: crate::clock::Rate,
    count: i64,
    mut frame: impl FnMut(i64) -> Result<image::RgbaImage>,
) -> Result<Value> {
    let mut p = Project::new("preview", size[0], size[1], rate.nominal()).with_rate(rate);
    p.duration_floor = count;
    stream(
        &p,
        Sink::File(path),
        Encoding {
            hardware: false,
            quality: 19,
        },
        Delivery {
            range: [0, count],
            replace: false,
        },
        &AtomicBool::new(false),
        |_| {},
        |t| frame(t).map(|im| Pixels::Byte(im.into())),
    )
}

pub(crate) fn export_version(
    p: &Project,
    file: &crate::queue::Output,
    encoding: Encoding,
    cancel: &AtomicBool,
    progress: impl FnMut(f64),
) -> Result<Value> {
    let output = Delivery {
        range: [0, p.duration()],
        replace: false,
    };
    render_to(p, Sink::Version(file), encoding, output, cancel, progress)
}

#[derive(Clone, Copy)]
enum Sink<'a> {
    File(&'a Path),
    Version(&'a crate::queue::Output),
}

fn render_to(
    p: &Project,
    sink: Sink<'_>,
    encoding: Encoding,
    output: Delivery,
    cancel: &AtomicBool,
    progress: impl FnMut(f64),
) -> Result<Value> {
    let mut renderer = Renderer::linear();
    let mut ahead = None;
    let end = output.range[1];
    let overlap = p.managed() && p.width as u64 * p.height as u64 <= 4096 * 2160;
    stream(p, sink, encoding, output, cancel, progress, |t| {
        if overlap {
            renderer
                .deliver(p, t, end, &mut ahead)
                .map(|v| Pixels::Word(v.into()))
        } else {
            Pixels::frame(&mut renderer, p, t)
        }
    })
}
fn stream(
    p: &Project,
    sink: Sink<'_>,
    encoding: Encoding,
    output: Delivery,
    cancel: &AtomicBool,
    mut progress: impl FnMut(f64),
    mut render: impl FnMut(i64) -> Result<Pixels>,
) -> Result<Value> {
    let path = match sink {
        Sink::File(p) => p,
        Sink::Version(v) => v.file.as_path(),
    };
    let [first, end] = output.range;
    ensure!(
        0 <= first && first < end && end <= p.duration(),
        "导出范围超出工程或为空"
    );
    ensure!(
        output.replace || !path.exists(),
        "输出文件已存在，请另选文件名"
    );
    ready(p)?;
    p.protect(path)?;
    ensure!(ext(path) == "mp4", "请导出为 .mp4");
    // An abrupt process exit must not leave a partial movie among the
    // deliverables. Keep the staging file on the output volume for rename.
    let temp_name = format!(".fw-{}.partial.mp4", uid());
    let tmp = match sink {
        Sink::File(_) => path.with_file_name(temp_name),
        Sink::Version(_) => {
            let staging = path
                .parent()
                .context("输出目录无效")?
                .join(".frameweft")
                .join("staging");
            fs::create_dir_all(&staging)?;
            staging.join(temp_name)
        }
    };
    let log = tmp.with_extension("log");
    let m4a = tmp.with_extension("m4a");
    let result = (|| -> Result<Value> {
        let mut cmd = tool("ffmpeg");
        cmd.args([
            "-nostdin",
            "-f",
            "rawvideo",
            "-pix_fmt",
            if p.managed() { "gbrp16le" } else { "rgba" },
            "-s",
            &format!("{}x{}", p.width, p.height),
            "-r",
            &p.rate().to_string(),
            "-i",
            "pipe:0",
        ]);
        let staged = dense(p);
        let audio = if staged {
            mix_range(p, &m4a, output.range, false, cancel, |x| progress(x * 0.08))?;
            cmd.arg("-i").arg(&m4a);
            true
        } else {
            false
        };
        cmd.args(["-map", "0:v:0"]);
        if staged {
            cmd.args(["-map", "1:a:0", "-c:a", "copy"]);
        }
        let profile = p.delivery();
        let mezzanine = profile.ten() && encoding.quality == 0;
        if p.managed() {
            use crate::grade::Master;
            let (primaries, transfer, matrix) = match profile {
                Master::Pq => ("bt2020", "smpte2084", "bt2020nc"),
                Master::Hlg => ("bt2020", "arib-std-b67", "bt2020nc"),
                _ => ("bt709", "bt709", "bt709"),
            };
            // RGB has already been encoded with the destination EOTF's inverse.
            // Use zimg for the matrix, legal range, chroma reduction and final dither.
            let code = if profile.hdr() { 9 } else { 1 };
            let dither = if mezzanine { "none" } else { "ordered" };
            // Keep zimg's 16 -> 10 conversion explicit before packing P010.
            let plane = if encoding.hardware && profile.ten() {
                ",format=yuv420p10le,format=p010le"
            } else {
                ""
            };
            cmd.args(["-vf",&format!("format=gbrp16le,zscale=matrixin=0:matrix={code}:rangein=full:range=limited:dither={dither}{plane},setparams=range=tv:color_primaries={primaries}:color_trc={transfer}:colorspace={matrix}"),
            "-color_primaries",primaries,"-color_trc",transfer,"-colorspace",matrix,"-color_range","tv"]);
        }
        encoding.args(p, &mut cmd);
        cmd.args(["-movflags", "+faststart"]).arg(&tmp);
        let mut proc = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(fs::File::create_new(&log)?)
            .spawn()
            .context("无法启动 FFmpeg")?;

        let n = end - first;
        let mut samples = Vec::with_capacity(3);
        let r = (|| -> Result<()> {
            let mut stdin = proc.stdin.take().context("编码管道错误")?;
            std::thread::scope(|scope| -> Result<()> {
                let (tx, rx) = std::sync::mpsc::sync_channel::<Pixels>(1);
                let writer = scope.spawn(move || -> std::io::Result<()> {
                    for frame in rx {
                        stdin.write_all(frame.bytes())?;
                    }
                    Ok(())
                });
                let mut timings =
                    std::env::var_os("FRAMEWEFT_PROFILE").map(|_| (0u128, 0u128, 0u128));
                for t in 0..n {
                    ensure!(!cancel.load(Ordering::Relaxed), "已取消");
                    let start = timings.map(|_| std::time::Instant::now());
                    let frame = render(first + t)?;
                    if t == 0 || t == n / 2 || t == n - 1 {
                        samples.push(check::Sample::new(t, &frame, p));
                    }
                    let work = start.map_or(0, |s| s.elapsed().as_micros());
                    if tx.send(frame).is_err() {
                        break;
                    }
                    if let (Some(start), Some((render, wait, peak))) = (start, &mut timings) {
                        *render += work;
                        *wait += start.elapsed().as_micros() - work;
                        *peak = (*peak).max(work);
                    }
                    let base = if staged { 0.08 } else { 0. };
                    progress(base + (1. - base) * (t + 1) as f64 / (n + 1) as f64);
                }
                if let Some((render, wait, peak)) = timings {
                    eprintln!(
                        "output {n} frames: render {render} us (max {peak}) backpressure {wait} us"
                    )
                }
                drop(tx);
                writer
                    .join()
                    .map_err(|_| anyhow::anyhow!("编码线程异常"))??;
                Ok(())
            })?;
            loop {
                ensure!(!cancel.load(Ordering::Relaxed), "已取消");
                if let Some(status) = proc.try_wait()? {
                    ensure!(status.success(), "编码器异常退出");
                    break;
                }
                std::thread::sleep(Duration::from_millis(30));
            }
            Ok(())
        })();
        if let Err(e) = r {
            let _ = proc.kill();
            let _ = proc.wait();
            let detail = err(&fs::read(&log).unwrap_or_default());
            bail!("{e} {detail}")
        }
        drop(proc);
        let (a, frames) = probe_with_count(&tmp)?;
        ensure!(
            (a.seconds - p.rate().sec(n)).abs() <= 1.01 / p.rate().hz()
                && frames == Some(n)
                && (a.rate - p.rate().hz()).abs() < 0.0001
                && a.w == p.width
                && a.h == p.height
                && a.audio == audio,
            "输出文件验证失败，读取到 {}×{}、{frames:?} 帧、{} fps、音轨 {}",
            a.w,
            a.h,
            a.rate,
            a.audio
        );
        if p.managed() {
            ensure!(
                a.signal
                    .as_ref()
                    .is_some_and(|s| s.depth == if profile.ten() { 10 } else { 8 }
                        && s.range == "tv"
                        && s.transfer
                            == match profile {
                                crate::grade::Master::Pq => "smpte2084",
                                crate::grade::Master::Hlg => "arib-std-b67",
                                _ => "bt709",
                            }),
                "文件位深或传递特性与工程不符，请检查随附的编码器"
            )
        }
        let content = check::read_back(&samples, &a, p, output.range, cancel)?;
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        if output.replace {
            fs::rename(&tmp, path).context("无法写入目标，请检查文件占用")?;
        } else {
            use windows::{Win32::Storage::FileSystem::MoveFileW, core::HSTRING};
            // A different writer can win the name during the encode. MoveFileW
            // fails atomically in that case. Both UTF-16 strings live through the call.
            unsafe { MoveFileW(&HSTRING::from(tmp.as_path()), &HSTRING::from(path)) }
                .context("无法写入目标，请检查同名文件或目录权限")?;
        }
        progress(1.);
        Ok(json!({
            "range":output.range, "frames":frames, "width":a.w, "height":a.h,
            "fps":a.rate, "audio":a.audio, "seconds":a.seconds,
            "audioSeconds":a.audio_duration, "audioOffset":a.audio_offset, "content":content
        }))
    })();
    let _ = fs::remove_file(log);
    let _ = fs::remove_file(m4a);
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    let media = result?;
    match sink {
        Sink::File(_) => Ok(media),
        Sink::Version(v) => v.record(media).context("已保留成片，未能确认续跑记录"),
    }
}
pub fn snapshot16(p: &Project, t: i64, path: &Path) -> Result<()> {
    ensure!(
        ext(path) == "png" && (0..p.duration()).contains(&t),
        "请输入有效的帧和 PNG 路径"
    );
    p.protect(path)?;
    ready(p)?;
    let im = Renderer::default().wide_frame(p, t, false, crate::linear::Destination::Screen)?;
    let mut bytes = std::io::Cursor::new(vec![]);
    im.write_to(&mut bytes, image::ImageFormat::Png)?;
    atomic(path, &bytes.into_inner())
}
pub fn snapshot(p: &Project, t: i64, path: &Path, original: bool) -> Result<()> {
    ensure!(ext(path) == "png", "快照只支持 PNG");
    p.protect(path)?;
    ready(p)?;
    ensure!(t >= 0 && t < p.duration(), "超出时间线");
    let mut bytes = std::io::Cursor::new(vec![]);
    Renderer::default()
        .frame(p, t, original)?
        .write_to(&mut bytes, image::ImageFormat::Png)?;
    atomic(path, &bytes.into_inner())
}
type Variant<'a> = (&'a Project, &'a crate::queue::Output);
/// Differences are a small sorted set of half-open intervals. Inactive
/// text and caption changes do not invalidate an entire shared long shot.
/// A different asset set, nested definition or structural change is kept
/// separate. No timeline pass compares serialized clips or masks.
fn differences((a, x): Variant<'_>, (b, y): Variant<'_>) -> Vec<(i64, i64)> {
    let all = || vec![(0, i64::MAX)];
    if x.scene != y.scene
        || x.scene.is_empty()
        || a.clips.len() != b.clips.len()
        || x.layers.len() != a.clips.len()
        || y.layers.len() != b.clips.len()
    {
        return all();
    }
    let mut spans = Vec::new();
    for ((l, r), (lhs, rhs)) in a
        .clips
        .iter()
        .zip(&b.clips)
        .zip(x.layers.iter().zip(&y.layers))
    {
        if lhs == rhs || l.kind == "audio" && r.kind == "audio" {
            continue;
        }
        if l.id != r.id || l.kind != r.kind || !l.lettering() || !r.lettering() {
            return all();
        }
        spans.push((l.start.min(r.start), l.end().max(r.end())));
    }
    spans.sort_unstable();
    let mut merged = Vec::<(i64, i64)>::new();
    for (s, e) in spans {
        if let Some(q) = merged.last_mut()
            && q.1 >= s
        {
            q.1 = q.1.max(e)
        } else {
            merged.push((s, e))
        }
    }
    merged
}
/// Bounded lockstep encoders. Each sink owns the normal export lifecycle and
/// muxer. Closing an individual channel cannot truncate a surviving sibling.
fn parallel(
    ps: &[Variant<'_>],
    encoding: Encoding,
    cancel: &AtomicBool,
    mut cb: impl FnMut(f64),
) -> (Vec<Result<Value>>, Value) {
    std::thread::scope(|scope| {
        let mut ports = vec![];
        let mut jobs = vec![];
        for &(p, output) in ps {
            let (tx, rx) = std::sync::mpsc::sync_channel(1);
            ports.push(tx);
            jobs.push(scope.spawn(move || {
                stream(
                    p,
                    Sink::Version(output),
                    encoding,
                    Delivery {
                        range: [0, p.duration()],
                        replace: false,
                    },
                    cancel,
                    |_| {},
                    move |_| rx.recv().context("渲染中断")?,
                )
            }));
        }
        let projects = ps.iter().map(|t| t.0).collect::<Vec<_>>();
        let changes = ps
            .iter()
            .enumerate()
            .map(|(i, &v)| {
                ps[..i]
                    .iter()
                    .map(|&u| differences(u, v))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        if std::env::var_os("FRAMEWEFT_PROFILE").is_some() {
            for (i, v) in changes.iter().enumerate().skip(1) {
                let diff = v[0]
                    .iter()
                    .map(|&(s, e)| e - s)
                    .sum::<i64>()
                    .min(projects[i].duration());
                eprintln!(
                    "variant {i} vs first: {diff} distinct frames, same inputs {}, {} changed layers",
                    ps[0].1.scene == ps[i].1.scene,
                    ps[0]
                        .1
                        .layers
                        .iter()
                        .zip(&ps[i].1.layers)
                        .filter(|(a, b)| a != b)
                        .count()
                )
            }
        }
        let stats = std::thread::scope(|workers| -> Result<Value> {
            let mut sinks = vec![];
            let mut replies = vec![];
            let mut handles = vec![];
            let n = projects[0].duration();
            let p = projects[0];
            // The source advances once in presentation order. Auxiliary cursors and
            // per-frame masks stay private. Limit the pipeline for UHD or large rigs.
            let ceiling = if p.managed()
                || p.width as u64 * p.height as u64 > 2400000
                || p.clips.iter().any(|c| {
                    c.lift.is_some()
                        || c.plane.is_some()
                        || (p.width > 1920 && c.slot.as_ref().is_some_and(|s| s.bottom.is_some()))
                }) {
                1
            } else {
                4
            };
            let count = std::env::var("FRAMEWEFT_LANES")
                .ok()
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get() / 9))
                .clamp(1, ceiling);
            for _ in 0..count {
                let (tx, rx) = std::sync::mpsc::sync_channel(1);
                let (out, back) = std::sync::mpsc::sync_channel(0);
                sinks.push(tx);
                replies.push(back);
                let all = &projects;
                let diff = &changes;
                handles.push(workers.spawn(move || {
                    let mut r = Renderer::linear();
                    let mut shared = 0u64;
                    for (t, base) in rx {
                        r.batch_frame();
                        let mut distinct = Vec::with_capacity(all.len());
                        let mut indices = Vec::with_capacity(all.len());
                        for (i, q) in all.iter().enumerate() {
                            let parent = diff[i].iter().position(|spans| {
                                let k = spans.partition_point(|&(_, end)| end <= t);
                                spans.get(k).is_none_or(|&(s, _)| t < s)
                            });
                            if let Some(k) = parent {
                                indices.push(indices[k]);
                                shared += 1;
                            } else {
                                indices.push(distinct.len());
                                distinct.push(*q);
                            }
                        }
                        let mut images = Vec::with_capacity(distinct.len());
                        if distinct.iter().any(|p| p.managed()) {
                            for q in distinct {
                                images.push(Pixels::frame(&mut r, q, t));
                            }
                        } else {
                            r.bundle(&distinct, t, base, |_, res| {
                                images.push(res.map(Pixels::Byte))
                            });
                        }
                        let result = indices
                            .into_iter()
                            .map(|k| {
                                images[k]
                                    .as_ref()
                                    .cloned()
                                    .map_err(|e| anyhow::anyhow!("{e:#}"))
                            })
                            .collect::<Vec<_>>();
                        if out.send(result).is_err() {
                            break;
                        }
                    }
                    let mut stats = r.stats();
                    stats["sharedFrames"] = json!(shared);
                    stats
                }));
            }
            let mut media = Media::linear();
            let mut sources = 0;
            let mut decode = 0u128;
            for f in 0..n + count as i64 {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let slot = f as usize % count;
                if f < n {
                    let clock = std::time::Instant::now();
                    let base = if projects.iter().any(|p| p.managed()) {
                        None
                    } else if let Some(c) = p
                        .clips
                        .iter()
                        .find(|c| c.visual() && c.applies(f) && !c.hidden)
                    {
                        sources += 1;
                        Some((c.id.clone(), media.source(p, c, f)?))
                    } else {
                        None
                    };
                    decode += clock.elapsed().as_micros();
                    sinks[slot].send((f, base)).context("合成任务已停止")?;
                }
                if f >= count as i64 {
                    let images = replies[slot].recv().context("合成任务已停止")?;
                    let mut live = false;
                    for (tx, im) in ports.iter().zip(images) {
                        live |= tx.send(im).is_ok()
                    }
                    if !live {
                        break;
                    }
                    cb((f + 1 - count as i64) as f64 / (n + 1) as f64);
                }
            }
            drop(sinks);
            drop(replies);
            let mut stats = json!({"lanes":count,"sources":sources,"decodeUs":decode});
            for h in handles {
                let result = h.join().map_err(|_| anyhow::anyhow!("合成任务中断"))?;
                if let Some(counts) = result.as_object() {
                    for (k, v) in counts {
                        stats[k] = json!(stats[k].as_u64().unwrap_or(0) + v.as_u64().unwrap_or(0));
                    }
                }
            }
            Ok(stats)
        });
        drop(ports);
        let results = jobs
            .into_iter()
            .map(|j| {
                j.join()
                    .unwrap_or_else(|_| Err(anyhow::anyhow!("编码线程异常")))
            })
            .collect();
        (
            results,
            stats.unwrap_or_else(|e| json!({"error":e.to_string()})),
        )
    })
}
pub fn batch(
    p: &Project,
    dir: &Path,
    cancel: &AtomicBool,
    cb: impl FnMut(f64, &str),
) -> Result<Value> {
    batch_encoded(p, dir, Encoding::select(p, 18, false), cancel, cb)
}
pub fn batch_encoded(
    p: &Project,
    dir: &Path,
    encoding: Encoding,
    cancel: &AtomicBool,
    cb: impl FnMut(f64, &str),
) -> Result<Value> {
    batch_with_options(p, dir, encoding, BatchOptions::default(), cancel, cb)
}
