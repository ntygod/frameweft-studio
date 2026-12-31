#![windows_subsystem = "windows"]
use anyhow::{Context, Result, bail, ensure};
use frameweft::{
    api::*, encode::*, localize::*, media::*, model::*, queue::queue, render::Renderer, speech::*,
    vision::*,
};
use serde_json::{Value, json};
use std::{
    fs,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder},
    window::{Icon, WindowBuilder},
};
use wry::{DragDropEvent, NewWindowResponse, WebContext, WebViewBuilder, http::Response};

use frameweft::proxy::home;
fn type_sample() -> PathBuf {
    root().join("sample").join("潮汐图志").join("潮汐图志.fw")
}
fn motion_sample() -> PathBuf {
    root().join("sample").join("逐浪").join("逐浪.fw")
}
fn sample() -> PathBuf {
    root().join("sample").join("向海而行.fw")
}
mod recovery;
#[path = "desktop/appearance.rs"]
mod appearance;
#[path = "desktop/edit.rs"]
mod edit;
#[path = "desktop/export.rs"]
mod export;
#[path="desktop/recut.rs"]
mod recut;
#[path="desktop/handoff.rs"]
mod handoff;
fn launch(flag: &str) -> Option<PathBuf> {
    let mut args = std::env::args_os().skip(2);
    while let Some(k) = args.next() {
        let path = args.next()?;
        if k == flag {
            return Some(path.into());
        }
    }
    None
}
#[path="desktop/frame_time.rs"]
mod frame_time;
use frame_time::FrameTrace;
fn collab_sample() -> PathBuf {
    root().join("sample").join("逐浪").join("审阅起点.fw")
}
fn coast_sample(file: &str) -> PathBuf {
    root().join("sample").join("海岸手记").join(file)
}
fn prism_sample(file: &str) -> PathBuf {
    root().join("sample").join("流光").join(file)
}
fn examples() -> [PathBuf; 14] {
    [
        sample(),
        motion_sample(),
        type_sample(),
        collab_sample(),
        coast_sample("scene.fw"),
        coast_sample("headlines.fw"),
        coast_sample("mixed.fw"),
        coast_sample("recut.fw"),
        coast_sample("replaced.fw"),
        coast_sample("agent.fw"),
        prism_sample("scene.fw"),
        prism_sample("moved.fw"),
        prism_sample("sail.fw"),
        prism_sample("pier.fw"),
    ]
}
fn built_in(path: &std::path::Path) -> bool {
    // Command-line opens may be relative to the launch directory.
    let full = std::path::absolute(path);
    let path = full.as_deref().unwrap_or(path);
    examples().iter().any(|s| {
        s == path
            || s.to_string_lossy()
                .eq_ignore_ascii_case(&path.to_string_lossy())
    })
}
struct ReviewView {
    ids: Vec<String>,
    lang: String,
    before: Option<Arc<Project>>,
    after: Arc<Project>,
}
struct ReviewState {
    token: String,
    original: Project,
    base: Project,
    draft: frameweft::review::Proposal,
    path: PathBuf,
    demo: bool,
    revision: String,
    duration: i64,
    draw: Mutex<Renderer>,
    cache: Mutex<Option<ReviewView>>,
    stamps: Vec<(u64, std::time::SystemTime)>,
}
fn stamps(p: &Project) -> Result<Vec<(u64, std::time::SystemTime)>> {
    p.assets
        .iter()
        .map(|a| {
            let m = fs::metadata(&a.path).context("素材缺失。请关闭审阅并重新定位")?;
            Ok((m.len(), m.modified()?))
        })
        .collect()
}
impl Studio {
    fn review(
        &self,
        mut e: std::sync::MutexGuard<'_, Editor>,
        op: &str,
        v: &Value,
    ) -> Result<Data> {
        use frameweft::review::*;
        if op == "reviewClose" {
            if e.review.as_ref().is_some_and(|s| v["token"] == s.token) {
                e.review = None;
            }
            return reply(Value::Null);
        }
        let coast = v["source"] == "coast";
        let demo = coast || v["source"] == "demo";
        ensure!(
            !e.dirty() || (!demo && e.file.is_some()),
            "请保留未保存的工程，再切换审阅示例"
        );
        if op == "reviewStart" {
            ensure!(e.review.is_none(), "请先关闭正在审阅的提案");
            let path = if coast {
                coast_sample("scene.fw")
            } else if demo {
                collab_sample()
            } else if let Some(ref s) = e.file {
                s.clone()
            } else if e.demo {
                examples()
                    .into_iter()
                    .find(|s| Project::load(s).is_ok_and(|p| p.revision == e.h.p.revision))
                    .context("请先打开生成提案时使用的工程")?
            } else {
                bail!("请先保存或打开作为基准的 .fw 工程")
            };
            let file = if coast {
                coast_sample("review.fwp")
            } else if demo {
                path.with_file_name("寻潮.fwp")
            } else if let Some(s) = v["drop"].as_str() {
                let f = PathBuf::from(s);
                ensure!(ext(&f) == "fwp", "请拖入 .fwp 文件");
                f
            } else {
                let dialog = rfd::FileDialog::new();
                let Some(selected) = (if v["source"] == "compare" {
                    dialog
                        .set_title("选择候选工程")
                        .add_filter("候选工程", &["fw"])
                        .pick_file()
                } else {
                    dialog
                        .set_title("打开修改提案")
                        .add_filter("修改提案", &["fwp"])
                        .pick_file()
                }) else {
                    return reply(Value::Null);
                };
                selected
            };
            let file = canonical(&file)?;
            let base = load_project(&path)?;
            self.job.set(0.1, "核对基准和素材");
            let draft = self.job.work(|| {
                check_disk(&base, &path)?;
                self.job.set(0.2, "正在校验项目与素材内容");
                let stop = &self.job.cancel;
                let r = if ext(&file) == "fw" && v["source"] == "compare" {
                    let candidate = load_project(&file)?;
                    Proposal::compare(
                        &base,
                        &candidate,
                        "比较当前工程与所选的候选版本",
                        Base::capture(&base, stop)?,
                    )?
                } else {
                    ensure!(ext(&file) == "fwp", "请选择 .fwp 提案");
                    Proposal::open(
                        &base,
                        read_json(file.to_str().context("无法识别路径")?)?,
                        stop,
                    )?
                };
                ensure!(!stop.load(Ordering::Relaxed), "已取消");
                Ok(r)
            })?;
            let mut data = draft.summary(&base)?;
            let original = base;
            let base = if demo {
                original.clone()
            } else {
                e.h.p.clone()
            };
            let selection =
                frameweft::review::reconcile::select(&original, &base, &draft.groups, None, None)?;
            data["merged"] = json!(selection.rows);
            data["modified"] = (original.revision != base.revision).into();
            data["duration"] = json!(base.duration().max(data["duration"].as_i64().unwrap_or(1)));
            let token = uid();
            data["token"] = json!(token);
            data["demo"] = json!(demo);
            if demo {
                data["demoFrame"] = json!(if coast { 14 } else { 24 });
            }
            data["source"] = json!(file.file_name().unwrap_or_default().to_string_lossy());
            let snapshot = stamps(&base)?;
            e.review = Some(Arc::new(ReviewState {
                token,
                original,
                base,
                draft,
                path,
                demo,
                revision: e.h.p.revision.clone(),
                duration: data["duration"].as_i64().unwrap_or(1),
                draw: Default::default(),
                cache: Default::default(),
                stamps: snapshot,
            }));
            return reply(data);
        }
        let s = e.review.clone().context("提案已关闭，请重新打开")?;
        ensure!(
            v["token"] == s.token && e.h.p.revision == s.revision,
            "工程或提案已变化，请重新开始审阅"
        );
        ensure!(
            s.stamps == stamps(&s.base)?,
            "素材在审阅期间发生变化。请关闭并重新打开提案以验证内容。"
        );
        let ids: Vec<String> = serde_json::from_value(v["groups"].clone())?;

        if op == "reviewFrame" || op == "reviewSound" {
            // This immutable proposal owns its own renderer. Do not serialize
            // audition, video seeks and the entire editor behind one guard.
            drop(e);
            let lang = frameweft::dub::locale(v["locale"].as_str().unwrap_or("source"))?;
            let (before, next) = {
                let mut cache = s.cache.lock().unwrap();
                if cache
                    .as_ref()
                    .is_none_or(|old| old.ids != ids || old.lang != lang)
                {
                    let project = frameweft::review::reconcile::select(
                        &s.original,
                        &s.base,
                        &s.draft.groups,
                        Some(&ids),
                        None,
                    )?
                    .project;
                    let (before, after) = if lang == frameweft::dub::MASTER {
                        (None, project)
                    } else {
                        (
                            Some(Arc::new(frameweft::dub::audition_project(&s.base, &lang))),
                            frameweft::dub::audition_project(&project, &lang),
                        )
                    };
                    *cache = Some(ReviewView {
                        ids: ids.clone(),
                        lang,
                        before,
                        after: Arc::new(after),
                    });
                }
                let view = cache.as_ref().unwrap();
                (view.before.clone(), view.after.clone())
            };
            let baseline = before.as_deref().unwrap_or(&s.base);
            let t = num(v, "t", -1);
            ensure!((0..s.duration).contains(&t), "时间超出提案");
            if op == "reviewSound" {
                let project = if v["after"] == true {
                    next.as_ref()
                } else {
                    baseline
                };
                return Ok((
                    "application/octet-stream",
                    if t < project.duration() {
                        sound(project, t)?
                    } else {
                        vec![]
                    },
                ));
            }
            let mut draw = s.draw.lock().unwrap();
            let max_side = if v["detail"] == true { 1920. } else { 1100. };
            let ratio = (max_side / s.base.width.max(s.base.height) as f64).min(1.);
            let w = (s.base.width as f64 * ratio).round().max(1.) as u32;
            let h = (s.base.height as f64 * ratio).round().max(1.) as u32;
            let mut at = |project: &Project| -> Result<image::RgbaImage> {
                draw.display_frame(&project.frame_view(t), t, false, w, h)
            };
            let before = at(baseline)?;
            let next = (!ids.is_empty()).then(|| at(&next)).transpose()?;
            let after = next.as_ref().unwrap_or(&before);
            let n = before.len();
            let both = DisplayMap::bytes(v, "capacity", 0) >= 2 * n
                && self.display.send(before.as_raw(), 0, n)
                && self.display.send(after.as_raw(), n, n);
            let mut buf = Vec::with_capacity(if both { 8 } else { 8 + 2 * n });
            buf.extend(w.to_le_bytes());
            buf.extend(h.to_le_bytes());
            if !both {
                buf.extend_from_slice(before.as_raw());
                buf.extend_from_slice(after.as_raw());
            }
            return Ok(("application/octet-stream", buf));
        }
        ensure!(
            op == "reviewAdopt" && !ids.is_empty(),
            "请先勾选要采纳的修改"
        );
        check_disk(&s.original, &s.path)?;
        let next = self.job.work(|| {
            s.draft.base.check(&s.original, &self.job.cancel)?;
            check_disk(&s.original, &s.path)?;
            let selected = frameweft::review::reconcile::select(
                &s.original,
                &s.base,
                &s.draft.groups,
                Some(&ids),
                None,
            )?
            .project;
            ensure!(
                !self.job.cancel.load(Ordering::Relaxed),
                "已取消核对，工程未改变"
            );
            Ok(selected)
        })?;
        let id = v["focus"].as_str().unwrap_or("");
        if s.demo {
            *e = Editor::new(s.base.clone(), None, true)
        }
        e.change(next, "")?;
        self.assistant.reset();
        e.review = None;
        if s.demo {
            e.file = None;
        }
        e.demo = false;
        e.needs_copy = true;
        *self.draw.lock().unwrap() = Renderer::default();
        reply(e.state(id, &Value::Null))
    }
}

/// A single writer for this editor's recovery file. A burst of keystrokes
/// keeps only the newest revision; explicit save/discard fences the writer.
#[derive(Default)]
struct RecoveryWriter {
    latest: Mutex<Option<(std::sync::Weak<Project>, Option<recovery::Origin>)>>,
    running: AtomicBool,
    io: Mutex<()>,
    error: Mutex<Option<String>>,
}
fn recovery_writer() -> &'static RecoveryWriter {
    static WRITER: std::sync::OnceLock<RecoveryWriter> = std::sync::OnceLock::new();
    WRITER.get_or_init(Default::default)
}
impl RecoveryWriter {
    fn clear(&self) {
        let _io = self.io.lock().unwrap();
        self.latest.lock().unwrap().take();
        self.error.lock().unwrap().take();
        recovery::clear();
    }
    fn submit(&'static self, p: &Arc<Project>, disk: Option<&frameweft::review::DiskMark>) {
        let mut pending = self.latest.lock().unwrap();
        *pending = Some((Arc::downgrade(p), disk.and_then(recovery::Origin::from_disk)));
        if !self.running.swap(true, Ordering::SeqCst) {
            thread::spawn(move || {
                loop {
                    thread::sleep(std::time::Duration::from_millis(160));
                    let _io = self.io.lock().unwrap();
                    let (item, origin) = {
                        let mut latest = self.latest.lock().unwrap();
                        let Some(item) = latest.take() else {
                            self.running.store(false, Ordering::SeqCst);
                            return;
                        };
                        item
                    };
                    if let Some(p) = item.upgrade() {
                        *self.error.lock().unwrap() = recovery::save(&p, origin)
                            .err()
                            .map(|e| format!("自动恢复副本写入失败 · {e}"));
                    }
                }
            });
        }
    }
}

struct Editor {
    decision: Option<frameweft::review::desk::Decision>,
    pending_media: Option<(String, String, Asset)>,
    epoch: String,
    // Undo can restore a previously seen revision within the same document.
    edit_turn: u64,
    review: Option<Arc<ReviewState>>,
    needs_copy: bool,
    h: History,
    file: Option<PathBuf>,
    /// What `file` held when this editor last read or wrote it.
    disk: Option<frameweft::review::DiskMark>,
    demo: bool,
    notice: String,
}
impl Editor {
    fn new(p: Project, file: Option<PathBuf>, demo: bool) -> Self {
        let collected = file.as_deref().is_some_and(frameweft::collect::is_copy);
        let h = History::new(p);
        let disk = file
            .as_deref()
            .and_then(|f| frameweft::review::DiskMark::read(f, h.snapshot()).ok());
        Self {
            pending_media: None,
            decision: None,
            review: None,
            epoch: uid(),
            edit_turn: 0,
            needs_copy: collected,
            h,
            file,
            disk,
            demo,
            notice: if collected { "交接副本 · 编辑后将另存新工程".into() } else { String::new() },
        }
    }
    fn dirty(&self) -> bool {
        self.h.p.revision != self.h.saved
    }
    /// Whether `file` still holds what this editor last read or wrote. Edits
    /// kept in memory do not count, and a project that was never saved has
    /// nothing on disk to keep. Revisions are not compared.
    fn disk_state(&self) -> std::result::Result<(), String> {
        let Some(path) = &self.file else {
            return Ok(());
        };
        let mark = self.disk.as_ref().filter(|d| d.path() == path.as_path());
        match mark.map(|d| d.unchanged()) {
            Some(Ok(true)) => Ok(()),
            Some(Ok(false)) => Err("磁盘上的工程已被其他程序修改".into()),
            Some(Err(e)) => Err(format!("无法核对磁盘上的工程（{e:#}）")),
            None => Err("无法核对磁盘上的工程".into()),
        }
    }
    fn state(&self, id: &str, view: &Value) -> Value {
        // The WebView may retain immutable trajectories from an exact history
        // entry. Missing/evicted snapshots and other documents get a full reply.
        let previous = (view["epoch"] == self.epoch)
            .then(|| {
                std::iter::once(&self.h.p)
                    .chain(self.h.past.iter().rev())
                    .chain(self.h.future.iter().rev())
                    .find(|s| view["revision"] == s.revision)
            })
            .flatten();
        let old: std::collections::HashMap<_, _> = previous
            .into_iter()
            .flat_map(|s| s.clips.iter())
            .filter(|c| {
                c.len > 0
                    && (c.rig.is_some()
                        || c.plane.is_some()
                        || c.type_track.is_some()
                        || c.motion.len() >= 64)
            })
            .map(|c| (c.id.as_str(), c))
            .collect();
        fn shared<T>(a: &Option<Arc<T>>, b: &Option<Arc<T>>) -> bool {
            a.as_ref()
                .zip(b.as_ref())
                .is_some_and(|(a, b)| Arc::ptr_eq(a, b))
        }
        let mut keep = Vec::new();
        let mut tracks = false;
        let mut missing = vec![];
        let mut verify = vec![];
        for a in &self.h.p.assets {
            match a.presence() {
                Some(false) => missing.push(&a.id),
                None => verify.push(&a.id),
                Some(true) => (),
            }
        }
        // Keep the editable mattes and compressed outlines on the Rust side.
        // The inspector receives only frame metadata and asks for alpha on demand.
        let mut p = self.h.p.clone();
        p.speech_task = None;
        let catalogs = p
            .clips
            .iter_mut()
            .map(|c| c.catalog.take().is_some())
            .collect::<Vec<_>>();
        let mut planes = vec![];
        let mut motions = vec![];
        for (i, c) in p.clips.iter_mut().enumerate() {
            c.placed = None;
            c.matte = None;
            if c.len == 0 {
                c.plane = None;
                c.rig = None;
                c.motion.clear();
                c.type_track = None;
                continue;
            }
            tracks |= c.rig.is_some()
                || c.plane.is_some()
                || c.type_track.is_some()
                || c.motion.len() >= 64;
            let mut same_plane = false;
            if let Some(a) = old.get(c.id.as_str()) {
                let mut fields = vec![];
                if c.raw_motion == a.raw_motion && shared(&c.rig, &a.rig) {
                    c.rig = None;
                    fields.push("rig")
                }
                if shared(&c.type_track, &a.type_track) {
                    c.type_track = None;
                    fields.push("typeTrack")
                }
                if c.motion.len() >= 64 && c.motion == a.motion {
                    c.motion.clear();
                    fields.push("motion")
                }
                if shared(&c.plane, &a.plane) {
                    same_plane = true;
                    fields.push("corners")
                }
                if !fields.is_empty() {
                    keep.push(json!([c.id, fields]));
                }
            }
            if let Some(a) = c.plane.take() {
                planes.push((i, a, same_plane));
            }
            if let Some(r) = c.rig.take() {
                motions.push((i, r));
            }
        }
        let lifts: Vec<_> = p.clips.iter_mut().map(|c| c.lift.take()).collect();
        for c in &mut p.clips {
            c.touch = None;
            c.ink_support = None;
            c.shield = None;
            c.exclusions.clear();
            c.cue = None;
            c.camera = None;
            c.cube = None;
            c.script = None;
            if let Some(s) = &mut c.slot {
                s.omit_pixels();
            }
        }
        p.reels.clear();
        let mut model = json!(p);
        model["levels"] = self.h.p.nav_info();
        model["duration"] = json!(self.h.p.duration());
        model["managed"] = json!(self.h.p.managed());
        for (i, c) in self.h.p.clips.iter().enumerate() {
            if c.matte.is_some() {
                model["clips"][i]["matte"] = true.into();
            }
            if c.nested()
                && let Ok(info) = self.h.p.reel_info(c)
            {
                model["clips"][i]["inside"] = info;
            }
            if c.warp.is_some() {
                model["clips"][i]["sections"] = json!(c.clock_sections());
                model["clips"][i]["sourceWindow"] = json!(c.bounds());
                // The same source sample can be revisited or skipped.
                // Expose timeline spans from the native clock for these
                // layers. Planes already include this data in their report.
                if c.rig.is_some() {
                    model["clips"][i]["motionReport"] =
                        json!(frameweft::motion::report(c, false).ok());
                } else if c.type_track.is_some() {
                    model["clips"][i]["motionReport"] =
                        json!(frameweft::inscription::report(c, false).ok());
                }
            }
            if c.object_kind() != c.kind {
                model["clips"][i]["objectKind"] = c.object_kind().into();
            }
            if let Some(s) = &c.slot && !s.ink.is_empty() {
                model["clips"][i]["inkReferences"] = json!(s.ink.iter()
                    .map(|r| [r.start,r.end,r.reference]).collect::<Vec<_>>());
            }
            if let Some(info) = frameweft::retouch::reveal_state(c) {
                model["clips"][i]["reveal"] = info;
            }
            if c.binding.is_some() && c.warp.is_some() {
                model["clips"][i]["visits"] = json!(c.visible_ranges());
            }
            if c.rig.is_some() || c.plane.is_some() || c.type_track.is_some() || !c.coverage.is_empty() {
                let spans = c.observed_ranges();
                if spans != [[c.start, c.end()]] {
                    model["clips"][i]["observations"] = json!(spans);
                }
            }
        }
        // A localized source preview may be downscaled. Numeric masks always
        // refer to the same working raster as the native compositor.
        for (i, a) in p.assets.iter().enumerate().filter(|(_, a)| a.w > 0 && a.h > 0) {
            model["assets"][i]["working"] = json!(fit(&p, a))
        }
        for (i, c) in self.h.p.clips.iter().enumerate() {
            if c.camera.is_some() {
                model["clips"][i]["camera"] = frameweft::framing::brief(c, c.start)
            }
            if c.cue.is_some() {
                model["clips"][i]["cue"] = frameweft::cue::brief(c)
            }
            if frameweft::shield::supported(c) || c.shield.is_some() {
                model["clips"][i]["shield"] = frameweft::shield::summary(&self.h.p, c)
            }
            if c.touch.is_some() {
                model["clips"][i]["retouch"] = frameweft::touch::summary(c)
            }
            if let Some(l) = &c.cube {
                model["clips"][i]["lutName"] = json!(l.name)
            }
        }
        if self
            .h
            .p
            .clips
            .iter()
            .any(|c| c.script.as_ref().is_some_and(|s| !s.takes.is_empty()))
        {
            model["dubbed"] = true.into()
        }
        for (i, c) in self.h.p.clips.iter().enumerate() {
            if c.len == 0 {
                continue;
            }
            if c.slot.as_ref().is_some_and(|s| s.raw_style.is_some()) {
                model["clips"][i]["usesOriginal"] = frameweft::template::original_word(c).into();
            }
            if !c.captured()
                && let Some(solid) = c.slot.as_ref().and_then(|s| s.rectangular())
            {
                model["clips"][i]["slot"]["solid"] = json!(solid)
            }
            if let Some(a) = c.slot.as_ref().and_then(|s| s.transfer.as_ref()) {
                model["clips"][i]["slot"]["transmission"] = json!(a.peak());
                if let Some(layer) = c.slot.as_ref().and_then(|s| s.recovered()) {
                    model["clips"][i]["slot"]["recovered"] = layer.report();
                }
            }
            if c.slot.as_ref().is_some_and(|s| s.bottom.is_some()) {
                model["clips"][i]["slot"]["detached"] = json!(true)
            }
        }
        for (i, has) in catalogs.into_iter().enumerate() {
            if has {
                model["clips"][i]["catalog"] = json!(true)
            }
        }
        for (i, a) in lifts.iter().enumerate() {
            if let Some(l) = a {
                model["clips"][i]["lift"] = l.brief(&self.h.p.clips[i]);
            }
        }
        for (i, a, same_plane) in planes {
            model["clips"][i]["plane"] = appearance::plane(&self.h.p.clips[i], &a, same_plane);
        }
        for (i, r) in motions {
            let shapes = r
                .shapes
                .iter()
                .map(|s| json!({"id":s.id,"f":s.f}))
                .collect::<Vec<_>>();
            let frames=r.frames.iter().map(|h|json!({"f":h.f,"score":h.score,"angle":h.angle,"scale":h.scale,"outline":h.outline.is_some(),"soft":h.soft.is_some(),"guided":h.soft.as_ref().is_some_and(|m|m.guided>0),"paired":h.soft.as_ref().is_some_and(|m|m.paired),"rect":h.selection(p.clips[i].raw_motion)})).collect::<Vec<_>>();
            model["clips"][i]["rig"] = json!({"keys":r.keys,"shapes":shapes,"frames":frames,"adaptive":r.roto,"videoMatte":r.frames.iter().any(|h|h.soft.is_some())});
        }
        // Only layers that occupy timeline space are sent to the canvas.
        if let Some(rows) = model["clips"].as_array_mut() {
            rows.retain(|x| x["len"] != 0);
        }
        json!({"p":model,"tracks":tracks,"retainTracks":keep,"epoch":self.epoch,"editTurn":self.edit_turn,"path":self.file,"dirty":self.dirty(),"canUndo":!self.h.past.is_empty(),
            "canRedo":!self.h.future.is_empty(),"id":id,"demo":self.demo,"missing":missing,"verify":verify,
            "notice":self.notice,"params":params(&self.h.p)})
    }

