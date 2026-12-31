//! A movable project is an ordinary .fw with relative, content-addressed
//! media. Keep original asset IDs so already issued proposals still work.
//! This directory is opt-in. A regular video export never includes sources.
use crate::{encode, frames, memo, model::*, review, template, typography};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

const SCHEMA: &str = "frameweft.collection/1";
const DOCUMENT: &str = "project.fw";
const FILM: &str = "movie.mp4";
const INDEX: &str = "collection.json";

pub fn is_copy(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case(DOCUMENT))
        && path.with_file_name(INDEX).is_file()
}

#[derive(Default, Clone, Copy)]
pub struct Options {
    pub library: bool,
    pub render: bool,
}

pub fn movie_folder(path: &Path) -> Option<&Path> {
    let dir = path.parent()?;
    (path.file_name()?.eq_ignore_ascii_case(FILM) && regular(&dir.join(INDEX))).then_some(dir)
}

fn clips(p: &Project) -> impl Iterator<Item = &Clip> {
    p.clips
        .iter()
        .chain(p.reels.values().flat_map(|r| &r.clips))
}

// Export only needs what is visible/audible now. Re-editing also needs
// muted takes, hidden layers, inactive reels, repair donors and version rows.
fn dependencies(p: &Project) -> HashSet<&str> {
    let mut used = HashSet::new();
    let mut fields = BTreeSet::new();
    for c in clips(p) {
        used.extend(c.media_inputs());
        if let Some(script) = &c.script {
            for take in script.takes.values() {
                used.extend(take.parts.iter().map(|a| a.asset.as_str()));
            }
        }
        if !c.param.is_empty() {
            let kind = template::input(c);
            if matches!(kind, "media" | "image" | "audio") {
                fields.insert((&c.param, kind));
            }
        }
    }
    for (key, kind) in fields {
        for row in &p.variants {
            if let Some(value) = row.get(key).filter(|v| !v.is_empty())
                && let Some(a) = template::row_asset(p, kind, value)
            {
                used.insert(a.id.as_str());
            }
        }
    }
    used
}

pub(crate) fn retain_dependencies(p: &mut Project) {
    let used: HashSet<String> = dependencies(p).into_iter().map(str::to_owned).collect();
    p.assets.retain(|a| used.contains(&a.id));
}

fn fonts(p: &Project) -> BTreeMap<String, bool> {
    let mut faces = BTreeSet::new();
    for c in clips(p).filter(|c| c.lettering()) {
        if let Some(plane) = &c.plane {
            for item in &plane.artwork {
                if let crate::surface::art::Content::Text { font, .. } = &item.content {
                    faces.insert(if font.is_empty() { "Microsoft YaHei UI" } else { font.as_str() });
                }
            }
        }
        if template::input(c) != "text" { continue; }
        faces.insert(c.font.as_str());
        if let Some(style) = &c.typeset {
            faces.extend(style.runs.iter().filter_map(|r| r.style.font.as_deref()));
        }
    }
    faces
        .into_iter()
        .filter(|f| !f.trim().is_empty())
        .map(|f| (f.to_owned(), typography::installed(f) || crate::compose::bundled_font(f)))
        .collect()
}

// A declared Latin face may resolve to several families in a mixed title.
// The reel book is ordered. Keep one entry per clip so repeated IDs in
// different reels do not overwrite one another.
#[derive(Serialize, Deserialize, PartialEq)]
struct LayerFonts {
    clip: String,
    runs: Vec<Value>,
}

fn font_runs(p: &Project, stop: &AtomicBool) -> Result<Vec<LayerFonts>> {
    let mut resolved = Vec::new();
    for c in clips(p) {
        if template::input(c) != "text"
            || c.text.is_empty()
            || template::original_word(c)
            || !crate::compose::enabled(c)
        {
            continue;
        }
        check(stop)?;
        let page = crate::compose::compose(c)?;
        resolved.push(LayerFonts {
            clip: c.id.clone(),
            runs: page.fonts(),
        });
    }
    Ok(resolved)
}

