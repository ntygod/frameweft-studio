//! Local recovery is indexed by the immutable project, never by a model
//! conversation or by the user's filename. Stored evidence is never trusted.
use super::workflow::{Expected, task::Task};
use crate::model::{self, Project};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{fs, path::PathBuf};

mod screening;
pub use screening::Screening;

fn recovery(p: &Project) -> Result<PathBuf> {
    Ok(crate::proxy::home()
        .join("tasks")
        .join(format!("{}.json", super::document(p)?)))
}

pub fn resume(p: &Project) -> Result<Value> {
    let path = recovery(p)?;
    if !path.is_file() {
        return Ok(Value::Null);
    }
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

pub fn remember(p: &Project, task: &Task, receipt: Value) -> Result<()> {
    store(p, task, receipt, false)
}

/// A reopened editor must ask for the proposal again. Never persist a path,
/// session handle, corrected draft or render evidence as a continuation token.
pub fn remember_pair(p: &Project, task: &Task) -> Result<()> {
    store(p, task, Value::Null, true)
}

fn store(p: &Project, task: &Task, receipt: Value, mut paired: bool) -> Result<()> {
    let path = recovery(p)?;
    fs::create_dir_all(path.parent().unwrap())?;
    // A recheck edits the candidate or budget and must retain the decision
    // that produced these outstanding requirements.
    let receipt = if receipt.is_null() && path.is_file() {
        let previous: Value = serde_json::from_slice(&fs::read(&path)?)?;
        if previous["task"]["requirements"] == serde_json::to_value(&task.requirements)? {
            paired |= previous["paired"] == true && task.candidate.is_none();
            previous["receipt"].clone()
        } else {
            Value::Null
        }
    } else {
        receipt
    };
    let record = json!({"task":task,"receipt":receipt,"paired":paired});
    model::atomic(&path, &serde_json::to_vec(&record)?)
}

/// A result is authority for one exact selection. It is never an access grant.
pub struct Decision {
    pub task: Task,
    pub draft: String,
    pub ready: bool,
    pub partial: bool,
    pub confirm_artwork: Vec<String>,
    pub local: bool,
    pub screening: Option<Screening>,
    pub media: Vec<(u64, std::time::SystemTime)>,
    pub applied: Vec<String>,
}

impl Decision {
    pub fn checked(
        task: Task,
        draft: String,
        report: &mut Value,
        local: bool,
        media: Vec<(u64, std::time::SystemTime)>,
    ) -> Self {
        let applied = report["targets"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|x| x["state"] == "matched")
            .map(|x| x["id"].as_str().unwrap().to_owned())
            .collect();
        // Local, one-decision confirmation only. Missing evidence, hidden
        // edits, omitted risks and other findings still require a new check.
        let mut confirm_artwork = Vec::new();
        if report["status"] == "review"
            && let Some(risks) = report["risks"].as_array()
            && !risks.is_empty()
            && report["riskCount"] == risks.len()
            && risks.iter().all(|r| r["code"] == "mark_estimated")
        {
            for risk in risks {
                let id = risk["id"].as_str().unwrap().to_owned();
                if !confirm_artwork.contains(&id) {
                    confirm_artwork.push(id);
                }
            }
            report["confirmArtwork"] = json!(confirm_artwork);
        }
        let screening = if local {
            Screening::for_report(&task, report)
        } else {
            None
        };
        if let Some(steps) = &screening {
            report["screening"] = json!(steps);
        }
        Self {
            task,
            local,
            screening,
            draft,
            confirm_artwork,
            ready: report["status"] == "ready",
            partial: report["canAcceptSelection"] == true,
            media,
            applied,
        }
    }
    pub fn permit(
        &self,
        p: &Project,
        key: &str,
        partial: bool,
        reviewed: &Value,
        watched: &Value,
        media: &[(u64, std::time::SystemTime)],
    ) -> Result<()> {
        ensure!(
            self.task.requirements.base == p.revision && self.draft == key && self.media == media,
            "工程、素材或所选组已经变化，请按原要求重新核对"
        );
        ensure!(
            self.ready
                || partial && self.partial
                || !self.confirm_artwork.is_empty() && reviewed == &json!(self.confirm_artwork)
                || self.screening.as_ref().is_some_and(|s| s.accepted(watched)),
            "仍有未解决的要求，请先核对当前候选"
        );
        Ok(())
    }
    /// A partial acceptance keeps all original requirements in the receipt.
    /// The next task protects accepted layers and cannot replay their edits.
    pub fn after(&self, base: &Project, p: &Project) -> Result<Value> {
        let mut next = self.task.clone();
        next.candidate = None;
        let r = &mut next.requirements;
        r.targets.retain(|t| {
            !self.applied.contains(&t.id)
                && !p.clip(&t.id).is_ok_and(|c| {
                    t.values
                        .iter()
                        .all(|(k, v)| crate::properties::read(c, k).as_ref() == Some(v))
                })
        });
        let receipt = json!({"original":self.task.requirements,"applied":self.applied,
            "by":"desktop","revision":p.revision,"complete":r.targets.is_empty(),
            "reviewedArtwork":self.confirm_artwork, "reviewedTracking":self.screening});
        if !r.targets.is_empty() {
            r.version += 1;
            r.base = p.revision.clone();
            // The owner of a protected region may already have been accepted.
            let pending = r
                .targets
                .iter()
                .map(|t| t.id.as_str())
                .collect::<std::collections::BTreeSet<_>>();
            r.preserve.extend(
                self.task
                    .requirements
                    .targets
                    .iter()
                    .filter(|t| !pending.contains(t.id.as_str()))
                    .map(|t| t.id.clone()),
            );
            for check in &mut r.checks {
                if check.expect == Expected::Changed
                    && !r
                        .targets
                        .iter()
                        .any(|t| p.clip(&t.id).is_ok_and(|c| c.applies(check.frame)))
                {
                    check.expect = Expected::Same;
                }
            }
            remember(p, &next, receipt.clone())?;
        } else if let Some(review) = &self.screening {
            record_canvas(
                base,
                p,
                json!({
                    "requirements":self.task.requirements, "appearanceId":review.result_id,
                    "range":review.range, "reviewedTracking":review
                }),
            )?;
        }
        Ok(receipt)
    }
}

/// A canvas receipt is local provenance, never an authorization token. Keep the
/// last few contiguous gestures together, independent from unfinished text tasks.
pub fn canvas_log(p: &Project) -> Result<Vec<Value>> {
    let path = recovery(p)?.with_extension("canvas.json");
    if path.is_file() {
        Ok(serde_json::from_slice(&fs::read(path)?)?)
    } else {
        Ok(vec![])
    }
}

pub fn record_canvas(base: &Project, p: &Project, mut result: Value) -> Result<()> {
    let mut log = canvas_log(base)?;
    result["revision"] = json!(p.revision);
    result["by"] = json!("desktop");
    log.insert(0, result);
    log.truncate(32);
    let path = recovery(p)?.with_extension("canvas.json");
    fs::create_dir_all(path.parent().unwrap())?;
    model::atomic(&path, &serde_json::to_vec(&log)?)
}

/// A match not yet materialized has no durable object ID. Keep the operator's
/// working set on this device, bound to the exact source and analysis.
pub fn match_choices(
    p: &Project,
    id: &str,
    media: &impl serde::Serialize,
    save: Option<&Value>,
) -> Result<Value> {
    let c = p.clip(id)?;
    let stamp = super::object_hash(&(super::document(p)?, id, media))?;
    let path = crate::proxy::home()
        .join("tasks")
        .join(format!("{stamp}.matches.json"));
    if let Some(board) = save {
        let rows = board["layers"].as_array().context("没有可保存的选择")?;
        ensure!(
            board["base"] == p.revision
                && board["id"] == id
                && board["seed"]["id"] == id
                && board["reference"].as_i64().is_some_and(|t| c.active(t))
                && !rows.is_empty(),
            "工程或原片已改变，请重新查找"
        );
        for row in rows {
            let a = row["start"].as_i64().context("请填写开始帧")?;
            let b = row["end"].as_i64().context("请填写结束帧")?;
            ensure!(
                c.start <= a
                    && a < b
                    && b <= c.end()
                    && !(row["rejected"] == true && row["enabled"] == true),
                "请核对已排除的位置与候选范围"
            );
        }
        let data = serde_json::to_vec(board)?;
        ensure!(data.len() <= super::LIMIT, "候选过多，请缩小查找范围");
        fs::create_dir_all(path.parent().unwrap())?;
        model::atomic(&path, &data)?;
        return Ok(json!(true));
    }
    if !path.is_file() {
        return Ok(Value::Null);
    }
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

/// A paired file is selected by the local host. Never treat stdin, an instruction
/// embedded in a proposal or an unverified receipt as the user's task.
pub fn read_task(path: &std::path::Path) -> Result<Task> {
    ensure!(model::ext(path) == "json", "请选择 .json 要求清单");
    let task = Task::parse(&super::read_json(
        path.to_str().context("要求文件路径无效")?,
    )?)?;
    ensure!(
        task.candidate.is_none(),
        "配对提案请使用不含候选操作的独立清单"
    );
    Ok(task)
}
pub fn open_proposal(
    p: &Project,
    path: &std::path::Path,
    stop: &std::sync::atomic::AtomicBool,
) -> Result<super::Proposal> {
    ensure!(model::ext(path) == "fwp", "请选择 .fwp 修改提案");
    super::Proposal::open(
        p,
        super::read_json(path.to_str().context("提案路径无效")?)?,
        stop,
    )
}
