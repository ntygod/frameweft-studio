//! Portable, data-only review documents. No file paths or edit commands are
//! accepted from a proposal. Recompute groups from the proposed values, both
//! to validate the dependency partition and to keep all summaries honest.
#[path = "reconcile.rs"]
pub mod reconcile;
pub mod workflow;
pub mod desk;
pub mod canvas;
use crate::{model::*, render::Renderer};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use windows::Win32::Security::Cryptography::*;

const LIMIT: usize = 24 * 1024 * 1024;
const MAX_EDITS: usize = 512;

struct Hash(BCRYPT_HASH_HANDLE);
impl Drop for Hash {
    fn drop(&mut self) {
        unsafe {
            let _ = BCryptDestroyHash(self.0);
        }
    }
}
/// Stream large mask dependencies into the same content hash as media;
/// never construct a second full JSON value of the project to make a key.
pub(crate) fn object_hash(v: &impl serde::Serialize) -> Result<String> {
    struct Sink(Hash);
    impl std::io::Write for Sink {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            unsafe {
                BCryptHashData((self.0).0, b, 0)
                    .ok()
                    .map_err(std::io::Error::other)?
            }
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut raw = BCRYPT_HASH_HANDLE::default();
    unsafe {
        BCryptCreateHash(BCRYPT_SHA256_ALG_HANDLE, &mut raw, None, None, 0).ok()?;
    }
    let mut writer = std::io::BufWriter::with_capacity(64 << 10, Sink(Hash(raw)));
    serde_json::to_writer(&mut writer, v)?;
    std::io::Write::flush(&mut writer)?;
    let mut out = [0u8; 32];
    unsafe {
        BCryptFinishHash(raw, &mut out, 0).ok()?;
    }
    Ok(out.iter().map(|n| format!("{n:02x}")).collect())
}
pub(crate) fn sha(mut input: impl Read, stop: &AtomicBool) -> Result<String> {
    let mut raw = BCRYPT_HASH_HANDLE::default();
    unsafe {
        BCryptCreateHash(BCRYPT_SHA256_ALG_HANDLE, &mut raw, None, None, 0).ok()?;
    }
    let h = Hash(raw);
    let mut out = [0u8; 32];
    // Small keys, curve stamps and masks also use this reader.
    let mut buf = vec![0u8; 4096];
    loop {
        ensure!(!stop.load(Ordering::Relaxed), "已取消");
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        unsafe {
            BCryptHashData(h.0, &buf[..n], 0).ok()?;
        }
        if n == buf.len() && n == 4096 {
            buf.resize(1024 * 1024, 0);
        }
    }
    unsafe {
        BCryptFinishHash(h.0, &mut out, 0).ok()?;
    }
    Ok(out.iter().map(|v| format!("{v:02x}")).collect())
}
pub(crate) fn document(p: &Project) -> Result<String> {
    let mut slim = p.clone();
    for a in &mut slim.assets {
        a.path = PathBuf::new();
    }
    object_hash(&slim)
}
fn media_name(p: &Project, id: &str) -> String {
    p.asset(id)
        .map_or_else(|_| "素材".into(), |a| a.name.clone())
}
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
pub struct Base {
    pub revision: String,
    document: String,
    media: BTreeMap<String, String>,
}
impl Base {
    pub fn capture(p: &Project, cancel: &AtomicBool) -> Result<Self> {
        p.check()?;
        let mut media = BTreeMap::new();
        let mut cache = BTreeMap::new();
        for a in &p.assets {
            if !cache.contains_key(&a.path) {
                let mut f = fs::File::open(&a.path)
                    .with_context(|| format!("素材不可用，请重新定位「{}」后再生成提案", a.name))?;
                ensure!(f.metadata()?.is_file(), "工程包含无效素材");
                let hash = sha(&mut f, cancel)?;
                cache.insert(a.path.clone(), hash);
            }
            media.insert(a.id.clone(), cache[&a.path].clone());
        }
        Ok(Self {
            revision: p.revision.clone(),
            document: document(p)?,
            media,
        })
    }
    fn verify(&self, p: &Project) -> Result<()> {
        ensure!(
            self.revision == p.revision && self.document == document(p)?,
            "提案基准与当前工程不一致。请打开生成提案时的工程，或让 Agent 基于最新版重新生成。"
        );
        Ok(())
    }
    pub fn check(&self, p: &Project, cancel: &AtomicBool) -> Result<()> {
        self.verify(p)?;
        let current = Self::capture(p, cancel)?;
        for (key, val) in &current.media {
            ensure!(
                self.media.get(key) == Some(val),
                "素材「{}」内容已变化，请还原原片或重新提审。",
                media_name(p, key)
            );
        }
        ensure!(self.media == current.media, "素材清单与基准不符");
        Ok(())
    }
}
pub fn check_disk(p: &Project, path: &Path) -> Result<()> {
    let q = load_project(path).context("无法核对基准文件，请先确认文件位置")?;
    ensure!(
        document(&q)? == document(p)?
            && q.assets
                .iter()
                .zip(&p.assets)
                .all(|(a, b)| a.path == b.path),
        "磁盘上的工程发生变化。请另存手动修改，重新打开最新版并生成新提案。"
    );
    Ok(())
}

/// What an editor last read from or wrote to its project file. Edits kept in
/// memory leave it alone. Another program writing the file does not, even
/// when it keeps the revision, so the revision alone is no disk baseline.
#[derive(Clone)]
pub struct DiskMark {
    path: PathBuf,
    modified: Option<std::time::SystemTime>,
    digest: String,
    project: Arc<Project>,
}
impl DiskMark {
    /// `project` is exactly what was just read from or written to `path`.
    pub fn read(path: &Path, project: Arc<Project>) -> Result<Self> {
        let file = fs::File::open(path)?;
        let modified = file.metadata().and_then(|m| m.modified()).ok();
        let digest = sha(file, &AtomicBool::new(false))?;
        Ok(Self {
            path: path.to_owned(),
            modified,
            digest,
            project,
        })
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    /// Time of the file read by this editor. Only for display, never for identity.
    pub fn modified(&self) -> Option<std::time::SystemTime> {
        self.modified
    }
    /// The file still holds the recorded project. Identical bytes pass at
    /// once; a rewrite must still be the same document with the same media
    /// paths, as [`check_disk`] requires of a review base.
    pub fn unchanged(&self) -> Result<bool> {
        let file = fs::File::open(&self.path).context("工程文件已移动或删除")?;
        if sha(file, &AtomicBool::new(false))? == self.digest {
            return Ok(true);
        }
        Ok(check_disk(&self.project, &self.path).is_ok())
    }
}
pub fn load_project(path: &Path) -> Result<Project> {
    ensure!(ext(path) == "fw", "请选择 .fw 工程");
    let p = Project::load(path)?;
    let s = fs::read_to_string(path)?;
    // Project already denies unknown fields. Only inspect untyped asset keys.
    #[derive(serde::Deserialize)]
    struct Fields {
        assets: Vec<Value>,
    }
    let fields: Fields = serde_json::from_str(s.trim_start_matches('\u{feff}'))?;
    for a in &fields.assets {
        for key in a.as_object().context("素材格式有误")?.keys() {
            ensure!(
                matches!(
                    key.as_str(),
                    "id" | "name"
                        | "kind"
                        | "path"
                        | "w"
                        | "h"
                        | "rate"
                        | "seconds"
                        | "audio"
                        | "audioOffset"
                        | "audioDuration"
                        | "digest"
                        | "displayRotation"
                        | "signal"
                ),
                "不支持的素材字段 {key}"
            );
        }
    }
    Ok(p)
}
pub fn read_json(path: &str) -> Result<Value> {
    let mut bytes = vec![];
    let src: Box<dyn Read> = if path == "-" {
        Box::new(std::io::stdin())
    } else {
        Box::new(fs::File::open(canonical(Path::new(path))?)?)
    };
    src.take(LIMIT as u64 + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= LIMIT, "提案超过 24 MiB，请按片段拆分");
    Ok(
        serde_json::from_slice(bytes.strip_prefix(&[239, 187, 191]).unwrap_or(&bytes))
            .context("提案 JSON 格式无效")?,
    )
}

fn write_project(path: &Path, p: Project) -> Result<()> {
    let (path, bytes) = p.into_file_bytes(path)?;
    write_new(&path, &bytes, "fw")
}

pub fn write_new(path: &Path, bytes: &[u8], suffix: &str) -> Result<()> {
    let path = canonical(path)?;
    ensure!(ext(&path) == suffix, "请使用 .{suffix} 后缀");
    ensure!(
        !path
            .to_string_lossy()
            .chars()
            .skip(2)
            .collect::<String>()
            .contains(':'),
        "请使用普通文件路径"
    );
    let mut f = fs::File::create_new(&path)
        .context("无法新建文件。请检查目标文件夹并选择未使用的文件名")?;
    if let Err(err) = f.write_all(bytes).and_then(|_| f.sync_all()) {
        drop(f);
        let _ = fs::remove_file(&path);
        return Err(err.into());
    }
    Ok(())
}
/// Drafts can contain minutes of masks and repair tiles. Keep inserted
/// clips typed and shared until an actual .fwp crosses the process boundary.
/// Reject altered/unknown wire fields before the normal proposal checks.
#[derive(Clone, Serialize, Deserialize)]
#[serde(try_from = "Value")]
pub struct Inserted(Arc<Clip>);
impl TryFrom<Value> for Inserted {
    type Error = anyhow::Error;
    fn try_from(value: Value) -> Result<Self> {
        let clip = Clip::deserialize(&value)?;
        // A typed f32 in an animated matte has a shorter wire
        // representation than a widened f64 in json!(clip). Verify the
        // actual canonical wire image, still rejecting extra fields.
        if json!(clip) != value {
            let wire: Value = serde_json::from_slice(&serde_json::to_vec(&clip)?)?;
            ensure!(wire == value, "新增图层包含不支持的字段");
        }
        Ok(Self(Arc::new(clip)))
    }
}
impl std::fmt::Debug for Inserted {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_tuple("Inserted").field(&self.0.id).finish()
    }
}
impl PartialEq for Inserted {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || json!(self.0) == json!(other.0)
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
pub enum Delta {
    Content {
        key: String,
        value: Option<Arc<crate::compound::Reel>>,
    },
    Canvas {
        width: u32,
        height: u32,
        overscan: bool,
    },
    Update {
        id: String,
        fields: BTreeMap<String, Value>,
    },
    Insert {
        index: usize,
        clip: Inserted,
    },
    Remove {
        id: String,
    },
    Variants {
        rows: Vec<Map>,
    },
    Channel {
        track: i64,
        strip: Option<Arc<crate::mixer::Strip>>,
    },
    Tracks {
        count: i64,
    },
}
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
pub struct Group {
    pub id: String,
    pub objects: Vec<String>,
    pub spans: Vec<[i64; 2]>,
    edits: Vec<Delta>,
}
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
pub struct Proposal {
    format: String,
    pub base: Base,
    pub intent: String,
    pub groups: Vec<Group>,
}

fn validate(p: &Project) -> Result<()> {
    p.check()?;
    ensure!(
        p.variants.len() <= 10000
            && p.variants
                .iter()
                .all(|r| r.len() <= 1024
                    && r.iter().all(|(k, v)| k.len() <= 256 && v.len() < 100000)),
        "版本表超出提案限制"
    );
    for c in &p.clips {
        ensure!(
            c.id.len() <= 256
                && c.param.len() <= 256
                && c.text.len() < 100000
                && c.original.len() < 100000,
            "对象标识或文案过长"
        );
        ensure!(
            !c.param.contains('\0') && !c.text.contains('\0') && !c.font.contains('\0'),
            "文本中包含无效字符"
        );
        ensure!(
            matches!(c.align.as_str(), "left" | "right" | "center"),
            "不支持对齐方式"
        );
        for s in [&c.color, &c.fill, &c.key_color, &c.ink_color] {
            ensure!(
                s.len() == 7
                    && s.starts_with('#')
                    && s.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit),
                "颜色需使用 #RRGGBB"
            )
        }
        for frame in c.clean_frame.into_iter().chain(c.clean_other) {
            let parent = p.clip(&c.parent)?;
            ensure!(
                frame < p.frames(p.asset(&parent.asset)?) && parent.kind == "video",
                "无字背景超出原片"
            );
        }
    }
    Ok(())
}

impl Group {
    pub(crate) fn updates(&self) -> Result<Vec<(&str, &BTreeMap<String, Value>)>> {
        self.edits.iter().map(|edit| match edit {
            Delta::Update { id, fields } => Ok((id.as_str(), fields)),
            _ => anyhow::bail!("仅允许修改范围内的既有图层"),
        }).collect()
    }
}

pub(crate) fn windows(c: &Clip) -> Vec<[i64; 2]> {
    c.observed_ranges()
}
// A brush operation may change only the coverage inside an otherwise
// identical rectangle. Compare actual source mattes before summarising them.
// New timing, a missing frame, an unbaked shape or an updated plate all
// retain the broader range derived from the two versions of the layer.
fn matte_windows(a: &Clip, b: &Clip) -> Option<Vec<[i64; 2]>> {
    let (x, y) = (a.rig.as_ref()?, b.rig.as_ref()?);
    if !x.roto
        || !y.roto
        || x.frames.len() != y.frames.len()
        || a.raw_motion
        || b.raw_motion
        || a.warp != b.warp
        || (a.start, a.offset, a.len) != (b.start, b.offset, b.len)
    {
        return None;
    }
    let mut windows = vec![];
    for (u, v) in x.frames.iter().zip(&y.frames) {
        if u.f != v.f || u.soft.is_none() || v.soft.is_none() {
            return None;
        }
        if u != v {
            let [l, r] = crate::rotoscope::presented(b, [v.f, v.f + 1]);
            if l < r {
                windows.push([l, r]);
            }
        }
    }
    (!windows.is_empty()).then(|| merged(windows))
}

// Keep the actual correction and its neighbours findable under reverse,
// freeze and variable speed. Return only numerical metadata to the UI.
fn matte_details(a: &Clip, b: &Clip) -> Option<Value> {
    let windows = matte_windows(a, b)?;
    let count = windows.iter().map(|[l, r]| r - l).sum::<i64>();
    let mut selected = BTreeSet::new();
    for c in [b, a] {
        let rig = c.rig.as_ref()?;
        for s in &rig.shapes {
            if !rig.keys.contains(&s.id) {
                continue;
            }
            let (l, r) = c.interval(s.f as f64 - 0.5, s.f as f64 + 0.5);
            if l < r && windows.iter().any(|[x, y]| *x <= l && l < *y) {
                selected.insert(l);
            }
            if selected.len() == 16 {
                break;
            }
        }
        if selected.len() == 16 {
            break;
        }
    }
    let n = (16 - selected.len() as i64).min(count);
    for i in 0..n {
        let mut k = i * (count - 1) / (n - 1).max(1);
        for &[l, r] in &windows {
            if k < r - l {
                selected.insert(l + k);
                break;
            }
            k -= r - l;
        }
    }
    let mark = |c: &Clip, t: i64| -> Option<Value> {
        let rig = c.rig.as_ref()?;
        let hit = rig.at(c.local(t))?;
        let soft = hit.soft.as_ref()?;
        Some(
            json!({"reference":rig.keys.contains(&hit.key)&&rig.shapes.iter().any(|s|s.id==hit.key&&s.f==hit.f),"rect":hit.selection(false),"柔边像素":soft.edge,"有笔迹":soft.guided>0}),
        )
    };
    let rows = selected
        .into_iter()
        .map(|t| json!({"frame":t,"before":mark(a,t),"after":mark(b,t)}))
        .collect::<Vec<_>>();
    Some(json!({"count":count,"rows":rows}))
}

use crate::ranges::union as merged;
/// Equal shared data cannot be part of the delta. In particular do not
/// expand an unchanged alpha sequence into two JSON trees to change gain.
fn compact_pair(a: &Clip, b: &Clip) -> (Value, Value) {
    use crate::dependency::shared;
    let (mut x, mut y) = (a.clone(), b.clone());
    macro_rules! omit{($($field:ident),*)=>{$(
   if shared(&x.$field,&y.$field){x.$field=None;y.$field=None}
 )*}}
    omit!(
        cube, catalog, plane, rig, type_track, ink_support, shield, script, strip, alignment, touch, typeset, cue,
        camera
    );
    if x.matte == y.matte {
        x.matte = None;
        y.matte = None;
    }
    if x.motion == y.motion {
        x.motion.clear();
        y.motion.clear();
    }
    if x.keys == y.keys {
        x.keys.clear();
        y.keys.clear();
    }
    if let (Some(u), Some(v)) = (&x.lift, &y.lift)
        && std::sync::Arc::ptr_eq(&u.book, &v.book)
    {
        if u.options() == v.options() {
            x.lift = None;
            y.lift = None
        }
    }
    (json!(x), json!(y))
}
pub(crate) fn delta(a: &Clip, b: &Clip) -> Result<Option<Delta>> {
    ensure!(
        a.kind == b.kind && a.asset == b.asset,
        "不支持更换对象类型或素材。请使用相同的素材和对象 ID"
    );
    let (old, new) = compact_pair(a, b);
    let mut fields = BTreeMap::new();
    for k in old
        .as_object()
        .unwrap()
        .keys()
        .chain(new.as_object().unwrap().keys())
    {
        if old[k] != new[k] {
            fields.insert(k.clone(), new[k].clone());
        }
    }
    Ok((!fields.is_empty()).then(|| Delta::Update {
        id: a.id.clone(),
        fields,
    }))
}
fn diff(a: &Project, b: &Project) -> Result<Vec<Group>> {
    partition(a, b, true)
}

fn partition(a: &Project, b: &Project, split_images: bool) -> Result<Vec<Group>> {
    validate(b)?;
    a.allow_automation(b)?;
    ensure!(
        a.master == b.master
            && a.name == b.name
            && a.guidance == b.guidance
            && a.language == b.language
            && a.dub_locale == b.dub_locale
            && a.rate() == b.rate()
            && a.schema == b.schema,
        "暂不支持修改输出色彩、创作要求、工程名、帧率或格式版本。请单独处理这些更改"
    );
    ensure!(
        json!(a.assets) == json!(b.assets),
        "两份工程的素材列表或路径不同。请用相同基准生成候选，不能通过审阅引入外部资源"
    );
    let old: BTreeMap<_, _> = a.clips.iter().map(|c| (c.id.as_str(), c)).collect();
    let new: BTreeMap<_, _> = b.clips.iter().map(|c| (c.id.as_str(), c)).collect();
    ensure!(
        a.clips
            .iter()
            .filter(|c| new.contains_key(c.id.as_str()))
            .map(|c| &c.id)
            .eq(b
                .clips
                .iter()
                .filter(|c| old.contains_key(c.id.as_str()))
                .map(|c| &c.id)),
        "暂不支持重排内部对象列表，请用片段的轨道与起点调整顺序"
    );
    let mut rows: Vec<(Delta, Vec<&Clip>)> = vec![];
    for key in a
        .reels
        .keys()
        .chain(b.reels.keys())
        .collect::<BTreeSet<_>>()
    {
        let (u, v) = (a.reels.get(key), b.reels.get(key));
        if u == v {
            continue;
        }
        let affected = [a, b]
            .into_iter()
            .flat_map(|p| {
                p.clips
                    .iter()
                    .filter(move |c| c.nested() && p.includes_reel(&c.reel, key))
            })
            .collect();
        rows.push((
            Delta::Content {
                key: key.clone(),
                value: v.cloned(),
            },
            affected,
        ));
    }
    for c in &a.clips {
        if let Some(&d) = new.get(c.id.as_str()) {
            if let Some(update) = delta(c, d)? {
                rows.push((update, vec![c, d]));
            }
        } else {
            rows.push((Delta::Remove { id: c.id.clone() }, vec![c]));
        }
    }
    for (index, c) in b.clips.iter().enumerate() {
        if !old.contains_key(c.id.as_str()) {
            ensure!(
                c.id.chars()
                    .all(|s| s.is_alphanumeric() || "_-.".contains(s)),
                "新对象 ID 包含无效字符"
            );
            rows.push((
                Delta::Insert {
                    index,
                    clip: Inserted(Arc::new(c.clone())),
                },
                vec![c],
            ));
        }
    }
    for &track in a
        .console
        .keys()
        .chain(b.console.keys())
        .collect::<BTreeSet<_>>()
    {
        if a.console.get(&track) != b.console.get(&track) {
            rows.push((
                Delta::Channel {
                    track,
                    strip: b.console.get(&track).cloned(),
                },
                vec![],
            ))
        }
    }
    let canvas = (a.width, a.height, a.overscan) != (b.width, b.height, b.overscan);
    if canvas {
        rows.push((
            Delta::Canvas {
                width: b.width,
                height: b.height,
                overscan: b.overscan,
            },
            vec![],
        ));
    }
    if a.tracks != b.tracks {
        rows.push((Delta::Tracks { count: b.tracks }, vec![]));
    }
    if a.variants != b.variants {
        rows.push((
            Delta::Variants {
                rows: b.variants.clone(),
            },
            vec![],
        ));
    }
    ensure!(
        rows.len() <= MAX_EDITS,
        "一次最多提交 512 个对象，请分批提审"
    );
    // Compute connected components on both old and new dependencies.
    // An inserted caption may be the second half of a split. Keep
    // structural edits atomic whenever existing timing or order changes.
    let restructuring = rows.iter().any(|(d, _)| match d {
        Delta::Update { fields, .. } => [
            "len", "offset", "warp", "binding", "group", "start", "track", "parent",
        ]
        .iter()
        .any(|k| fields.contains_key(*k)),
        Delta::Remove { .. } | Delta::Tracks { .. } => true,
        _ => false,
    });
    // Existing text and image slots can be accepted independently even at
    // the same instant. Only disconnect the parent edge for pure content
    // changes. Timing, layout, shared parameters and group edges stay intact.
    let content_only = split_images && rows.iter().any(|(d, _)|
        matches!(d, Delta::Update{fields,..} if fields.contains_key("slot")))
        && rows.iter().all(|(d, clips)| {
            let (Delta::Update { fields, .. }, [c, next]) = (d, clips.as_slice()) else {
                return false;
            };
            if fields.len() != 1 || !c.group.is_empty() {
                return false;
            }
            if fields.contains_key("text") {
                return c.lettering() && c.slot.as_ref().is_none_or(|s| {
                    s.role == "text" && s.group.is_empty() && s.dock.is_none() && s.flow.is_none()
                        && s.raw_style.as_deref().is_some_and(|key| key.starts_with("source/"))
                });
            }
            let (Some(slot), Some(after)) = (c.slot.as_ref(), next.slot.as_ref()) else {
                return false;
            };
            if slot.role != "mark" || !slot.group.is_empty() || slot.replacement == after.replacement {
                return false;
            }
            let mut expected = json!(slot);
            expected["replacement"] = json!(after.replacement);
            fields.get("slot") == Some(&expected)
        });
    // Fitted inscriptions can share an unchanged reel without sharing an
    // edit. Keep simultaneous repairs, structural edits and their parents
    // together. Older proposals have no calibrated ink box and retain the
    // exact partition recorded in the review document.
    let separate = |c: &Clip| {
        !restructuring
            && !canvas
            && c.kind == "patch"
            && c.slot.is_none()
            && c.group.is_empty()
            && c.finish.as_ref().is_some_and(|f| f.ink_box)
            && !rows.iter().flat_map(|(_, clips)| clips).any(|other| {
                other.id == c.parent
                    || other.id != c.id
                        && other.parent == c.parent
                        && other.start < c.end()
                        && c.start < other.end()
            })
    };
    let mut edges: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, (d, clips)) in rows.iter().enumerate() {
        let mut link = |s: String| edges.entry(s).or_default().push(i);
        if canvas {
            link("canvas".into())
        }
        let structural = match d {
            Delta::Canvas { .. } | Delta::Content { .. } => true,
            Delta::Tracks { .. } | Delta::Remove { .. } => true,
            Delta::Insert { clip, .. } => {
                restructuring
                    || !matches!(clip.0.kind.as_str(), "text" | "caption") && !separate(&clip.0)
                    || clip.0.track >= a.tracks
                    || a.tracks != b.tracks
            }
            Delta::Update { fields, .. } => [
                "parent", "track", "len", "start", "offset", "warp", "binding", "group",
            ]
            .iter()
            .any(|k| fields.contains_key(*k)),
            Delta::Channel { track, .. } => {
                link(format!("mix-bus:{track}"));
                let old = a.console.get(track);
                let new = b.console.get(track);
                if old.is_some_and(|v| v.solo) != new.is_some_and(|v| v.solo) {
                    link("mix-solo".into());
                }
                for ch in old.into_iter().chain(new) {
                    if ch.duck_track >= 0 {
                        link(format!("mix-bus:{}", ch.duck_track))
                    }
                }
                *track >= a.tracks || a.tracks != b.tracks
            }
            Delta::Variants { .. } => {
                link("variants".into());
                false
            }
        };
        if structural {
            link("timeline".into());
        }
        for c in clips {
            link(format!("clip:{}", c.id));
            if let Delta::Update { fields, .. } = d
                && fields.contains_key("strip")
                && let Some(s) = &c.strip
            {
                if s.solo {
                    link("mix-solo".into())
                }
                if s.duck_track >= 0 {
                    link(format!("mix-bus:{}", s.duck_track))
                }
            }
            if c.kind == "cutout" {
                link(format!("matte:{}", c.matte_id()))
            }
            if let Some(s) = &c.touch {
                for id in s.guard_ids() {
                    link(format!("matte:{}", id))
                }
            }
            if let Some(m) = c.plane.as_ref().and_then(|a| a.mesh.as_ref())
                && m.enabled
                && !m.guard.is_empty()
            {
                link(format!("matte:{}", m.guard))
            }
            if let Some(g) = &c.grade
                && !g.mask.is_empty()
            {
                link(format!("matte:{}", g.mask))
            }
            if !c.parent.is_empty() && !content_only && !separate(c) {
                link(format!("clip:{}", c.parent));
            }
            if let Some(q) = &c.cue
                && !q.group.is_empty()
            {
                link(format!("path:{}", q.group));
            }
            if !c.param.is_empty() {
                link(format!("param:{}", c.param));
                if a.variants != b.variants {
                    link("variants".into());
                }
            }
        }
    }
    let mut roots: Vec<usize> = (0..rows.len()).collect();
    for set in edges.values() {
        let root = set.iter().map(|&i| roots[i]).min().unwrap();
        for &i in set {
            let was = roots[i];
            if was != root {
                for val in &mut roots {
                    if *val == was {
                        *val = root
                    }
                }
            }
        }
    }
    let mut groups: BTreeMap<usize, Group> = BTreeMap::new();
    for (i, (d, clips)) in rows.into_iter().enumerate() {
        let g = groups.entry(roots[i]).or_insert_with(|| Group {
            id: String::new(),
            objects: vec![],
            spans: vec![],
            edits: vec![],
        });
        if clips.len() == 2
            && clips[0].strip.as_ref().is_some_and(|s| s.solo)
                != clips[1].strip.as_ref().is_some_and(|s| s.solo)
        {
            g.spans.push([0, a.duration().max(b.duration())])
        }
        if let Some(c) = clips.first() {
            g.objects.push(c.id.clone())
        }
        let base = a;
        if let Delta::Update { fields, .. } = &d
            && fields.len() == 1
            && let [a, b] = clips.as_slice()
            && let Some(ranges) = if fields.contains_key("rig") {
                matte_windows(a, b)
            } else if fields.contains_key("shield") {
                crate::shield::windows(base.clip(&a.parent)?, a, b)
            } else if fields.contains_key("touch") {
                crate::touch::windows(a, b)
            } else if fields.contains_key("plane") {
                crate::bend::edited_windows(a, b).map(merged)
            } else {
                None
            }
        {
            g.spans.extend(ranges);
        } else {
            for c in clips {
                g.spans.extend(windows(c));
            }
        }
        if let Delta::Channel { track, .. } = &d {
            let all = *track < 0
                || a.console.get(track).is_some_and(|s| s.solo)
                    != b.console.get(track).is_some_and(|s| s.solo);
            let mut found = false;
            for c in &b.clips {
                if (all || c.track == *track)
                    && matches!(c.kind.as_str(), "audio" | "video")
                    && crate::mixer::is_sound(b, c)
                {
                    if !g.objects.contains(&c.id) {
                        g.objects.push(c.id.clone())
                    }
                    if !all {
                        g.spans.push([c.start, c.end()])
                    }
                    found = true;
                }
            }
            if all || !found {
                g.spans.push([0, a.duration().max(b.duration())]);
            }
        }
        if matches!(d, Delta::Variants { .. }) {
            // A changed table affects future renders of bound fields, even
            // when the operator has not applied a row to the open timeline.
            let mut columns = BTreeSet::new();
            for i in 0..a.variants.len().max(b.variants.len()) {
                let (old, new) = (a.variants.get(i), b.variants.get(i));
                for k in old.into_iter().chain(new).flat_map(|row| row.keys()) {
                    if old.and_then(|r| r.get(k)) != new.and_then(|r| r.get(k)) {
                        columns.insert(k);
                    }
                }
            }
            for c in a
                .clips
                .iter()
                .chain(&b.clips)
                .filter(|c| !c.param.is_empty() && columns.contains(&c.param))
            {
                if !g.objects.contains(&c.id) {
                    g.objects.push(c.id.clone())
                }
                g.spans.extend(windows(c));
            }
        }
        g.edits.push(d)
    }
    Ok(groups
        .into_values()
        .enumerate()
        .map(|(i, mut g)| {
            g.id = format!("g{}", i + 1);
            g.spans = merged(g.spans);
            g
        })
        .collect())
}