/// Inspect metadata only. Copying checks the bytes again as they are read.
pub fn plan(p: &Project, library: bool) -> Value {
    let used = dependencies(p);
    let mut paths = HashSet::new();
    let mut size = 0;
    let mut missing = 0;
    let mut unused = 0;
    let mut assets = vec![];
    for a in &p.assets {
        let needed = used.contains(a.id.as_str());
        if !needed {
            unused += 1;
            if !library {
                continue;
            }
        }
        let bytes = fs::metadata(&a.path)
            .ok()
            .filter(|m| m.is_file())
            .map(|m| m.len());
        if paths.insert(&a.path) {
            size += bytes.unwrap_or(0);
        }
        let issue = if a.preview {
            Some("proxy")
        } else if bytes.is_none() {
            Some("missing")
        } else if a.presence() == Some(false) {
            Some("changed")
        } else {
            None
        };
        missing += usize::from(issue.is_some());
        assets.push(json!({"id":a.id,"name":a.name,"kind":a.kind,"bytes":bytes,"needed":needed,"issue":issue}));
    }
    json!({"base":p.revision,"name":p.name,"assets":assets,"bytes":size,"unavailable":missing,
        "omitted":p.assets.len()-assets.len(),"unused":unused,"fonts":fonts(p),"versions":p.variants.len(),
        "hasNotes":!p.guidance.is_empty() || p.speech_task.is_some(),"duration":p.duration(),
        "layers":clips(p).count(),"library":library})
}

#[derive(Serialize, Deserialize)]
struct Digest {
    bytes: u64,
    sha256: String,
}
#[derive(Serialize, Deserialize)]
struct Manifest {
    schema: String,
    revision: String,
    project: Digest,
    media: BTreeMap<String, Digest>,
    #[serde(skip_serializing_if = "Option::is_none")]
    movie: Option<Digest>,
    fonts: BTreeMap<String, bool>,
    #[serde(rename = "fontRuns", skip_serializing_if = "Option::is_none")]
    font_runs: Option<Vec<LayerFonts>>,
    frames: Vec<(i64, String)>,
}

fn check(stop: &AtomicBool) -> Result<()> {
    ensure!(!stop.load(Ordering::Relaxed), "已取消");
    Ok(())
}

fn digest(path: &Path, stop: &AtomicBool) -> Result<Digest> {
    let input = File::open(path)?;
    let bytes = input.metadata()?.len();
    let sha256 = review::sha(input, stop)?;
    Ok(Digest { bytes, sha256 })
}

// Forward the very same buffer to disk and the streaming hasher. Large
// recordings need no in-memory archive and no extra read of the original.
struct Transfer<'a, F> {
    source: File,
    out: File,
    advance: &'a mut F,
}
impl<F: FnMut(u64)> Read for Transfer<'_, F> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.source.read(buf)?;
        self.out.write_all(&buf[..n])?;
        (self.advance)(n as u64);
        Ok(n)
    }
}

fn copy_source(
    a: &Asset,
    root: &Path,
    stop: &AtomicBool,
    mut advance: impl FnMut(u64),
) -> Result<(String, Digest)> {
    let before = memo::identity(&a.path)?;
    let suffix = ext(&a.path);
    ensure!(
        suffix.len() <= 16 && suffix.bytes().all(|b| b.is_ascii_alphanumeric()),
        "素材后缀无效"
    );
    let temp = root.join("media/.copy");
    let mut transfer = Transfer {
        source: File::open(&a.path)?,
        out: File::create_new(&temp)?,
        advance: &mut advance,
    };
    let sha256 = review::sha(&mut transfer, stop)?;
    let bytes = transfer.out.metadata()?.len();
    ensure!(
        before == memo::identity(&a.path)? && before.1 == bytes,
        "复制时原文件已变化"
    );
    ensure!(
        a.digest.is_empty() || a.digest == sha256,
        "文件与原素材不一致"
    );
    drop(transfer);
    let mut name = sha256.clone();
    if !suffix.is_empty() {
        name.push('.');
        name.push_str(&suffix);
    }
    let target = root.join("media").join(&name);
    if target.exists() {
        fs::remove_file(temp)?;
    } else {
        fs::rename(&temp, &target)?;
        memo::remap(&target, &sha256)?;
    }
    Ok((name, Digest { bytes, sha256 }))
}

fn frame_numbers(p: &Project) -> Vec<i64> {
    let end = p.duration();
    if end == 0 {
        return vec![];
    }
    let mut times = BTreeSet::from([0, end / 2, end - 1]);
    let mut candidates: Vec<_> = p
        .clips
        .iter()
        .filter(|c| !c.hidden && c.kind != "audio")
        .map(|c| c.start + (c.len - 1) / 2)
        .collect();
    candidates.sort_unstable();
    candidates.dedup();
    let count = candidates.len().min(6);
    for n in 0..count {
        times.insert(candidates[n * candidates.len() / count]);
    }
    times.into_iter().collect()
}

fn sample(p: &Project, stop: &AtomicBool, mut step: impl FnMut(f64)) -> Result<Vec<(i64, String)>> {
    let times = frame_numbers(p);
    if times.is_empty() {
        return Ok(vec![]);
    }
    let request = frames::Request {
        frames: times,
        ..Default::default()
    };
    let batch = frames::Batch::new(p, &request)?;
    let mut out = Vec::with_capacity(batch.jobs().len());
    batch.render(|job, im| {
        out.push((job.frame, review::sha(im.as_raw().as_slice(), stop)?));
        step(out.len() as f64 / batch.jobs().len() as f64);
        Ok(())
    })?;
    Ok(out)
}

