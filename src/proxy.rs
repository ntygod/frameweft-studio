//! Explicit, disposable short-GOP media for fast browsing. Never serialized
//! into the document or passed to analysis, audio, snapshots or encoding.
use crate::{
    media::{probe, tool},
    model::{Asset, Project, uid},
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    cmp::Reverse,
    collections::BinaryHeap,
    fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::Stdio,
    sync::atomic::{AtomicBool, Ordering},
};
pub fn home() -> PathBuf {
    std::env::var_os("FRAMEWEFT_DATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join(concat!(
                "Frameweft-",
                env!("CARGO_PKG_VERSION_MAJOR"),
                ".",
                env!("CARGO_PKG_VERSION_MINOR")
            ))
        })
}
fn path(a: &Asset) -> Option<PathBuf> {
    if a.kind != "video" || a.preview || a.signal.as_ref().is_some_and(|s| s.hdr() || s.depth > 8) {
        return None;
    }
    let source = if a.digest.is_empty() {
        // Old documents have no saved digest. Never read a multi-GB file
        // on a scrub just to check whether a proxy exists.
        crate::memo::known(&a.path)?
    } else {
        a.digest.clone()
    };
    let key = crate::memo::key(&format!(
        "pts-960-v2|{source}|{}x{}|{:?}",
        a.w, a.h, a.display_rotation
    ));
    Some(home().join("Proxies").join(format!("{key}.mp4")))
}
fn verified(file: &Path) -> bool {
    let Some(sum) = crate::memo::known(file) else {
        return false;
    };
    fs::read_to_string(file.with_extension("proof")).is_ok_and(|s| s == sum)
}
/// A matching duration does not guarantee an identical time grid. Compare
/// presentation order, allowing decode reordering and a different origin.
struct Clock {
    probe: std::process::Child,
    lines: std::io::Lines<BufReader<std::process::ChildStdout>>,
    pending: BinaryHeap<Reverse<i64>>,
    base: Option<i64>,
    done: bool,
}
impl Drop for Clock {
    fn drop(&mut self) {
        if !self.done {
            let _ = self.probe.kill();
            let _ = self.probe.wait();
        }
    }
}
impl Clock {
    fn open(file: &Path) -> Result<Self> {
        let mut probe = tool("ffprobe")
            .args([
                "-v",
                "error",
                "-protocol_whitelist",
                "file,pipe",
                "-select_streams",
                "V:0",
                "-show_packets",
                "-show_entries",
                "packet=pts_time,flags",
                "-of",
                "csv=p=0",
            ])
            .arg(file)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()?;
        let lines = BufReader::new(probe.stdout.take().context("无法读取视频时钟")?).lines();
        Ok(Self {
            probe,
            lines,
            pending: BinaryHeap::new(),
            base: None,
            done: false,
        })
    }
    fn next(&mut self) -> Result<Option<i64>> {
        while !self.done && self.pending.len() < 64 {
            if let Some(line) = self.lines.next() {
                let line = line?;
                let Some((pts, flags)) = line.split_once(',') else {
                    continue;
                };
                if flags.split(',').next().unwrap_or_default().contains('D') {
                    continue;
                }
                let t: f64 = pts.parse().context("原片缺少可靠时间戳，继续使用原片")?;
                self.pending.push(Reverse((t * 1e6).round() as i64))
            } else {
                ensure!(self.probe.wait()?.success(), "无法验证代理时钟");
                self.done = true
            }
        }
        Ok(self
            .pending
            .pop()
            .map(|Reverse(t)| t - *self.base.get_or_insert(t)))
    }
}
fn compare(input: &Path, proxy: &Path, cancel: &AtomicBool) -> Result<()> {
    let (mut a, mut b) = (Clock::open(input)?, Clock::open(proxy)?);
    let mut n = 0;
    loop {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        match (a.next()?, b.next()?) {
            (Some(x), Some(y)) if x.abs_diff(y) <= 3 => n += 1,
            (None, None) if n > 0 => return Ok(()),
            _ => bail!("第 {} 帧与原片的时间戳不一致，继续使用原片", n + 1),
        }
    }
}
fn size(a: &Asset) -> (u32, u32) {
    let r = (960. / a.w.max(a.h) as f64).min(1.);
    let even = |v: u32| ((v as f64 * r * 0.5).round() as u32 * 2).max(2);
    (even(a.w), even(a.h))
}
pub fn status(a: &Asset) -> bool {
    path(a).is_some_and(|p| verified(&p)) && a.online()
}
pub fn ready_ids(p: &Project) -> Vec<&str> {
    p.assets
        .iter()
        .filter(|a| status(a))
        .map(|a| a.id.as_str())
        .collect()
}
/// Render only a working set from Project::frame_view. Round the proxy
/// grid to even dimensions. Manual refinement always sees the original.
pub fn use_cached(p: &mut Project) -> bool {
    if let Some(draft) = preview(p) {
        *p = draft;
        true
    } else {
        false
    }
}
/// The common case has no proxies. Do not clone the active project and
/// its editable keyframes merely to discover that fact on every scrub.
pub fn preview(p: &Project) -> Option<Project> {
    if p.master.ten()
        || p.clips.iter().any(|c| {
            c.nested()
                || !c.parent.is_empty()
                || c.touch.is_some()
                || c.rig.is_some()
                || c.slot.is_some()
                || c.cue.is_some()
                || matches!(c.kind.as_str(), "patch" | "cutout")
        })
    {
        return None;
    }
    let mut draft = None;
    for (i, a) in p.assets.iter().enumerate() {
        if let Some(file) = path(a)
            && verified(&file)
            && a.online()
        {
            let (w, h) = size(a);
            let a = &mut draft.get_or_insert_with(|| p.clone()).assets[i];
            a.display_rotation = None;
            a.w = w;
            a.h = h;
            a.path = file;
            // Keep clip identity (camera, animation, associations). The decoder
            // and renderer already key their working sets by asset path.
            a.preview = true;
            a.digest.clear();
        }
    }
    draft
}
pub fn make(a: &Asset, cancel: &AtomicBool, mut progress: impl FnMut(f64)) -> Result<Value> {
    ensure!(a.kind == "video", "只可为视频建立代理");
    let check = || -> Result<()> {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        Ok(())
    };
    let mark = crate::memo::identity(&a.path)?;
    crate::memo::file(&a.path, check)?;
    a.require_original()?;
    let dest = path(a).context("高位深和 HDR 片段保持原片精度，不生成 8 位代理")?;
    let (w, h) = size(a);
    let result = |reused: bool| json!({"id":a.id,"width":w,"height":h,"cached":reused,"file":dest,"bytes":dest.metadata().map(|m|m.len()).unwrap_or_default()});
    if verified(&dest) {
        progress(1.);
        return Ok(result(true));
    }
    fs::create_dir_all(dest.parent().unwrap())?;
    let tmp = dest.with_extension(format!("{}.tmp.mp4", uid()));
    let build = (|| -> Result<()> {
        let mut child = tool("ffmpeg")
            .args([
                "-nostdin",
                "-nostats",
                "-progress",
                "pipe:1",
                "-stats_period",
                "0.20",
                "-threads",
                "4",
                "-protocol_whitelist",
                "file,pipe",
                "-i",
            ])
            .arg(&a.path)
            .args([
                "-map",
                "0:V:0",
                "-an",
                "-sn",
                "-dn",
                "-filter_threads",
                "2",
                "-vf",
                &format!("setpts=PTS-STARTPTS,scale={w}:{h}:flags=bicubic,setsar=1"),
                "-fps_mode",
                "passthrough",
                "-enc_time_base:v",
                "demux",
                "-map_metadata",
                "-1",
                "-c:v",
                "libx264",
                "-preset",
                "veryfast",
                "-pix_fmt",
                "yuv420p",
                "-crf",
                "16",
                "-g",
                "6",
                "-bf",
                "0",
                "-threads",
                "4",
            ])
            .arg(&tmp)
            .stderr(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()?;
        let output = child.stdout.take().context("无法读取代理进度")?;
        for line in BufReader::new(output).lines() {
            if cancel.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                bail!("已取消")
            }
            if let Ok(line) = line
                && let Some(time) = line.strip_prefix("out_time_us=")
                && let Ok(us) = time.parse::<f64>()
            {
                progress((us / 1e6 / a.seconds).clamp(0., 0.95));
            }
        }
        ensure!(
            child.wait()?.success(),
            "生成失败，请检查原片和可用磁盘空间"
        );
        let info = probe(&tmp)?;
        ensure!(
            (info.w, info.h) == (w, h)
                && (info.seconds - a.seconds).abs() < (2. / a.rate.max(1.)).max(0.08),
            "代理时长或尺寸不匹配，仍使用原片"
        );
        ensure!(
            path(a).as_ref() == Some(&dest),
            "生成期间原片已变化，请重新生成"
        );
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        progress(0.96);
        compare(&a.path, &tmp, cancel)?;
        let sum = crate::memo::file(&tmp, check)?;
        ensure!(
            crate::memo::identity(&a.path)? == mark,
            "生成期间原片已变化"
        );
        check()?;
        fs::rename(&tmp, &dest)?;
        crate::memo::remap(&dest, &sum)?;
        crate::model::atomic(&dest.with_extension("proof"), sum.as_bytes())?;
        progress(1.);
        Ok(())
    })();
    if build.is_err() {
        let _ = fs::remove_file(tmp);
    }
    build?;
    Ok(result(false))
}