    /// No track, ordering or lifetime change. Keep all trajectory, matte,
    /// version and catalog data out of property responses.
    fn delta(&self, base: &Value, eff: &frameweft::action::Effect) -> Result<Value> {
        let c = self.h.p.clip(&eff.id)?;
        let mut values = json!({});
        if c.slot.as_ref().is_some_and(|s| s.raw_style.is_some()) {
            values["usesOriginal"] = frameweft::template::original_word(c).into();
        }
        for k in &eff.fields {
            if k == "console" {
                continue;
            }
            if k == "typeset" || k == "text" {
                values["typeset"] = json!(c.typeset);
                if k == "typeset" {
                    continue;
                }
            }
            if k == "strip" {
                values[k] = json!(c.strip);
                continue;
            }
            if k == "alignment" {
                values[k] = json!(c.alignment);
                continue;
            }
            if k == "grade" {
                values["grade"] = json!(c.grade);
                values["keys"] = json!(c.keys);
                values["lutName"] = json!(c.cube.as_ref().map(|x| &x.name));
            } else if k != "keys" {
                values[k] = frameweft::properties::read(c, k).context("无法读取属性")?
            }
        }
        if eff
            .fields
            .iter()
            .any(|k| k == "keys" || PROPS.contains(&k.as_str()))
        {
            values["keys"] = json!(c.keys)
        }
        let mut result = json!({"base":base,"revision":self.h.p.revision,"id":eff.id,"delta":values,"affected":eff.affected,
         "dirty":self.dirty(),"canUndo":!self.h.past.is_empty(),"canRedo":false,"notice":self.notice});
        if eff.fields.iter().any(|k| k == "console") {
            result["console"] = json!(self.h.p.console)
        }
        if eff
            .fields
            .iter()
            .any(|k| matches!(k.as_str(), "param" | "text" | "color" | "hidden"))
            && (!c.param.is_empty() || c.slot.is_some() || eff.fields.iter().any(|k| k == "param"))
        {
            result["params"] = json!(params(&self.h.p));
        }
        Ok(result)
    }

    fn autosave(&mut self) {
        let writer = recovery_writer();
        if self.dirty() {
            writer.submit(&self.h.snapshot(), self.disk.as_ref());
            if let Some(error) = writer.error.lock().unwrap().take() {
                self.notice = error
            }
        } else {
            writer.clear()
        }
    }
    fn change(&mut self, draft: Project, group: &str) -> Result<()> {
        self.h.commit(draft, group)?;
        self.autosave();
        Ok(())
    }
    fn save(&mut self, save_as: bool) -> Result<bool> {
        let path = if !self.needs_copy && !save_as && self.file.is_some() {
            self.file.clone()
        } else {
            rfd::FileDialog::new()
                .set_title("保存工程")
                .add_filter("Frameweft", &["fw"])
                .set_file_name(format!("{}.fw", self.h.p.name))
                .save_file()
        };
        if let Some(path) = path {
            ensure!(!built_in(&path), "请另存一份，保留示例原件");
            if self.file.as_ref() == Some(&path) && path.is_file() && !save_as {
                // Another writer may keep the revision, so compare the file
                // itself with what this editor last read or wrote.
                if let Err(why) = self.disk_state() {
                    bail!("{why}，未保存。请另存工程或重新打开");
                }
            }
            if self.needs_copy {
                ensure!(!path.exists(), "请使用新文件名保存副本，保留原有工程。");
            }
            self.h.p.save(&path)?;
            self.disk = frameweft::review::DiskMark::read(&path, self.h.snapshot()).ok();
            self.needs_copy = false;
            self.h.saved = self.h.p.revision.clone();
            self.file = Some(path);
            self.demo = false;
            self.autosave();
            Ok(true)
        } else {
            Ok(false)
        }
    }
}
#[derive(Default)]
struct Job {
    pause: AtomicBool,
    active: AtomicBool,
    cancel: AtomicBool,
    status: Mutex<(f64, String)>,
}
impl Job {
    fn set(&self, f: f64, s: &str) {
        *self.status.lock().unwrap() = (f, s.into())
    }
    fn work<T>(&self, f: impl FnOnce() -> Result<T>) -> Result<T> {
        ensure!(
            !self.active.swap(true, Ordering::SeqCst),
            "已有任务正在运行"
        );
        struct Done<'a>(&'a AtomicBool);
        impl Drop for Done<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::SeqCst)
            }
        }
        let _done = Done(&self.active);
        self.cancel.store(false, Ordering::SeqCst);
        self.pause.store(false, Ordering::SeqCst);
        self.set(0., "准备中");
        f()
    }
}
// The native owner stays in the STA. Only the mapping's byte address is
// shared with the renderer. The UI's single-flight frame pump won't start
// another write until putImageData returns. Old WebView versions use RPC.
const SURFACE_BYTES: usize = 4096 * 2160 * 4;
#[derive(Default, Clone)]
struct DisplayMap(Arc<Mutex<Option<usize>>>);
fn picture_reply(info: &Value, picture: image::RgbaImage) -> Result<Data> {
    let meta = serde_json::to_vec(info)?;
    let mut data = Vec::with_capacity(12 + meta.len() + picture.len());
    data.extend(picture.width().to_le_bytes());
    data.extend(picture.height().to_le_bytes());
    data.extend((meta.len() as u32).to_le_bytes());
    data.extend(meta);
    data.extend(picture.into_raw());
    Ok(("application/octet-stream", data))
}