pub fn collect(
    p: &Project,
    dir: &Path,
    options: Options,
    stop: &AtomicBool,
    mut progress: impl FnMut(f64, &str),
) -> Result<Value> {
    let dest = canonical(dir)?;
    ensure!(
        !dest.try_exists()?,
        "请选择新的交接目录，已有目录不会被覆盖"
    );
    check(stop)?;
    let mut copy = p.clone().home()?;
    let prior = copy.assets.len();
    if !options.library {
        retain_dependencies(&mut copy);
    }
    let omitted = prior - copy.assets.len();
    if omitted > 0 {
        copy.revision = uid();
    }
    copy.check()?;
    let mut paths = HashSet::new();
    let mut total = 0u64;
    for a in &copy.assets {
        ensure!(!a.preview, "请先恢复原素材「{}」", a.name);
        if paths.insert(&a.path) {
            let m = fs::metadata(&a.path).with_context(|| format!("缺少原素材「{}」", a.name))?;
            ensure!(m.is_file(), "无效素材「{}」", a.name);
            total += m.len();
        }
    }
    let root = dest.with_file_name(format!(".fw-{}.partial", uid()));
    fs::create_dir(&root).context("无法在此处创建交接目录")?;
    let result = (|| {
        fs::create_dir(root.join("media"))?;
        let mut done = 0;
        let mut media = BTreeMap::new();
        let mut files: HashMap<PathBuf, String> = HashMap::new();
        let split = if options.render { 0.35 } else { 0.8 };
        for a in &mut copy.assets {
            check(stop)?;
            let name = if let Some(name) = files.get(&a.path) {
                name.clone()
            } else {
                let label = format!("收集素材 · {}", a.name);
                let (name, sum) = copy_source(a, &root, stop, |n| {
                    done += n;
                    progress(split * done as f64 / total.max(1) as f64, &label)
                })
                .with_context(|| format!("不能收集「{}」", a.name))?;
                files.insert(a.path.clone(), name.clone());
                media.insert(name.clone(), sum);
                name
            };
            ensure!(
                a.digest.is_empty() || a.digest == media[&name].sha256,
                "「{}」与工程记录不符",
                a.name
            );
            a.path = root.join("media").join(name);
        }
        let path = root.join(DOCUMENT);
        copy.save(&path)?;
        // Reopen the serialized copy, not the original document or preview.
        let portable = Project::load(&path)?;
        let after = if options.render { 0.45 } else { 1. };
        let frames = sample(&portable, stop, |f| {
            progress(split + (after - split) * f, "核对交接画面")
        })?;
        let movie = if options.render {
            let target = root.join(FILM);
            let export = encode::export_encoded(
                &portable,
                &target,
                encode::Encoding::select(&portable, 18, false),
                stop,
                |f| progress(after + (0.98 - after) * f, "生成可播放成片"),
            );
            // The audio pool outlives the renderer. Release this private
            // directory before either publishing it or cleaning up on error.
            crate::av::pcm::release_in(&root);
            export?;
            progress(0.98, "记录成片校验值");
            Some(digest(&target, stop)?)
        } else {
            None
        };
        let info = Manifest {
            schema: SCHEMA.to_owned(),
            revision: portable.revision.clone(),
            fonts: fonts(&portable),
            font_runs: Some(font_runs(&portable, stop)?),
            project: digest(&path, stop)?,
            media,
            movie,
            frames,
        };
        fs::write(root.join(INDEX), serde_json::to_vec_pretty(&info)?)?;
        check(stop)?;
        fs::rename(&root, &dest).context("交接目录已存在或无法写入")?;
        progress(1., "工程副本已保存");
        Ok(
            json!({"directory":dest,"project":dest.join(DOCUMENT),"base":portable.revision,
            "omitted":omitted,"assets":portable.assets.len(),"files":info.media.len(),
            "bytes":info.media.values().map(|d|d.bytes).sum::<u64>(),
            "frames":info.frames.iter().map(|f|f.0).collect::<Vec<_>>(),"fonts":info.fonts,
            "fontRuns":info.font_runs,"movie":info.movie.map(|_|dest.join(FILM))}),
        )
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&root);
    }
    result
}

fn regular(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_file())
}

