//! Resumable, independent project generation. Paths in manifests resolve relative
//! to the manifest, so moving a folder keeps the inputs and the retry file usable.
use crate::{encode::*, localize::*, media::*, model::*, speech::*, vision::*};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    sync::{Arc, Weak},
};

fn field(base: &Path, row: &Value, key: &str) -> Result<PathBuf> {
    canonical(&base.join(text(row, key)?))
}
// The checkpoint describes the *inputs*, not a UI revision or a filename.
// All requests below are local, even if the text first came from a service.
fn identity(row: &Value, base: &Path, stop: &AtomicBool) -> Result<String> {
    let hash = |path: &Path| {
        crate::memo::file(path, || {
            ensure!(!stop.load(Ordering::Relaxed), "已取消");
            Ok(())
        })
    };
    let mut h = vec![];
    for k in ["input", "subtitles", "voice", "recipe"] {
        if row[k].is_string() {
            let path = field(base, row, k)?;
            h.push(hash(&path)?);
            if k == "input" && ext(&path) == "fw" {
                let p = Project::load(&path)?;
                for a in &p.assets {
                    // Changing an available input still invalidates the result.
                    // A missing unused alternate is not a failed render.
                    h.push(if a.path.is_file() {
                        hash(&a.path)?
                    } else {
                        format!("offline:{}", a.id)
                    });
                }
            }
        }
    }
    Ok(crate::memo::key(&format!("queue-{}|{row}|{h:?}", env!("CARGO_PKG_VERSION"))))
}
// Shared, immutable analysis is the dominant part of a multi-version
// project. Hash each Arc once per export. Weak owners keep addresses unique
// without retaining released alpha planes or a row's full draft.
#[derive(Default)]
pub(crate) struct Digests {
    objects: HashMap<usize, (Weak<dyn std::any::Any>, String)>,
    files: HashMap<crate::memo::Identity, String>,
}
impl Digests {
    fn item<T: serde::Serialize + 'static>(&mut self, data: Arc<T>) -> Result<String> {
        let key = Arc::as_ptr(&data) as usize;
        if let Some((_, s)) = self.objects.get(&key) {
            return Ok(s.clone());
        }
        let s = crate::review::object_hash(&*data)?;
        self.objects.insert(
            key,
            (Arc::downgrade(&data) as Weak<dyn std::any::Any>, s.clone()),
        );
        Ok(s)
    }
    fn layer(&mut self, c: &Clip, lang: &str) -> Result<String> {
        let heavy = c.rig.is_some()
            || c.cue.is_some()
            || c.camera.is_some()
            || c.plane.is_some()
            || c.lift.is_some()
            || c.touch.is_some()
            || c.slot.is_some()
            || c.type_track.is_some()
            || c.cube.is_some();
        if !heavy
            && c.placed.is_none()
            && c.catalog.is_none()
            && c.script.is_none()
            && !c.manual_only
        {
            return crate::review::object_hash(c);
        }
        let mut clean = c.clone();
        clean.catalog = None;
        clean.placed = None;
        clean.manual_only = false;
        if let Some(script) = clean.script.as_mut() {
            let s = Arc::make_mut(script);
            s.cells.clear();
            s.takes.retain(|name, _| name == lang);
        }
        if !heavy {
            return crate::review::object_hash(&clean);
        }
        let mut parts = vec![];
        macro_rules! share {
            ($name:literal,$item:expr) => {
                if let Some(v) = $item.take() {
                    parts.push(($name, self.item(v)?));
                }
            };
        }
        share!("rig", clean.rig);
        share!("cue", clean.cue);
        share!("camera", clean.camera);
        share!("plane", clean.plane);
        share!("type", clean.type_track);
        share!("touch", clean.touch);
        share!("lut", clean.cube);
        if let Some(s) = clean.slot.as_mut() {
            share!("stamp", s.stamp);
            share!("transfer", s.transfer);
        }
        for (name, data) in [
            ("lift", clean.lift.take()),
            ("bottom", clean.slot.as_mut().and_then(|s| s.bottom.take())),
        ] {
            if let Some(v) = data {
                parts.push((
                    name,
                    crate::review::object_hash(&(v.options(), self.item(v.book)?))?,
                ));
            }
        }
        crate::review::object_hash(&(clean, parts))
    }

    /// Serialize the actual rendering dependency set once per row.
    /// Paths are replaced by content identity; delivery names, other language
    /// columns and catalogues do not affect the current version's cache key.
    pub(crate) fn plan(&mut self, file: &Path, p: &Project, stop: &AtomicBool) -> Result<Output> {
        self.plan_encoded(file, p, stop, Encoding::select(p, 18, false))
    }
    pub(crate) fn plan_encoded(
        &mut self,
        file: &Path,
        p: &Project,
        stop: &AtomicBool,
        encoding: Encoding,
    ) -> Result<Output> {
        let lang = crate::dub::active(p);
        let ids = crate::encode::inputs(p)?;
        let mut layer_keys = |clips: &[Clip]| -> Result<Vec<String>> {
            clips
                .iter()
                .map(|c| {
                    ensure!(!stop.load(Ordering::Relaxed), "已取消");
                    self.layer(c, lang)
                })
                .collect()
        };
        let layers = layer_keys(&p.clips)?;
        let mut reels = vec![];
        for (name, r) in &p.reels {
            reels.push((
                name,
                r.width,
                r.height,
                r.duration_floor,
                r.tracks,
                &r.console,
                layer_keys(&r.clips)?,
            ));
        }
        let mut files = vec![];
        let mut inputs = vec![];
        for a in &p.assets {
            if !ids.contains(&a.id) {
                continue;
            }
            let mut item = a.clone();
            let mark = crate::memo::identity(&a.path)?;
            let digest = if let Some(d) = self.files.get(&mark) {
                d.clone()
            } else {
                let value = crate::memo::file(&a.path, || {
                    ensure!(!stop.load(Ordering::Relaxed), "已取消");
                    Ok(())
                })?;
                self.files.insert(mark.clone(), value.clone());
                value
            };
            inputs.push(mark);
            item.name.clear();
            item.digest.clear();
            item.path = PathBuf::new();
            files.push((digest, item));
        }
        // Compare a version's full layer dependencies only once. Active
        // time spans below can then be shared by both renderers without a
        // second, perpetually incomplete list of selected Clip properties.
        // Voice takes stay in the delivery receipt. A different recording
        // cannot invalidate identical image planes before or after the cues.
        let visual: HashSet<_> = p
            .clips
            .iter()
            .chain(p.reels.values().flat_map(|s| &s.clips))
            .filter(|c| c.kind != "audio" && !c.hidden)
            .flat_map(Clip::picture_inputs)
            .collect();
        let pictures = files
            .iter()
            .filter(|(_, a)| visual.contains(a.id.as_str()))
            .collect::<Vec<_>>();
        let scene = crate::review::object_hash(&(
            p.width,
            p.height,
            p.tracks,
            p.rate(),
            p.overscan,
            &p.master,
            &pictures,
            &reels,
        ))?;
        let job = crate::review::object_hash(&(
            "batch-4",
            encoding.name(p),
            encoding.quality,
            p.duration(),
            env!("CARGO_PKG_VERSION"),
            p.width,
            p.height,
            p.tracks,
            p.rate(),
            p.overscan,
            &p.master,
            &p.console,
            lang,
            files,
            &layers,
            reels,
        ))?;
        let mut out = Output::plan(file, job, inputs)?;
        out.scene = scene;
        out.layers = layers;
        Ok(out)
    }
}