// Loading a few fields of a non-scalar proposal must not decode and
// re-encode every unrelated mask, atlas and curve. Keep their Arc identity:
// the next preview, history entry and diff can still recognize shared data.
fn swap_untouched(c: &mut Clip, storage: &mut Clip, fields: &BTreeMap<String, Value>) {
    macro_rules! keep{($($field:ident),*)=>{$(
        if !fields.contains_key(stringify!($field)){std::mem::swap(&mut c.$field,&mut storage.$field)}
    )*}}
    keep!(
        cube, catalog, plane, rig, script, strip, alignment, touch, shield, typeset, cue, camera, lift,
        matte, motion, keys, slot, pins, coverage, grade
    );
    if !fields.contains_key("typeTrack") {
        std::mem::swap(&mut c.type_track, &mut storage.type_track)
    }
}
fn selected_values(c: &Clip, fields: &BTreeMap<String, Value>) -> Value {
    let mut lite = c.clone();
    swap_untouched(&mut lite, &mut Clip::default(), fields);
    json!(lite)
}
fn apply(base: &Project, groups: impl Iterator<Item = Group>) -> Result<Project> {
    let mut p = base.clone();
    let mut remove = BTreeSet::new();
    let mut additions = vec![];
    let mut count = 0;
    for g in groups {
        for d in g.edits {
            count += 1;
            ensure!(count <= MAX_EDITS, "提案规模过大");
            match d {
                Delta::Update { id, mut fields } => {
                    let clip = p
                        .clips
                        .iter_mut()
                        .find(|c| c.id == id)
                        .context("提案引用的对象不存在")?;
                    if crate::properties::restore(clip, &fields)? {
                        continue;
                    }
                    let mut stored = Clip::default();
                    swap_untouched(clip, &mut stored, &fields);
                    let mut data = json!(clip);
                    for (key, v) in &mut fields {
                        ensure!(
                            !matches!(key.as_str(), "asset" | "id" | "kind"),
                            "不能更换标识或素材"
                        );
                        if v.is_null() {
                            data.as_object_mut().unwrap().remove(key);
                        } else {
                            data[key.as_str()] = v.take();
                        }
                    }
                    *clip = serde_json::from_value(data)?;
                    swap_untouched(clip, &mut stored, &fields);
                }
                Delta::Remove { id } => {
                    remove.insert(id);
                }
                Delta::Insert { index, clip } => {
                    additions.push((index, Arc::unwrap_or_clone(clip.0)))
                }
                Delta::Content { key, value } => {
                    if let Some(next) = value {
                        p.reels.insert(key, next);
                    } else {
                        p.reels.remove(&key);
                    }
                }
                Delta::Variants { rows } => p.variants = rows,
                Delta::Channel { track, strip } => {
                    if let Some(s) = strip {
                        p.console.insert(track, s);
                    } else {
                        p.console.remove(&track);
                    }
                }
                Delta::Canvas {
                    width,
                    height,
                    overscan,
                } => {
                    p.width = width;
                    p.height = height;
                    p.overscan = overscan;
                }
                Delta::Tracks { count } => p.tracks = count,
            }
        }
    }
    p.clips.retain(|c| !remove.contains(&c.id));
    additions.sort_by_key(|(i, _)| *i);
    for (i, c) in additions {
        p.clips.insert(i.min(p.clips.len()), c);
    }
    validate(&p)?;
    base.allow_automation(&p)?;
    Ok(p)
}
fn safe_action(p: &Project, v: &Value) -> Result<()> {
    let op = text(v, "op")?;
    let keys = match op.as_str() {
        "reading" => "id param text",
        "layout" => "id dx dy scale flow remember motion",
        "patch" => crate::typography::PATCH_ARGS,
        "unpin" | "dropTypeKey" | "untrack" => "id t",
        "copy" => "id",
        "shield" => crate::shield::ARGS,
        "retouch" => crate::touch::ARGS,
        "bend" => crate::bend::ARGS,
        "subject" => crate::subject::ARGS,
        "roto" => crate::rotoscope::ARGS,
        "graphic" => "id t rect start end shape dx dy scale remove",
        "unmix" => crate::template::unmix::ARGS,
        "region" => "id t rect tilt pin",
        "typeKey" => "id t rect tilt zoom",
        "plate" => "id t clear",
        _ => crate::action::Verb::parse(&op)
            .with_context(|| {
                format!("操作 {op} 不支持提审。可调整已有对象、字幕、关键帧、修复或版本表。")
            })?
            .args(),
    };
    for (k, val) in v.as_object().context("操作必须为对象")? {
        ensure!(
            k == "op" || keys.split_ascii_whitespace().any(|s| s == k),
            "操作 {op} 不支持参数 {k}"
        );
        match k.as_str() {
            "t" | "start" | "end" | "track" | "len" => ensure!(
                val.as_i64().is_some_and(|i| (0..=20_000_000).contains(&i)),
                "帧或轨道需为非负整数"
            ),
            "key" | "pin" | "clear" => ensure!(val.is_boolean(), "参数 {k} 需为布尔值"),
            "projected" | "fitStyle" | "keepOriginal" if op == "patch" => {
                ensure!(val.is_boolean(), "参数 {k} 需为布尔值")
            }
            "method" | "repair" if op == "patch" => ensure!(val.is_string(), "参数 {k} 需为文字"),
            "zoom" | "tilt" => ensure!(val.is_number(), "参数 {k} 需为数字"),
            "id" | "param" | "text" => ensure!(val.is_string(), "参数 {k} 需为文字"),
            _ => {}
        }
    }
    if op == "patch" {
        crate::typography::review_patch(p, v)?;
    }
    if op == "set" {
        ensure!(
            v["values"].as_object().is_some_and(|m| !m.is_empty()),
            "缺少修改值"
        );
        for k in v["values"].as_object().context("缺少修改值")?.keys() {
            ensure!(
                crate::properties::reviewable(k),
                "不支持字段 {k}，区域和关键帧请用专用命令"
            );
        }
    }
    if op == "move" || op == "trim" {
        ensure!(
            v.get("start").is_some() || v.get(if op == "trim" { "end" } else { "track" }).is_some(),
            "需要明确片段移动或裁剪的位置"
        );
    }
    if let Some(n) = v.get("track") {
        ensure!(n.as_i64().is_some_and(|t| t < 64), "轨道编号需在 0–63 内");
    }
    Ok(())
}
impl Proposal {
    pub fn compare(a: &Project, b: &Project, intent: &str, seal: Base) -> Result<Self> {
        seal.verify(a)?;
        ensure!(
            !intent.trim().is_empty() && intent.chars().count() <= 480 && !intent.contains('\0'),
            "请提供 1–480 字的修改说明"
        );
        let groups = diff(a, b)?;
        ensure!(!groups.is_empty(), "没有可审阅的修改，候选与基准相同");
        let proposal = Self {
            format: "frameweft.review/1".into(),
            base: seal,
            intent: intent.into(),
            groups,
        };
        ensure!(
            serde_json::to_vec(&proposal)?.len() <= LIMIT,
            "提案超过 24 MiB，请分批"
        );
        let mut result = proposal.select(a, None)?;
        // Candidate revisions are generated by edit/save; only the source
        // revision is authoritative. Compare all other document fields.
        result.revision.clone_from(&b.revision);
        ensure!(
            document(&result)? == document(b)?,
            "存在无法无损表达的更改，请拆分提案"
        );
        Ok(proposal)
    }
    pub fn from_ops(p: &Project, request: &Value, seal: Base) -> Result<Self> {
        Self::stage_ops(p, request, seal, &AtomicBool::new(false))
    }
    pub(crate) fn stage_ops(
        p: &Project,
        request: &Value,
        seal: Base,
        stop: &AtomicBool,
    ) -> Result<Self> {
        for k in request
            .as_object()
            .context("请提交含 intent 与 ops 的对象")?
            .keys()
        {
            ensure!(
                matches!(k.as_str(), "base" | "intent" | "ops"),
                "未知提案属性 {k}"
            );
        }
        let ops = request["ops"].as_array().context("请提供 ops 操作数组")?;
        ensure!(
            (1..=MAX_EDITS).contains(&ops.len()),
            "每次提交 1–512 条操作"
        );
        for op in ops {
            safe_action(p, op)?;
        }
        let (draft, _) = crate::api::run_checked(p, request, || {
            ensure!(!stop.load(Ordering::Relaxed), "已取消，保留上个草稿");
            Ok(())
        })?;
        Self::compare(p, &draft, &text(request, "intent")?, seal)
    }
    pub fn open(p: &Project, raw: Value, cancel: &AtomicBool) -> Result<Self> {
        let proposal: Self = serde_json::from_value(raw)
            .context("提案格式无效或含不支持的指令。请用 fw propose 或 fw diff 生成")?;
        ensure!(
            proposal.format == "frameweft.review/1"
                && (1..=MAX_EDITS).contains(&proposal.groups.len()),
            "无法识别提案版本或数量"
        );
        proposal.base.verify(p)?;
        let b = proposal.select(p, None)?;
        let derived = Self::compare(p, &b, &proposal.intent, proposal.base.clone())?;
        // Existing /1 proposals may use the 3.0 partition. Keep their
        // exact group IDs only after reproducing that complete partition.
        ensure!(
            derived.groups == proposal.groups || partition(p, &b, false)? == proposal.groups,
            "提案的范围、内容或分组与实际修改不符，请重新生成"
        );
        proposal.base.check(p, cancel)?;
        Ok(proposal)
    }
    pub fn select(&self, p: &Project, ids: Option<&[String]>) -> Result<Project> {
        self.base.verify(p)?;
        if let Some(set) = ids {
            ensure!(
                set.len() <= self.groups.len()
                    && set.iter().collect::<BTreeSet<_>>().len() == set.len()
                    && set.iter().all(|id| self.groups.iter().any(|g| g.id == *id)),
                "选择包含未知或重复的修改组"
            );
        }
        let keep = |g: &Group| ids.is_none_or(|i| i.contains(&g.id));
        // Insertions use indices in the complete candidate. If an earlier
        // title is declined, shift later insertions back by one. Removal
        // and track changes are already atomic with structural insertions.
        let mut skipped = self
            .groups
            .iter()
            .filter(|g| !keep(g))
            .flat_map(|g| &g.edits)
            .filter_map(|d| {
                if let Delta::Insert { index, .. } = d {
                    Some(*index)
                } else {
                    None
                }
            })
            .collect::<Vec<_>>();
        skipped.sort_unstable();
        apply(
            p,
            self.groups
                .iter()
                .filter(|g| keep(g))
                .cloned()
                .map(|mut g| {
                    for item in &mut g.edits {
                        if let Delta::Insert { index, .. } = item {
                            *index = index.saturating_sub(skipped.partition_point(|i| *i < *index));
                        }
                    }
                    g
                }),
        )
    }
    pub fn save(&self, path: &Path) -> Result<()> {
        write_new(path, &serde_json::to_vec(self)?, "fwp")
    }
    pub fn summary(&self, p: &Project) -> Result<Value> {
        let b = self.select(p, None)?;
        let mut groups = vec![];
        for g in &self.groups {
            let mut items = vec![];
            let mut voices = std::collections::BTreeSet::new();
            for d in &g.edits {
                let (prev, next, keys) = match d {
                    Delta::Update { id, fields } => (
                        Some(p.clip(id)?),
                        Some(b.clip(id)?),
                        fields.keys().cloned().collect::<Vec<_>>(),
                    ),
                    Delta::Insert { clip, .. } => (None, Some(b.clip(&clip.0.id)?), vec![]),
                    Delta::Remove { id } => (Some(p.clip(id)?), None, vec![]),
                    Delta::Variants { rows } => {
                        let mut fields = vec![];
                        for i in 0..p.variants.len().max(rows.len()) {
                            let (a, r) = (p.variants.get(i), rows.get(i));
                            if a != r {
                                fields
                                    .push(json!({"key":"variants","row":i+1,"before":a,"after":r}));
                            }
                        }
                        items.push(
                            json!({"kind":"variants","label":"多语言版本表","fields":fields}),
                        );
                        continue;
                    }
                    Delta::Channel { track, strip } => {
                        let prior = p.console.get(track);
                        let label = if *track < 0 {
                            "总线".into()
                        } else {
                            format!("轨道 {} · 混音", track + 1)
                        };
                        items.push(json!({"kind":"channel","label":label,"fields":[{"key":"strip","before":prior,"after":strip}]}));
                        continue;
                    }
                    Delta::Content { key, value } => {
                        items.push(json!({"kind":"content","label":"复合片段 · 共享内容","fields":[{"key":"content","before":p.reels.get(key).map(|r|r.brief()),"after":value.as_ref().map(|r|r.brief())}]}));
                        continue;
                    }
                    Delta::Canvas { width, height, .. } => {
                        items.push(json!({"kind":"canvas","label":"工程画幅","fields":[{"key":"canvas","before":format!("{} × {}",p.width,p.height),"after":format!("{width} × {height}")}]}));
                        continue;
                    }
                    Delta::Tracks { count } => {
                        items.push(json!({"kind":"tracks","label":"工程轨道","fields":[{"key":"tracks","before":p.tracks,"after":count}]}));
                        continue;
                    }
                };
                let c = prev.or(next).unwrap();
                let title = if c.lettering() {
                    c.text.clone()
                } else {
                    media_name(p, &c.asset)
                };
                let old = json!(prev);
                let new = json!(next);
                let a = &old["script"]["takes"];
                let z = &new["script"]["takes"];
                for lang in [a, z]
                    .into_iter()
                    .filter_map(Value::as_object)
                    .flat_map(|m| m.keys())
                {
                    if a[lang] != z[lang] {
                        voices.insert(lang.clone());
                    }
                }
                let keys = if prev.is_none() || next.is_none() {
                    let obj = if prev.is_none() { &new } else { &old };
                    let default = json!(Clip::default());
                    obj.as_object()
                        .unwrap()
                        .iter()
                        .filter(|(k, v)| {
                            !matches!(k.as_str(), "kind" | "id")
                                && (default[k] != **v
                                    || matches!(k.as_str(), "text" | "start" | "len" | "track"))
                        })
                        .map(|(k, _)| k.clone())
                        .collect()
                } else {
                    keys
                };
                let fields = keys
                    .iter()
                    .map(|k| {
                        let mut field =
                            json!({"key":k,"before":brief(k,&old[k]),"after":brief(k,&new[k])});
                        let matte = if k == "rig" {
                            prev.zip(next).and_then(|(a, b)| matte_details(a, b))
                        } else {
                            None
                        };
                        if let Some(index) = matte.or_else(|| detail_frames(k, &old, &new)) {
                            field["detail"] = index
                        }
                        field
                    })
                    .collect::<Vec<_>>();
                let action = if prev.is_none() {
                    "add"
                } else if next.is_none() {
                    "remove"
                } else {
                    "change"
                };
                items.push(json!({"id":c.id,"label":title,"kind":c.kind,"action":action,"track":c.track,"beforeRange":prev.map(|o|[o.start,o.end()]),"afterRange":next.map(|o|[o.start,o.end()]),"fields":fields}));
            }
            groups.push(json!({"id":g.id,"spans":g.spans,"objects":g.objects,"items":items,"voices":voices}));
        }
        Ok(
            json!({"intent":self.intent,"base":p.revision,"project":p.name,"width":p.width,"height":p.height,"fps":p.fps,"frameRate":p.rate(),"duration":p.duration().max(b.duration()).max(1),"groups":groups}),
        )
    }
}