fn valid_media(name: &str, sum: &Digest) -> bool {
    let (stem, suffix) = name.split_once('.').unwrap_or((name, ""));
    stem == sum.sha256
        && stem.len() == 64
        && stem.bytes().all(|b| b.is_ascii_hexdigit())
        && suffix.len() <= 16
        && suffix.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn matches_file(path: &Path, sum: &Digest, stop: &AtomicBool) -> Result<bool> {
    if !regular(path) {
        return Ok(false);
    }
    let id = memo::identity(path)?;
    if id.1 != sum.bytes || digest(path, stop)?.sha256 != sum.sha256 || memo::identity(path)? != id
    {
        return Ok(false);
    }
    // A cold render would otherwise read every large source a second
    // time just to re-establish the same identity before decoding.
    memo::remember(id, &sum.sha256);
    Ok(true)
}

/// A manifest detects drift, not authorship. Read only the named children of
/// this folder. Never send project-provided paths to a decoder before all
/// references, file contents and their membership have been checked.
pub fn verify(dir: &Path, stop: &AtomicBool, mut progress: impl FnMut(f64, &str)) -> Result<Value> {
    let root = canonical(dir)?;
    let path = root.join(DOCUMENT);
    let list = root.join(INDEX);
    ensure!(regular(&list), "此目录没有交接清单 collection.json");
    let manifest: Manifest =
        serde_json::from_slice(&fs::read(list)?).context("交接清单无法解析")?;
    ensure!(manifest.schema == SCHEMA, "不支持此交接清单版本");
    let mut issues = Vec::new();
    if !matches_file(&path, &manifest.project, stop)? {
        issues.push("工程文件缺失或已修改".to_owned());
    }
    let folder = root.join("media");
    ensure!(
        fs::symlink_metadata(&folder).is_ok_and(|m| m.is_dir()),
        "缺少素材目录 media"
    );
    let mut verified = HashMap::new();
    for (i, (name, sum)) in manifest.media.iter().enumerate() {
        ensure!(valid_media(name, sum), "交接清单中的文件名无效");
        let file = folder.join(name);
        progress(
            0.65 * i as f64 / manifest.media.len() as f64,
            "核对素材内容",
        );
        if !matches_file(&file, sum, stop)? {
            issues.push(format!("素材缺失或内容变化 · {name}"));
        } else {
            verified.insert(file, &sum.sha256);
        }
    }
    if let Some(movie) = &manifest.movie {
        progress(0.65, "核对成片文件");
        if !matches_file(&root.join(FILM), movie, stop)? {
            issues.push("成片缺失或已修改".to_owned());
        }
    }
    check(stop)?;
    if !issues.is_empty() {
        return Ok(
            json!({"status":"blocked","ok":false,"issues":issues,"files":verified.len(),"frames":[]}),
        );
    }
    let p = Project::load(&path)?;
    ensure!(p.revision == manifest.revision, "工程版本不同");
    for a in &p.assets {
        let sum = verified.get(&a.path).context("工程引用了清单以外的素材")?;
        ensure!(
            a.digest.is_empty() || &a.digest == *sum,
            "素材标识与工程不符"
        );
    }
    let samples = sample(&p, stop, |f| progress(0.7 + 0.3 * f, "重新合成交接画面"))?;
    let mut different = Vec::new();
    for ((t, now), (at, expected)) in samples.iter().zip(&manifest.frames) {
        ensure!(t == at, "交接抽样帧号与工程不符");
        if now != expected {
            different.push(t);
        }
    }
    ensure!(samples.len() == manifest.frames.len(), "交接抽样记录不完整");
    if !different.is_empty() {
        issues.push(format!("合成画面不同 · 第 {different:?} 帧"));
    }
    let faces = fonts(&p);
    let resolved = font_runs(&p, stop)?;
    if manifest
        .font_runs
        .as_ref()
        .is_some_and(|list| *list != resolved)
    {
        issues.push("排版实际使用的字体或回退区间与原机不同".to_owned());
    }
    for layer in &resolved {
        if layer.runs.iter().any(|run| run["missing"] == true) {
            issues.push(format!("排版存在缺字 · {}", layer.clip));
        }
    }
    for (family, available) in &faces {
        if !available {
            issues.push(format!("本机未找到字体 · {family}"));
        } else if manifest.fonts.get(family) == Some(&false) {
            issues.push(format!("原机未找到字体 · {family}"));
        }
    }
    check(stop)?;
    Ok(
        json!({"status":if issues.is_empty() {"ready"}else{"review"},
        "ok":issues.is_empty(),"base":p.revision,"project":path,"files":verified.len(),
        "frames":samples.iter().map(|f| f.0).collect::<Vec<_>>(),"different":different,
        "issues":issues,"movie":manifest.movie.is_some(),"fonts":faces,"fontRuns":resolved}),
    )
}