/// A successful encode is the only point at which a receipt may be written.
/// Never infer success from a matching file name (or replace a user's file).
pub(crate) struct Output {
    pub file: PathBuf,
    pub reused: bool,
    pub(crate) scene: String,
    pub(crate) layers: Vec<String>,
    inputs: Vec<crate::memo::Identity>,
    receipt: PathBuf,
    pub(crate) job: String,
    pub(crate) previous: Option<Value>,
}
fn proof(file: &Path, job: &str) -> Result<Value> {
    let m = file.metadata()?;
    let mut record = json!({"job":job,"bytes":m.len(),"mtime":m.modified()?.duration_since(std::time::UNIX_EPOCH)?.as_nanos().to_string()});
    let kind = if ext(file) == "fw" { "edit" } else { "video" };
    record[kind] = crate::memo::file(file, || Ok(()))?.into();
    Ok(record)
}
impl Output {
    /// A generated document has a known byte image before it is saved.
    /// If a process ends just after the write, match that image directly.
    pub(crate) fn document(file: &Path, bytes: &[u8], stop: &AtomicBool) -> Result<Self> {
        Self::select(file, crate::review::sha(bytes, stop)?, vec![], true)
    }
    pub(crate) fn plan(
        file: &Path,
        job: String,
        inputs: Vec<crate::memo::Identity>,
    ) -> Result<Self> {
        Self::select(file, job, inputs, false)
    }
    fn select(
        file: &Path,
        job: String,
        inputs: Vec<crate::memo::Identity>,
        document: bool,
    ) -> Result<Self> {
        let dir = file.parent().context("输出目录无效")?;
        let stem = file
            .file_stem()
            .and_then(|s| s.to_str())
            .context("版本名无效")?;
        let ext = ext(file);
        ensure!(matches!(ext.as_str(), "mp4" | "fw"), "续跑格式不支持");
        let mut empty = None;
        let mut previous = None;
        for name in [stem.to_string(), format!("{stem}-{}", &job[..10])] {
            let path = dir.join(format!("{name}.{ext}"));
            let receipt = dir.join(".frameweft").join(if ext == "fw" {
                format!("{name}.fw.json")
            } else {
                format!("{name}.json")
            });
            if !path.exists() {
                // A previous run may have used the suffixed name while a
                // different file occupied the first choice.
                empty.get_or_insert((path, receipt));
                continue;
            }
            if document {
                if crate::memo::file(&path, || Ok(())).is_ok_and(|v| v == job) {
                    previous = Some((path, receipt, None));
                    break;
                }
                continue;
            }
            let Some(mut saved) = fs::read(&receipt)
                .ok()
                .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            else {
                continue;
            };
            let media = saved.as_object_mut().and_then(|v| v.remove("media"));
            if saved["job"] == job && proof(&path, &job).is_ok_and(|v| v == saved) {
                previous = Some((path, receipt, media));
                break;
            }
        }
        let reused = previous.is_some();
        let (file, receipt, previous) = previous
            .or_else(|| empty.map(|(p, r)| (p, r, None)))
            .context("版本文件被改动或占用，已保留。请更换版本名")?;
        Ok(Self {
            file,
            scene: String::new(),
            layers: vec![],
            inputs,
            reused,
            receipt,
            job,
            previous,
        })
    }
    pub fn commit(&self) -> Result<()> {
        self.record(Value::Null).map(|_| ())
    }
    pub(crate) fn record(&self, mut media: Value) -> Result<Value> {
        for stamp in &self.inputs {
            ensure!(
                crate::memo::identity(&stamp.0)? == *stamp,
                "编码时源素材已变化，本次结果不参与复用"
            );
        }
        let mut saved = proof(&self.file, &self.job)?;
        if !media.is_null() {
            media["sha256"] = saved["video"].clone();
            saved["media"] = media.clone();
        }
        let bytes = serde_json::to_vec(&saved)?;
        fs::create_dir_all(self.receipt.parent().unwrap())?;
        atomic(&self.receipt, &bytes)?;
        Ok(media)
    }
}