// Changed motion records are stored on source clips. Expose a compact
// frame index in timeline coordinates for both UI and agent clients.
fn detail_frames(key: &str, old: &Value, new: &Value) -> Option<Value> {
    if !matches!(key, "typeTrack" | "rig" | "pins" | "motion" | "keys") {
        return None;
    }
    let index = |doc: &Value| -> BTreeMap<i64, Value> {
        let mut out = BTreeMap::new();
        if doc.is_null() {
            return out;
        }
        let start = doc["start"].as_i64().unwrap_or(0);
        let at = |f: i64| start + f - doc["offset"].as_i64().unwrap_or(0);
        let live = |f: i64| start <= f && f < start + doc["len"].as_i64().unwrap_or(0);
        if key == "keys" {
            if let Some(obj) = doc[key].as_object() {
                for (prop, points) in obj {
                    for row in points.as_array().into_iter().flatten() {
                        let n = at(row[0].as_i64().unwrap_or(0));
                        if live(n) {
                            out.entry(n).or_insert(Value::Null)[prop] = row[1].clone()
                        }
                    }
                }
            }
            return out;
        }
        let list = if key == "rig" {
            &doc[key]["frames"]
        } else {
            &doc[key]
        };
        let refs: BTreeSet<i64> = if key == "rig" {
            let ids = doc[key]["keys"].as_array();
            doc[key]["shapes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|s| ids.is_some_and(|list| list.contains(&s["id"])))
                .filter_map(|s| s["f"].as_i64())
                .collect()
        } else {
            BTreeSet::new()
        };
        for row in list.as_array().into_iter().flatten() {
            let f = at(row["f"].as_i64().or_else(|| row[0].as_i64()).unwrap_or(0));
            if !live(f) {
                continue;
            }
            let pose = match key {
                "typeTrack" => {
                    json!({"tilt":row["tilt"],"scale":row["zoom"],"rect":row["rect"],"reference":row["key"]})
                }
                "rig" => {
                    json!({"angle":row["angle"],"scale":row["scale"],"rect":row["subject"].as_array().map_or(&row["rect"],|_|&row["subject"]),"reference":row["f"].as_i64().is_some_and(|r|refs.contains(&r))})
                }
                _ => json!({"rect":row[1]}),
            };
            out.insert(f, pose);
        }
        out
    };
    let a = index(old);
    let b = index(new);
    let mut marks = vec![];
    let mut others = vec![];
    let frames: BTreeSet<i64> = a.keys().chain(b.keys()).copied().collect();
    for t in frames {
        let (before, after) = (a.get(&t), b.get(&t));
        if before == after {
            continue;
        }
        if before.or(after).is_some_and(|v| v["reference"] == true)
            || after.is_some_and(|v| v["reference"] == true)
        {
            marks.push(t)
        } else {
            others.push(t)
        }
    }
    let count = marks.len() + others.len();
    if count == 0 {
        return None;
    }
    // Prioritize hand-set anchors, then evenly sample dense changes.
    let mut sample = vec![];
    for list in [marks, others] {
        let n = list.len().min(16 - sample.len());
        for i in 0..n {
            sample.push(list[i * (list.len() - 1) / (n.saturating_sub(1)).max(1)])
        }
    }
    sample.sort_unstable();
    let rows = sample
        .into_iter()
        .map(|t| json!({"frame":t,"before":a.get(&t),"after":b.get(&t)}))
        .collect::<Vec<_>>();
    Some(json!({"count":count,"rows":rows}))
}

fn brief(key: &str, v: &Value) -> Value {
    if v.is_null() {
        return Value::Null;
    }
    let count = |v: &Value| v.as_array().map_or(0, |a| a.len());
    let summary = match key {
        "placed" => return json!("保留这次对应关系，后续复用会保留手调项"),
        "warp" => {
            if let Ok(w) = serde_json::from_value::<crate::retime::Curve>(v.clone())
                && w.check().is_ok()
            {
                let holds = w
                    .legs()
                    .into_iter()
                    .filter(|x| x.2 == 0)
                    .map(|x| x.1 - x.0)
                    .sum::<i64>();
                let direction = if w.turning() {
                    "往返"
                } else if holds == w.end() {
                    "定格"
                } else if w.backwards() {
                    "倒放"
                } else {
                    "正放"
                };
                let quality = if w.sampling == crate::retime::Sampling::Flow {
                    "光流"
                } else {
                    "邻帧"
                };
                let rest = if holds > 0 {
                    format!(" · 停留 {holds} 帧")
                } else {
                    String::new()
                };
                return json!(format!(
                    "{direction} · 平均 {:.3}× · {} 个节点{rest} · {quality}",
                    w.distance() / w.end() as f64,
                    w.knots.len()
                ));
            }
            return json!("时间映射待检查");
        }
        "swaps" => {
            let Some(items) = v.as_object() else {
                return Value::Null;
            };
            if items.is_empty() {
                return json!("使用共享内容");
            }
            let mut labels = vec![];
            for item in items.values().take(4) {
                let mut parts = vec![];
                if let Some(text) = item["text"].as_str() {
                    parts.push(format!("「{}」", text.chars().take(24).collect::<String>()));
                }
                for (field, title) in [
                    ("color", "颜色"),
                    ("size", "字号"),
                    ("font", "字体"),
                    ("volume", "音量"),
                ] {
                    if !item[field].is_null() {
                        parts.push(format!(
                            "{} {}",
                            title,
                            item[field]
                                .as_str()
                                .map(String::from)
                                .unwrap_or_else(|| item[field].to_string())
                        ));
                    }
                }
                if item["asset"].is_string() {
                    parts.push("替换素材".into());
                }
                if let Some(h) = item["hidden"].as_bool() {
                    parts.push(if h { "隐藏" } else { "显示" }.into());
                }
                labels.push(parts.join(" · "));
            }
            format!("{} 层 · {}", items.len(), labels.join(" / "))
        }
        "camera" => format!(
            "{} 个取景点 · {} 处人工约束 · {} 处提示",
            count(&v["poses"]),
            count(&v["pins"]),
            count(&v["review"])
        ),
        "cue" => format!(
            "{} 个路径点 · {}{}",
            count(&v["keys"]),
            if v["source"].is_object() {
                "原片恢复"
            } else {
                "手动路径"
            },
            if v["group"].as_str().is_some_and(|s| !s.is_empty()) {
                " · 组联动"
            } else {
                ""
            }
        ),
        "typeset" => {
            let detail = v["runs"]
                .as_array()
                .into_iter()
                .flatten()
                .take(3)
                .map(|r| {
                    let s = &r["style"];
                    let mut items = vec![];
                    for (k, n) in [
                        ("color", "颜色"),
                        ("size", "字号"),
                        ("weight", "字重"),
                        ("font", "字体"),
                        ("stroke", "描边色"),
                        ("outline", "描边"),
                        ("italic", "倾斜"),
                        ("spacing", "字距"),
                        ("rise", "基线"),
                        ("opacity", "不透明度"),
                    ] {
                        if !s[k].is_null() {
                            items.push(format!("{} {}", n, s[k].to_string().trim_matches('"')))
                        }
                    }
                    format!("{}–{} {}", r["start"], r["end"], items.join(" "))
                })
                .collect::<Vec<_>>()
                .join(" / ");
            format!(
                "{} · {} 处 {}",
                match v["adapt"].as_str() {
                    Some("locked") => "固定字号",
                    Some("balance") => "均衡换行",
                    Some("one") => "单行适配",
                    _ => "自动排版",
                },
                count(&v["runs"]),
                detail
            )
        }
        "shield" => format!("前景保护 · {} 笔", count(v)),
        "touch" => {
            let detail = v["marks"]
                .as_array()
                .into_iter()
                .flatten()
                .rev()
                .take(3)
                .map(|m| {
                    let name = match m["mode"].as_str().unwrap_or_default() {
                        "add" => "合并",
                        "subtract" => "扣除",
                        "intersect" => "相交",
                        "replace" => "选区",
                        "reshape" => "修边",
                        "protect" => "保护",
                        "heal" => "修复",
                        "clone" => "仿制",
                        _ => "路径",
                    };
                    let strength = if m["hidden"] == true {
                        "已隐藏".to_owned()
                    } else {
                        format!("{:.0}%", 100. * m["opacity"].as_f64().unwrap_or(1.))
                    };
                    let info = if m["donor"].is_object() {
                        let t = m["donor"]["frame"]
                            .as_i64()
                            .map_or("随帧".into(), |f| format!("源帧 {f}"));
                        format!("{:.1}px · {t}", m["diameter"].as_f64().unwrap_or_default())
                    } else {
                        format!(
                            "{} 点 · 羽化 {:.1}px",
                            count(&m["nodes"]),
                            m["feather"].as_f64().unwrap_or_default()
                        )
                    };
                    format!("{name} {strength} · {info} · {} 处校正", count(&m["keys"]))
                })
                .collect::<Vec<_>>()
                .join(" / ");
            format!("{} 项 · {detail}", count(&v["marks"]))
        }
        "plane" if v["aspect"].is_number() && !v["artwork"].is_array() => {
            format!("正视宽高比 {:.4}", v["aspect"].as_f64().unwrap())
        }
        "plane" if v["artwork"].is_array() => {
            let items = v["artwork"].as_array().unwrap();
            let detail = items.iter().take(4).map(|i| {
                let part = &i["content"];
                let name = if part["kind"]=="video" {
                    let link = part["link"].as_str().map_or("独立".to_owned(), |s| format!("共享「{s}」"));
                    let fit = if part["fit"] == "contain" { "完整显示" } else { "铺满" };
                    let end = match part["end"].as_str() {
                        Some("hide") => "到尾隐藏",
                        Some("loop") => "循环",
                        _ => "停末帧",
                    };
                    format!("静音视频 {} · {link} · {fit} · {end}", part["asset"].as_str().unwrap_or_default())
                } else if part["kind"]=="stroke" {
                    format!("笔画 {}", part["color"].as_str().unwrap_or_default())
                } else if let Some(text) = part["text"].as_str() {
                    format!("「{}」", text.chars().take(24).collect::<String>())
                } else {
                    format!("图片 {}", part["asset"].as_str().unwrap_or_default())
                };
                let percent = |field: &str| (i[field].as_f64().unwrap_or_default() * 100.).round();
                if i["hidden"] == true { format!("{name} 隐藏") }
                else { format!("{name} ({:.0}%, {:.0}%) 宽 {:.0}% · {:.0}° · {:.0}%",
                    percent("x"), percent("y"), percent("width"),
                    i["angle"].as_f64().unwrap_or_default(), percent("opacity")) }
            }).collect::<Vec<_>>().join(" / ");
            let ratio = v["aspect"].as_f64().map_or(String::new(), |r| format!(" · 宽高比 {r:.4}"));
            format!("正视图文 {} 层{ratio} · {detail}", items.len())
        }
        "plane" if v["mesh"]["enabled"] == true => format!(
            "曲面 {} × {} · 已定位 {} 帧 · {} 个手工钉点",
            v["mesh"]["grid"]["cols"],
            v["mesh"]["grid"]["rows"],
            count(&v["frames"]),
            count(&v["mesh"]["pins"])
        ),
        "plane" => format!("四角定位 · {} 帧", count(&v["frames"])),
        "matte" => format!("{} × {} · {} 段", v["w"], v["h"], count(&v["runs"])),
        "rig" => format!("{} 个参考 · {} 帧", count(&v["keys"]), count(&v["frames"])),
        "typeTrack" | "motion" | "pins" | "coverage" => format!("{} 条记录", count(v)),
        _ => return v.clone(),
    };
    let hash = sha(v.to_string().as_bytes(), &AtomicBool::new(false)).unwrap_or_default();
    json!(format!("{} · {}", summary, hash.get(..8).unwrap_or("")))
}

pub fn picture(p: &Project, t: i64) -> Result<image::RgbaImage> {
    if t >= p.duration() {
        return Ok(image::RgbaImage::from_pixel(
            p.width,
            p.height,
            image::Rgba([0, 0, 0, 255]),
        ));
    }
    Renderer::default().frame(p, t, false)
}
pub fn view_png(p: &Project, t: i64, bound: u32) -> Result<Vec<u8>> {
    let mut im = picture(p, t)?;
    let side = im.width().max(im.height());
    if side > bound {
        let ratio = bound as f64 / side as f64;
        im = image::imageops::resize(
            &im,
            ((im.width() as f64 * ratio).round() as u32).max(1),
            ((im.height() as f64 * ratio).round() as u32).max(1),
            image::imageops::FilterType::Triangle,
        );
    }
    let mut buf = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(im).write_to(&mut buf, image::ImageFormat::Png)?;
    Ok(buf.into_inner())
}

pub fn run(args: &[String]) -> Result<Value> {
    let arg = |i: usize| {
        args.get(i)
            .map(String::as_str)
            .context("缺少参数，请运行 fw help")
    };
    let path = Path::new(arg(1)?);
    let p = load_project(path)?;
    let stop = AtomicBool::new(false);
    let mode = arg(0)?;
    let proposal = match mode {
        "propose" => Proposal::from_ops(&p, &read_json(arg(2)?)?, Base::capture(&p, &stop)?)?,
        "diff" => Proposal::compare(
            &p,
            &load_project(Path::new(arg(2)?))?,
            args.get(4)
                .map_or("比较两个已保存的工程版本", String::as_str),
            Base::capture(&p, &stop)?,
        )?,
        _ => Proposal::open(&p, read_json(arg(2)?)?, &stop)?,
    };
    check_disk(&p, path)?;
    if mode == "merge" {
        let current = load_project(Path::new(arg(3)?))?;
        let request = args
            .get(4)
            .map(|x| x.split(',').map(str::to_owned).collect::<Vec<_>>());
        let selected = reconcile::select(
            &p,
            &current,
            &proposal.groups,
            request.as_deref().filter(|_| arg(4).ok() != Some("safe")),
            None,
        )?;
        if let Some(out) = args.get(5) {
            ensure!(!selected.kept.is_empty(), "没有可采纳的修改");
            write_project(Path::new(out), selected.project)?;
        }
        return Ok(json!({"selection":selected.kept,"groups":selected.rows,"out":args.get(5)}));
    }
    if mode == "review" {
        return proposal.summary(&p);
    }
    if matches!(mode, "propose" | "diff") {
        proposal.save(Path::new(arg(3)?))?;
        let mut s = proposal.summary(&p)?;
        s["file"] = json!(arg(3)?);
        return Ok(s);
    }
    let input = arg(3)?;
    let ids: Vec<String> = input.split(',').map(str::to_owned).collect();
    let mut draft = proposal.select(&p, (input != "all").then_some(&ids))?;
    if mode == "review-frame" {
        let n = arg(4)?.parse::<i64>()?;
        ensure!(
            (0..draft.duration().max(p.duration())).contains(&n),
            "帧号超出范围"
        );
        write_new(Path::new(arg(5)?), &view_png(&draft, n, u32::MAX)?, "png")?;
        return Ok(json!({"file":arg(5)?,"frame":n}));
    }
    ensure!(mode == "adopt", "不支持的审阅命令");
    let revision = uid();
    draft.revision = revision.clone();
    write_project(Path::new(arg(4)?), draft)?;
    Ok(json!({"file":arg(4)?,"revision":revision,"groups":input}))
}

#[cfg(test)]
mod disk_tests {
    use super::*;

    fn rewrite(path: &Path, edit: impl FnOnce(&mut Value)) {
        let mut v: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        edit(&mut v);
        fs::write(path, serde_json::to_vec(&v).unwrap()).unwrap();
    }

    #[test]
    fn disk_mark_sees_other_writers_even_with_the_same_revision() {
        let dir = std::env::temp_dir().join(format!("frameweft-disk-{}", uid()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("project.fw");
        Project::new("disk", 64, 36, 24).save(&path).unwrap();
        let original = fs::read(&path).unwrap();
        let mark = DiskMark::read(&path, Arc::new(Project::load(&path).unwrap())).unwrap();
        assert!(mark.unchanged().unwrap());
        // The same document from another serializer is not an external edit.
        let v: Value = serde_json::from_slice(&original).unwrap();
        fs::write(&path, serde_json::to_vec_pretty(&v).unwrap()).unwrap();
        assert!(mark.unchanged().unwrap());
        // A content-only write that keeps the revision.
        rewrite(&path, |v| v["name"] = json!("elsewhere"));
        assert!(!mark.unchanged().unwrap());
        // A normal save by another editor.
        fs::write(&path, &original).unwrap();
        assert!(mark.unchanged().unwrap());
        rewrite(&path, |v| v["revision"] = json!(uid()));
        assert!(!mark.unchanged().unwrap());
        // Unreadable or missing files cannot be confirmed.
        fs::write(&path, b"{").unwrap();
        assert!(!mark.unchanged().unwrap());
        fs::remove_file(&path).unwrap();
        assert!(mark.unchanged().is_err());
        fs::remove_dir_all(&dir).unwrap();
    }
}