struct Surface {
    mapping: DisplayMap,
    _buffer: webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2SharedBuffer,
}
impl Drop for Surface {
    fn drop(&mut self) {
        *self.mapping.0.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }
}
impl DisplayMap {
    fn create(&self, view: &wry::WebView) -> Result<Surface> {
        use webview2_com::Microsoft::Web::WebView2::Win32::*;
        use windows::core::Interface;
        use wry::WebViewExtWindows;
        let env: ICoreWebView2Environment12 = view.environment().cast()?;
        unsafe {
            let buf = env.CreateSharedBuffer(SURFACE_BYTES as u64)?;
            let web: ICoreWebView2_17 = view.controller().CoreWebView2()?.cast()?;
            let mut addr = std::ptr::null_mut();
            buf.Buffer(&mut addr)?;
            ensure!(!addr.is_null(), "共享缓冲区不可用");
            web.PostSharedBufferToScript(
                &buf,
                COREWEBVIEW2_SHARED_BUFFER_ACCESS_READ_ONLY,
                windows::core::w!(r#"{"frameweft":1}"#),
            )?;
            *self.0.lock().unwrap() = Some(addr as usize);
            Ok(Surface {
                mapping: self.clone(),
                _buffer: buf,
            })
        }
    }
    // Byte counts are not project coordinates. The coordinate parser saturates
    // at 20M, below a UHD frame, corrupting tail offsets in concurrent tools.
    fn bytes(v: &Value, key: &str, default: usize) -> usize {
        v.get(key).map_or(default, |n| {
            n.as_u64()
                .and_then(|u| usize::try_from(u).ok())
                .unwrap_or(usize::MAX)
        })
    }
    fn bitmap(&self, v: &Value, im: &image::RgbaImage, quality: u8) -> Result<Data> {
        let offset = Self::bytes(v, "imageOffset", usize::MAX);
        if offset < SURFACE_BYTES && self.send(im.as_raw(), offset, Self::bytes(v, "imageBytes", 0))
        {
            let mut info = Vec::with_capacity(8);
            info.extend(im.width().to_le_bytes());
            info.extend(im.height().to_le_bytes());
            return Ok(("application/octet-stream", info));
        }
        Ok(("image/jpeg", jpeg(im, quality)?))
    }
    fn send(&self, pixels: &[u8], offset: usize, capacity: usize) -> bool {
        if pixels.len() > capacity
            || offset > SURFACE_BYTES
            || pixels.len() > SURFACE_BYTES - offset
        {
            return false;
        }
        let map = self.0.lock().unwrap();
        let Some(addr) = *map else { return false };
        // Surface::drop takes this lock before releasing the COM mapping.
        unsafe {
            std::ptr::copy_nonoverlapping(
                pixels.as_ptr(),
                (addr as *mut u8).add(offset),
                pixels.len(),
            )
        }
        std::sync::atomic::fence(Ordering::Release);
        true
    }
}

/// The WebView needs page numbers and metadata, never the trajectory bundle.
/// A sharing ticket seals the exact prepared plan, page options and source.
struct LocalRead {
    epoch: String,
    handle: String,
    input: frameweft::dependency::Input,
    plan: Arc<Value>,
}
struct PageProof {
    token: String,
    handle: String,
    page: usize,
    detail: bool,
    overview: bool,
    pack: frameweft::reading::Sheet,
}
impl Studio {
    fn keep_read(&self, p: &Project, epoch: &str, id: &str, plan: Value) -> Result<Value> {
        let rows = plan["ops"].as_array().context("缺少字行")?;
        let ids = rows
            .iter()
            .filter(|r| r["done"] != true)
            .filter_map(|r| r["readId"].as_i64())
            .collect::<std::collections::BTreeSet<_>>();
        let done = rows
            .iter()
            .filter(|r| r["done"] == true && r["original"].as_str().is_some_and(|s| !s.is_empty()))
            .count();
        let handle = uid();
        let meta = json!({"handle":handle,"pending":ids.len(),"numbers":ids,"done":done,"count":rows.len(),"single":plan["single"],
        "t":plan["ops"][0]["t"],"start":plan["start"],"end":plan["end"],"cached":plan["cached"],"reusedReads":plan["reusedReads"],"truncated":plan["truncated"]});
        let input = frameweft::dependency::Input::of(p, id)?;
        *self.reading.lock().unwrap() = Some(LocalRead {
            epoch: epoch.to_owned(),
            handle,
            input,
            plan: Arc::new(plan),
        });
        *self.proof.lock().unwrap() = None;
        Ok(meta)
    }
    fn read_plan(&self, p: &Project, epoch: &str, id: &str, handle: &str) -> Result<Arc<Value>> {
        let guard = self.reading.lock().unwrap();
        let item = guard
            .as_ref()
            .filter(|item| item.epoch == epoch && item.handle == handle && item.input.clip == id)
            .context("待识读列表已变化，请重开文字轨道")?;
        item.input.check(p)?;
        let mut plan = item.plan.clone();
        if plan["base"] != p.revision {
            Arc::make_mut(&mut plan)["base"] = p.revision.clone().into()
        }
        Ok(plan)
    }
}
struct CanvasCheck {
    selection: frameweft::review::canvas::Selection,
    media: Vec<(u64, std::time::SystemTime)>,
    stop: AtomicBool,
    result: Mutex<Option<Value>>,
}
impl CanvasCheck {
    fn begin(p:&Project,v:&Value)->Result<Option<Arc<Self>>> {
        let Some(selection)=frameweft::review::canvas::Selection::read(p,v)? else {return Ok(None)};
        Ok(Some(Self::selected(p,selection)?))
    }
    fn selected(p:&Project,selection:frameweft::review::canvas::Selection)->Result<Arc<Self>>{
        Ok(Arc::new(Self{selection,media:stamps(p)?,stop:AtomicBool::new(false),result:Mutex::default()}))
    }
    fn current(&self,p:&Project)->Result<()> {
        ensure!(!self.stop.load(Ordering::Relaxed) && self.media==stamps(p)?, "选框或素材已变化，请重新预览");
        Ok(())
    }
}
struct FrameTrial {
    task: Option<Arc<CanvasCheck>>,
    session: String,
    epoch: String,
    id: String,
    base: String,
    project: Arc<Project>,
}
// Keep scrub and settled full-resolution canvas images separate. The weak identity covers
// undo, proposal and language snapshots without pinning a project or
// trusting a revision reused by a different file. No export reads these.
struct StillKey {
    snapshot: std::sync::Weak<Project>,
    t: i64,
    scrub: bool,
    original: bool,
    files: Vec<(u64, std::time::SystemTime)>,
}
impl StillKey {
    fn matches(&self, k: &Self) -> bool {
        self.t == k.t
            && self.scrub == k.scrub
            && self.original == k.original
            && self.snapshot.ptr_eq(&k.snapshot)
            && self.files == k.files
    }
}
#[derive(Default)]
struct Stills(std::collections::VecDeque<(StillKey, Arc<image::RgbaImage>)>);
impl Stills {
    fn find(&mut self, key: &StillKey) -> Option<Arc<image::RgbaImage>> {
        let i = self.0.iter().position(|(q, _)| q.matches(key))?;
        let entry = self.0.remove(i)?;
        let im = entry.1.clone();
        self.0.push_front(entry);
        Some(im)
    }
    fn remember(&mut self, key: StillKey, im: &Arc<image::RgbaImage>) {
        self.0
            .retain(|(q, _)| q.snapshot.strong_count() > 0 && !q.matches(&key));
        self.0.push_front((key, im.clone()));
        // Share the original 64 MiB. Keep the previous eight full-size
        // slots when there are no small images competing for that space.
        let (mut small, mut bytes) = (0, 0);
        self.0.retain(|(k, v)| {
            if !k.scrub {
                return true;
            }
            small += 1;
            if small > 16 || bytes + v.as_raw().capacity() > 32 << 20 {
                return false;
            }
            bytes += v.as_raw().capacity();
            true
        });
        let mut full = 0;
        self.0.retain(|(k, v)| {
            if k.scrub {
                return true;
            }
            full += 1;
            bytes += v.as_raw().capacity();
            full <= 8 && bytes <= 64 << 20
        });
    }
}
struct ExportDestination {
    token: String,
    epoch: String,
    base: String,
    path: PathBuf,
}
struct Studio {
    destination: Mutex<Option<ExportDestination>>,
    movie: Mutex<Option<export::Movie>>,
    task_draw: Mutex<Renderer>,
    stills: Mutex<Stills>,
    picker: Mutex<frameweft::pick::Picker>,
    version: Mutex<Option<(std::sync::Weak<Project>, Map, Arc<Project>)>>,
    framing: Mutex<Option<FrameTrial>>,
    appearance: Mutex<Option<FrameTrial>>,
    recut: Mutex<Option<recut::Session>>,
    handoff: Mutex<Option<Arc<handoff::Pair>>>,
    scan: Mutex<(String, f64)>,
    proof: Mutex<Option<PageProof>>,
    reading: Mutex<Option<LocalRead>>,
    translation: Mutex<Option<(String, String, Arc<Project>)>>,
    assistant: frameweft::assistant::Assistant,
    superseded: frameweft::av::Superseded,
    foreground: std::sync::atomic::AtomicU64,
    display: DisplayMap,
    edit: Mutex<Editor>,
    touch: Mutex<frameweft::touch::Desk>,
    mesh: Mutex<frameweft::bend::Draft>,
    mesh_view: Mutex<frameweft::render::SurfacePreview>,
    filmstrip: Mutex<Filmstrip>,
    draw: Mutex<Renderer>,
    job: Job,
}
type Data = (&'static str, Vec<u8>);
fn reply(v: Value) -> Result<Data> {
    Ok(("application/json", serde_json::to_vec(&v)?))
}
fn media_dialog() -> rfd::FileDialog {
    rfd::FileDialog::new().set_title("导入媒体").add_filter(
        "视频、音频与图片",
        &[
            "mp4", "m4v", "mkv", "mov", "avi", "ts", "m2ts", "mts", "mpg", "mpeg", "3gp", "mxf",
            "webm", "wmv", "flv", "wav", "mp3", "flac", "aac", "ogg", "m4a", "wma", "aif", "aiff",
            "opus", "jpg", "jpeg", "png", "bmp", "webp", "gif", "tif", "tiff", "avif", "heic",
        ],
    )
}
impl Studio {
    fn detail_frame(&self, v:&Value, p:&Project, t:i64, crop:Option<[u32;4]>) -> Result<Data> {
        let bound = num(v, "bound", 1160).clamp(640, 1920) as f64;
        let erase = v["erase"] == true && v["before"] != true;
        if crop.is_some() || erase {
            let [x,y,w,h] = crop.unwrap_or([0,0,p.width,p.height]);
            let image = if erase {
                self.draw.lock().unwrap().erased_frame(p,t,&text(v,"id")?)?
            } else {
                self.draw.lock().unwrap().frame(p,t,false)?
            };
            let tile = image::imageops::crop_imm(&image, x, y, w, h).to_image();
            let scale = bound / w.max(h) as f64;
            let detail = if scale < 1. {
                frameweft::preview::resize(
                    &tile,
                    (w as f64 * scale).round().max(1.) as u32,
                    (h as f64 * scale).round().max(1.) as u32,
                )
            } else {
                tile
            };
            return self.display.bitmap(v, &detail, 96);
        }
        let ratio = (bound / p.width.max(p.height) as f64).min(1.);
        let (w, h) = (
            (p.width as f64 * ratio).round().max(1.) as u32,
            (p.height as f64 * ratio).round().max(1.) as u32,
        );
        let small = self.draw.lock().unwrap().display_frame(
            p,
            t,
            false,
            w,
            h,
        )?;
        self.display.bitmap(v, &small, 95)
    }

    fn mark_preview(&self,p:&Project,id:&str,t:i64,v:&Value)->Result<Data>{
        let im=frameweft::template::unmix::view(p,id,t,&text(v,"view")?,v.get("trim"))?;
        let mut out=std::io::Cursor::new(vec![]);
        im.write_to(&mut out,image::ImageFormat::Png)?;
        Ok(("image/png",out.into_inner()))
    }
    fn rpc(&self, mut v: Value, timing: &mut FrameTrace) -> Result<Data> {
        let view_base = v
            .as_object_mut()
            .and_then(|o| o.remove("_view"))
            .unwrap_or_default();
        let op = text(&v, "op")?;
        let t = num(&v, "t", 0);
        match op.as_str() {
            "recutOpen" | "recutCompare" | "recutFrame" | "recutListen" | "recutBox" | "recutStage" |
            "recutCommit" | "recutInspect" | "recutSave" | "recutDismiss" => {
                return self.recut(&v,&op,&view_base)
            }
            "recoveryList" => return reply(json!(recovery::list()?)),
            "removeRecovery" => {
                recovery::remove(&text(&v, "copy")?)?;
                return reply(json!(true));
            }
            "solvePlan" => {
                let e = self.edit.lock().unwrap();
                ensure!(v["base"] == e.h.p.revision && e.review.is_none(), "工程已改变，请重新核对");
                let active = e.h.snapshot();
                drop(e);
                return reply(frameweft::solve::plan(&active,&v["operation"])?);
            }
            "realignPreview" | "inkPreview" | "revealPreview" => {
                let e = self.edit.lock().unwrap();
                ensure!(v["base"] == e.h.p.revision && e.review.is_none(), "工程已改变，请重新核对");
                let id = text(&v, "id")?;
                let active = e.h.snapshot();
                let epoch = e.epoch.clone();
                drop(e);
                let change = frameweft::solve::Change {
                    task: match op.as_str() {
                        "inkPreview" => frameweft::solve::Task::Ink,
                        "revealPreview" => frameweft::solve::Task::Reveal,
                        _ => frameweft::solve::Task::Realign,
                    },
                    remove: v["remove"] == true,
                    range: Some(serde_json::from_value(v["range"].clone())?),
                    reference: v["reference"].as_i64(),
                    opposite: v["opposite"].as_i64(),
                    preserve: v.get("preserve").cloned().map(serde_json::from_value).transpose()?.unwrap_or_default(),
                    still: v["still"].as_i64(),
                    match_fade: v["matchFade"] == true,
                    ..Default::default()
                };
                let mut next = (*active).clone();
                let effect = self.job.work(|| {
                    change.apply(&mut next, &id, t, |r, label| {
                        ensure!(!self.job.cancel.load(Ordering::Relaxed), "已取消");
                        self.job.set(r, label);
                        Ok(())
                    })
                })?;
                next.check()?;
                next.revision = uid();
                let session = uid();
                let handle = json!({"session":session,"id":id,"base":active.revision,
                    "ranges":effect.ranges,"observation":effect.observation});
                *self.appearance.lock().unwrap() = Some(FrameTrial {
                    task: None, session, epoch, id, base: active.revision.clone(), project: Arc::new(next)
                });
                return reply(handle);
            }
            "shieldStart" => {
                let e = self.edit.lock().unwrap();
                ensure!(v["base"] == e.h.p.revision && e.review.is_none(), "请退出审阅并重新选择图层");
                let id=text(&v,"id")?;
                let c=e.h.p.clip(&id)?;
                ensure!(frameweft::shield::supported(c) && e.h.p.clip(&c.parent)?.kind=="video",
                    "请选择跟随视频的改字、图形或四角平面图层");
                let session=uid();
                *self.appearance.lock().unwrap()=Some(FrameTrial{
                    task:None,session:session.clone(),epoch:e.epoch.clone(),id:id.clone(),
                    base:e.h.p.revision.clone(),project:e.h.snapshot(),
                });
                return reply(json!({"id":id,"session":session,"base":e.h.p.revision}));
            }
            "cameraDismiss" | "appearanceDismiss" => {
                let store = if op == "cameraDismiss" {
                    &self.framing
                } else {
                    &self.appearance
                };
                let mut guard = store.lock().unwrap();
                if guard.as_ref().is_some_and(|d| v["session"] == d.session) {
                    if let Some(task) = guard.take().and_then(|d|d.task) {
                        task.stop.store(true,Ordering::Relaxed);
                    }
                }
                return reply(Value::Null);
            }
            "cameraDraft" | "cameraFrame" | "cameraCommit" | "framingView" | "appearanceFrame"
            | "appearanceCommit" | "appearanceCheck" | "appearanceArt" | "appearanceMark" | "appearanceTrim"
            | "appearanceShield" | "appearanceShieldView" | "appearanceShieldScan" => {
                let appearance = op.starts_with("appearance");
                let store = if appearance {
                    &self.appearance
                } else {
                    &self.framing
                };
                let mut e = self.edit.lock().unwrap();
                ensure!(
                    v["base"] == e.h.p.revision && e.review.is_none(),
                    "工程已改变，请重新预览"
                );
                let session = text(&v, "session")?;
                let id = text(&v, "id")?;
                let epoch = e.epoch.clone();
                let active = e.h.snapshot();
                if op == "appearanceArt" {
                    let mut trial = store.lock().unwrap();
                    let draft = trial.as_mut()
                        .filter(|d| d.matches(&epoch, &active.revision, &session, &id))
                        .context("预览已变化，请重新打开正视编辑")?;
                    return reply(draft.layout(&active, &v["operation"])?);
                }
                let (draft,task) = store
                    .lock()
                    .unwrap()
                    .as_ref()
                    .filter(|d| d.matches(&epoch, &active.revision, &session, &id))
                    .map(|d| (Some(d.project.clone()),d.task.clone())).unwrap_or_default();
                ensure!(!appearance || draft.is_some(), "请重新预览替换效果");
                if op.starts_with("appearanceShield") || op=="appearanceTrim" {
                    ensure!(task.is_none(),"请先退出当前核对");
                    let p=draft.context("请重新打开画面预览")?;
                    drop(e);
                    if op=="appearanceShieldView" {
                        let mut im=frameweft::shield::view(&p,&id,t,&text(&v,"view")?,
                            &mut self.draw.lock().unwrap())?;
                        let edge=im.width().max(im.height());
                        if edge>1600 {
                            let size=|v:u32|(v*1600+edge/2)/edge;
                            im=frameweft::preview::resize(&im,size(im.width()).max(1),size(im.height()).max(1));
                        }
                        return self.display.bitmap(&v,&im,96);
                    }
                    let scan=op=="appearanceShieldScan";
                    let progress=|r|{
                        ensure!(!self.job.cancel.load(Ordering::Relaxed),"已取消，保留上次预览");
                        self.job.set(r,if scan{"逐帧检查前景和变化"}else{"跟随前景轮廓"});
                        Ok(())
                    };
                    if scan {
                        let span=frameweft::action::Span::new(num(&v,"start",-1),num(&v,"end",-1))?;
                        return reply(self.job.work(||frameweft::shield::scan(&p,&id,span,progress))?);
                    }
                    let mut next=(*p).clone();
                    let proof=if op=="appearanceTrim" {
                        let strokes=v["trim"].as_array().context("请先画一笔")?;
                        let cmd=json!({"id":id,"trim":strokes});
                        frameweft::template::unmix::apply(&mut next,&cmd,|_,_|Ok(()))?;
                        next.clip(&id)?.slot.as_ref().and_then(|s|s.recovered())
                            .context("请先提取透明图形")?.report()
                    }else{
                        let mut cmd=v["command"].take();
                        cmd["id"]=json!(id);
                        self.job.work(||frameweft::shield::execute(&mut next,&cmd,progress))?.observation.unwrap()
                    };
                    next.revision=uid();
                    let mut trial=store.lock().unwrap();
                    let current=trial.as_mut().filter(|d|d.session==session && Arc::ptr_eq(&p,&d.project))
                        .context("预览已变化，请重新绘制")?;
                    current.project=Arc::new(next);
                    return reply(proof);
                }
                if op=="appearanceMark" {
                    let p=draft.context("请先生成图形预览")?;
                    drop(e);
                    return self.mark_preview(&p,&id,t,&v);
                }
                if op=="appearanceCheck" {
                    let p=draft.context("请重新生成预览")?;
                    let task=task.context("请指定本次任务")?;
                    drop(e);
                    task.current(&active)?;
                    let mut result=task.selection.inspect(&active,&p,&id,&mut self.task_draw.lock().unwrap(),&task.stop)?;
                    if !task.stop.load(Ordering::Relaxed){task.selection.check_anchor(&p,&id,&mut result)?;}
                    task.current(&active)?;
                    *task.result.lock().unwrap()=Some(result.clone());
                    return reply(result);
                }
                if matches!(op.as_str(), "cameraCommit" | "appearanceCommit") {
                    let p = draft.context("请先预览取景结果")?;
                    let receipt = if let Some(task)=&task {
                        task.current(&active)?;
                        let result=task.result.lock().unwrap().clone().context("请先核对修改范围")?;
                        ensure!(result["status"]!="blocked","应保留的画面有变化，请核对选框和时段");
                        ensure!(result["status"]=="ready" || v["acknowledge"]==true,"请先人工复核提示帧");
                        Some(result)
                    }else{None};
                    store.lock().unwrap().take();
                    e.change(Arc::unwrap_or_clone(p), "")?;
                    e.notice = if receipt.as_ref().is_some_and(|s| s["level"]=="preserve") {
                        "已保留原片并建立文字层，双击可改字".into()
                    } else if appearance {
                        "已应用预览中的修改".into()
                    } else {
                        format!("已应用智能取景 · {} × {}", e.h.p.width, e.h.p.height)
                    };
                    if let Some(result)=receipt && let Err(err)=frameweft::review::desk::record_canvas(&active,&e.h.p,result) {
                        e.notice=format!("预览已应用，无法保存核对记录 · {err}");
                    }
                    return reply(e.state(&id, &view_base));
                }
                drop(e);
                let reuse = draft.is_some() && v["unchanged"] == true;
                let mut p = draft.unwrap_or_else(|| active.clone());
                if op == "cameraDraft" {
                    let change: frameweft::framing::Change =
                        serde_json::from_value(v["change"].clone())?;
                    let (next, out) = self.job.work(|| {
                        let mut next = (*p).clone();
                        let out = change.solve(&mut next, &id, t, reuse, &mut |r, label| {
                            ensure!(!self.job.cancel.load(Ordering::Relaxed), "已取消");
                            self.job.set(r, label);
                            Ok(())
                        })?;
                        next.check()?;
                        next.revision = uid();
                        Ok((next, out))
                    })?;
                    p = Arc::new(next);
                    *self.framing.lock().unwrap() = Some(FrameTrial {
                        task:None,
                        epoch,
                        session,
                        id: id.clone(),
                        base: active.revision.clone(),
                        project: p.clone(),
                    });
                    let mut q = frameweft::framing::brief(p.clip(&id)?, t);
                    if q.is_object() {
                        q["reused"] = json!(out.fields.iter().any(|v| v == "camera.reuse"));
                        q["local"] = json!(out.fields.iter().any(|v| v == "camera.shot"));
                    }
                    return reply(q);
                }
                if matches!(op.as_str(), "cameraFrame" | "appearanceFrame") {
                    let crop = if appearance && v["detail"] == true {
                        let focus = p.clip(&id)?;
                        Some(frameweft::pick::detail(&p, &id, t.clamp(focus.start, focus.end()-1))?)
                    } else {
                        None
                    };
                    if appearance && v["before"] == true {
                        p = active;
                    }
                    let mut view = p.frame_view(t);
                    // The type specimen is for comparison only. The draft
                    // checked and committed above still uses source pixels.
                    if appearance && v["specimen"] == true && v["before"] != true
                        && let Some(label) = view.clips.iter_mut().find(|c| c.id == id)
                        && frameweft::template::uses_original(label)
                    {
                        label.slot.as_mut().unwrap().raw_style = None;
                        view.revision.push_str(".specimen");
                    }
                    return self.detail_frame(&v,&view,t,crop);
                }
                let c = p.clip(&id)?;
                return reply(frameweft::framing::brief(c, t));
            }
            "cueView" => {
                let e = self.edit.lock().unwrap();
                ensure!(v["base"] == e.h.p.revision, "动效已变化");
                let p = e.h.snapshot();
                drop(e);
                let c = p.clip(&text(&v, "id")?)?;
                return reply(frameweft::cue::info(&p, c, t)?);
            }
            "letterBoxes" | "letterView" => {
                let e = self.edit.lock().unwrap();
                ensure!(
                    e.review.is_none() && e.h.p.revision == v["base"],
                    "工程已更新，请重新进入文字编辑"
                );
                if op == "letterView" {
                    e.check_letter_view(&v)?;
                }
                let (epoch, turn) = (e.epoch.clone(), e.edit_turn);
                let snapshot = e.h.snapshot();
                drop(e);
                let p = &*snapshot;
                if op == "letterBoxes" {
                    let mut boxes = serde_json::Map::new();
                    let mut anim = serde_json::Map::new();
                    let mut fonts = serde_json::Map::new();
                    for c in &p.clips {
                        if (c.cue.is_some() || c.camera.is_some()) && c.applies(t) && !c.hidden {
                            let mut state = json!({"x":c.val("x",t),"y":c.val("y",t),"scale":c.val("scale",t),"angle":c.val("angle",t)});
                            if let Some(s) = c
                                .cue
                                .as_ref()
                                .and_then(|q| q.shape.as_ref())
                                .filter(|s| s.kind != "source")
                                && c.slot.as_ref().is_some_and(|s| s.replacement.is_empty())
                            {
                                state["size"] = json!([s.width, s.height]);
                            }
                            anim.insert(c.id.clone(), state);
                        }
                        if c.applies(t)
                            && !c.hidden
                            && c.lettering()
                            && c.decal().is_none()
                            && !c.text.is_empty()
                            && let Ok(mut info) = frameweft::compose::hit_box(p, c, t)
                        {
                            boxes.insert(c.id.clone(), info["quad"].take());
                            if info["fonts"].as_array().is_some_and(|runs| !runs.is_empty()) {
                                fonts.insert(c.id.clone(), info["fonts"].take());
                            }
                        }
                    }
                    if !fonts.is_empty() {
                        boxes.insert("_fonts".into(), Value::Object(fonts));
                    }
                    if !anim.is_empty() {
                        boxes.insert("_paths".into(), Value::Object(anim));
                    }
                    return reply(Value::Object(boxes));
                }
                let id = text(&v, "id")?;
                let mut c = p.clip(&id)?.clone();
                ensure!(c.lettering() && c.decal().is_none(), "请选中文字");
                if v["state"].is_object() {
                    c.text = text(&v["state"], "text")?;
                    c.typeset = serde_json::from_value(v["state"]["typeset"].clone())?;
                    frameweft::compose::validate(&c)?;
                }
                if v.get("steps").is_some() {
                    ensure!(v["step"].is_null(), "请选择单步或多步文字预览");
                    for step in frameweft::compose::steps(&v)? {
                        step.apply(&mut c)?;
                    }
                } else if v["step"].is_object() {
                    let op: frameweft::compose::Edit = serde_json::from_value(v["step"].clone())?;
                    op.apply(&mut c)?;
                }
                let transform = v.get("transform").unwrap_or(&v["state"]["transform"]);
                if let Some(patch) = frameweft::action::title_transform(p, &c, t, transform)? {
                    patch.apply(&mut c);
                }
                c.typeset.get_or_insert_with(Default::default);
                let info = frameweft::compose::inspect(p, &c, t)?;
                let mut state = json!({"text":c.text,"typeset":c.typeset});
                if !transform.is_null() {
                    state["transform"] = transform.clone();
                }
                return reply(json!({"layout":info,"state":state,
                    "epoch":epoch,"editTurn":turn,"base":p.revision,"id":id,"t":t,"sourceFrame":c.local(t)}));
            }
            "endTouch" => {
                *self.touch.lock().unwrap() = Default::default();
                return reply(Value::Null);
            }
            "touchView" | "touchFinish" => {
                let e = self.edit.lock().unwrap();
                ensure!(
                    e.review.is_none() && v["base"] == e.h.p.revision,
                    "请关闭审阅或重新进入精修"
                );
                let epoch = e.epoch.clone();
                let p = e.h.snapshot();
                drop(e);
                let progress = |f| {
                    ensure!(
                        !self.job.cancel.load(Ordering::Relaxed),
                        "已取消，保留上次修改"
                    );
                    self.job.set(
                        f,
                        if op == "touchFinish" {
                            "更新关联底图"
                        } else {
                            "沿局部纹理跟踪"
                        },
                    );
                    Ok(())
                };
                if op == "touchFinish" {
                    return self.job.work(|| {
                        let mut draft = (*p).clone();
                        let id = text(&v, "id")?;
                        let selected = self.touch.lock().unwrap().finish(
                            &mut draft,
                            &id,
                            t,
                            v["layer"] == true,
                            progress,
                        )?;
                        progress(1.)?;
                        let mut e = self.edit.lock().unwrap();
                        ensure!(
                            epoch == e.epoch && p.revision == e.h.p.revision && e.review.is_none(),
                            "工程已变化，请重新打开精修"
                        );
                        e.change(draft, "")?;
                        *self.touch.lock().unwrap() = Default::default();
                        reply(e.state(&selected, &view_base))
                    });
                }
                let mut bytes = if v["cmd"]["action"] == "track" || v["cmd"]["follow"] == "flow" {
                    self.job
                        .work(|| self.touch.lock().unwrap().update(&p, &v, progress))?
                } else {
                    self.touch.lock().unwrap().update(&p, &v, |_| Ok(()))?
                };
                if v["shared"] == true && bytes.len() > 32 {
                    let header = 32 + u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize;
                    if bytes.len() > header
                        && self.display.send(
                            &bytes[header..],
                            DisplayMap::bytes(&v, "offset", 0),
                            SURFACE_BYTES,
                        )
                    {
                        bytes[28] |= 2;
                        bytes.truncate(header)
                    }
                }
                return Ok(("application/octet-stream", bytes));
            }
            "endMesh" => {
                *self.mesh_view.lock().unwrap() = Default::default();
                *self.mesh.lock().unwrap() = Default::default();
                return reply(Value::Null);
            }
            "bindDialogue" => {
                let ops = v["ops"].as_array().context("请选择画面字")?;
                ensure!(
                    !ops.is_empty()
                        && ops
                            .iter()
                            .all(|op| op["op"] == "reading" && op["versionOnly"] == true),
                    "请从字轨选择"
                );
                let e = self.edit.lock().unwrap();
                ensure!(
                    e.review.is_none() && v["base"] == e.h.p.revision,
                    "工程已变化，请重新选择"
                );
                let epoch = e.epoch.clone();
                let mut draft = (*e.h.snapshot()).clone();
                drop(e);
                let result = self.job.work(|| {
                    frameweft::api::execute(&mut draft, ops, &mut Media::default(), |f, n| {
                        ensure!(!self.job.cancel.load(Ordering::Relaxed), "已取消");
                        self.job.set(f, n);
                        Ok(())
                    })
                })?;
                let mut e = self.edit.lock().unwrap();
                ensure!(
                    epoch == e.epoch && e.review.is_none() && v["base"] == e.h.p.revision,
                    "编辑已变化，未覆盖手工修改"
                );
                e.change(draft, "")?;
                return reply(e.state(&result.id, &view_base));
            }
            "dubLane" | "dubStatus" | "dubListen" | "dubPlan" | "dubBuild" | "dubImport"
            | "dubStem" => {
                let e = self.edit.lock().unwrap();
                ensure!(e.review.is_none(), "请先关闭提案审阅");
                let base = e.h.snapshot();
                let epoch = e.epoch.clone();
                let target = e
                    .file
                    .as_ref()
                    .filter(|_| !e.demo && !e.needs_copy)
                    .map(|p| p.with_extension("audio"));
                drop(e);
                let progress = |r: f64, msg: &str| -> Result<()> {
                    ensure!(!self.job.cancel.load(Ordering::Relaxed), "已停止");
                    self.job.set(r, msg);
                    Ok(())
                };
                let tag = v["locale"].as_str().unwrap_or("source");
                match op.as_str() {
                    "dubLane" => return reply(frameweft::dub::lane(&base, tag)),
                    "dubStatus" => return reply(frameweft::dub::status(&base, tag)?),
                    "dubListen" => {
                        return Ok((
                            "application/octet-stream",
                            frameweft::dub::audition(&base, &v)?,
                        ));
                    }
                    "dubPlan" => {
                        let mut data = self.assistant.dub_plan(&base, &v)?.summary(&base);
                        data["folder"] = json!(target);
                        return reply(data);
                    }
                    "dubStem" => {
                        let Some(dest) = rfd::FileDialog::new()
                            .set_file_name("对白.wav")
                            .add_filter("WAV", &["wav"])
                            .save_file()
                        else {
                            return reply(Value::Null);
                        };
                        let mode = text(&v, "mode")?;
                        self.job.work(|| {
                            frameweft::dub::stem(&base, tag, &mode, &dest, |r| {
                                progress(r, "导出音轨")
                            })
                        })?;
                        return reply(json!({"path":dest}));
                    }
                    _ => {}
                }
                ensure!(
                    v["revision"] == base.revision,
                    "工程已修改，请重新确认配音范围"
                );
                let mut p = (*base).clone();
                let report = if op == "dubImport" {
                    let Some(file) = rfd::FileDialog::new()
                        .set_title("选择录音")
                        .add_filter(
                            "录音",
                            &[
                                "wav", "mp3", "m4a", "flac", "ogg", "opus", "aac", "wma", "aiff",
                            ],
                        )
                        .pick_file()
                    else {
                        return reply(Value::Null);
                    };
                    let id = import(&mut p, &file, false)?;
                    ensure!(p.asset(&id)?.audio, "文件没有音轨");
                    json!({"asset":id})
                } else {
                    let plan = self.assistant.dub_plan(&p, &v)?;
                    ensure!(
                        plan.summary(&p)["sent"] == v["sent"],
                        "配音来源或复用范围改变，请重新确认发送内容"
                    );
                    let dir = if plan.generated() {
                        if let Some(path) = target {
                            path
                        } else {
                            let Some(folder) = rfd::FileDialog::new()
                                .set_title("选择配音素材的长期保存位置")
                                .pick_folder()
                            else {
                                return reply(Value::Null);
                            };
                            folder.join("Frameweft.audio")
                        }
                    } else {
                        PathBuf::new()
                    };
                    self.job
                        .work(|| self.assistant.dub_build(&mut p, plan, &v, &dir, progress))?
                };
                let mut live = self.edit.lock().unwrap();
                ensure!(
                    live.h.p.revision == base.revision
                        && live.epoch == epoch
                        && live.review.is_none(),
                    "已切换工程或有手工修改，未覆盖当前内容。可重新检查并复用已生成的句子"
                );
                if report["written"].as_u64().unwrap_or(0) > 0 || report["asset"].is_string() {
                    live.change(p, "")?;
                }
                let mut res = live.state(report["id"].as_str().unwrap_or(""), &view_base);
                res["dubReport"] = report;
                return reply(res);
            }
            "languageMemory" => {
                let e = self.edit.lock().unwrap();
                let base = e.h.p.revision.clone();
                let epoch = e.epoch.clone();
                drop(e);
                let Some(file) = rfd::FileDialog::new()
                    .add_filter("已校对的 Frameweft 工程", &["fw"])
                    .pick_file()
                else {
                    return reply(Value::Null);
                };
                let memory = frameweft::multilingual::Memory::approved(
                    &Project::load(&file)?,
                    &text(&v, "locale")?,
                )?;
                let mut e = self.edit.lock().unwrap();
                ensure!(
                    e.h.p.revision == base && e.epoch == epoch && e.review.is_none(),
                    "已切换工程或条目"
                );
                let mut p = e.h.p.clone();
                let report = memory.reuse(&mut p)?;
                if report["matched"].as_u64().unwrap_or(0) > 0 {
                    e.change(p, "")?
                }
                let mut s = e.state("", &view_base);
                s["languageReport"] = report;
                return reply(s);
            }
            "speechCursor" => {
                let e = self.edit.lock().unwrap();
                return reply(json!(
                    e.h.p
                        .speech_task
                        .as_ref()
                        .map(|s| json!({"request":s.request,"count":s.pending.len()}))
                ));
            }
            "speechSample" => return Ok(("audio/wav", self.assistant.sample_audio(&v)?)),
            "languageInfo" => return reply(self.assistant.language_info(&v)?),
            "dialogueRows" | "dialogueWords" | "translationPlan" | "speechPlan"
            | "translateApi" | "transcribeApi" => {
                let e = self.edit.lock().unwrap();
                let p = e.h.snapshot();
                let epoch = e.epoch.clone();
                ensure!(e.review.is_none(), "请先结束提案审阅");
                drop(e);
                let progress = |n: f64, name: &str| -> Result<()> {
                    ensure!(!self.job.cancel.load(Ordering::Relaxed), "已停止");
                    self.job.set(n, name);
                    Ok(())
                };
                match op.as_str() {
                    "dialogueRows" => return reply(frameweft::dialogue::lines(&p, &v)?),
                    "dialogueWords" => {
                        return reply(frameweft::dialogue::words(&p, p.clip(&text(&v, "id")?)?));
                    }
                    "translationPlan" => {
                        let plan = frameweft::multilingual::plan(
                            &p,
                            &serde_json::from_value(v["request"].clone())?,
                        )?;
                        let mut info = plan.summary();
                        info["revision"] = json!(p.revision);
                        return reply(info);
                    }
                    "speechPlan" => {
                        return reply(self.job.work(|| {
                            self.assistant.prepare_audio(
                                &p,
                                serde_json::from_value(v["request"].clone())?,
                                progress,
                            )
                        })?);
                    }
                    _ => {}
                }
                let voice = op == "transcribeApi";
                let (draft, report, basis) = self.job.work(|| {
                    if voice {
                        let transcript = self.assistant.send_audio(
                            &p,
                            &v,
                            || self.job.pause.load(Ordering::Relaxed),
                            |n, name| {
                                progress(n, name)?;
                                ensure!(
                                    self.edit.lock().unwrap().epoch == epoch,
                                    "已切换工程，停止发送"
                                );
                                Ok(())
                            },
                        )?;
                        // Apply to the current subtitle state, not the state at
                        // upload. install rejects a changed audio graph.
                        let live = self.edit.lock().unwrap();
                        ensure!(
                            live.epoch == epoch && live.review.is_none(),
                            "工程已切换，切片已缓存"
                        );
                        let now = live.h.snapshot();
                        drop(live);
                        let mut draft = (*now).clone();
                        let report = transcript.install(&mut draft)?;
                        Ok((draft, report, now.revision.clone()))
                    } else {
                        ensure!(
                            v["revision"] == p.revision,
                            "工程已变化，请重新预览发送内容"
                        );
                        let mut draft = (*p).clone();
                        let report = self.assistant.translate(&mut draft, &v, progress)?;
                        Ok((draft, report, p.revision.clone()))
                    }
                })?;
                let mut live = self.edit.lock().unwrap();
                ensure!(
                    live.epoch == epoch && live.review.is_none(),
                    "已切换工程，未写入结果"
                );
                let count = report[if voice { "created" } else { "written" }]
                    .as_u64()
                    .unwrap_or_default();
                if count > 0
                    || report["cursorChanged"] == true
                    || report["anchored"].as_u64().unwrap_or(0) > 0
                {
                    ensure!(
                        live.h.p.revision == basis,
                        "编辑已变更，未覆盖手工修改。请刷新后继续"
                    );
                    live.change(draft, "")?;
                }
                let mut result = live.state(report["id"].as_str().unwrap_or(""), &view_base);
                result["languageReport"] = report;
                return reply(result);
            }
            "listenRange" => {
                let p = self.edit.lock().unwrap().h.snapshot();
                let a = num(&v, "from", 0);
                let b = num(&v, "until", 0);
                ensure!(
                    a >= 0
                        && b > a
                        && b - a <= 30000
                        && b <= p.rate().ticks(p.duration(), 1000) + 1,
                    "请选择 30 秒以内的试听区间"
                );
                let rate = p.rate();
                let lo = (rate.frame(a, 1000) - 1).max(0);
                let hi = (rate.frame(b, 1000) + 1).min(p.duration());
                let data = if let Some(lang) = v["language"].as_str() {
                    let row = p
                        .variants
                        .iter()
                        .find(|row| row.get("name").is_some_and(|s| s == lang))
                        .context("译版已移除")?;
                    frameweft::encode::mix_block(
                        &frameweft::template::variant_inner(&p, row, false).0,
                        lo,
                        hi,
                    )?
                } else {
                    frameweft::encode::mix_block(&p, lo, hi)?
                };
                ensure!(!data.is_empty(), "此处没有可试听的音频");
                let pos =
                    |ms: i64| ((ms * 48 - rate.samples(lo)).max(0) as usize * 8).min(data.len());
                return Ok(("application/octet-stream", data[pos(a)..pos(b)].to_vec()));
            }
            "engines" => return reply(capabilities()),
            "maskEngines" => return reply(mask_engines()),
            "agentScanStatus" | "agentScanCancel" => {
                let mut job = self.scan.lock().unwrap();
                if op == "agentScanCancel" && v["tag"] == job.0 {
                    job.0.clear()
                }
                return reply(json!({"tag":job.0,"progress":job.1}));
            }
            "agentScenes" => {
                let e = self.edit.lock().unwrap();
                let rev = e.h.p.revision.clone();
                let p = if let Some(k) = v["key"].as_str() {
                    self.assistant.preview(&e.h.p, k)?
                } else {
                    e.h.snapshot()
                };
                drop(e);
                let tag = text(&v, "tag")?;
                *self.scan.lock().unwrap() = (tag.clone(), 0.);
                return reply(frameweft::scenes::scan(&p, &v, |fraction| {
                    ensure!(
                        self.edit.lock().unwrap().h.p.revision == rev,
                        "工程已更新，请重新查找"
                    );
                    let mut job = self.scan.lock().unwrap();
                    ensure!(job.0 == tag, "已停止查找");
                    job.1 = fraction;
                    Ok(())
                })?);
            }
            "reuseCapture" | "reuseInspect" | "reuseTry" => {
                let e = self.edit.lock().unwrap();
                ensure!(e.review.is_none(), "请先完成提案审阅");
                let (base, old, epoch) = (e.h.snapshot(), e.h.previous(), e.epoch.clone());
                ensure!(base.revision == v["base"], "工程已变更，请重新匹配");
                drop(e);
                let ids: Vec<String> = serde_json::from_value(v["ids"].clone())?;
                if op == "reuseCapture" {
                    if v["layout"] == true {
                        return reply(json!(frameweft::reuse::capture_layout(&base, &ids)?));
                    }
                    let prior = if v["last"] == true {
                        Some(old.as_deref().context("没有上次修改")?)
                    } else {
                        None
                    };
                    return reply(json!(frameweft::reuse::capture(&base, prior, &ids)?));
                }
                let t = num(&v, "t", 0);
                let change: frameweft::reuse::Change = serde_json::from_value(v["change"].clone())?;
                if op == "reuseInspect" {
                    if v["change"]["discover"] == true
                        || v["change"]["regions"]
                            .as_object()
                            .is_some_and(|m| !m.is_empty())
                    {
                        return reply(self.job.work(|| {
                            change.inspect_with(&base, &ids, t, |f| {
                                ensure!(!self.job.cancel.load(Ordering::Relaxed), "已取消");
                                self.job.set(f, "查找新片中的文字与图形");
                                Ok(())
                            })
                        })?);
                    }
                    return reply(change.inspect(&base, &ids, t)?);
                }
                let (draft, effect) = self.job.work(|| {
                    let mut draft = (*base).clone();
                    let effect = change.apply(&mut draft, &ids, t, &mut Media::default(), |f| {
                        ensure!(!self.job.cancel.load(Ordering::Relaxed), "已取消");
                        self.job.set(f, "重放本机编辑步骤");
                        Ok(())
                    })?;
                    draft.check()?;
                    draft.revision = uid();
                    Ok((draft, effect))
                })?;
                let staged =
                    frameweft::assistant::LocalReview::prepare(base.clone(), draft, effect, t)?;
                let e = self.edit.lock().unwrap();
                ensure!(e.epoch == epoch && e.review.is_none(), "已切换工程，未修改");
                let mut result = self.assistant.stage(staged)?;
                if e.h.p.revision != base.revision {
                    let latest = self
                        .assistant
                        .subset(&e.h.p, &text(&result, "key")?, None)?;
                    result
                        .as_object_mut()
                        .unwrap()
                        .extend(latest.as_object().unwrap().clone());
                }
                return reply(result);
            }
            "reuseSave" | "reuseLoad" => {
                let dialog = rfd::FileDialog::new().add_filter("可复用编辑", &["fwsteps"]);
                if op == "reuseLoad" {
                    let Some(path) = dialog.pick_file() else {
                        return reply(Value::Null);
                    };
                    let saved: frameweft::reuse::Recipe = serde_json::from_slice(&fs::read(path)?)?;
                    return reply(json!(saved));
                }
                let saved: frameweft::reuse::Recipe = serde_json::from_value(v["recipe"].clone())?;
                if let Some(path) = dialog.set_file_name("图层编辑.fwsteps").save_file() {
                    atomic(&path, &serde_json::to_vec_pretty(&saved)?)?;
                    return reply(json!(true));
                }
                return reply(json!(false));
            }
            "analysisStorage" => return reply(frameweft::memo::status(v["clear"] == true)),
            "agentLocate" => {
                let e = self.edit.lock().unwrap();
                let base = e.h.snapshot();
                drop(e);
                return reply(frameweft::review::workflow::locate_editor(&base, &v)?);
            }
            "agentWorkflowLoad" | "agentWorkflowSave" => {
                use frameweft::review::workflow::task::Task;
                let dialog = rfd::FileDialog::new().add_filter("Frameweft 工作流", &["json"]);
                if op == "agentWorkflowLoad" {
                    let Some(path) = dialog.pick_file() else { return reply(Value::Null) };
                    let input = frameweft::review::read_json(path.to_str().context("请选择有效的 JSON 文件")?)?;
                    return reply(json!(Task::parse(&input)?));
                }
                let goal = Task::parse(&v["plan"])?;
                if let Some(path) = dialog.set_file_name("核对目标.json").save_file() {
                    frameweft::review::write_new(&path, &serde_json::to_vec_pretty(&goal)?, "json")?;
                    return reply(json!(true));
                }
                return reply(json!(false));
            }
            "agentHandoffOpen" => return self.open_handoff(&v),
            "agentTaskResume" => {
                let base=self.edit.lock().unwrap().h.snapshot();
                let saved=frameweft::review::desk::resume(&base)?;
                let canvas=frameweft::review::desk::canvas_log(&base)?;
                return reply(json!({"base":base.revision,"saved":saved,"canvas":canvas}));
            }
            "agentWorkflow" | "agentWorkflowCheck" => {
                use frameweft::review::{workflow::task::Task,desk::{Decision,remember}};
                let e=self.edit.lock().unwrap();
                ensure!(e.review.is_none(),"请先关闭提案审阅");
                let epoch=e.epoch.clone();
                let base=e.h.snapshot();
                let checking=op=="agentWorkflowCheck";
                let previous=e.decision.as_ref().filter(|_| checking);
                let mut task=if let Some(d)=previous {
                    ensure!(v.get("plan").is_none(),"请沿用已经确认的任务要求");
                    d.task.clone()
                }else{
                    Task::parse(&v["plan"])?
                };
                let pair=self.incoming(&v,&epoch,Some(&task))?;
                ensure!(pair.is_none() || !checking,"已有草稿请直接核对所选组");
                let draft_key=v["key"].as_str().unwrap_or_default();
                let draft=if previous.is_some(){
                    Some(self.assistant.preview(&base,draft_key)?)
                }else if checking{
                    Some(self.assistant.comparison(&base,draft_key)?)
                }else{None};
                drop(e);
                let (mut evaluated,media)=self.job.work(||{
                    self.job.set(0.05,"核对目标、属性与有效时段");
                    let progress=|i:usize,n:usize|self.job.set(0.1+0.88*i as f64/n as f64,&format!("对照合成画面 · {} / {n}",i+1));
                    let supplied=draft.map(|p| (*p).clone());
                    if let Some(budget)=v["budget"].as_u64(){task.budget=task.budget.max(budget as usize);}
                    if let Some(frame)=v["probe"].as_i64() && !task.probes.contains(&frame){task.probes.push(frame);}
                    if v["allFrames"]==true {task.probe_all()?;}
                    let media=stamps(&base)?;
                    task.validate(&base,None)?;
                    if !checking {remember(&base,&task,Value::Null)?;}
                    let supplied=if let Some(hand)=&pair{
                        hand.corrected(&base,&task,&v,&self.job.cancel)?
                    }else{supplied};
                    let mut result=task.evaluate(&base,supplied,None,&mut self.task_draw.lock().unwrap(),&self.job.cancel,progress)?;
                    if pair.is_some() {
                        for row in result.report["targets"].as_array_mut().unwrap(){
                            if matches!(row["state"].as_str(),Some("missed"|"mismatch"))
                                && (row["state"]=="missed" || row.get("resultId").is_none() || row["resultId"].is_string())
                                && let Some(id)=row["resultId"].as_str().or_else(||row["id"].as_str())
                                && let Ok(c)=result.draft.clip(id)
                            {
                                if row["kind"] == "graphic" {
                                    row["observedReplacement"]=json!(c.slot.as_ref().map(|s|&s.replacement));
                                } else {
                                    row["observedText"]=json!(c.text);
                                }
                            }
                        }
                    }
                    ensure!(media==stamps(&base)?,"素材已更新，请重新核对");
                    Ok((result,media))
                })?;
                let mut e=self.edit.lock().unwrap();
                ensure!(e.epoch==epoch && e.review.is_none() && base.revision==e.h.p.revision,
                    "工程已更新，未生成草稿。请重新定位");
                ensure!(!self.job.cancel.load(Ordering::Relaxed),"已取消，保留原草稿");
                if checking {
                    self.assistant.preview(&base,draft_key)?;
                    let local=e.decision.as_ref().is_some_and(|d|d.local);
                    remember(&base,&task,Value::Null)?;
                    e.decision=Some(Decision::checked(task,draft_key.to_owned(),&mut evaluated.report,local,media));
                    return reply(json!({"workflow":evaluated.report}));
                }
                if let Some(hand)=&pair {
                    ensure!(self.handoff.lock().unwrap().as_ref().is_some_and(|p|Arc::ptr_eq(p,hand)),
                        "已切换交接提案，请重新核对");
                }
                if !evaluated.passed() && evaluated.report["status"]!="review" {
                    return reply(json!({"workflow":evaluated.report}));
                }
                let (staged,mut report)=frameweft::assistant::LocalReview::workflow(base.clone(),&task.requirements,evaluated)?;
                let mut result=self.assistant.stage(staged)?;
                let local=pair.is_none() && task.candidate.is_none();
                task.candidate=None;
                e.decision=Some(Decision::checked(task,result["key"].as_str().unwrap().to_owned(),&mut report,local,media));
                result["workflow"]=report;
                return reply(result);
            }
            "agentSend" => {
                let e = self.edit.lock().unwrap();
                ensure!(e.review.is_none(), "请先关闭提案审阅");
                let task=v.get("textTask").map(frameweft::review::workflow::task::Task::parse).transpose()?;
                if let Some(t)=&task{
                    frameweft::review::desk::remember(&e.h.p,t,Value::Null)?;
                }
                let round = self
                    .assistant
                    .begin(&v, e.h.snapshot())?
                    .with_previous(e.h.previous());
                drop(e);
                let mut result = self.assistant.run(round)?;
                let mut e = self.edit.lock().unwrap();
                if result["key"].is_string() && let Some(t)=task {
                    e.decision=Some(frameweft::review::desk::Decision{
                        task:t,draft:String::new(),ready:false,partial:false,confirm_artwork:vec![],local:false,screening:None,media:vec![],applied:vec![]
                    });
                }
                if result["base"] != e.h.p.revision
                    && let Some(k) = result["key"].as_str()
                {
                    let snap = self.assistant.subset(&e.h.p, k, None)?;
                    result
                        .as_object_mut()
                        .unwrap()
                        .extend(snap.as_object().unwrap().clone());
                    result["rebased"] = true.into();
                }
                return reply(result);
            }
            "agentSubset" => {
                let e = self.edit.lock().unwrap();
                let chosen: Option<Vec<String>> = serde_json::from_value(v["groups"].clone())?;
                ensure!(
                    chosen.is_none() || v["revision"] == e.h.p.revision,
                    "工程已变化，请重新选择"
                );
                return reply(self.assistant.subset(
                    &e.h.p,
                    &text(&v, "key")?,
                    chosen.as_deref(),
                )?);
            }
            "agentTrackPair" => {
                let mut e = self.edit.lock().unwrap();
                let key = text(&v, "key")?;
                let base = e.h.snapshot();
                let draft = self.assistant.preview(&base, &key)?;
                let d = e.decision.as_mut().context("请先核对本机草稿")?;
                ensure!(d.task.requirements.base == base.revision && d.draft == key,
                    "工程或草稿已更新，请重新核对");
                let s = d.screening.as_mut().context("请先逐帧核对跟踪范围")?;
                let bytes = s.pair(&base, &draft, num(&v, "t", -1), v["full"] == true,
                    &mut self.task_draw.lock().unwrap())?;
                return Ok(("application/octet-stream", bytes));
            }
            "agentWrite" => {
                let e = self.edit.lock().unwrap();
                let hand=self.incoming(&v,&e.epoch,e.decision.as_ref().map(|d|&d.task))?;
                let path=hand.as_ref().and_then(|h|h.source.as_ref()).or(e.file.as_ref()).context("请先保存基准工程")?;
                frameweft::review::check_disk(&e.h.p, path)?;
                if let Some(d)=&e.decision{d.permit(&e.h.p,&text(&v,"key")?,false,&v["reviewedArtwork"],&Value::Null,&stamps(&e.h.p)?)?;}
                let p = self.assistant.preview(&e.h.p, &text(&v, "key")?)?;
                let doc = frameweft::review::Proposal::compare(
                    &e.h.p,
                    &p,
                    e.decision.as_ref().map_or("助手草稿 · 已选修改",|d|d.task.requirements.intent.as_str()),
                    frameweft::review::Base::capture(&e.h.p, &AtomicBool::new(false))?,
                )?;
                if v["returnFile"]==true {
                    let out=hand.as_ref().and_then(|h|h.output.as_ref()).context("未指定交还提案的文件名")?;
                    doc.save(out)?;
                    return reply(json!(true));
                }
                if let Some(out) = rfd::FileDialog::new()
                    .add_filter("提案", &["fwp"])
                    .set_file_name("助手修改.fwp")
                    .save_file()
                {
                    doc.save(&out)?;
                    return reply(json!(true));
                }
                return reply(json!(false));
            }
            "agentApply" => {
                let mut e = self.edit.lock().unwrap();
                ensure!(e.review.is_none(), "请先关闭提案审阅");
                let key=text(&v,"key")?;
                if let Some(d)=&e.decision{d.permit(&e.h.p,&key,v["partial"]==true,&v["reviewedArtwork"],&v["reviewedTracking"],&stamps(&e.h.p)?)?;}
                let base=e.h.snapshot();
                let (draft,id)=self.assistant.adopt(&base,&key)?;
                e.change(draft,"")?;
                let mut state=e.state(&id,&view_base);
                if let Some(d)=e.decision.take(){
                    match d.after(&base,&e.h.p) {
                        Ok(receipt)=>state["taskReceipt"]=receipt,
                        Err(_) if d.screening.is_some()=>state["taskWarning"]=json!("已人工采纳，未能保存本机审片记录。可撤销。"),
                        Err(_)=>state["taskWarning"]=json!("已应用修改，未能保存剩余任务。可撤销后另存目标。"),
                    }
                }
                return reply(state);
            }
            "agentDiscard"=>{
                let result=self.assistant.manage(&op,&v)?;
                self.edit.lock().unwrap().decision=None;
                self.handoff.lock().unwrap().take();
                return reply(result);
            }
            k if k.starts_with("agent") => return reply(self.assistant.manage(k, &v)?),
            "status" => return reply(json!(*self.job.status.lock().unwrap())),
            "pauseSpeech" | "pauseAnalysis" => {
                self.job.pause.store(true, Ordering::SeqCst);
                return reply(json!(true));
            }
            "cancel" => {
                self.job.cancel.store(true, Ordering::SeqCst);
                return reply(json!(true));
            }
            "discard" => {
                recovery_writer().clear();
                return reply(json!(true));
            }
            _ => {}
        }
        timing.mark("editWait");
        let mut e = self.edit.lock().unwrap();
        timing.mark("edit");
        if matches!(
            op.as_str(),
            "reviewStart" | "reviewClose" | "reviewAdopt" | "reviewFrame" | "reviewSound"
        ) {
            return self.review(e, &op, &v);
        }
        ensure!(
            e.review.is_none()
                || matches!(op.as_str(), "frame" | "wave" | "thumb" | "sound" | "state"),
            "请先关闭提案审阅"
        );
        let id = v["id"].as_str().unwrap_or("");
        let mut selected = String::new();
        e.notice.clear();
        macro_rules! pick {
            ($expr:expr) => {
                match $expr {
                    Some(x) => x,
                    None => return reply(Value::Null),
                }
            };
        }
        match op.as_str() {
            "proxy" => {
                let a = e.h.p.asset(id)?.clone();
                drop(e);
                return reply(self.job.work(|| {
                    frameweft::proxy::make(&a, &self.job.cancel, |r| {
                        self.job.set(r, "生成本地预览代理")
                    })
                })?);
            }
            "cube" => {
                let rev = e.h.p.revision.clone();
                drop(e);
                let path = pick!(
                    rfd::FileDialog::new()
                        .set_title("载入 3D LUT")
                        .add_filter("3D LUT", &["cube"])
                        .pick_file()
                );
                let cube = frameweft::grade::Cube::read(&path)?;
                let mut e = self.edit.lock().unwrap();
                ensure!(
                    e.review.is_none() && e.h.p.revision == rev,
                    "工程已变化，请重新选择"
                );
                let fx = e.h.gesture(
                    frameweft::action::Edit::Grade(
                        id.into(),
                        t,
                        Box::new(frameweft::grade::Change {
                            cube: Some(cube),
                            ..Default::default()
                        }),
                    ),
                    "",
                )?;
                e.autosave();
                return reply(e.delta(&json!(rev), &fx)?);
            }
            "measureGrade" => {
                let snap = e.h.snapshot();
                drop(e);
                let c = snap.clip(id)?;
                if v["sample"].is_array() {
                    let point = serde_json::from_value(v["sample"].clone())?;
                    let key = self.draw.lock().unwrap().pick_color(&snap, c, t, point)?;
                    return reply(json!({"key":key,"base":snap.revision}));
                }
                let mut draw = self.draw.lock().unwrap();
                if v["pin"] == true {
                    let frozen = draw.color_reference(&snap, t)?;
                    return reply(json!({"frozen":frozen,"base":snap.revision}));
                }
                let target = serde_json::from_value(v["frozen"].clone())?;
                let values = draw.match_color(&snap, c, t, target)?;
                return reply(json!({"values":values,"base":snap.revision}));
            }
            "compoundInfo" => {
                let c = e.h.p.clip(&text(&v, "id")?)?;
                let r = e.h.p.content(c)?;
                return reply(
                    json!({"members":r.clips.iter().map(|x|json!({"id":x.id,"kind":x.kind,"text":x.text,"asset":x.asset,"label":x.param,"field":x.lettering(),"hidden":x.hidden,"audio":e.h.p.has_audio_member(x),"volume":x.volume,"color":x.color,"size":x.size,"font":x.font,"range":[x.start,x.end()]})).collect::<Vec<_>>()}),
                );
            }
            "navigate" => {
                ensure!(
                    e.review.is_none() && v["base"] == e.h.p.revision,
                    "请先结束审阅，或刷新当前内容"
                );
                let target = v["id"].as_str().unwrap_or_default();
                let hit = if let Some(pt) = v["point"].as_array().filter(|_| !target.is_empty()) {
                    let point = serde_json::from_value(json!(pt))?;
                    e.h.p.inspect_reel(target, num(&v, "t", 0), Some(point))?["hit"]
                        .as_str()
                        .map(String::from)
                } else {
                    None
                };
                let (id, frame) = e.h.navigate(
                    v["id"].as_str().unwrap_or(""),
                    num(&v, "t", 0),
                    v["private"] == true,
                )?;
                e.epoch = uid();
                self.assistant.reset();
                *self.reading.lock().unwrap() = None;
                *self.version.lock().unwrap() = None;
                *self.filmstrip.lock().unwrap() = Default::default();
                if e.dirty() {
                    e.autosave()
                }
                let mut snap = e.state(hit.as_deref().unwrap_or(&id), &view_base);
                snap["seek"] = json!(frame);
                return reply(snap);
            }
            "timePlan" => {
                let p = e.h.snapshot();
                drop(e);
                return reply(frameweft::sequence::plan(&p, &v)?);
            }
            "verifyMedia" => {
                if v["epoch"] != e.epoch {
                    return reply(Value::Null);
                }
                let doc = e.h.snapshot();
                drop(e);
                let ids: std::collections::HashSet<&str> = v["ids"]
                    .as_array()
                    .context("缺少素材列表")?
                    .iter()
                    .filter_map(Value::as_str)
                    .collect();
                let offline = doc
                    .assets
                    .iter()
                    .filter(|a| ids.contains(a.id.as_str()) && !a.online())
                    .map(|a| &a.id)
                    .collect::<Vec<_>>();
                return reply(json!(offline));
            }
            "proxies" => {
                let doc = e.h.snapshot();
                drop(e);
                return reply(json!(frameweft::proxy::ready_ids(&doc)));
            }
            "state" => {}
            "mixCue" | "mixWave" | "mixPoint" | "mixAlign" | "mixMeter" | "mixInfo" => {
                let q = e.h.snapshot();
                drop(e);
                if op == "mixCue" {
                    return Ok(("application/octet-stream", frameweft::wave::cue(&q, &v)?));
                }
                if op == "mixWave" {
                    return Ok((
                        "application/octet-stream",
                        frameweft::wave::peaks(&q, q.clip(id)?, &v)?,
                    ));
                }
                if op == "mixPoint" {
                    return reply(frameweft::wave::sync_view(&q, q.clip(id)?, t, &v)?);
                }
                if op == "mixInfo" {
                    if v["scope"].is_string() {
                        return reply(frameweft::mixer::envelope_view(&q, id, t, &v)?);
                    }
                    return reply(frameweft::mixer::inspect(&q, id, t)?);
                }
                return self.job.work(|| {
                    let update = |r: f64, s: &str| self.job.set(r, s);
                    if op == "mixAlign" {
                        return reply(json!(frameweft::mixer::align(
                            &q,
                            id,
                            &text(&v, "asset")?,
                            &self.job.cancel,
                            update
                        )?));
                    }
                    reply(frameweft::mixer::measure(
                        &q,
                        id,
                        &v,
                        &self.job.cancel,
                        update,
                    )?)
                });
            }
            "thumb" | "wave" => {
                // A queued thumbnail can outlive its project.
                let Ok(asset) = e.h.p.asset(id).cloned() else {
                    return Ok(("application/octet-stream", vec![]));
                };
                let rate = if v["sourceFrame"] == true {
                    e.h.p.rate()
                } else {
                    24.into()
                };
                if v["epoch"].as_str().is_some_and(|s| s != e.epoch)
                    || v["digest"].as_str().is_some_and(|s| s != asset.digest)
                {
                    return Ok(("application/octet-stream", vec![]));
                }
                drop(e);
                if op == "thumb" {
                    return Ok((
                        "image/jpeg",
                        self.filmstrip.lock().unwrap().thumbnail(
                            &asset,
                            t,
                            rate,
                            v["poster"] == true,
                        )?,
                    ));
                }
                return Ok(("application/octet-stream", waveform(&asset)?));
            }
            "frame" | "sound" | "scan" | "check" | "translate" | "variantCheck" => {
                let proposal = if matches!(op.as_str(), "frame" | "sound")
                    && let Some(key) = v["assistant"].as_str()
                {
                    Some(self.assistant.preview(&e.h.p, key)?)
                } else if matches!(op.as_str(), "frame" | "sound" | "check")
                    && v["original"] != true
                    && let Some(lang) = v["language"].as_str()
                {
                    let master = &e.h.p;
                    let mut cache = self.translation.lock().unwrap();
                    if let Some((_, _, draft)) = cache
                        .as_ref()
                        .filter(|(rev, name, _)| rev == &master.revision && name == lang)
                    {
                        Some(draft.clone())
                    } else if let Some(row) = master
                        .variants
                        .iter()
                        .find(|row| row.get("name").is_some_and(|s| s == lang))
                    {
                        let (mut draft, _) = frameweft::template::variant_inner(master, row, false);
                        draft.revision = format!("{}|language|{}", master.revision, lang);
                        let draft = Arc::new(draft);
                        *cache = Some((master.revision.clone(), lang.into(), draft.clone()));
                        Some(draft)
                    } else {
                        None
                    }
                } else {
                    None
                };
                if op == "sound" {
                    let mut snap = proposal.unwrap_or_else(|| e.h.snapshot());
                    drop(e);
                    if v["draft"]["op"] == "mix" {
                        let q = Arc::make_mut(&mut snap);
                        let act = frameweft::action::Edit::from_wire(q, &v["draft"])?
                            .context("无效的试听设置")?;
                        act.apply(q)?;
                    }
                    let r = snap.rate();
                    let end = num(&v, "until", t + r.frames(5))
                        .min(t + r.frames(5))
                        .min(snap.duration());
                    let out = if t < 0 || t >= end {
                        vec![]
                    } else {
                        frameweft::encode::mix_block(&snap, t, end)?
                    };
                    return Ok(("application/octet-stream", out));
                }
                let scrub = v["quality"] == "scrub";
                let snapshot = (op == "frame"
                    && (scrub || v["settled"] == true && v["quality"] == "full")
                    && !v["draft"].is_object()
                    && v["colorMask"].as_str().is_none_or(str::is_empty)
                    && v["colorBefore"].as_str().is_none_or(str::is_empty))
                .then(|| {
                    proposal
                        .as_ref()
                        .map(Arc::downgrade)
                        .unwrap_or_else(|| Arc::downgrade(&e.h.snapshot()))
                });
                let src = proposal.as_deref().unwrap_or(&e.h.p);
                let visible_only = op == "frame"
                    && (!v["draft"].is_object()
                        || matches!(
                            v["draft"]["op"].as_str(),
                            Some("set" | "grade" | "lettering" | "animate")
                        ) && v["draft"]["id"]
                            .as_str()
                            .and_then(|key| src.clip(key).ok())
                            .is_some_and(|c| {
                                c.active(t)
                                    && !c.hidden
                                    && c.kind != "audio"
                                    && (c.parent.is_empty()
                                        || src.clip(&c.parent).is_ok_and(|q| !q.hidden))
                            }));
                let mut p = if visible_only {
                    src.frame_view(t)
                } else {
                    src.clone()
                };
                let jog = op == "frame" && scrub && v["jog"].is_i64();
                let sweep = (jog
                    && proposal.is_none()
                    && v["original"] != true
                    && !v["draft"].is_object()
                    && v["scope"] != true)
                    .then(|| e.h.snapshot());
                drop(e);
                timing.mark("view");
                // Prefer an exact revisit over a warm neighbouring sample.
                // Explicit on-disk proxies have their own lifetime and keys.
                let mut key = snapshot.and_then(|snapshot| {
                    if scrub && p.assets.iter().any(frameweft::proxy::status) {
                        return None;
                    }
                    Some(StillKey {
                        snapshot,
                        t,
                        scrub,
                        original: v["original"] == true,
                        files: p.assets.iter().map(signature).collect::<Option<Vec<_>>>()?,
                    })
                });
                let ready = key.as_ref().and_then(|k| self.stills.lock().unwrap().find(k));
                let t = if ready.is_none()
                    && let Some(src) = sweep
                    && let Ok(draw) = self.draw.try_lock()
                {
                    let at = draw.scrub_time(&p, t, num(&v, "jog", t));
                    if at != t
                        && at >= 0
                        && src.clips.iter().all(|c| {
                            c.kind == "audio"
                                || c.start > t.max(at)
                                || c.end() <= t.min(at)
                                || c.active(t) && c.active(at)
                        })
                    {
                        // Same active set: reuse the view. The renderer resolves
                        // every clock and transform at the reported display time.
                        if let Some(k) = &mut key {
                            k.t = at;
                        }
                        at
                    } else {
                        t
                    }
                } else {
                    t
                };
                if op == "frame" && v["draft"]["op"] == "lettering" {
                    let id = text(&v["draft"], "id")?;
                    ensure!(visible_only, "工程已变化，请重新排版");
                    edit::apply_lettering(&mut p, &id, t, &v["draft"])?;
                } else if op == "frame" && v["draft"].is_object() {
                    ensure!(
                        matches!(
                            v["draft"]["op"].as_str(),
                            Some("set" | "region" | "grade" | "animate")
                        ),
                        "无效预览"
                    );
                    if v["draft"]["op"] == "animate" {
                        ensure!(
                            matches!(
                                v["draft"]["change"]["mode"].as_str(),
                                Some("key" | "options" | "time")
                            ) && v["draft"]["base"] == p.revision,
                            "路径已变化"
                        )
                    }
                    let dest = p.edit(&v["draft"])?;
                    if visible_only {
                        p.check_clip(p.clip(&dest)?)?
                    } else {
                        p.check()?
                    }
                }
                if op == "frame"
                    && let Some(target) = v["colorBefore"].as_str().filter(|s| !s.is_empty())
                {
                    p.master = p.delivery();
                    for c in &mut p.clips {
                        if c.id == target || target == "*" {
                            if let Some(g) = &mut c.grade {
                                g.bypass = true
                            }
                            c.brightness = 0.;
                            c.contrast = 1.;
                            c.saturation = 1.;
                            if c.kind == "adjustment" {
                                c.hidden = true
                            }
                        }
                    }
                }
                match op.as_str() {
                    "frame" => {
                        let edge = p.width.max(p.height);
                        let target = match v["quality"].as_str() {
                            Some("half") => edge / 2,
                            Some("quarter") => edge / 4,
                            Some("auto") => 1440,
                            Some("scrub" | "proxy") => 960,
                            _ if v["small"] == true => 1440,
                            _ => edge,
                        };
                        let ratio = (target as f64 / edge as f64).min(1.);
                        let (w, h) = (
                            (p.width as f64 * ratio).round().max(1.) as u32,
                            (p.height as f64 * ratio).round().max(1.) as u32,
                        );
                        // Resizing after full composition keeps automatic playback faithful.
                        // Manual proxy grids avoid rasterizing invisible pixels. Repair
                        // kernels and masks always operate in original source coordinates.
                        if ratio < 1.
                            && v["quality"] != "auto"
                            && w >= 16
                            && h >= 16
                            && w % 2 == 0
                            && h % 2 == 0
                            && !p.overscan
                            && !p
                                .clips
                                .iter()
                                .any(|c| matches!(c.kind.as_str(), "patch" | "cutout"))
                        {
                            p.reframe(w, h, false)?;
                        }
                        let im = if let Some(im) = ready {
                            timing.mark("still");
                            im
                        } else {
                            timing.mark("drawWait");
                            let mut draw = self.draw.lock().unwrap();
                            timing.mark("drawBegin");
                            let mut im = draw.interactive(
                                &self.superseded,
                                v["ticket"].as_u64().unwrap_or(0),
                                v["settled"] == true,
                                |draw| {
                                    let cached = if let Some(id) =
                                        v["colorMask"].as_str().filter(|id| !id.is_empty())
                                    {
                                        Some(draw.grade_matte(&p, t, id)?)
                                    } else if (v["draft"]["op"] == "lettering"
                                        || v["draft"]["op"] == "animate"
                                            && v["draft"]["id"]
                                                .as_str()
                                                .and_then(|id| p.clip(id).ok())
                                                .is_some_and(|a| a.lettering()))
                                        && v["original"] != true
                                    {
                                        Some(draw.type_drag(&p, t, &text(&v["draft"], "id")?)?)
                                    } else if v["draft"]["op"] == "set"
                                        && v["original"] != true
                                        && visible_only
                                        && let Some(id) = v["draft"]["id"].as_str()
                                        && v["draft"]["values"].as_object().is_some_and(|args| {
                                            args.keys().all(|k| {
                                                matches!(
                                                    k.as_str(),
                                                    "x" | "y"
                                                        | "dx"
                                                        | "dy"
                                                        | "angle"
                                                        | "scale"
                                                        | "pivot"
                                                )
                                            })
                                        })
                                    {
                                        Some(draw.place_drag(&p, t, id)?)
                                    } else if v["draft"]["op"] == "grade"
                                        && v["original"] != true
                                        && v["colorBefore"].as_str().is_none_or(str::is_empty)
                                        && v["draft"]["change"].as_object().is_some_and(|obj| {
                                            obj.keys().all(|k| {
                                                matches!(
                                                    k.as_str(),
                                                    "radius" | "feather" | "values" | "bypass"
                                                )
                                            }) && obj.get("bypass").is_none_or(|v| v == false)
                                        })
                                        && let Some(id) = v["draft"]["id"].as_str()
                                    {
                                        Some(draw.grade_drag(&p, t, id)?)
                                    } else if matches!(
                                        v["quality"].as_str(),
                                        Some("proxy" | "scrub")
                                    ) && !v["draft"].is_object()
                                        && v["original"] != true
                                    {
                                        if let Some(draft) = frameweft::proxy::preview(&p) {
                                            draw.frame(&draft, t, false).ok()
                                        } else {
                                            None
                                        }
                                    } else {
                                        None
                                    };
                                    match cached {
                                        Some(im) => Ok(im),
                                        None if (v["quality"] == "scrub"
                                            || v["settled"] == true)
                                            && !v["draft"].is_object() =>
                                        {
                                            draw.timeline_frame(
                                                &p,
                                                t,
                                                v["original"] == true,
                                                (w, h),
                                                v["quality"] == "scrub",
                                            )
                                        }
                                        None => {
                                            draw.display_frame(&p, t, v["original"] == true, w, h)
                                        }
                                    }
                                },
                            )?;
                            timing.mark("drawEnd");
                            drop(draw);
                            if im.dimensions() != (w, h) {
                                im = frameweft::preview::resize(&im, w, h);
                            }
                            let im = Arc::new(im);
                            if let Some(k) = key {
                                self.stills.lock().unwrap().remember(k, &im)
                            }
                            im
                        };
                        let scope = (v["scope"] == true).then(|| frameweft::grade::scopes(&im));
                        timing.mark("pack");
                        let shared = v["shared"] == true
                            && self.display.send(
                                im.as_raw(),
                                0,
                                DisplayMap::bytes(&v, "capacity", 0).min(SURFACE_BYTES),
                            );
                        timing.mark(if shared {"shared"}else{"inline"});
                        let header = if jog { 16 } else { 8 };
                        let mut data =
                            Vec::with_capacity(if shared { header } else { im.len() + header });
                        data.extend(im.width().to_le_bytes());
                        data.extend(im.height().to_le_bytes());
                        if jog {
                            data.extend(t.to_le_bytes());
                        }
                        if !shared {
                            data.extend_from_slice(im.as_raw())
                        }
                        if let Some(wave) = scope {
                            data.extend(wave)
                        }
                        timing.mark("packed");
                        return Ok(("application/octet-stream", data));
                    }

                    "scan" => {
                        let c = p.clip(id)?;
                        ensure!(c.active(t), "请选择当前片段");
                        let img = Media::default().source(&p, c, t)?;
                        let r = if v["rect"].is_array() {
                            serde_json::from_value(v["rect"].clone())?
                        } else {
                            [0., 0., 1., 1.]
                        };
                        return reply(json!(scan(&img, r)?));
                    }
                    "variantCheck" => {
                        let rows: Vec<Map> = serde_json::from_value(v["rows"].clone())?;
                        return reply(json!(
                            rows.iter()
                                .map(|r| frameweft::quality::version(&p, r))
                                .collect::<Vec<_>>()
                        ));
                    }
                    "translate" => {
                        return reply(json!(translate(
                            &p,
                            &text(&v, "language")?,
                            &text(&v, "model")?
                        )?));
                    }
                    _ => return reply(json!(frameweft::quality::inspect(&p))),
                }
            }
            "pickDocument" => {
                drop(e);
                let mut formats = vec!["fw"];
                formats.extend_from_slice(VIDEO_EXTENSIONS);
                let all = ("Frameweft 工程和视频", formats.as_slice());
                let project = ("Frameweft 工程", &["fw"][..]);
                let video = ("视频", VIDEO_EXTENSIONS);
                let (title, filters) = match v["kind"].as_str() {
                    Some("video") => ("打开视频", [video, project, all]),
                    Some("project") => ("打开工程", [project, video, all]),
                    _ => ("打开工程或视频", [all, project, video]),
                };
                let mut picker = rfd::FileDialog::new().set_title(title);
                for (label, extensions) in filters {
                    picker = picker.add_filter(label, extensions);
                }
                return reply(json!(picker.pick_file()));
            }
            "collectionMovie" => {
                let path = canonical(&PathBuf::from(text(&v, "path")?))?;
                return reply(json!(frameweft::collect::movie_folder(&path).is_some()));
            }
            "collectPlan" | "collectProject" | "verifyCollection" => {
                use frameweft::collect;
                let p = e.h.snapshot();
                drop(e);
                if op == "collectPlan" {
                    let root = (*p).clone().home()?;
                    return reply(collect::plan(&root, true));
                }
                let verifying = op == "verifyCollection";
                ensure!(verifying || v["base"] == p.revision, "工程已更新，请重新查看交接范围");
                let title = if verifying { "选择包含 collection.json 的交接文件夹" }
                    else { "选择保存位置，程序将在其中新建工程副本" };
                return reply(self.job.work(|| {
                    let progress = |f, s: &str| self.job.set(f, s);
                    if verifying && let Some(file) = v["movie"].as_str() {
                        let path = canonical(std::path::Path::new(file))?;
                        let dir = collect::movie_folder(&path).context("未找到成片对应的交接目录")?;
                        let report = collect::verify(dir, &self.job.cancel, progress)?;
                        ensure!(report["movie"] == true || report["status"] == "blocked", "这份交接记录没有附带成片");
                        return Ok(report);
                    }
                    let Some(dir) = rfd::FileDialog::new().set_title(title).pick_folder() else {
                        return Ok(Value::Null);
                    };
                    if verifying {
                        return collect::verify(&dir, &self.job.cancel, progress);
                    }
                    let name = p.name.chars()
                        .filter(|c| !c.is_control() && !r#"<>:"/\|?*"#.contains(*c))
                        .take(48).collect::<String>();
                    let title = name.trim_matches([' ', '.']);
                    let stem = format!("Frameweft - {}", if title.is_empty() { "工程" } else { title });
                    let mut path = dir.join(&stem);
                    for n in 2.. {
                        if !path.try_exists()? { break; }
                        path = dir.join(format!("{stem} ({n})"));
                    }
                    let options = collect::Options { library: v["library"]==true, render:v["render"]==true };
                    collect::collect(&p, &path, options, &self.job.cancel, progress)
                })?);
            }
            "save" | "saveAs" => {
                if !e.save(op == "saveAs")? {
                    return reply(Value::Null);
                }
            }
            "recover" | "open" | "openVideo" | "demo" | "motionDemo" | "typeDemo" | "coastDemo"
            | "coastSource" | "coastRecut" | "prismDemo" | "pierDemo" | "new" => {
                let mut next = match op.as_str() {
                    "openVideo" => {
                        let path = PathBuf::from(text(&v, "path")?);
                        let epoch = e.epoch.clone();
                        let revision = e.h.p.revision.clone();
                        drop(e);
                        let p = self.job.work(|| from_video(&path, || {
                            ensure!(!self.job.cancel.load(Ordering::Relaxed), "已停止");
                            Ok(())
                        }))?;
                        e = self.edit.lock().unwrap();
                        ensure!(epoch == e.epoch && revision == e.h.p.revision && e.review.is_none(),
                                "当前工程已更改，请重新打开视频");
                        selected = p.clips[0].id.clone();
                        Editor::new(p, None, false)
                    }
                    "new" => {
                        let p = Project::new(
                            &text(&v, "name")?,
                            num(&v, "w", 1920) as u32,
                            num(&v, "h", 1080) as u32,
                            30,
                        )
                        .with_rate(frameweft::clock::Rate::parse(&v["fps"], 30.into())?);
                        p.check()?;
                        Editor::new(p, None, false)
                    }
                    "recover" => {
                        let mut a = Editor::new(recovery::open(&text(&v, "copy")?)?, None, false);
                        a.needs_copy = true;
                        a.notice = "已恢复为副本，保存时请选择新文件名".into();
                        a.h.saved.clear();
                        a
                    }
                    "demo" => Editor::new(Project::load(&sample())?, None, true),
                    "typeDemo" => Editor::new(Project::load(&type_sample())?, None, true),
                    "motionDemo" => Editor::new(Project::load(&motion_sample())?, None, true),
                    "pierDemo" => {
                        Editor::new(Project::load(&prism_sample("pier.fw"))?, None, true)
                    }
                    "prismDemo" => {
                        Editor::new(Project::load(&prism_sample("moved.fw"))?, None, true)
                    }
                    "coastSource" => {
                        Editor::new(Project::load(&coast_sample("scene.fw"))?, None, true)
                    }
                    "coastDemo" => {
                        Editor::new(Project::load(&coast_sample("headlines.fw"))?, None, true)
                    }
                    "coastRecut" => {
                        Editor::new(Project::load(&coast_sample("recut.fw"))?, None, true)
                    }
                    _ => {
                        let path = if let Some(s) = v["path"].as_str() {
                            PathBuf::from(s)
                        } else {
                            pick!(
                                rfd::FileDialog::new()
                                    .add_filter("Frameweft", &["fw"])
                                    .pick_file()
                            )
                        };
                        ensure!(ext(&path) == "fw", "请打开 .fw 工程");
                        let demo = built_in(&path);
                        Editor::new(
                            Project::load(&path)?,
                            if demo { None } else { Some(path) },
                            demo,
                        )
                    }
                };
                if op == "recover" {
                    // The snapshot remains selectable. Start writing this
                    // session's own copy only when the user edits it.
                    recovery_writer().clear();
                } else {
                    next.autosave();
                }
                *e = next;
                *self.translation.lock().unwrap() = None;
                self.assistant.clear_audio();
                self.assistant.reset();
                frameweft::vos::clear_features();
                frameweft::dependency::clear();
                *self.reading.lock().unwrap() = None;
                *self.proof.lock().unwrap() = None;
                *self.version.lock().unwrap() = None;
                *self.filmstrip.lock().unwrap() = Default::default();
                *self.draw.lock().unwrap() = Renderer::default()
            }
            "undo" | "redo" => {
                e.travel(op == "redo")?;
                e.autosave()
            }
            "import" => {
                let epoch = e.epoch.clone();
                let level = e.h.p.trail.len();
                drop(e);
                let paths: Vec<PathBuf> = if v["paths"].is_array() {
                    serde_json::from_value(v["paths"].clone())?
                } else {
                    pick!(media_dialog().pick_files())
                };
                let mut errors = vec![];
                let mut ready = vec![];
                self.job.work(|| {
                    for (index, path) in paths.iter().enumerate() {
                        if self.job.cancel.load(Ordering::Relaxed) {
                            errors
                                .push(format!("已停止，还有 {} 份素材未入库", paths.len() - index));
                            break;
                        }
                        let name = path.file_name().unwrap_or_default().to_string_lossy();
                        self.job.set(
                            index as f64 / paths.len() as f64,
                            &format!("导入 {}/{} · {name}", index + 1, paths.len()),
                        );
                        match frameweft::relink::identify(path, || {
                            ensure!(!self.job.cancel.load(Ordering::Relaxed), "已停止");
                            Ok(())
                        }) {
                            Ok(a) => ready.push(a),
                            Err(err) => errors.push(format!("{name} · {err}")),
                        }
                    }
                    Ok(())
                })?;
                e = self.edit.lock().unwrap();
                ensure!(
                    e.epoch == epoch && e.review.is_none() && level == e.h.p.trail.len(),
                    "已切换工程或编辑层级，未导入"
                );
                // A replacement picker belongs to a specific reviewed analysis.
                // A normal media import may still append to a later cut.
                ensure!(
                    v.get("base").is_none_or(|r| *r == e.h.p.revision),
                    "工程已变化，请重新选择替换位置"
                );
                let mut p = e.h.p.clone();
                for a in ready {
                    match attach_media(&mut p, a, v["append"] != false) {
                        Ok(id) => {
                            if selected.is_empty() {
                                selected = id
                            }
                        }
                        Err(err) => errors.push(err.to_string()),
                    }
                }
                if !selected.is_empty() {
                    e.change(p, "")?
                }
                e.notice = errors.join("\n");
                if v["ticketOnly"] == true {
                    return reply(
                        json!({"revision":e.h.p.revision,"id":selected,"notice":e.notice,"epoch":e.epoch}),
                    );
                }
            }
            "relinkInspect" | "relinkFolder" => {
                ensure!(e.h.p.trail.is_empty(), "请回到主时间线再重连素材");
                let doc = e.h.snapshot();
                let epoch = e.epoch.clone();
                e.pending_media = None;
                drop(e);
                if op == "relinkInspect" {
                    let path = pick!(media_dialog().set_title("重新定位原片").pick_file());
                    let (candidate, report) = self.job.work(|| {
                        self.job.set(0.1, "核对原片内容");
                        let candidate = frameweft::relink::identify(&path, || {
                            ensure!(!self.job.cancel.load(Ordering::Relaxed), "已取消");
                            Ok(())
                        })?;
                        let report = frameweft::relink::preview(&doc, id, &candidate)?;
                        Ok((candidate, report))
                    })?;
                    let mut live = self.edit.lock().unwrap();
                    ensure!(
                        live.epoch == epoch && live.h.p.revision == doc.revision,
                        "工程已变化，请再次核对"
                    );
                    live.pending_media = Some((id.into(), doc.revision.clone(), candidate));
                    return reply(report);
                }
                let dir = pick!(
                    rfd::FileDialog::new()
                        .set_title("按原始文件名和内容重连")
                        .pick_folder()
                );
                let mut draft = (*doc).clone();
                let report = self.job.work(|| {
                    frameweft::relink::folder(&mut draft, &dir, |r, name| {
                        ensure!(!self.job.cancel.load(Ordering::Relaxed), "已取消");
                        self.job.set(r, name);
                        Ok(())
                    })
                })?;
                e = self.edit.lock().unwrap();
                ensure!(
                    e.epoch == epoch && e.review.is_none() && e.h.p.revision == doc.revision,
                    "工程已变化，请再次核对"
                );
                let n = report["linked"].as_array().map_or(0, Vec::len);
                if n > 0 {
                    e.change(draft, "")?;
                    *self.version.lock().unwrap() = None;
                    *self.filmstrip.lock().unwrap() = Default::default();
                    *self.draw.lock().unwrap() = Renderer::default();
                }
                e.notice = format!("已重连 {n} 份素材");
                for v in report["pending"].as_array().into_iter().flatten().take(8) {
                    e.notice.push_str(&format!(
                        "\n{} · {}",
                        v["name"].as_str().unwrap_or(""),
                        v["reason"].as_str().unwrap_or("")
                    ))
                }
            }
            "relink" => {
                let (which, revision, a) = e.pending_media.take().context("请先核对新素材")?;
                ensure!(
                    id == which && e.h.p.revision == revision,
                    "工程已变化，请重新定位"
                );
                let mut draft = e.h.p.clone();
                frameweft::relink::bind(
                    &mut draft,
                    id,
                    a,
                    v["policy"].as_str().unwrap_or_default(),
                )?;
                e.change(draft, "")?;
                *self.version.lock().unwrap() = None;
                *self.filmstrip.lock().unwrap() = Default::default();
                *self.draw.lock().unwrap() = Renderer::default();
            }
            "csv" | "captions" => {
                let file = match op.as_str() {
                    "csv" => rfd::FileDialog::new()
                        .add_filter("版本表", &["csv", "json"])
                        .pick_file(),
                    _ => rfd::FileDialog::new()
                        .add_filter("字幕", &["srt", "vtt"])
                        .pick_file(),
                };
                let (p, a) = transaction(&e.h.p, &json!({"op":op,"id":id,"path":pick!(file)}))?;
                selected = a;
                e.change(p, "")?;
                *self.version.lock().unwrap() = None;
                *self.filmstrip.lock().unwrap() = Default::default();
                *self.draw.lock().unwrap() = Renderer::default()
            }
            "showExport" => {
                drop(e);
                ensure!(v.get("path").is_none(), "请使用刚导出的成片回执");
                let movie = self.movie.lock().unwrap();
                let movie = movie.as_ref().filter(|m| v["receipt"] == m.token)
                    .context("导出回执已失效，请在文件夹中查看成片")?;
                movie.show(&text(&v, "action")?)?;
                return reply(json!({"ok": true}));
            }
            "chooseExport" => {
                let p = e.h.snapshot();
                ensure!(v["base"] == p.revision, "工程已改变，请重新核对导出内容");
                let epoch = e.epoch.clone();
                drop(e);
                let path = pick!(rfd::FileDialog::new().add_filter("MP4", &["mp4"])
                    .set_title("选择导出位置").set_file_name(format!("{}.mp4", p.name)).save_file());
                let token = uid();
                let info = json!({"path":path, "exists":path.exists(), "token":token});
                *self.destination.lock().unwrap() = Some(ExportDestination {
                    token, epoch, base: p.revision.clone(), path,
                });
                return reply(info);
            }
            "snapshot" | "layer" | "subtitles" | "template" | "export" | "batch" | "formats" => {
                let mut p = e.h.snapshot();
                let destination = if op == "export" && v.get("token").is_some() {
                    let guard = self.destination.lock().unwrap();
                    let chosen = guard.as_ref().filter(|d| d.token == v["token"] &&
                        d.epoch == e.epoch && d.base == p.revision && v["base"] == p.revision)
                        .context("导出位置或工程已改变，请重新选择")?;
                    Some(chosen.path.clone())
                } else { None };
                if op == "formats"
                    && let Some(session) = v["session"].as_str()
                {
                    p = self
                        .framing
                        .lock()
                        .unwrap()
                        .as_ref()
                        .filter(|d| {
                            d.epoch == e.epoch && d.base == p.revision && d.session == session
                        })
                        .context("请先预览取景")?
                        .project
                        .clone()
                }
                drop(e);
                if !p.trail.is_empty()
                    && matches!(op.as_str(), "export" | "template" | "batch" | "subtitles")
                {
                    p = Arc::new((*p).clone().home()?);
                }
                if op == "export"
                    && let Some(tag) = v["language"].as_str()
                {
                    let row = p
                        .variants
                        .iter()
                        .find(|m| m.get("name").is_some_and(|s| s == tag))
                        .context("请选择已有版本")?;
                    p = Arc::new(frameweft::template::variant_inner(&p, row, false).0);
                }
                if op == "batch"
                    && let Some(langs) = v["languages"].as_array()
                {
                    Arc::make_mut(&mut p)
                        .variants
                        .retain(|r| r.get("name").is_some_and(|s| langs.iter().any(|x| x == s)));
                }
                let retry = op == "batch" && v.get("retryRows").is_some();
                if retry {
                    let indexes: Vec<usize> = serde_json::from_value(v["retryRows"].clone())?;
                    frameweft::template::retry_rows(Arc::make_mut(&mut p), &v["base"], &indexes)?;
                }
                let extension = match op.as_str() {
                    "snapshot" | "layer" => "png",
                    "subtitles" => {
                        if v["vtt"] == true {
                            "vtt"
                        } else {
                            "srt"
                        }
                    }
                    "template" => "csv",
                    _ => "mp4",
                };
                let file = if let Some(path) = destination {
                    path
                } else if op == "batch" || op == "formats" {
                    pick!(
                        rfd::FileDialog::new()
                            .set_title("选择批量导出的文件夹")
                            .pick_folder()
                    )
                } else {
                    pick!(
                        (if op == "template" {
                            rfd::FileDialog::new()
                                .add_filter("CSV 表格", &["csv"])
                                .add_filter("JSON 版本表", &["json"])
                        } else {
                            rfd::FileDialog::new().add_filter(extension, &[extension])
                        })
                        .set_file_name(format!("{}.{}", p.name, extension))
                        .save_file()
                    )
                };
                let file = if retry { file.join(format!("重试-{}", uid())) } else { file };
                let mut results = Value::Null;
                let mut output = Value::Null;
                let fast = v["fast"] == true && matches!(op.as_str(), "batch" | "export");
                let encoding = Encoding::select(
                    &p,
                    if op == "export" {
                        num(&v, "crf", 18)
                    } else {
                        18
                    },
                    fast,
                );
                match op.as_str() {
                    "snapshot" => snapshot(&p, t, &file, v["original"] == true)?,
                    "layer" => frameweft::render::layer_png(&p, id, t, &file)?,
                    "subtitles" => subtitles(&p, &file, v["locale"].as_str())?,
                    "template" => csv_out(&p, &file)?,
                    "formats" => {
                        let dims: Vec<[u32; 2]> = serde_json::from_value(v["dims"].clone())?;
                        let change = serde_json::from_value(v["change"].clone())?;
                        results = self.job.work(|| {
                            frameweft::framing::formats(
                                &p,
                                &file,
                                &dims,
                                change,
                                true,
                                v["versions"] == true,
                                &self.job.cancel,
                                |r, name| self.job.set(r, name),
                            )
                        })?
                    }
                    "batch" => {
                        results = self.job.work(|| {
                            batch_encoded(&p, &file, encoding, &self.job.cancel, |r, name| {
                                self.job.set(r, name)
                            })
                        })?
                    }
                    _ => output = self.job.work(|| {
                        let range = serde_json::from_value::<Option<[i64;2]>>(v["range"].clone())?
                            .unwrap_or([0,p.duration()]);
                        let output = frameweft::encode::Delivery { range, replace:false };
                        export_with_report(&p, &file, encoding, output, &self.job.cancel, |r| {
                            self.job.set(r, "编码视频")
                        })
                    })?,
                }
                let mut response = json!({"path":file,"results":results,"output":output,"encoder":encoding.name(&p),"fallback":fast&&!encoding.hardware});
                if op == "export" {
                    let movie = export::Movie::record(&file);
                    if let Some(done) = &movie {
                        response["receipt"] = json!(done.token);
                    }
                    *self.movie.lock().unwrap() = movie;
                }
                return reply(response);
            }
            "queue" => {
                drop(e);
                let source = pick!(
                    rfd::FileDialog::new()
                        .set_title("选择多条成片清单")
                        .add_filter("JSON", &["json"])
                        .pick_file()
                );
                let dest = pick!(
                    rfd::FileDialog::new()
                        .set_title("选择输出目录")
                        .pick_folder()
                );
                let result = self
                    .job
                    .work(|| queue(&source, &dest, &self.job.cancel, |r, n| self.job.set(r, n)))?;
                return reply(json!({"results":result,"path":dest}));
            }
            "offline" => {
                let draft = e.h.snapshot();
                drop(e);
                let language = text(&v, "language")?;
                return reply(json!(self.job.work(|| offline(
                    &draft,
                    &language,
                    &self.job.cancel,
                    |r, n| self.job.set(r, n)
                ))?));
            }
            "voice" => {
                let file = pick!(
                    rfd::FileDialog::new()
                        .set_title("保存新配音 · 请选择新文件名")
                        .add_filter("WAV", &["wav"])
                        .set_file_name(format!("配音-{}.wav", t))
                        .save_file()
                );
                let mut draft = e.h.p.clone();
                ensure!(draft.tracks < 64, "轨道数已满");
                selected = narrate(
                    &mut draft,
                    &text(&v, "script")?,
                    num(&v, "voice", 0) as u32,
                    t,
                    &file,
                )?;
                e.change(draft, "")?
            }
            "speech" => {
                let mut draft = e.h.p.clone();
                let rev = draft.revision.clone();
                drop(e);
                let n = self.job.work(|| {
                    transcribe(
                        &mut draft,
                        &text(&v, "lang")?,
                        v["turbo"] == true,
                        v["english"] == true,
                        v["replace"] == true,
                        &self.job.cancel,
                        |r, n| self.job.set(r, n),
                    )
                })?;
                let mut e = self.edit.lock().unwrap();
                ensure!(rev == e.h.p.revision, "工程已改变，转写未写入");
                let id = draft.clips[draft.clips.len() - n].id.clone();
                e.change(draft, "")?;
                e.notice = format!("已插入 {n} 条字幕，请校对文字和时间码");
                return reply(e.state(&id, &view_base));
            }
            "prepareVos" => {
                drop(e);
                frameweft::vos::prepare()?;
                return reply(json!(true));
            }
            "mattePreview" => {
                let p = e.h.snapshot();
                drop(e);
                let mut c = p.clip(id)?.clone();
                c.raw_motion = v["hard"] == true;
                c.spill = v["spill"].as_f64().unwrap_or(c.spill).clamp(0., 1.);
                c.alpha_bias = v["bias"].as_f64().unwrap_or(c.alpha_bias).clamp(-0.5, 0.5);
                let im = self.draw.lock().unwrap().matte_view(&p, &c, t)?;
                let (w, h) = fit(&p, p.asset(&c.asset)?);
                let r = c.region(t);
                let mut data = Vec::with_capacity(24 + im.as_raw().len());
                for n in [
                    im.width(),
                    im.height(),
                    w,
                    h,
                    (r[0] * w as f64).round() as u32,
                    (r[1] * h as f64).round() as u32,
                ] {
                    data.extend(n.to_le_bytes())
                }
                data.extend(im.into_raw());
                return Ok(("application/octet-stream", data));
            }
            "nestedFields" => {
                let p = e.h.snapshot();
                drop(e);
                return reply(frameweft::template::nested_fields(&p));
            }
            "versionFrame" => {
                let p = e.h.snapshot();
                drop(e);
                let values: Map = serde_json::from_value(v["row"].clone())?;
                let draft = {
                    let mut snap = self.version.lock().unwrap();
                    if let Some((origin, row, project)) = snap.as_ref()
                        && origin.ptr_eq(&Arc::downgrade(&p))
                        && *row == values
                    {
                        project.clone()
                    } else {
                        let draft =
                            Arc::new(frameweft::template::variant_inner(&p, &values, false).0);
                        *snap = Some((Arc::downgrade(&p), values, draft.clone()));
                        draft
                    }
                };
                let scale = (900. / draft.width.max(draft.height) as f64).min(1.);
                let (w, h) = (
                    (draft.width as f64 * scale).round().max(1.) as u32,
                    (draft.height as f64 * scale).round().max(1.) as u32,
                );
                let im = self.draw.lock().unwrap().display_frame(
                    &draft.frame_view(t),
                    t,
                    v["original"] == true,
                    w,
                    h,
                )?;
                return self.display.bitmap(&v, &im, 93);
            }
            "objects" => {
                let p = e.h.snapshot();
                drop(e);
                let mut view = frameweft::api::objects::snapshot(&p);
                view["durable"] = true.into();
                return reply(view);
            }
            "versionProof" => {
                ensure!(v["base"]==e.h.p.revision, "工程已更新，请重新审阅");
                let p=e.h.snapshot();
                drop(e);
                return reply(frameweft::multilingual::review::frame(
                    &p, &text(&v,"locale")?, t, &[id], &mut self.task_draw.lock().unwrap(), &AtomicBool::new(false)
                )?);
            }
            "versionReview" => {
                let p = e.h.snapshot();
                drop(e);
                return reply(frameweft::multilingual::review::local(&p, &v)?);
            }
            "objectPair" => {
                ensure!(v["base"] == e.h.p.revision, "工程已更新，请重新选择");
                let [a,b]: [String;2]=serde_json::from_value(v["ids"].clone())?;
                return reply(frameweft::api::objects::pair(&e.h.p,&a,&b)?);
            }
            "objectVisits" => {
                let p=e.h.snapshot();
                drop(e);
                let c=p.clip(id)?;
                let coverage=frameweft::objects::coverage(&p,id,[c.start,c.end()])?;
                return reply(json!({"base":p.revision,"id":id,"coverage":coverage}));
            }
            "objectRisks" => {
                let p = e.h.snapshot();
                drop(e);
                let offset = v["offset"].as_u64().unwrap_or(0) as usize;
                return reply(frameweft::api::objects::risks(&p, p.clip(id)?, offset));
            }
            "trialEdit" => {
                // A local, reversible edit preview. Never execute paths or service
                // operations here. The same epoch and revision gate every frame.
                let epoch = e.epoch.clone();
                let base = e.h.snapshot();
                ensure!(v["base"] == base.revision && e.review.is_none(), "工程已改变，请重新选择");
                drop(e);
                let ops = v["ops"].as_array().context("请提供试改动作")?;
                let (mut project,target,task)=if let [cmd]=ops.as_slice() && cmd["op"]=="setTextSpan" {
                    let (selection,p,out)=frameweft::review::canvas::segment(&base,cmd)?;
                    (p,out.id,Some(CanvasCheck::selected(&base,selection)?))
                }else if let [cmd]=ops.as_slice() && cmd["op"]=="cutout" {
                    let check=CanvasCheck::begin(&base,&v)?.context("请先框选要保护的原片前景")?;
                    ensure!(matches!(check.selection.goal,frameweft::review::canvas::Goal::Foreground{..})
                        && cmd["id"]==check.selection.source_id,"需要原片前景选区");
                    let (p,target)=transaction(&base,&v)?;
                    (p,target,Some(check))
                }else{
                    ensure!(!ops.is_empty() && ops.iter().all(|op| matches!(op["op"].as_str(),
                        Some("set" | "setObjectText" | "bind" | "planeOptions" | "layout" | "apply" | "variants" | "plate"))), "请使用可预览的编辑动作");
                    let (p,target)=transaction(&base,&v)?;
                    (p,target,None)
                };
                project.revision = uid();
                let checks = if ops.iter().any(|op| op["op"] == "layout") {
                    frameweft::quality::layout_checks(&project, &target)
                } else { vec![] };
                let e = self.edit.lock().unwrap();
                ensure!(epoch == e.epoch && base.revision == e.h.p.revision && e.review.is_none(),
                    "工程已改变，请重新试改");
                let session = uid();
                let handle = json!({"session":session,"base":base.revision,"id":target,"checks":checks,"verify":task.is_some()});
                *self.appearance.lock().unwrap() = Some(FrameTrial {
                    task, session, epoch, id: target, base: base.revision.clone(), project: Arc::new(project)
                });
                return reply(handle);
            }
            "pick" => {
                let p = e.h.snapshot();
                drop(e);
                let point = serde_json::from_value(v["point"].clone())?;
                return reply(
                    self.picker
                        .lock()
                        .unwrap()
                        .pick(&p, t, point, v["id"].as_str())?,
                );
            }
            "readLine" => {
                let p = e.h.snapshot();
                drop(e);
                ensure!(v["base"] == p.revision, "工程已变化，请重新点选");
                let quad = serde_json::from_value(v["quad"].clone())?;
                let frame = self.picker.lock().unwrap().cached_source(&p, id, t);
                return reply(match frame {
                    Some(im) => frameweft::vision::line::suggest(&im, quad)?,
                    None => frameweft::vision::line::read(&p, id, t, quad)?,
                });
            }
            "textSpan" => {
                let p = e.h.snapshot();
                drop(e);
                let rect = serde_json::from_value(v["rect"].clone())?;
                return reply(self.job.work(|| {
                    self.job.set(0.1, "定位文字时段");
                    let stop=|| {
                        ensure!(!self.job.cancel.load(Ordering::Relaxed), "已取消");
                        Ok(())
                    };
                    let corners = serde_json::from_value(v["quad"].clone())?;
                    frameweft::pick::picked_span(&p, id, t, rect, corners, v["near"]==true, stop)
                })?);
            }
            "matchChoices" => {
                let p=e.h.snapshot();
                ensure!(v["base"]==p.revision && e.review.is_none(),"工程已变化，请重新选择原片");
                drop(e);
                let asset=p.asset(&p.clip(id)?.asset)?;
                let source=fs::metadata(&asset.path).context("请先重新定位原片")?;
                let media=(source.len(),source.modified()?);
                return reply(frameweft::review::desk::match_choices(&p,id,&media,v.get("board"))?);
            }
            "correctAppearance" => {
                return reply(json!(frameweft::blueprint::correct(&e.h.p, &v)?));
            }
            "motif" => {
                let p = e.h.snapshot();
                drop(e);
                return reply(self.job.work(|| {
                    frameweft::blueprint::search(&p, &v, |r| {
                        ensure!(!self.job.cancel.load(Ordering::Relaxed), "已取消");
                        self.job.set(r, "匹配同一图形的其它位置");
                        Ok(())
                    })
                })?);
            }
            "blueprint" => {
                let mut p = e.h.p.clone();
                drop(e);
                if let Some(cat) = v.get("index") {
                    ensure!(
                        cat["start"] == v["start"] && cat["end"] == v["end"],
                        "请重新确认文字索引范围"
                    );
                    frameweft::text_index::attach(&mut p, id, cat)?;
                }
                return reply(self.job.work(|| {
                    frameweft::blueprint::analyze(
                        &p,
                        id,
                        num(&v, "start", 0),
                        num(&v, "end", p.duration()),
                        |r| {
                            ensure!(!self.job.cancel.load(Ordering::Relaxed), "已取消");
                            self.job.set(
                                r,
                                if r < 0.68 {
                                    "识别画面文字"
                                } else if r < 0.88 {
                                    "分析镜头与图形"
                                } else {
                                    "校对运动与重复位置"
                                },
                            );
                            Ok(())
                        },
                    )
                })?);
            }
            "readRegion" | "readPrepare" | "readSheet" | "readSend" | "readFill" => {
                use frameweft::reading as rc;
                let epoch = e.epoch.clone();
                let p = e.h.snapshot();
                drop(e);
                return reply(self.job.work(|| {
                    let check = || -> Result<()> {
                        ensure!(!self.job.cancel.load(Ordering::Relaxed), "已取消");
                        Ok(())
                    };
                    if op == "readRegion" {
                        return self.keep_read(&p, &epoch, id, rc::region(&p, id, t, &v, check)?);
                    }
                    if op == "readPrepare" {
                        *self.proof.lock().unwrap() = None;
                        let plan = rc::prepare(
                            &p,
                            id,
                            num(&v, "start", 0),
                            num(&v, "end", p.duration()),
                            v["refresh"] == true,
                            |f| {
                                check()?;
                                self.job.set(f, "在本机定位字行与时间范围");
                                Ok(())
                            },
                        )?;
                        return self.keep_read(&p, &epoch, id, plan);
                    }
                    let handle = if let Some(s) = v["plan"]["handle"].as_str() {
                        s.to_owned()
                    } else {
                        // Returning from manual review can include user corrections.
                        ensure!(
                            v["plan"]["base"] == p.revision
                                && v["plan"]["clip"] == id
                                && op != "readSend",
                            "工程已变化，请重开文字索引"
                        );
                        text(
                            &self.keep_read(&p, &epoch, id, v["plan"].clone())?,
                            "handle",
                        )?
                    };
                    let mut plan = self.read_plan(&p, &epoch, id, &handle)?;
                    let detail = v["detail"] == true;
                    let scene = v["overview"] == true;
                    let page = num(&v, "page", 0).max(0) as usize;
                    if op == "readSheet" {
                        let pack = rc::sheet(&p, &plan, page, detail, scene, check)?;
                        let mut reply = pack.preview()?;
                        let ticket = uid();
                        reply["proof"] = ticket.clone().into();
                        reply["handle"] = handle.clone().into();
                        *self.proof.lock().unwrap() = Some(PageProof {
                            token: ticket,
                            handle,
                            page,
                            detail,
                            overview: scene,
                            pack,
                        });
                        return Ok(reply);
                    }
                    let mut issue = None::<String>;
                    let mut usage = vec![];
                    if op == "readFill" {
                        // An empty local resume only rebinds the existing rows.
                        if !v["rows"].as_array().is_some_and(Vec::is_empty)
                            || v.get("extra").is_some()
                        {
                            rc::feed(&p, Arc::make_mut(&mut plan), &v, check)?;
                        }
                    } else {
                        let cap = if detail { rc::CAP / 2 } else { rc::CAP };
                        let pages = rc::pending(&plan).div_ceil(cap).max(1);
                        let n = num(&v, "limit", 1);
                        ensure!(
                            n > 0 && n as usize <= pages,
                            "待识读页数已变化，请重新核对发送范围"
                        );
                        let allowed = frameweft::dependency::Input::of(&p, id)?;
                        let proof = self
                            .proof
                            .lock()
                            .unwrap()
                            .take()
                            .context("请先预览将要发送的裁图")?;
                        ensure!(
                            v["proof"] == proof.token
                                && proof.handle == handle
                                && proof.page == page
                                && proof.detail == detail
                                && proof.overview == scene
                                && (n == 1 || page == 0),
                            "预览已变化，请重新确认"
                        );
                        let mut first = Some(proof.pack);
                        for i in 0..n {
                            if i > 0 && self.job.pause.load(Ordering::Relaxed) {
                                issue = Some(format!(
                                    "已暂停，完成 {i} 页 · 剩余 {} 个字行",
                                    rc::pending(&plan)
                                ));
                                break;
                            }
                            self.job.set(
                                (i as f64 + 0.28) / n as f64,
                                &format!("识读字行 · 第 {} / {} 页", i + 1, n),
                            );
                            let turn = (|| -> Result<bool> {
                                check()?;
                                let pack = if let Some(f) = first.take() {
                                    f
                                } else {
                                    rc::sheet(&p, &plan, 0, detail, false, check)?
                                };
                                // Revalidate the user's approved source and range for each
                                // upload. Changing an unrelated title does not invalidate it.
                                let current = {
                                    let live = self.edit.lock().unwrap();
                                    ensure!(live.epoch == epoch, "已切换工程，停止发送画面");
                                    live.h.snapshot()
                                };
                                allowed.check(&current)?;
                                let mut out =
                                    self.assistant.read_sheet(&pack, &v["approved"], check)?;
                                self.job.set((i as f64 + 0.8) / n as f64, "校准原片位置");
                                // Commit a page as one unit. Keep earlier pages on interruption.
                                rc::feed(&p, Arc::make_mut(&mut plan), &out, check)?;
                                let missed = num(&out, "missing", 0) > 0;
                                out.as_object_mut().unwrap().retain(|k, _| {
                                    matches!(
                                        k.as_str(),
                                        "ms" | "model" | "input" | "output" | "missing"
                                    )
                                });
                                usage.push(out);
                                Ok(missed)
                            })();
                            match turn {
                                Ok(false) => {}
                                Ok(true) => {
                                    issue = Some("服务未读完本页，可继续补读".into());
                                    break;
                                }
                                Err(e) => {
                                    issue = Some(e.to_string());
                                    break;
                                }
                            }
                        }
                    }
                    let live = self.edit.lock().unwrap();
                    ensure!(live.epoch == epoch, "已切换工程，未写入此前的识读结果");
                    let current = live.h.snapshot();
                    drop(live);
                    self.read_plan(&current, &epoch, id, &handle)?;
                    if plan["base"] != current.revision {
                        Arc::make_mut(&mut plan)["base"] = current.revision.clone().into()
                    }
                    let mut catalog = rc::catalog(&current, &plan)?;
                    catalog["pending"] = rc::pending(&plan).into();
                    // The user may continue editing while the results are parked.
                    // Keep the completed plan behind the same validated local handle,
                    // so an unrelated revision can rebind it without sending again.
                    if let Some(slot) = self
                        .reading
                        .lock()
                        .unwrap()
                        .as_mut()
                        .filter(|r| r.epoch == epoch && r.handle == handle)
                    {
                        slot.plan = plan;
                    }
                    Ok(json!({"catalog":catalog,"usage":usage,"issue":issue}))
                })?);
            }
            "textQuery" => {
                let snapshot = e.h.snapshot();
                drop(e);
                return reply(frameweft::text_index::query(
                    &snapshot,
                    id,
                    v["query"].as_str().unwrap_or(""),
                    v["frame"].as_i64(),
                )?);
            }
            "typeSample" => {
                let mut p = e.h.p.layer_view(id);
                drop(e);
                let mut cmd = v["item"].clone();
                cmd["id"] = json!(id);
                cmd["op"] = json!("patch");
                let c = p.clip(id)?;
                let (w, h) = fit(&p, p.asset(&c.asset)?);
                let reuse = frameweft::reading::replacement(&p, &cmd)?;
                let layer = if let Some(change) = reuse {
                    // Do not insert a second copy of an existing repair layer.
                    let dest = p.edit(&change)?;
                    Some(p.clip(&dest)?.clone())
                } else {
                    None
                };
                p.clips
                    .retain(|a| a.id == id || a.parent == id && a.finish.is_some());
                let key = if let Some(c) = layer {
                    let dest = c.id.clone();
                    p.clips.retain(|z| z.id != dest);
                    p.clips.push(c);
                    dest
                } else if frameweft::typography::typed(&cmd) {
                    let a = num(&cmd, "start", 0);
                    let b = num(&cmd, "end", p.duration());
                    ensure!(a < b, "请检查文字范围");
                    let sample = num(&cmd, "t", a).clamp(a, b - 1);
                    if cmd["projected"] == true
                        && (cmd["manual"] == true
                            || cmd["verified"]
                                .as_array()
                                .is_none_or(|h| h.len() != (b - a) as usize))
                    {
                        cmd["start"] = sample.into();
                        cmd["end"] = (sample + 1).into()
                    }
                    frameweft::typography::materialize(&mut p, &cmd, &mut Media::default(), |_| {
                        Ok(())
                    })?
                } else {
                    extract(&mut p, &cmd)?
                };
                p.clips.retain(|a| a.id == id || a.id == key);
                p.clips.sort_by_key(|a| a.id != id);
                let mut draw = self.draw.lock().unwrap();
                p.check()?;
                let patch = p.clip(&key)?;
                let t = num(&v, "frame", num(&cmd, "t", patch.start))
                    .clamp(patch.start, patch.start + (patch.len - 1).max(0));
                let src = &mut p.clips[0];
                src.hidden = false;
                src.x = p.width as f64 / 2.;
                src.y = p.height as f64 / 2.;
                src.scale = 1.;
                src.angle = 0.;
                src.keys.clear();
                src.fade_in = 0;
                src.fade_out = 0;
                src.opacity = 1.;
                let im = draw.frame(&p, t, false)?;
                drop(draw);
                let im =
                    image::imageops::crop_imm(&im, (p.width - w) / 2, (p.height - h) / 2, w, h)
                        .to_image();
                return self.display.bitmap(&v, &im, 96);
            }
            "source" | "segment" | "discover" => {
                let p = e.h.snapshot();
                drop(e);
                let c = p.clip(id)?;
                ensure!(c.visual() && c.active(t), "播放头需在当前画面内");
                if op == "source" {
                    let im = self.draw.lock().unwrap().source_view(&p, c, t)?;
                    return self.display.bitmap(&v, &im, 95);
                }
                return reply(self.job.work(|| {
                    if op == "segment" {
                        self.job.set(0.22, "本机分析主体轮廓");
                        if v["adaptive"] == true {
                            let result = frameweft::rotoscope::segment(&p, id, t, &v["points"])?;
                            ensure!(!self.job.cancel.load(Ordering::Relaxed), "已取消");
                            Ok(result)
                        } else if v["video"] == true {
                            let result = frameweft::vos::segment(&p, id, t, &v["points"], false)?;
                            ensure!(!self.job.cancel.load(Ordering::Relaxed), "已取消");
                            Ok(result)
                        } else {
                            segment(&p, id, t, &v["points"], &self.job.cancel)
                        }
                    } else {
                        frameweft::spans::discover(
                            &p,
                            id,
                            num(&v, "start", c.start),
                            num(&v, "end", c.end()),
                            num(&v, "step", p.fps / 2),
                            |r| {
                                ensure!(!self.job.cancel.load(Ordering::Relaxed), "已取消");
                                self.job.set(
                                    r,
                                    if r < 0.78 {
                                        "分析镜头与文字"
                                    } else {
                                        "整理同一镜头中的文字"
                                    },
                                );
                                Ok(())
                            },
                        )
                    }
                })?);
            }
            "maskSurface" => {
                let p = e.h.snapshot();
                drop(e);
                return Ok((
                    "application/octet-stream",
                    frameweft::rotoscope::surface(&p, id, t)?,
                ));
            }
            "maskAt" => {
                let p = e.h.snapshot();
                drop(e);
                if v["baseOnly"] == true {
                    let c = p.clip(id)?;
                    return reply(json!({"matte":c.matte,"rect":c.region(t)}));
                }
                return reply(frameweft::motion::mask_at(&p, id, t)?);
            }
            "sequence" => {
                let p = e.h.snapshot();
                drop(e);
                self.job.set(0., "请选择新序列文件夹");
                let path = pick!(
                    rfd::FileDialog::new()
                        .set_title("为透明序列选择位置并输入新文件夹名称")
                        .set_file_name("Frameweft 透明序列")
                        .save_file()
                );
                self.job.work(|| {
                    frameweft::render::sequence(&p, id, None, &path, |r| {
                        ensure!(!self.job.cancel.load(Ordering::Relaxed), "已取消");
                        self.job.set(r, "导出透明 PNG 序列");
                        Ok(())
                    })
                })?;
                return reply(json!({"path":path}));
            }
            "focusFrame" => {
                ensure!(v["base"]==e.h.p.revision && e.review.is_none(),"工程已变化，请重新定位");
                let p=e.h.snapshot();
                drop(e);
                let p = edit::inspection(p, &v, id, t)?;
                let c=p.clip(id)?;
                ensure!((0..p.duration()).contains(&t),"检查帧超出工程");
                let crop=if v["detail"]==true && c.kind=="patch" {
                    Some(frameweft::pick::detail(&p,id,t.clamp(c.start,c.end()-1))?)
                }else{None};
                let mut view=p.frame_view(t);
                if v["before"]==true {
                    // A visual aid only. This is not a per-edit contribution proof.
                    view.clips.retain(|layer| layer.id!=id);
                }
                return self.detail_frame(&v,&view,t,crop);
            }
            "audit" | "inspectResult" => {
                let p = e.h.snapshot();
                ensure!(v["base"].is_null() || v["base"]==p.revision,"工程已变化，请重新检查");
                drop(e);
                let draft = op == "inspectResult" && !v["draft"].is_null();
                let mut data = self.job.work(|| {
                    if op == "inspectResult" {
                        let p = edit::inspection(p, &v, id, t)?;
                        let range = serde_json::from_value(v["range"].clone())?;
                        return frameweft::retouch::inspect_result(&p, id, range, |r| {
                            ensure!(!self.job.cancel.load(Ordering::Relaxed), "已取消");
                            self.job.set(r, "对照去字底图与最终合成");
                            Ok(())
                        });
                    }
                    frameweft::retouch::audit(&p, id, |r| {
                        ensure!(!self.job.cancel.load(Ordering::Relaxed), "已取消");
                        self.job.set(r, "核对字迹和背景匹配");
                        Ok(())
                    })
                })?;
                if draft {
                    data["draft"] = true.into();
                    if !v["draft"]["repair"].is_null() {
                        data["repairDraft"] = true.into();
                    }
                }
                return reply(data);
            }
            "planeFit" => {
                let p = e.h.snapshot();
                drop(e);
                let q = serde_json::from_value(v["quad"].clone())?;
                return reply(json!(frameweft::surface::fit_line(&p, p.clip(id)?, t, q)?));
            }
            "plateInfo" => {
                let p = e.h.snapshot();
                drop(e);
                let layer = frameweft::template::plate_layer(&p, p.clip(id)?)?;
                return reply(layer.lift.as_ref().context("请先生成底图")?.brief(&layer));
            }
            "markView" | "markRange" => {
                ensure!(v["base"]==e.h.p.revision,"工程已变化，请重新选取图形");
                let p=e.h.snapshot();
                drop(e);
                if op=="markView" {return self.mark_preview(&p,id,t,&v);}
                let result=self.job.work(||frameweft::template::unmix::suggest(&p,&v,|r,label|{
                    ensure!(!self.job.cancel.load(Ordering::Relaxed),"已取消");
                    self.job.set(r,label);
                    Ok(())
                }))?;
                return reply(result);
            }
            "liftView" => {
                let mut p = e.h.snapshot();
                drop(e);
                let view = v["view"].as_str().unwrap_or("source");
                if let Some(opts) = v.get("settings") {
                    frameweft::lift::edit(Arc::make_mut(&mut p), opts)?;
                    p.check()?;
                }
                let c = p.clip(id)?;
                let im = if view == "composite" {
                    self.draw.lock().unwrap().frame(&p, t, false)?
                } else {
                    self.draw.lock().unwrap().lift_view(&p, c, t, view)?
                };
                return self.display.bitmap(&v, &im, 96);
            }
            "meshHandles" => {
                let c = e.h.p.clip(id)?;
                return reply(frameweft::bend::handles(&e.h.p, c, t)?);
            }
            "meshState" => {
                let p = e.h.snapshot();
                drop(e);
                return reply(self.mesh.lock().unwrap().observe(&p, p.clip(id)?, t, &v)?);
            }
            "planeView" => {
                let p = e.h.snapshot();
                drop(e);
                let preview = v["view"].as_str().unwrap_or("");
                if v.get("pins").is_some() {
                    let c = self.mesh.lock().unwrap().preview(&p, p.clip(id)?, &v)?;
                    let bytes = self.mesh_view.lock().unwrap().surface_detail(
                        &p,
                        &c,
                        t,
                        preview,
                        v["background"] == true,
                    )?;
                    return Ok(("application/octet-stream", bytes));
                }
                let mut p = (*p).clone();
                let target = if let Some(cmd) = v.get("operation") {
                    let id = frameweft::plane::edit(&mut p, cmd)?;
                    p.check()?;
                    id
                } else {
                    id.to_owned()
                };
                if let Some(txt) = v["text"].as_str() {
                    p.edit(&json!({"op":"set","id":target,"values":{"text":txt}}))?;
                }
                let c = p.clip(&target)?;
                let im = self.draw.lock().unwrap().surface_view(&p, c, t, preview)?;
                return self.display.bitmap(&v, &im, 96);
            }
            "artView" => {
                ensure!(v["base"] == e.h.p.revision, "工程已变化，请重新打开正视编辑");
                let mut p = if let Some(session) = v["session"].as_str() {
                    ensure!(e.review.is_none() && v["sources"].as_array().is_none_or(Vec::is_empty),
                        "请先退出审阅，或在建层后更换片源");
                    if let Some(op) = v.get("operation") {
                        appearance::check_operation(op, id)?;
                    }
                    self.appearance.lock().unwrap().as_ref()
                        .filter(|d| d.matches(&e.epoch, &e.h.p.revision, session, id))
                        .context("预览已变化，请重新打开正视编辑")?
                        .art_project(&e.h.p)?
                } else {
                    e.h.snapshot()
                };
                drop(e);
                if let Some(sources) = v["sources"].as_array() {
                    for op in sources {
                        ensure!(op["op"] == "screenSource", "只允许预览共享片源更换");
                        Arc::make_mut(&mut p).edit(op)?;
                    }
                }
                let mut c = p.clip(id)?.clone();
                if let Some(op) = v.get("operation") {
                    let change = frameweft::surface::art::Change::parse(&p, &c, op)?;
                    change.apply(&mut c);
                    p.check_clip(&c)?;
                    if v["session"].is_string() {
                        ensure!(appearance::local(&c), "请在建层后添加外部素材或更换片源");
                    }
                }
                let mode = v["view"].as_str().unwrap_or("result");
                let bound = num(&v, "bound", 960).clamp(160, 1920) as u32;
                let (info, picture) = if mode == "shot" {
                    if v.get("operation").is_some() {
                        *Arc::make_mut(&mut p).clips.iter_mut().find(|c| c.id == id).unwrap() = c;
                    }
                    let mut im = self.draw.lock().unwrap().frame(&p, t, false)?;
                    let k = bound as f32 / im.width().max(im.height()) as f32;
                    if k < 1. {
                        im = image::imageops::resize(
                            &im, (im.width() as f32 * k).round().max(1.) as u32,
                            (im.height() as f32 * k).round().max(1.) as u32,
                            image::imageops::FilterType::Triangle,
                        );
                    }
                    (json!({"mode":mode,"frame":t}), im)
                } else {
                    let view = self.draw.lock().unwrap().artboard(&p, &c, t, mode, bound)?;
                    (view.info, view.image)
                };
                return picture_reply(&info, picture);
            }
            "repairView" | "plateView" => {
                let mut p = e.h.p.clone();
                drop(e);
                let (info, mut picture) = if op == "plateView" {
                    let c = p.clip(id)?;
                    let parent = p.clip(&c.parent)?;
                    ensure!(parent.active(t), "请选择同一原视频内的时间点");
                    let a = p.asset(&parent.asset)?;
                    let (w, h) = fit(&p, a);
                    let scale = (820. / w.max(h) as f64).min(1.);
                    let im = Media::default().get(
                        "plate",
                        a,
                        parent.local(t),
                        p.rate(),
                        ((w as f64 * scale) as u32).max(1),
                        ((h as f64 * scale) as u32).max(1),
                    )?;
                    (json!({"inUse":c.applies(t)}), (*im).clone())
                } else {
                    if let Some(n) = v["plateT"].as_i64() {
                        p.edit(&json!({"op":"plate","t":n,"id":id}))?;
                    }
                    let (info, img) = frameweft::retouch::inspect(
                        &p,
                        id,
                        t,
                        v["view"].as_str().unwrap_or("erase"),
                    )?;
                    let [x, y, w, h]: [u32; 4] = serde_json::from_value(info["crop"].clone())?;
                    (info, image::imageops::crop_imm(&img, x, y, w, h).to_image())
                };
                if picture.width().max(picture.height()) > 1800 {
                    let r = 1800. / picture.width().max(picture.height()) as f64;
                    picture = image::imageops::resize(
                        &picture,
                        ((picture.width() as f64 * r) as u32).max(1),
                        ((picture.height() as f64 * r) as u32).max(1),
                        image::imageops::FilterType::Triangle,
                    )
                }
                return picture_reply(&info, picture);
            }
            "autoframe" | "traceAnimation" | "subject" | "roto" | "graphic" | "detachInset" | "unmix"
            | "reconstruct" | "typeset" | "track" | "follow" | "lettering" | "planar" | "lift" => {
                let epoch = e.epoch.clone();
                let analysis = frameweft::dependency::Analysis::start(e.h.snapshot(), id, &op)?;
                drop(e);
                let task=CanvasCheck::begin(&analysis.base,&v)?;
                let mut p = (*analysis.base).clone();
                let rev = p.revision.clone();
                let mut target = id.to_owned();
                let msg = self.job.work(|| {
                    if op=="subject" || op=="roto"{
                        ensure!(v["base"]==rev,"片段已变化，请重新检查当前画面");
                        let progress=|s:f64,phase:&str|{
                            ensure!(!self.job.cancel.load(Ordering::Relaxed),"已取消");
                            self.job.set(s,phase);Ok(())
                        };
                        let (_,info)=frameweft::subject::execute(&mut p,&v,v.get("seed"),progress)?;
                        ensure!(!self.job.cancel.load(Ordering::Relaxed),"已取消");
                        target=text(&info,"id")?;
                        let label=match v["mode"].as_str(){
                           Some("lift")=>"已切出主体并补底",Some("remove")=>"已移除主体并补底",Some("copy")=>"已复制运动主体",_=>"已更新主体轮廓"
                        };
                        let issue=if let Some(f)=info["stopped"][0].as_i64(){format!(" · 笔迹在第 {f} 帧失去匹配，保留原轮廓")}
                          else if let Some(f)=info["lost"][0][0].as_i64(){format!(" · 第 {f} 帧起有缺失，请重选")}
                          else if let Some(f)=info["review"][0][0].as_i64(){format!(" · 请复核第 {f} 帧附近")}
                          else if info["background"]["painted"].as_i64().unwrap_or(0)>0{" · 部分区域使用纹理补绘".into()}else{String::new()};
                        return Ok(format!("{label} · {} / {} 帧{issue}",info["tracked"],info["total"]));
                    }
                    if op=="autoframe"{
                       ensure!(v["base"]==rev,"片段已改变，请重新选取构图");
                       let change:frameweft::framing::Change=serde_json::from_value(v["change"].clone())?;
                       let out=change.apply(&mut p,id,t,&mut |r,label|{
                           ensure!(!self.job.cancel.load(Ordering::Relaxed),"已取消");self.job.set(r,label);Ok(())
                       })?;
                       if let Some(name)=v["name"].as_str().filter(|v|!v.trim().is_empty()){p.name=name.trim().to_owned()}
                       target=out.id;
                       let data=frameweft::framing::brief(p.clip(&target)?,t);
                       let n=data["review"].as_array().map_or(0,Vec::len);
                       return Ok(format!("已调整至 {} × {}{}",p.width,p.height,if n>0 {format!(" · {n} 处取景提示")}else{String::new()}))
                    }
                    if op=="traceAnimation"{
                       ensure!(v["base"]==rev,"取样后工程已更改，请重新选择");
                       let change=serde_json::from_value(v["change"].clone())?;
                       target=frameweft::cue::recover(&mut p,id,t,&change,&mut Media::default(),|r,label|{
                           ensure!(!self.job.cancel.load(Ordering::Relaxed),"已取消");self.job.set(r,label);Ok(())
                       })?;
                       let note=frameweft::cue::brief(p.clip(&target)?);
                       return Ok(format!("已提取 {} 个路径点{}",note["count"],if note["capture"]["review"].as_array().is_some_and(|a|!a.is_empty()){" · 有遮挡或弱边缘，请复核标记帧"}else{""}))
                    }
                    if op=="graphic"{
                     ensure!(v["base"]==rev,"片段已变化，请重新框选");
                     let item=serde_json::from_value::<frameweft::graphic::Graphic>(v.clone())?;
                     let result=item.apply(&mut p,&mut Media::default(),|f,label|{
                         ensure!(!self.job.cancel.load(Ordering::Relaxed),"已取消");self.job.set(f,label); Ok(())
                     })?;
                     target=result.key;
                     let action=if v["remove"]==true{"已移除图形 · 可在补底设置中恢复"}else{"已分离图形并补底 · 可拖动新图层"};
                     return Ok(format!("{action} · 第 {}–{} 帧",result.span[0],result.span[1]-1))
                    }
                    if op=="unmix"{
                        ensure!(v["base"]==rev && v["preview"]==true,"请重新预览图形");
                        target=frameweft::template::unmix::apply(&mut p,&v,|r,label|{
                            ensure!(!self.job.cancel.load(Ordering::Relaxed),"已取消");
                            self.job.set(r,label);
                            Ok(())
                        })?;
                        return Ok(if v.get("trim").is_some() {"已应用图形修边"}else{"已还原图形和透明度"}.into());
                    }
                    if op=="detachInset"{
                        target=frameweft::template::detach(&mut p,&v,|r,msg|{ensure!(!self.job.cancel.load(Ordering::Relaxed),"已取消");self.job.set(r,msg);Ok(())})?;
                        return Ok(if v["clear"] == true {"已移除底图"} else {"已完成借帧补底"}.into())
                    }
                    if op=="reconstruct"{
                     target=frameweft::template::reconstruct(&mut p,&v,|r|{
                      ensure!(!self.job.cancel.load(Ordering::Relaxed),"已取消");
                      self.job.set(r,"还原图层、字形与动画");Ok(())
                     })?;
                     ensure!(!self.job.cancel.load(Ordering::Relaxed),"已取消");
                     return Ok(format!("已创建模板 · {} 个字段",params(&p).len()))
                    }
                    if op=="typeset"{
                        ensure!(v["base"]==rev,"索引已过期，请重新打开文字轨道");
                        if let Some(data)=v.get("index"){
                            frameweft::text_index::attach(&mut p,id,data)?;
                        }
                        let selected=v["items"].as_array().context("请选择要转换的文字")?;
                        if let Some(key)=v["update"].as_str(){
                            let prev=p.clip(key)?;
                            ensure!(prev.parent==id && prev.kind=="patch" && prev.slot.is_none() && selected.len()==1,"请确认原改字层");
                            let row=&selected[0];
                            p.edit(&json!({"op":"set","id":key,"t":t,"values":{"text":row["text"],"original":row["original"],"repair":row["repair"],"rect":row["rect"]}}))?;
                            target=key.to_owned();
                            return Ok("已更新改字层".to_owned());
                        }
                        // Keep an indexed line's original evidence and timing. Resolve
                        // it from this revision instead of recreating it from a box.
                        if let [row] = selected.as_slice() && row["op"] == "reading" {
                            ensure!(row["id"] == id && row["visit"] == t && row["versionOnly"].is_null(),
                                "请在原片的对应时段修改文字");
                            let out = frameweft::api::execute(&mut p, selected, &mut Media::default(), |f, label| {
                                ensure!(!self.job.cancel.load(Ordering::Relaxed), "已取消");
                                self.job.set(f, label);
                                Ok(())
                            })?;
                            target = out.id;
                            return Ok("已按索引更新文字".into());
                        }
                        let out=frameweft::api::text_edits(&mut p,id,selected,&mut Media::default(),|f,label|{
           ensure!(!self.job.cancel.load(Ordering::Relaxed),"已取消");
           self.job.set(f,label); Ok(())
         })?;
         target=out.id;
         if v["fit"]==true && selected.len()==1{
             frameweft::inscription::fit_line(&mut p,&json!({"id":target,"t":t,"initialStyle":true}))?;
         }
         let missing=out.unmatched;
         let items=selected;
                        let mut note=if items.is_empty(){"已将文字索引加入工程 · 再次打开文字轨道即可搜索".to_string()}
                             else{format!("已应用 {} 项文字修改 · 可继续调整字形或阴影",items.len())};
                        if missing>0{note.push_str(&format!(" · 未匹配 {missing} 帧保留原画面"))}
                        return Ok(note)
                    }
                    if op=="lift"{
                        ensure!(v["base"]==rev,"工程已更改，请重试");
                        let r=frameweft::solve::plate(&mut p,id,&v,|progress,phase|{
                            ensure!(!self.job.cancel.load(Ordering::Relaxed),"已取消");
                            self.job.set(progress,phase);Ok(())
                        })?;
                        ensure!(!self.job.cancel.load(Ordering::Relaxed),"已取消");
                        let seen=r["seen"].as_u64().unwrap_or(0);
                        let holes=r["painted"].as_u64().unwrap_or(0);
                        return Ok(format!("底图已生成 · 约 {}% 来自原片 · 可在右侧切换切出与移除",(100*seen+(seen+holes)/2)/(seen+holes).max(1)))
                    }
                    if op=="planar"{
                        ensure!(v["base"]==rev,"项目已更改，请重新框选");
                        if let Some(cmd)=v.get("operation"){
                            self.job.set(0.01,"校正透视 · 重建平面底图");
                            target=frameweft::plane::edit(&mut p,cmd)?;
                            p.check()?;
                        }
                        if let Some(txt)=v["text"].as_str(){
                            p.edit(&json!({"op":"set","id":target,"values":{"text":txt}}))?;
                        }
                        ensure!(!self.job.cancel.load(Ordering::Relaxed),"已取消");
                        if v["solve"]==false{return Ok("已更新四角平面".into())}
                        let flex=p.clip(&target)?.plane.as_ref().and_then(|a|a.mesh.as_ref()).is_some_and(|m|m.enabled);
                        let info=frameweft::solve::follow(&mut p,&target,t,frameweft::solve::Task::Plane,frameweft::solve::reach(v["between"]==true),|r|{
                            ensure!(!self.job.cancel.load(Ordering::Relaxed),"已取消");
                            self.job.set(r*0.94+0.02,if flex{"双向光流 · 拟合局部形变与遮挡"}else{"双向匹配平面纹理与遮挡"});
                            Ok(())
                        })?;
                        ensure!(!self.job.cancel.load(Ordering::Relaxed),"已取消");
                        let suffix=if let Some(f)=info["lost"][0][0].as_i64(){format!(" · 第 {f} 帧起有缺口，已保留原画面")}
                            else if let Some(f)=info["review"][0][0].as_i64(){format!(" · 从第 {f} 帧起请复核透视")}
                            else if flex{" · 可在曲面网格中拖动钉点".into()}else{" · 可在检查器中校正四角".into()};
                        return Ok(format!("平面定位 {} / {} 帧{}",info["tracked"],info["total"],suffix))
                    }
                    if op=="lettering"{
                        if let Some(create)=v.get("create"){
                            target=if create["fitStyle"]==true{frameweft::typography::materialize(&mut p,create,&mut Media::default(),|_|Ok(()))?}else{extract(&mut p,create)?};
                            if v["fit"]==true{
                                frameweft::inscription::fit_line(&mut p,&json!({"id":target,"t":t,"initialStyle":true}))?;
                            }
                        }
                        let info=frameweft::solve::follow(&mut p,&target,t,frameweft::solve::Task::Letters,frameweft::solve::reach(v["between"]==true),|r|{
                            ensure!(!self.job.cancel.load(Ordering::Relaxed),"已取消");
                            self.job.set(r,"跟踪原字笔画、角度和缩放");
                            Ok(())
                        })?;
                        ensure!(!self.job.cancel.load(Ordering::Relaxed),"已取消");
                        let suffix=if let Some(f)=info["lost"][0][0].as_i64(){format!(" · 第 {f} 帧起有未匹配区间，保留原画面")}
                            else if let Some(f)=info["review"][0][0].as_i64(){format!(" · 请复核第 {f} 帧起的字迹")}
                            else{" · 可切到原字修复，逐帧校正".into()};
                        return Ok(format!("文字跟踪 · 已覆盖 {} / {} 帧{}",info["tracked"],info["total"],suffix))
                    }
                    if op == "follow" {
                        if v["create"]==true{
                            target=extract(&mut p,&json!({"op":"cutout","mask":"subject","id":id,"t":t,"rect":v["rect"],"matte":v["matte"]}))?;
                        }
                        let video=v["video"]==true;
                        let progress=|r:f64|{
                            ensure!(!self.job.cancel.load(Ordering::Relaxed),"已取消");
                            self.job.set(r,if video{if r<0.03{"载入本机视频分割模型"}else{"逐帧分离主体与细化边缘"}}else{"分析主体位置、角度和轮廓"});
                            Ok(())
                        };
                        let info=if video{frameweft::vos::follow(&mut p,&target,t,v["between"]==true,false,progress)?}else{
                          frameweft::solve::follow(&mut p,&target,t,frameweft::solve::Task::Geometry,frameweft::solve::reach(v["between"]==true),progress)?
                        };
                        ensure!(!self.job.cancel.load(Ordering::Relaxed), "已取消");
                        let result = format!(
                            "{} · 已覆盖 {} / {} 帧",
                            if video{if info["analysis"]["backend"]=="CPU"{"视频记忆 CPU"}else{"视频记忆 GPU"}}else{"主体跟踪"},info["tracked"], info["total"]
                        );
                        let suffix = if let Some(a) = info["lost"][0][0].as_i64() {
                            format!(" · 第 {a} 帧起有缺口，请重选主体")
                        } else if let Some(a) = info["review"][0][0].as_i64() {
                            format!(" · 请复核第 {a} 帧附近的轮廓")
                        } else {
                            " · 可在任意帧精修轮廓".to_string()
                        };
                        return Ok(result + &suffix);
                    }
                    track(&mut p, id, t, |r| {
                        ensure!(!self.job.cancel.load(Ordering::Relaxed), "已取消");
                        self.job.set(r, "匹配运动与校正点");
                        Ok(())
                    })
                })?;
                let live = {
                    let e = self.edit.lock().unwrap();
                    ensure!(
                        epoch == e.epoch && e.review.is_none(),
                        "工程已切换，未写入旧任务"
                    );
                    e.h.snapshot()
                };
                let (mut p, merged) = analysis.finish(&live, p)?;
                let preview = matches!(op.as_str(), "reconstruct" | "typeset" | "lettering" | "graphic" | "unmix")
                    && v["preview"] == true;
                if preview {
                    ensure!(!merged && v["base"] == rev, "工程已改变，请重新预览");
                    p.revision = uid();
                }
                let mut e = self.edit.lock().unwrap();
                ensure!(
                    epoch == e.epoch && live.revision == e.h.p.revision && e.review.is_none(),
                    "合并期间编辑已变化，已保留当前工程"
                );
                if preview {
                    // Keep exactly the project the operator inspected. Scrubbing and
                    // committing it must never run the tracker or repair setup again.
                    let session = uid();
                    let mut handle = json!({"session":session,"base":rev,"id":target});
                    if task.is_some(){ handle["verify"]=json!(true); }
                    if op=="unmix" {
                        let c=p.clip(&target)?;
                        handle["range"]=json!([c.start,c.end()]);
                        handle["recovered"]=c.slot.as_ref().and_then(|s|s.recovered()).unwrap().report();
                    } else if op=="graphic" {
                        let c=p.clip(&target)?;
                        handle["range"]=json!([c.start,c.end()]);
                    } else if op != "reconstruct" {
                        let c = p.clip(&target)?;
                        handle["text"] = appearance::text_info(c, &msg);
                    }
                    let trial = FrameTrial {
                        task,
                        session,
                        epoch,
                        id: target,
                        base: rev,
                        project: Arc::new(p),
                    };
                    if op == "typeset" {
                        trial.add_plane(&mut handle);
                    }
                    *self.appearance.lock().unwrap() = Some(trial);
                    return reply(handle);
                }
                e.change(p, "")?;
                e.notice = if merged {
                    format!("{msg} · 已保留并行的手动修改")
                } else {
                    msg
                };
                return reply(e.state(&target, &view_base));
            }
            "manualHold" => {
                ensure!(v["base"] == e.h.p.revision, "工程已变化，请重新选择");
                let mut next = e.h.p.clone();
                let hold = v["on"].as_bool().context("请选择是否保护")?;
                if let Some(track) = v["track"].as_i64() {
                    ensure!((0..next.tracks).contains(&track), "轨道不存在");
                    if hold {
                        next.manual_tracks.insert(track);
                    } else {
                        next.manual_tracks.remove(&track);
                    }
                } else {
                    let ids: Vec<String> = serde_json::from_value(v["ids"].clone())?;
                    ensure!(!ids.is_empty(), "先选择图层");
                    for id in ids {
                        next.clips
                            .iter_mut()
                            .find(|c| c.id == id)
                            .context("图层已变化")?
                            .manual_only = hold;
                        selected = id;
                    }
                }
                e.change(next, "")?
            }
            "edit" => {
                match e.apply_edit(&v)? {
                    edit::Applied::Unchanged(id) => {
                        let mut state = e.state(&id, &view_base);
                        state["unchanged"] = true.into();
                        return reply(state);
                    }
                    edit::Applied::Delta(effect) => {
                        e.autosave();
                        return reply(e.delta(&v["base"], &effect)?);
                    }
                    edit::Applied::Full(id) => {
                        selected = id;
                        e.autosave();
                    }
                }
            }
            _ => bail!("不存在的编辑操作"),
        }
        reply(e.state(&selected, &view_base))
    }
}
enum Ui {
    Surface,
    Exit,
    Script(String),
}
fn run() -> Result<()> {
    fs::create_dir_all(home())?;
    recovery::start()?;
    let input = std::env::args_os().nth(1).map(PathBuf::from);
    let movie = input.as_ref().filter(|path| VIDEO_EXTENSIONS.contains(&ext(path).as_str()));
    let path = input.clone().filter(|p| ext(p) == "fw");
    // Installed examples remain available. A build with no example media
    // starts with a usable empty timeline, without attempting a missing file.
    let empty = || Editor::new(Project::new("未命名工程", 1920, 1080, 30), None, false);
    let opening = if movie.is_some() { None } else {
        path.or_else(|| [type_sample(), sample()].into_iter().find(|v| v.is_file()))
    };
    let mut session = match opening {
        None => empty(),
        Some(path) => match Project::load(&path) {
            Ok(p) => {
                let demo = built_in(&path);
                Editor::new(p, (!demo).then_some(path), demo)
            }
            Err(err) => {
                let mut e = empty();
                e.notice = format!("打开工程失败 · {err:#}");
                e
            }
        },
    };
    let coast_recut = ["recut.fw", "recut.mp4", "mixed.fw", "coast.mp4", "mark.png", "glass.png"]
        .iter()
        .all(|file| coast_sample(file).is_file());
    let start = json!({
        "message":std::mem::take(&mut session.notice),
        "movie":movie,
        "fromCut":launch("--from-cut").is_some(),
        "fromScript":launch("--task").is_some()||launch("--proposal").is_some(),
        "examples":{"demo":sample().is_file(),"typeDemo":type_sample().is_file(),
            "motionDemo":motion_sample().is_file(),"reviewDemo":collab_sample().is_file(),
            "coastDemo":coast_sample("headlines.fw").is_file(),"coastSource":coast_sample("scene.fw").is_file(),
            "coastRecut":coast_recut,
            "pierDemo":(["pier.fw","pier.mp4","sails.png"].iter().all(|file|prism_sample(file).is_file())),
            "prismDemo":prism_sample("moved.fw").is_file() && prism_sample("prism.mp4").is_file(),
            "coastReview":coast_sample("scene.fw").is_file() && coast_sample("review.fwp").is_file()}
    });
    let studio = Arc::new(Studio {
        task_draw: Default::default(),
        stills: Default::default(),
        picker: Default::default(),
        translation: Mutex::default(),
        assistant: Default::default(),
        scan: Default::default(),
        proof: Default::default(),
        reading: Default::default(),
        superseded: Default::default(),
        foreground: Default::default(),
        display: Default::default(),
        edit: Mutex::new(session),
        touch: Mutex::default(),
        mesh: Mutex::default(),
        framing: Mutex::default(),
        appearance: Mutex::default(),
        destination: Mutex::default(),
        movie: Mutex::default(),
        recut: Mutex::default(),
        handoff: Mutex::default(),
        mesh_view: Mutex::default(),
        version: Mutex::default(),
        filmstrip: Mutex::default(),
        draw: Default::default(),
        job: Job::default(),
    });
    let event_loop = EventLoopBuilder::<Ui>::with_user_event().build();
    let icon = image::load_from_memory(include_bytes!("../art/mark.png"))?.into_rgba8();
    let window = WindowBuilder::new()
        .with_title("Frameweft")
        .with_window_icon(Some(Icon::from_rgba(icon.into_raw(), 128, 128)?))
        .with_inner_size(LogicalSize::new(1480., 908.))
        .with_min_inner_size(LogicalSize::new(940., 620.))
        .with_maximized(true)
        .build(&event_loop)?;
    let mut context = WebContext::new(Some(home().join("View")));
    let proxy = event_loop.create_proxy();
    let drag = event_loop.create_proxy();
    let superseded = studio.superseded.clone();
    let shared = studio.clone();
    let profile_frames=std::env::var_os("FRAMEWEFT_FRAME_TRACE").is_some_and(|v|v=="1");
    // The canvas pump is single-flight. Reusing a thread keeps allocator and
    // decoder locality across frames without serializing audio or cancellation.
    let (frames, inbox)=std::sync::mpsc::channel::<Box<dyn FnOnce()+Send>>();
    thread::Builder::new().name("canvas".into()).spawn(move|| {
        while let Ok(render)=inbox.recv() { render() }
    })?;
    let view=WebViewBuilder::new_with_web_context(&mut context)
        .with_background_color((18,20,23,255))
        .with_asynchronous_custom_protocol("frame".into(),move |_,req,responder|{
            let received=profile_frames.then(std::time::Instant::now);
            let path=req.uri().path().to_owned();
            let app=shared.clone();let startup=start.clone();
            let canvas=path=="/canvas";
            if canvas {app.foreground.store(0,Ordering::Relaxed);}
            let work=move||{
                let mut timing=FrameTrace::default();
                let mut idle=None;
                let response=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||->Result<Data>{
                    match path.as_str(){
                        "/"=>Ok(("text/html; charset=utf-8",include_bytes!("../ui/index.html").to_vec())),
                        "/app.js"=>Ok(("text/javascript; charset=utf-8",concat!(include_str!("../ui/studio.js"),"\n",include_str!("../ui/time.js"),"\n",include_str!("../ui/compound.js"),"\n",include_str!("../ui/grade.js"),"\n",include_str!("../ui/mixer.js"),"\n",include_str!("../ui/timeline.js"),"\n",include_str!("../ui/inspector.js"),"\n",include_str!("../ui/lift.js"),"\n",include_str!("../ui/motion.js"),"\n",include_str!("../ui/lettering.js"),"\n",include_str!("../ui/continuity.js"),"\n",include_str!("../ui/plane.js"),"\n",include_str!("../ui/composition.js"),"\n",include_str!("../ui/cue.js"),"\n",include_str!("../ui/framing.js"),"\n",include_str!("../ui/touch.js"),"\n",include_str!("../ui/vision.js"),"\n",include_str!("../ui/glyph.js"),"\n",include_str!("../ui/review.js"),"\n",include_str!("../ui/template.js"),"\n",include_str!("../ui/agent.js"),"\n",include_str!("../ui/workflow.js"),"\n",include_str!("../ui/screening.js"),"\n",include_str!("../ui/scenes.js"),"\n",include_str!("../ui/language.js"),"\n",include_str!("../ui/localization.js"),"\n",include_str!("../ui/dub.js"),"\n",include_str!("../ui/reuse.js"),"\n",include_str!("../ui/recut.js"),"\n",include_str!("../ui/workspace.js"),"\n",include_str!("../ui/objects.js"),"\n",include_str!("../ui/pick.js"),"\n",include_str!("../ui/replacement.js"),"\n",include_str!("../ui/inspection.js"),"\n",include_str!("../ui/collection.js"),"\n",include_str!("../ui/unmix.js"),"\n",include_str!("../ui/artboard.js"),"\n",include_str!("../ui/shield.js"),"\n",include_str!("../ui/selection.js"),"\n",include_str!("../ui/editor.js"),"\n",include_str!("../ui/delivery.js"),"\n",include_str!("../ui/local-review.js"),"\n",include_str!("../ui/surface.js"),"\n",include_str!("../ui/commands.js")).as_bytes().to_vec())),
                        "/app.css"=>Ok(("text/css; charset=utf-8",concat!(include_str!("../ui/app.css"),"\n",include_str!("../ui/review.css"),"\n",include_str!("../ui/plane.css"),"\n",include_str!("../ui/composition.css"),"\n",include_str!("../ui/cue.css"),"\n",include_str!("../ui/framing.css"),"\n",include_str!("../ui/touch.css"),"\n",include_str!("../ui/lift.css"),"\n",include_str!("../ui/glyph.css"),"\n",include_str!("../ui/template.css"),"\n",include_str!("../ui/agent.css"),"\n",include_str!("../ui/workflow.css"),"\n",include_str!("../ui/screening.css"),"\n",include_str!("../ui/scenes.css"),"\n",include_str!("../ui/language.css"),"\n",include_str!("../ui/localization.css"),"\n",include_str!("../ui/dub.css"),"\n",include_str!("../ui/time.css"),"\n",include_str!("../ui/compound.css"),"\n",include_str!("../ui/grade.css"),"\n",include_str!("../ui/mixer.css"),"\n",include_str!("../ui/reuse.css"),"\n",include_str!("../ui/recut.css"),"\n",include_str!("../ui/workspace.css"),"\n",include_str!("../ui/collection.css"),"\n",include_str!("../ui/unmix.css"),"\n",include_str!("../ui/artboard.css"),"\n",include_str!("../ui/shield.css"),"\n",include_str!("../ui/objects.css"),"\n",include_str!("../ui/pick.css"),"\n",include_str!("../ui/replacement.css"),"\n",include_str!("../ui/inspection.css"),"\n",include_str!("../ui/editor.css"),"\n",include_str!("../ui/results.css"),"\n",include_str!("../ui/surface.css")).as_bytes().to_vec())),
                        "/fonts/Inter.woff2"=>Ok(("font/woff2",include_bytes!("../ui/fonts/Inter.woff2").to_vec())),
                        "/fonts/Mono.woff2"=>Ok(("font/woff2",include_bytes!("../ui/fonts/Mono.woff2").to_vec())),
                        "/mark.png"=>Ok(("image/png",include_bytes!("../art/mark.png").to_vec())),
                        "/pier.png"=>Ok(("image/png",include_bytes!("../ui/posters/pier.png").to_vec())),
                        "/coast.png"=>Ok(("image/png",include_bytes!("../ui/posters/coast.png").to_vec())),
                        "/prism.png"=>Ok(("image/png",include_bytes!("../ui/posters/prism.png").to_vec())),
                        "/startup"=>reply(json!(startup)),
                        "/api" | "/canvas" if req.method()=="POST"=>{
                            let v:Value=serde_json::from_slice(req.body())?;
                            if v["op"]=="frame"{
                                let ticket=v["ticket"].as_u64().unwrap_or(0);
                                timing.start(received,ticket);
                                app.foreground.store(ticket,Ordering::Relaxed);
                                if ticket!=0 && v["settled"]==true {idle=Some(ticket)}
                            }else if !matches!(v["op"].as_str(),Some("status"|"wave"|"thumb"|"sound"|"progress"|"verifyMedia"|"readLine")){
                                app.foreground.store(0,Ordering::Relaxed)
                            }
                            app.rpc(v,&mut timing)
                        },
                        _=>bail!("未知路径")
                    }
                })).unwrap_or_else(|_|Err(anyhow::anyhow!("操作异常，请重新打开恢复副本")));
                let (code,ty,body)=match response{Ok((ty,data))=>(200,ty,data),Err(e)=>(400,"text/plain; charset=utf-8",format!("{e:#}").into_bytes())};
                let mut response=Response::builder().status(code).header("Content-Type",ty).header("Cache-Control","no-store");
                if let Some(times)=timing.finish(){response=response.header("X-Frameweft-Timing",times)}
                responder.respond(response
                    .header("Content-Security-Policy","default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' blob: data:; media-src 'self' blob:; connect-src 'self'; object-src 'none'; base-uri 'none'")
                    .body(body).unwrap());
                // Hand the image to WebView first. The existing decode cursors
                // work only until the next foreground operation arrives.
                if code==200 && let Some(id)=idle && app.foreground.load(Ordering::Relaxed)==id
                    && let Ok(mut draw)=app.draw.try_lock(){
                    draw.backfill(&app.foreground,id)
                }
            };
            if canvas {
                if let Err(task)=frames.send(Box::new(work)){thread::spawn(task.0);}
            } else {thread::spawn(work);}
        })
        .with_navigation_handler(|url|url=="http://frame.localhost/"||url=="frame://localhost/"||url=="about:blank")
        .with_new_window_req_handler(|_,_|NewWindowResponse::Deny)
        .with_ipc_handler(move|m|{
            if let Some(id)=m.body().strip_prefix("supersede:").and_then(|s|s.parse().ok()){superseded.cancel(id)}
            if m.body()=="surface"{let _=proxy.send_event(Ui::Surface);}
            if m.body()=="exit"{let _=proxy.send_event(Ui::Exit);}
        })
        .with_drag_drop_handler(move|ev|{
            let script=match ev{
                DragDropEvent::Enter{..}=>"document.body.classList.add('external')".into(),
                DragDropEvent::Drop{paths,..}=>format!("window.importPaths?.({})",json!(paths)),
                DragDropEvent::Leave=>"document.body.classList.remove('external')".into(),
                _=>return true
            };let _=drag.send_event(Ui::Script(script));true
        })
        .with_url("frame://localhost/").build(&window)?;
    let mut surface: Option<Surface> = None;
    event_loop.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(Ui::Surface) => {
                drop(surface.take());
                surface = studio.display.create(&view).ok();
            }
            Event::UserEvent(Ui::Exit) => *flow = ControlFlow::Exit,
            Event::UserEvent(Ui::Script(js)) => {
                let _ = view.evaluate_script(&js);
            }
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                // A live text draft can exist before the document becomes dirty.
                // The existing close flow settles it and posts "exit" on success.
                let _ = view.evaluate_script(
                    "if (window.requestClose) window.requestClose(); else window.ipc.postMessage('exit')",
                );
            }
            _ => {}
        }
        let _ = &window;
    })
}
fn main() {
    if let Err(e) = run() {
        rfd::MessageDialog::new()
            .set_title("Frameweft")
            .set_description(format!("无法打开编辑器。请检查 WebView2 运行环境。\n{e:#}"))
            .set_level(rfd::MessageLevel::Error)
            .show();
    }
}