fn checkpoint(path: &Path, key: &str, video: bool) -> Result<Value> {
    let doc = crate::memo::file(&path.join("edit.fw"), || Ok(()))?;
    let mut stamp = json!({"job":key,"edit":doc});
    if video {
        stamp["output"] = proof(&path.join("video.mp4"), key)?;
    }
    Ok(stamp)
}
fn matches(path: &Path, key: &str, video: bool) -> bool {
    fs::read(path.join(".fw-job"))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .is_some_and(|saved| {
            saved["job"] == key && checkpoint(path, key, video).is_ok_and(|v| v == saved)
        })
}
fn recipe(
    row: &Value,
    base: &Path,
    p: &mut Project,
    stop: &AtomicBool,
    mut progress: impl FnMut(f64),
) -> Result<()> {
    if row["recipe"].is_null() {
        return Ok(());
    }
    let saved: Value = if row["recipe"].is_string() {
        serde_json::from_slice(&fs::read(field(base, row, "recipe")?)?)?
    } else {
        row["recipe"].clone()
    };
    let mut opts = row.get("binding").cloned().unwrap_or(json!({}));
    ensure!(opts.is_object(), "binding 需要可复用编辑的匹配选项");
    opts["recipe"] = saved;
    let change: crate::reuse::Change = serde_json::from_value(opts)?;
    let ids = serde_json::from_value::<Vec<String>>(row.get("ids").cloned().unwrap_or(json!([])))?;
    change
        .apply(p, &ids, num(row, "t", 0), &mut Media::default(), |f| {
            ensure!(!stop.load(Ordering::Relaxed), "已取消");
            progress(f);
            Ok(())
        })
        .context("步骤需人工核对")?;
    p.revision = uid();
    Ok(())
}
fn one(
    key: &str,
    row: &Value,
    base: &Path,
    out: &Path,
    stop: &AtomicBool,
    mut progress: impl FnMut(f64),
) -> Result<Value> {
    let mut report = vec![];
    let resumed = matches(out, key, false);
    let p = if resumed {
        report.push("复用已完成的工程，继续编码".to_string());
        Project::load(&out.join("edit.fw"))?
    } else {
        ensure!(
            !out.exists(),
            "发现未完成或被手工修改的工程，请另取名称保留该工程"
        );
        let input = field(base, row, "input")?;
        let mut p = if ext(&input) == "fw" {
            Project::load(&input)?
        } else {
            let a = crate::relink::identify(&input, || {
                ensure!(!stop.load(Ordering::Relaxed), "已取消");
                Ok(())
            })?;
            ensure!(a.kind == "video", "input 应当是视频或 .fw 文件");
            let mut p = Project::new("批处理", (a.w + 1) & !1, (a.h + 1) & !1, 30).with_rate(
                crate::clock::Rate::parse(&row["fps"], crate::clock::Rate::infer(a.rate))?,
            );
            p.check()?;
            let id = a.id.clone();
            p.assets.push(a);
            p.place(&id, 0, 1)?;
            p
        };
        let before = p.exclusions().then(|| p.clone());
        p.name = text(row, "name")?;
        p.revision = uid();
        if let Some(ops) = row["patches"].as_array() {
            for v in ops {
                ensure!(!stop.load(Ordering::Relaxed), "已取消");
                let t = num(v, "t", 0);
                let c = p
                    .clips
                    .iter()
                    .find(|c| {
                        c.kind == "video"
                            && c.active(t)
                            && v["id"].as_str().is_none_or(|s| c.id == s)
                    })
                    .context("没有找到目标视频片段")?
                    .clone();
                let mut op = v.clone();
                op["id"] = json!(c.id);
                op["op"] = json!("patch");
                ensure!(!p.protected(&c), "目标片段已设为仅手工编辑");
                if op.get("rect").is_none() && c.catalog.is_some() {
                    let desired = text(v, "find")?;
                    let catalog = crate::text_index::query(&p, &c.id, &desired, Some(t))?;
                    let hits = catalog["ops"]
                        .as_array()
                        .context("请核对文字轨")?
                        .iter()
                        .filter(|q| q["original"] == desired)
                        .collect::<Vec<_>>();
                    ensure!(
                        hits.len() == 1,
                        "画面原字在此帧未唯一匹配，请调整帧号或提供 rect"
                    );
                    let found = hits[0];
                    if v.as_object().is_some_and(|m| {
                        m.keys()
                            .all(|k| matches!(k.as_str(), "find" | "id" | "t" | "text" | "style"))
                    }) {
                        let change = json!({"op":"reading","id":c.id,"text":text(v,"text")?,"param":found["param"]});
                        let out = crate::api::execute(
                            &mut p,
                            &[change],
                            &mut Media::default(),
                            |f, _| {
                                ensure!(!stop.load(Ordering::Relaxed), "已取消");
                                progress(f * 0.12);
                                Ok(())
                            },
                        )?;
                        if let Some(style) = op.get("style") {
                            p.edit(&json!({"op":"set","id":out.id,"values":style}))?;
                        }
                        continue;
                    }
                    ensure!(
                        found["existing"] != true,
                        "已有独立改字层，请按图层引用修改"
                    );
                    for k in ["rect", "original", "start", "end"] {
                        if op.get(k).is_none() {
                            op[k] = found[k].clone();
                        }
                    }
                } else if op.get("rect").is_none() {
                    let target = text(v, "find")?.replace(' ', "");
                    let img = Media::default().source(&p, &c, t)?;
                    let found = scan(&img, [0., 0., 1., 1.])?;
                    let matches = found
                        .iter()
                        .filter(|j| {
                            j["text"]
                                .as_str()
                                .is_some_and(|s| s.replace(' ', "") == target)
                        })
                        .collect::<Vec<_>>();
                    ensure!(
                        matches.len() == 1,
                        "未唯一匹配原文 {target}，请检查或提供 rect"
                    );
                    op["rect"] = matches[0]["rect"].clone();
                    op["original"] = json!(target);
                }
                let id = extract(&mut p, &op)?;
                if let Some(style) = op.get("style") {
                    p.edit(&json!({"op":"set","id":id,"values":style}))?;
                }
                if v["fitLine"] == true {
                    crate::inscription::fit_line(
                        &mut p,
                        &json!({"id":id,"t":t,"initialStyle":op.get("style").is_none()}),
                    )?;
                }
                if v["track"] == "lettering" {
                    let stats = crate::solve::follow(
                        &mut p,
                        &id,
                        t,
                        crate::solve::Task::Letters,
                        crate::solve::Reach::All,
                        |r| {
                            ensure!(!stop.load(Ordering::Relaxed), "已取消");
                            progress(r * 0.12);
                            Ok(())
                        },
                    )?;
                    ensure!(
                        stats["tracked"].as_i64().unwrap_or(0) > 1 || stats["total"] == 1,
                        "只有参考帧匹配，请检查选区或原字色"
                    );
                    report.push(format!(
                        "文字跟踪 · 已匹配 {} / {} 帧",
                        stats["tracked"], stats["total"]
                    ));
                } else if v["track"] == true {
                    report.push(track(&mut p, &id, t, |r| {
                        ensure!(!stop.load(Ordering::Relaxed), "已取消");
                        progress(r * 0.12);
                        Ok(())
                    })?)
                }
                if let Some(n) = v["plate"].as_i64() {
                    p.edit(&json!({"op":"plate","id":id,"t":n}))?;
                }
            }
        }
        if let Some(lang) = row["speech"].as_str() {
            transcribe(
                &mut p,
                lang,
                false,
                row["english"] == true,
                true,
                stop,
                |_, _| {},
            )?;
        }
        if row["subtitles"].is_string() {
            captions(&mut p, &field(base, row, "subtitles")?)?;
        }
        if row["voice"].is_string() {
            if row["muteOriginal"] == true {
                for c in &mut p.clips {
                    c.muted = true
                }
            }
            let id = import(&mut p, &field(base, row, "voice")?, false)?;
            ensure!(p.asset(&id)?.kind == "audio", "配音需要音频文件");
            p.place(&id, 0, 0)?;
        }
        if let Some(language) = row["translate"].as_str() {
            let map = offline(&p, language, stop, |_, _| {})?;
            p.variants.push(map.clone());
            p = variant(&p, &map).0;
        }
        if let Some(values) = row.get("values") {
            let map: Map = serde_json::from_value(values.clone())?;
            let (draft, alerts) = variant(&p, &map);
            p = draft;
            report.extend(alerts);
        }
        recipe(row, base, &mut p, stop, |r| progress(0.12 + r * 0.06))?;
        if let Some(b) = before {
            b.allow_automation(&p)?
        }
        ready(&p)?;
        report.extend(issues(&p));
        fs::create_dir_all(out)?;
        p.save(&out.join("edit.fw"))?;
        if p.clips.iter().any(|c| c.kind == "caption" && !c.hidden) {
            subtitle(&p, &out.join("captions.srt"))?;
        }
        atomic(
            &out.join(".fw-job"),
            &serde_json::to_vec(&checkpoint(out, key, false)?)?,
        )?;
        p
    };
    let plan = Encoding::select(&p, num(row, "crf", 18), row["fast"] == true);
    if row["fast"] == true {
        report.push(format!("编码器 · {}", plan.name(&p)));
    }
    export_encoded(&p, &out.join("video.mp4"), plan, stop, |r| {
        progress(0.18 + r * 0.82)
    })?;
    ensure!(
        identity(row, base, stop)? == key,
        "导出时输入有变化，请先核对"
    );
    atomic(
        &out.join(".fw-job"),
        &serde_json::to_vec(&checkpoint(out, key, true)?)?,
    )?;
    Ok(
        json!({"resumed":resumed,"project":out.join("edit.fw"),"file":out.join("video.mp4"),"warnings":report}),
    )
}
pub fn queue(
    file: &Path,
    dir: &Path,
    stop: &AtomicBool,
    mut progress: impl FnMut(f64, &str),
) -> Result<Value> {
    let file = canonical(file)?;
    let dir = canonical(dir)?;
    let manifest: Value =
        serde_json::from_str(fs::read_to_string(&file)?.trim_start_matches('\u{feff}'))?;
    let rows = manifest["jobs"].as_array().context("需要 jobs 数组")?;
    ensure!(
        !rows.is_empty() && manifest["schema"] == 1,
        "需要 schema 1 和非空 jobs 列表"
    );
    let base = file.parent().context("清单路径错误")?;
    fs::create_dir_all(&dir)?;
    let report = dir.join(format!("queue-{}.json", uid()));
    let mut results = vec![];
    let mut names = HashSet::new();
    for (idx, row) in rows.iter().enumerate() {
        ensure!(!stop.load(Ordering::Relaxed), "已取消，已完成文件保留");
        let mut job = row.clone();
        for k in ["recipe", "binding"] {
            if job.is_object()
                && job.get(k).is_none()
                && let Some(x) = manifest.get(k)
            {
                job[k] = x.clone();
            }
        }
        let row = &job;
        let name = row["name"].as_str().unwrap_or("");
        let outcome = (|| -> Result<Value> {
            ensure!(
                !name.is_empty()
                    && name
                        .chars()
                        .all(|v| v.is_alphanumeric() || " -_".contains(v))
                    && name.trim() == name
                    && name.len() <= 150,
                "名称应使用字母、数字、中文、空格、下划线或连字符"
            );
            ensure!(names.insert(name.to_lowercase()), "名称重复");
            let out = dir.join(name);
            let key = identity(row, base, stop)?;
            ensure!(!key.is_empty(), "无法记录输入信息");
            if out.exists() {
                ensure!(
                    matches(&out, &key, true),
                    "同名输出未通过来源校验。可能是原片、步骤或输出有变化，已保留，请另取名称"
                );
                return Ok(
                    json!({"skipped":true,"reason":"源片和编辑设置相同，沿用已完成文件","file":out.join("video.mp4")}),
                );
            }
            let stage = dir.join(format!(".pending-{key}"));
            let mut data = one(&key, row, base, &stage, stop, |r| {
                progress((idx as f64 + r) / rows.len() as f64, name)
            })?;
            fs::rename(&stage, &out).context("无法发布，目标目录已存在")?;
            data["project"] = json!(out.join("edit.fw"));
            data["file"] = json!(out.join("video.mp4"));
            Ok(data)
        })();
        let mut info = outcome.unwrap_or_else(|e| json!({"error":format!("{e:#}")}));
        info["name"] = json!(name);
        info["index"] = json!(idx);
        results.push(info);
        atomic(&report, &serde_json::to_vec_pretty(&results)?)?;
    }
    Ok(json!(results))
}
