//! In-memory goal attempts live alongside ordinary proposals. An incomplete
//! attempt never erases the previous passing, reviewable candidate.
use super::*;

pub(super) struct Staged {
    pub id: String,
    pub proposal: Proposal,
    pub sent: bool,
}

// Corrections can change the candidate and coverage, never the bound requirements.
pub(super) struct BoundTask {
    pub id: String,
    pub task: crate::review::workflow::task::Task,
    pub verified: Option<String>,
    pub renderer: crate::render::Renderer,
}

impl Session {
    pub(super) fn bind_task(&mut self, a: &Value) -> Result<Value> {
        use crate::review::workflow::task::Task;
        only(a, "task")?;
        ensure!(self.task.is_none(), "本会话的要求已固定，请沿用 taskId");
        let task = Task::parse(&a["task"])?;
        ensure!(task.candidate.is_none(), "请先独立声明要求，再提交候选");
        let r = &task.requirements;
        if self.range.is_some() {
            for t in &r.targets {
                ensure!(
                    t.before
                        .keys()
                        .all(|k| crate::review::workflow::BEFORE_FIELDS
                            .split_ascii_whitespace()
                            .any(|f| f == k)),
                    "受限会话不能核对隐藏属性"
                );
            }
            self.in_scope(&json!({"ops":r.actions()}))?;
            ensure!(r.search.is_none(), "时段会话不能搜索完整索引");
            for id in r.preserve.iter().chain(&r.exclude) {
                let c = self.project.clip(id)?;
                ensure!(self.whole(c) && self.visible(c, None), "只可引用已授权图层");
            }
        }
        task.validate(&self.project, self.range)?;
        let id = uid();
        let result =
            json!({"taskId":id,"scope":r.scope,"version":r.version,"count":r.targets.len()});
        self.task = Some(BoundTask {
            id,
            task,
            verified: None,
            renderer: Default::default(),
        });
        Ok(content(result))
    }

    pub(super) fn review_task(&mut self, a: &Value, stop: &AtomicBool) -> Result<Value> {
        only(a, "taskId candidate draft groups budget probes allFrames")?;
        let bound = self
            .task
            .as_ref()
            .filter(|b| a["taskId"] == b.id)
            .context("请先打开核对任务")?;
        let mut task = bound.task.clone();
        let supplied = self.selection(a)?;
        if let Some(v) = a.get("candidate") {
            ensure!(supplied.is_none(), "有草稿时请直接核对草稿");
            let candidate: crate::review::workflow::task::Candidate =
                serde_json::from_value(v.clone())?;
            if self.range.is_some() {
                ensure!(
                    candidate.targets.iter().all(|id| task
                        .requirements
                        .targets
                        .iter()
                        .any(|t| &t.id == id)),
                    "请使用已授权的目标"
                );
                if let Some(ops) = &candidate.ops {
                    self.in_scope(&json!({"ops":ops}))?;
                }
            }
            task.candidate = Some(candidate);
        }
        if let Some(v) = a.get("budget") {
            let requested: usize = serde_json::from_value(v.clone())?;
            ensure!(requested > 0, "抽查预算至少为一帧");
            task.budget = task.budget.max(requested);
        }
        if let Some(v) = a.get("probes") {
            task.probes
                .extend(serde_json::from_value::<Vec<i64>>(v.clone())?);
            task.probes.sort_unstable();
            task.probes.dedup();
        }
        if a.get("allFrames")
            .map(|v| v.as_bool().context("allFrames 应为布尔值"))
            .transpose()?
            .unwrap_or(false)
        {
            task.probe_all()?;
        }
        let p = &self.project;
        self.seal.check(p, stop)?;
        let mut eval = task.evaluate(
            p,
            supplied,
            self.range,
            &mut self.task.as_mut().unwrap().renderer,
            stop,
            |_, _| {},
        )?;
        check_disk(p, &self.path)?;
        ensure!(!stop.load(Ordering::Relaxed), "已取消，原草稿仍可继续");
        // Keep the host's original requirements and all completed requests
        // for additional evidence. A candidate is never part of this binding.
        let bound = self.task.as_mut().unwrap();
        bound.task.budget = task.budget;
        bound.task.probes = task.probes;
        bound.verified = None;
        eval.report["taskId"] = a["taskId"].clone();
        if let Some(id) = a.get("draft") {
            eval.report["draft"] = id.clone();
            if eval.passed() && a.get("groups").is_none() {
                bound.verified = Some(self.pending.as_ref().unwrap().id.clone());
            }
        } else if eval.passed() {
            let intent = if self.range.is_some() {
                "授权范围内的改字提案"
            } else {
                &task.requirements.intent
            };
            let proposal = Proposal::compare(p, &eval.draft, intent, self.seal.clone())?;
            let id = uid();
            eval.report["groups"] = self.summary(&proposal)?["groups"].take();
            eval.report["draft"] = json!(id);
            self.task.as_mut().unwrap().verified = Some(id.clone());
            self.pending = Some(Staged {
                id,
                proposal,
                sent: false,
            });
        }
        Ok(content(eval.report))
    }
}
