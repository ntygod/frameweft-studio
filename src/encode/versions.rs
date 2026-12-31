//! One receipt per finished movie, even when another encoder is still
//! running. The batch report controls selection, never filesystem paths.
use super::*;
use crate::queue::{Digests, Output};

#[derive(Default)]
pub struct BatchOptions<'a> {
    /// Zero based indexes in the original table, in ascending order.
    pub rows: Option<&'a [usize]>,
    /// A previous batch response, including the successful rows.
    pub retry: Option<&'a Value>,
    /// Keep an editable local document beside each movie.
    pub editable: bool,
}

struct Entry<'a> {
    index: usize,
    name: String,
    file: PathBuf,
    keep: Option<&'a Value>,
}

fn entries<'a>(p: &Project, dir: &Path, opts: BatchOptions<'a>) -> Result<Vec<Entry<'a>>> {
    ensure!(
        opts.rows.is_none() || opts.retry.is_none(),
        "请选择指定行或失败报告中的一种"
    );
    let old = opts
        .retry
        .map(|doc| doc.as_array().context("重试需要完整的版本报告"))
        .transpose()?;
    let indexes = if let Some(items) = old {
        items
            .iter()
            .map(|v| {
                v["index"]
                    .as_u64()
                    .and_then(|n| usize::try_from(n).ok()?.checked_sub(1))
                    .context("报告缺少原始行号，请用 --rows 明确选择")
            })
            .collect::<Result<Vec<_>>>()?
    } else if let Some(ids) = opts.rows {
        ids.to_vec()
    } else {
        (0..p.variants.len()).collect()
    };
    ensure!(
        !indexes.is_empty()
            && indexes.windows(2).all(|w| w[0] < w[1])
            && indexes.last().is_some_and(|&i| i < p.variants.len()),
        "请按升序指定有效且不重复的版本行号"
    );
    indexes
        .into_iter()
        .enumerate()
        .map(|(position, index)| {
            let n = index + 1;
            let name = p.variants[index]
                .get("name")
                .cloned()
                .unwrap_or_else(|| format!("v{n}"));
            let safe: String = name
                .chars()
                .filter(|c| c.is_alphanumeric() || "-_ ".contains(*c))
                .take(80)
                .collect();
            let file = dir.join(format!("{n:02}-{}.mp4", safe.trim()));
            let keep = if let Some(items) = old {
                let row = &items[position];
                ensure!(
                    row["name"] == name
                        && row["editable"] == opts.editable
                        && (row["error"].is_string()
                            || row.get("error").is_some_and(Value::is_null)),
                    "第 {n} 行名称、可编辑设置或报告已变化，请检查表格和 --editable"
                );
                row["error"].is_null().then_some(row)
            } else {
                None
            };
            Ok(Entry {
                index,
                name,
                file,
                keep,
            })
        })
        .collect()
}

fn project_copy(draft: &Project, movie: &Output, stop: &AtomicBool) -> Result<(Output, Vec<u8>)> {
    let mut edit = draft.clone();
    crate::collect::retain_dependencies(&mut edit);
    edit.revision = crate::memo::key(&format!("version-1|{}|{}", draft.revision, movie.job));
    let (file, bytes) = edit.into_file_bytes(&movie.file.with_extension("fw"))?;
    Ok((Output::document(&file, &bytes, stop)?, bytes))
}

struct Plan<'a> {
    p: &'a Project,
    encoding: Encoding,
    stop: &'a AtomicBool,
    editable: bool,
    digests: Digests,
}

impl Plan<'_> {
    fn prepare(
        &mut self,
        entry: &Entry<'_>,
        result: &mut Value,
    ) -> Result<Option<(Project, Output)>> {
        let row = &self.p.variants[entry.index];
        let (mut draft, warnings) = crate::localize::variant(self.p, row);
        draft.variants = vec![row.clone()];
        draft.keep_reels();
        let missing = warnings.iter().any(|s| s.contains("素材不可用"));
        result["warnings"] = json!(warnings);
        ensure!(!missing, "请修正缺失的版本素材");
        ready(&draft)?;
        let movie = self
            .digests
            .plan_encoded(&entry.file, &draft, self.stop, self.encoding)?;
        result["file"] = json!(movie.file);
        result["job"] = json!(movie.job);
        result["encoder"] = self.encoding.name(&draft).into();
        result["quality"] = self.encoding.quality.into();
        result["reused"] = movie.reused.into();
        if let Some(old) = entry.keep {
            ensure!(old["job"] == movie.job, "已完成版本的输入或编码设置已变化");
            ensure!(
                movie.reused
                    && movie.previous.as_ref().is_some_and(
                        |v| v["sha256"].is_string() && old["output"]["sha256"] == v["sha256"]
                    ),
                "已完成版本的成片或续跑记录缺失或已变化"
            );
        }
        if self.editable {
            let (project, bytes) = project_copy(&draft, &movie, self.stop)?;
            if let Some(old) = entry.keep {
                ensure!(
                    project.reused && old["projectSha256"] == project.job,
                    "已完成版本的可编辑工程已变化"
                );
            } else if !project.reused {
                crate::review::write_new(&project.file, &bytes, "fw")?;
            }
            result["project"] = json!(project.file);
            result["projectSha256"] = json!(project.job);
            result["projectReused"] = project.reused.into();
        }
        if movie.reused {
            result["error"] = Value::Null;
            result["output"] = movie.previous.unwrap_or_default();
            result["state"] = if entry.keep.is_some() {
                "kept"
            } else {
                "reused"
            }
            .into();
            Ok(None)
        } else {
            Ok(Some((draft, movie)))
        }
    }
}

