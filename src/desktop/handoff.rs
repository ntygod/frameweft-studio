//! A user selects a task and an independent proposal. Keep both in Rust.
//! Client messages carry a handle and per-target corrections, never filenames.
use super::*;
use frameweft::review::{self, Proposal, desk, workflow::task::Task};
use std::collections::BTreeMap;

pub(super) struct Pair {
    pub handle: String,
    pub epoch: String,
    key: String,
    proposal: Proposal,
    pub source: Option<PathBuf>,
    pub output: Option<PathBuf>,
}

impl Pair {
    pub fn check(&self, token: &str, epoch: &str, task: &Task) -> Result<()> {
        ensure!(
            token == self.handle
                && epoch == self.epoch
                && task.key()? == self.key
                && task.candidate.is_none(),
            "交接或要求已变化，请重新选择提案"
        );
        Ok(())
    }
    pub fn corrected(
        &self,
        base: &Project,
        task: &Task,
        v: &Value,
        stop: &AtomicBool,
    ) -> Result<Option<Project>> {
        self.proposal.base.check(base, stop)?;
        if v["rebuild"] == true {
            return Ok(None);
        }
        let supplied = self.proposal.select(base, None)?;
        let Some(edits) = v.get("corrections") else {
            return Ok(Some(supplied));
        };
        let fields: BTreeMap<String, String> = serde_json::from_value(edits.clone())?;
        if fields.is_empty() {
            return Ok(Some(supplied));
        }
        let mut ops = Vec::new();
        for (id, value) in fields {
            let target = task
                .requirements
                .targets
                .iter()
                .find(|t| t.id == id)
                .context("只能纠正任务中已选的图层")?;
            if matches!(target.scope, review::workflow::Scope::Segment) {
                let range = target.range.context("局部改字缺少时段")?;
                let original = base.clip(&id)?;
                let anchor = supplied.clip(&id)?;
                if (original.start, original.end()) == (anchor.start, anchor.end()) {
                    ops.push(json!({"op":"setTextSpan","id":id,"range":range,"text":value}));
                } else {
                    // A repair on a returned split must address the selected
                    // piece. The original ID can belong to the retained head.
                    let start = supplied.clips.iter().position(|c| c.id == id).unwrap();
                    let piece = supplied
                        .clips
                        .get(start + usize::from(range[0] > original.start))
                        .filter(|c| {
                            c.object_id() == anchor.object_id()
                                && [c.start, c.end()] == range
                                && c.parent == original.parent
                                && c.track == original.track
                                && c.kind == original.kind
                        })
                        .context("分段范围有变化，请按清单重建")?;
                    ops.push(json!({"op":"set","id":piece.id,"values":{"text":value}}));
                }
                continue;
            }
            let values = if target.values.contains_key("replacement") {
                ensure!(
                    target.values["replacement"] == value,
                    "请使用清单已指定的图片"
                );
                json!({"replacement":value})
            } else {
                json!({"text":value})
            };
            ops.push(json!({"op":"set","id":id,"values":values}));
        }
        Ok(Some(frameweft::api::run(&supplied, &json!({"ops":ops}))?.0))
    }
}

impl Studio {
    pub(super) fn open_handoff(&self, v: &Value) -> Result<Data> {
        let e = self.edit.lock().unwrap();
        ensure!(
            e.review.is_none() && v["base"] == e.h.p.revision,
            "请先确认基准工程"
        );
        let base = e.h.snapshot();
        let epoch = e.epoch.clone();
        drop(e);
        let startup = v["startup"] == true;
        let (task, file, source, output) = if startup {
            let source = std::env::args_os()
                .nth(1)
                .map(PathBuf::from)
                .context("请指定 .fw 基准工程")?;
            let file = launch("--proposal").context("请用 --proposal 指定 .fwp 提案")?;
            let path = launch("--task").context("请用 --task 指定独立的核对清单")?;
            let output = launch("--return");
            ensure!(
                output.as_ref().is_none_or(|p| ext(p) == "fwp"),
                "交还的提案请使用 .fwp 后缀"
            );
            (desk::read_task(&path)?, file, Some(source), output)
        } else {
            let task = Task::parse(&v["task"])?;
            let Some(file) = rfd::FileDialog::new()
                .set_title("与清单配对的修改提案")
                .add_filter("Frameweft 提案", &["fwp"])
                .pick_file()
            else {
                return reply(Value::Null);
            };
            (task, file, None, None)
        };
        ensure!(
            task.candidate.is_none() && task.requirements.base == base.revision,
            "请选择同一修订的独立要求清单，不要包含候选操作"
        );
        task.validate(&base, None)?;
        desk::remember_pair(&base, &task)?;
        let proposal = self.job.work(|| {
            if let Some(path) = &source {
                review::check_disk(&base, path)?;
            }
            desk::open_proposal(&base, &file, &self.job.cancel)
        })?;
        let handle = uid();
        let result = json!({"task":task,"incoming":handle,"output":output,"name":file.file_name().and_then(|n|n.to_str())});
        let e = self.edit.lock().unwrap();
        ensure!(
            e.epoch == epoch
                && e.h.p.revision == base.revision
                && e.review.is_none()
                && !self.job.cancel.load(Ordering::Relaxed),
            "基准已改变或检查已停止，请重新配对"
        );
        *self.handoff.lock().unwrap() = Some(Arc::new(Pair {
            handle,
            epoch,
            key: task.key()?,
            proposal,
            source,
            output,
        }));
        reply(result)
    }
    pub(super) fn incoming(
        &self,
        v: &Value,
        epoch: &str,
        task: Option<&Task>,
    ) -> Result<Option<Arc<Pair>>> {
        let Some(token) = v.get("incoming") else {
            return Ok(None);
        };
        let pair = self
            .handoff
            .lock()
            .unwrap()
            .clone()
            .context("请重新选择待核对的提案")?;
        pair.check(
            token.as_str().unwrap_or_default(),
            epoch,
            task.context("缺少独立清单")?,
        )?;
        Ok(Some(pair))
    }
}
