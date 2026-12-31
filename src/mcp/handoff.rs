//! Import only the two inputs named by the host before the stdio session.
//! A model never supplies paths and cannot replace the independent task.
use super::*;

impl Session {
    pub(super) fn load_handoff(
        &mut self,
        task: Option<&String>,
        proposal: Option<&String>,
    ) -> Result<()> {
        if task.is_none() && proposal.is_none() {
            return Ok(());
        }
        ensure!(self.range.is_none(), "受限会话不能读取完整提案");
        let (Some(task), Some(proposal)) = (task, proposal) else {
            bail!("请同时提供 --task 要求.json 和 --proposal 提案.fwp")
        };
        let task = desk::read_task(Path::new(task))?;
        self.bind_task(&json!({"task":task}))?;
        let proposal =
            desk::open_proposal(&self.project, Path::new(proposal), &AtomicBool::new(false))?;
        let id = uid();
        self.handoff = Some(id.clone());
        self.pending = Some(Staged {
            id,
            proposal,
            sent: false,
        });
        Ok(())
    }

    pub(super) fn review_handoff(&mut self, a: &Value, stop: &AtomicBool) -> Result<Value> {
        only(a, "groups budget probes allFrames")?;
        let incoming = self
            .handoff
            .as_ref()
            .filter(|id| {
                self.range.is_none() && self.pending.as_ref().is_some_and(|s| &s.id == *id)
            })
            .context("没有待核对的交接提案，或草稿已替换")?;
        let mut input = a.clone();
        input["taskId"] = json!(self.task.as_ref().context("缺少要求清单")?.id);
        input["draft"] = json!(incoming);
        self.review_task(&input, stop)
    }
}