fn completed(row: &mut Value, result: Result<Value>) {
    match result {
        Ok(media) => {
            row["state"] = "exported".into();
            row["output"] = media;
            row["error"] = Value::Null;
        }
        Err(e) => {
            row["state"] = "failed".into();
            row["error"] = format!("{e:#}").into();
        }
    }
}

pub fn batch_with_options(
    p: &Project,
    dir: &Path,
    encoding: Encoding,
    opts: BatchOptions<'_>,
    cancel: &AtomicBool,
    mut cb: impl FnMut(f64, &str),
) -> Result<Value> {
    ensure!(!p.variants.is_empty(), "请先设置版本表");
    let mut plan = Plan {
        p,
        encoding,
        stop: cancel,
        editable: opts.editable,
        digests: Digests::default(),
    };
    let entries = entries(p, dir, opts)?;
    let report = dir.join(format!("检查报告-{}.json", uid()));
    let mut results = entries
        .iter()
        .map(|e| {
            json!({
                "index":e.index+1, "name":e.name, "file":e.file, "report":report,
                "editable":plan.editable,"state":"pending","error":"尚未导出",
                "warnings":[],"reused":false
            })
        })
        .collect::<Vec<_>>();

    // Preflight every success before allowing even the first retry to
    // write a file. An edited previous row is not a failed export.
    for (entry, result) in entries
        .iter()
        .zip(&mut results)
        .filter(|(e, _)| e.keep.is_some())
    {
        plan.prepare(entry, result).with_context(|| {
            format!(
                "第 {} 行已完成，请核对原表和原输出目录。需要重新评估全部版本时请去掉 --retry",
                entry.index + 1
            )
        })?;
    }
    fs::create_dir_all(dir)?;
    let total = entries.len() as f64;
    let area = p.width as u64 * p.height as u64;
    let count = if std::env::var_os("FRAMEWEFT_SERIAL_BATCH").is_some() || area > 9_000_000 {
        1
    } else if area > 2_500_000 {
        2
    } else {
        4
    };
    for start in (0..entries.len()).step_by(count) {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let stop = (start + count).min(entries.len());
        let mut drafts = vec![];
        for i in start..stop {
            if entries[i].keep.is_some() {
                continue;
            }
            match plan.prepare(&entries[i], &mut results[i]) {
                Ok(Some((draft, output))) => drafts.push((draft, output, i)),
                Ok(None) => (),
                Err(e) => completed(&mut results[i], Err(e)),
            }
        }
        let group = drafts
            .iter()
            .map(|q| entries[q.2].name.as_str())
            .collect::<Vec<_>>()
            .join(" · ");
        let mut progress = |f: f64| cb((start as f64 + (stop - start) as f64 * f) / total, &group);
        if drafts.len() > 1
            && drafts
                .iter()
                .all(|d| d.0.duration() == drafts[0].0.duration())
        {
            let ps = drafts.iter().map(|q| (&q.0, &q.1)).collect::<Vec<_>>();
            let (out, stats) = parallel(&ps, encoding, cancel, &mut progress);
            for ((_, _, i), r) in drafts.iter().zip(out) {
                completed(&mut results[*i], r);
                results[*i]["batchGroup"] = start.into();
            }
            results[drafts[0].2]["shared"] = stats;
        } else {
            for (j, (draft, file, i)) in drafts.iter().enumerate() {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let outcome = export_version(draft, file, encoding, cancel, |f| {
                    progress((j as f64 + f) / drafts.len() as f64)
                });
                completed(&mut results[*i], outcome);
            }
        }
        progress(1.);
    }
    atomic(&report, &serde_json::to_vec_pretty(&results)?)?;
    ensure!(
        !cancel.load(Ordering::Relaxed),
        "已取消，已完成文件保留。重新运行原任务可继续"
    );
    Ok(Value::Array(results))
}
