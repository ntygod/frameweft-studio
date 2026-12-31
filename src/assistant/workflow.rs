//! Offline goals enter exactly the same group selector, preview and undo
//! history as an assistant proposal. The compositor runs outside editor locks.
use super::{Assistant, LocalReview, Project, reconcile, uid};
use crate::review::workflow::{Evaluation, task::Requirements};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::sync::Arc;

impl LocalReview {
    pub fn workflow(
        base: Arc<Project>,
        requirements: &Requirements,
        evaluated: Evaluation,
    ) -> Result<(Self, Value)> {
        ensure!(
            evaluated.passed() || evaluated.report["status"] == "review",
            "请先纠正未完成的目标"
        );
        let Evaluation { mut draft, report } = evaluated;
        draft.revision = uid();
        let groups = reconcile::groups(&base, &draft)?;
        ensure!(!groups.is_empty(), "目标已经达成，无需应用");
        let (rows, selected) = reconcile::initial(&base, &groups)?;
        let mut changes = vec![];
        let short = |s: &str| s.chars().take(72).collect::<String>();
        let mut focus = String::new();
        for (n, target) in requirements.targets.iter().enumerate() {
            if report["targets"][n]["state"] == "already" {
                continue;
            }
            let id = report["targets"][n]["resultId"]
                .as_str()
                .unwrap_or(&target.id);
            let c = draft.clip(id)?;
            let old = base.clip(&target.id)?;
            let spans: Vec<[i64; 2]> =
                serde_json::from_value(report["targets"][n]["affected"].clone())?;
            let at = spans.first().map_or(c.start, |[a, b]| a + (b - a - 1) / 2);
            let [a, b] = spans
                .iter()
                .find(|[a, b]| *a <= at && at < *b)
                .copied()
                .unwrap_or([c.start, c.end()]);
            if focus.is_empty() {
                focus = id.to_owned()
            }
            let lettering = c.text != old.text;
            let (action, label, original) = if target.values.contains_key("replacement") {
                let image = |clip: &crate::model::Clip| {
                    clip.slot
                        .as_ref()
                        .and_then(|s| base.asset(&s.replacement).ok())
                        .map_or_else(|| "原片图形".to_owned(), |a| short(&a.name))
                };
                ("换图", image(c), Some(image(old)))
            } else if lettering {
                ("改字", short(&c.text), Some(short(&old.text)))
            } else {
                (
                    "调整",
                    if !c.text.is_empty() {
                        short(&c.text)
                    } else {
                        target.values.keys().cloned().collect::<Vec<_>>().join("、")
                    },
                    None,
                )
            };
            changes.push(json!({"id":id,"ref":changes.len()+1,"text":label,
                "original":original,
                "action":action,"start":a,"end":b,"t":at,
                "track":c.track,"spans":spans,"affected":[a,b]}));
        }
        Ok((
            Self {
                base,
                draft: Arc::new(draft),
                groups,
                rows,
                selected,
                changes,
                versions: vec![],
                focus,
            },
            report,
        ))
    }
}

impl Assistant {
    /// A first check of an ordinary draft must use the actual selected draft,
    /// never a transient canvas preview. Later checks use the desktop decision.
    pub fn comparison(&self, p: &Project, key: &str) -> Result<Arc<Project>> {
        let state = self.state.lock().unwrap();
        let chat = &state.chat;
        let draft = chat
            .draft
            .as_ref()
            .filter(|d| d.revision == key && chat.base == p.revision)
            .context("草稿或工程已更新，请重新核对")?
            .clone();
        Ok(draft)
    }
}
