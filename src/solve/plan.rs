//! Scope of a proposed local correction. This reads the saved references
//! only. Cuts, usable matches and the final visits belong to the solve.
use super::*;
use crate::ranges;
use anyhow::Context;

impl Change {
    pub(super) fn check_preserve(&self) -> Result<()> {
        ensure!(
            self.preserve.is_empty()
                || self.range.is_some() && matches!(self.task, Task::Reveal | Task::Subject),
            "保留时段仅用于指定范围的主体纠正或邻帧补底"
        );
        Ok(())
    }

    pub(crate) fn writable(&self, c: &Clip, span: [i64; 2]) -> Result<Vec<[i64; 2]>> {
        let within = |&[a, b]: &[i64; 2]| c.start <= a && a < b && b <= c.end();
        ensure!(
            within(&span) && self.preserve.iter().all(within),
            "修复与保留时段必须在当前图层内"
        );
        let writable = ranges::subtract(&[span], &ranges::union(self.preserve.clone()));
        ensure!(!writable.is_empty(), "整个修复段都已指定保留");
        Ok(writable)
    }

    // Mattes propagate continuously outwards from a manual key. Do not
    // skip a held interval and silently resume on its far side.
    pub(super) fn around(&self, c: &Clip, t: i64, span: [i64; 2]) -> Result<[i64; 2]> {
        ensure!(span[0] <= t && t < span[1], "请在指定范围内选择参考帧");
        self.writable(c, span)?
            .into_iter()
            .find(|&[a, b]| a <= t && t < b)
            .context("当前参考帧在保留时段中，请调整范围")
    }
}

pub fn plan(p: &Project, operation: &Value) -> Result<Value> {
    let Some(crate::action::Edit::Solve(id, t, change)) =
        crate::action::Edit::from_wire(p, operation)?
    else {
        anyhow::bail!("请提供一个 solve 操作")
    };
    let c = p.clip(&id)?;
    p.automatic_enabled()?;
    ensure!(!p.protected(c), "目标已设为仅手工编辑");
    change.check_preserve()?;
    let range = change.range.unwrap_or([c.start, c.end()]);
    let allowed = change.writable(c, range)?;
    let mut report = match change.task {
        Task::Subject => {
            let scope = match change.range {
                Some(span) => Scope::Range(change.around(c, t, span)?),
                None if matches!(change.reach, Reach::Nearby) => Scope::Nearby,
                _ => anyhow::bail!("请选择附近范围或指定主体的局部时段"),
            };
            crate::rotoscope::local_plan(p, c, t, scope)?
        }
        Task::Reveal if change.range.is_some() => {
            crate::retouch::reveal::plan(p, c, range, &allowed, &change)?
        }
        _ => anyhow::bail!("请选择局部主体纠正或指定范围的邻帧补底"),
    };
    report["base"] = json!(p.revision);
    report["id"] = json!(id);
    report["t"] = json!(t);
    report["task"] = json!(change.task);
    report["range"] = json!(range);
    report["preserved"] = json!(ranges::subtract(&[range], &allowed));
    Ok(report)
}
