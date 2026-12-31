//! In-round verification uses the public workflow evaluator locally, without
//! exposing revision keys, filenames or project identifiers to the provider.
use super::*;
use crate::review::workflow::task::{Task, VERSION};
use std::sync::atomic::{AtomicBool, Ordering};

impl Desk {
    /// The desktop supplies this before the first provider request. IDs, raw
    /// instructions, media and excluded layers never enter model context here.
    pub(in crate::assistant) fn bind_requirements(&mut self, raw: &Value) -> Result<()> {
        let task = Task::parse(raw)?;
        task.validate(&self.base, None)?;
        let plan = &task.requirements;
        ensure!(
            task.candidate.is_none() && (1..=32).contains(&plan.targets.len()),
            "本轮只可附上 1 至 32 个已确认的文字或换图要求"
        );
        for target in &plan.targets {
            let c = self.base.clip(&target.id)?;
            ensure!(
                self.scope.disclose(c)
                    && (!self.scope.sheet()
                        || self
                            .scope
                            .shots
                            .iter()
                            .any(|s| s.start <= c.start && c.end() <= s.end)),
                "请先核对本轮文字与画面分享范围，不能附上未分享的目标"
            );
        }
        self.approved_task = Some(task);
        Ok(())
    }

    pub(super) fn shared_requirements(&self) -> Option<Vec<Value>> {
        self.approved_task.as_ref().map(|task| {
            task.requirements
                .targets
                .iter()
                .map(|t| {
                    let id = self.refs.label(&t.id);
                    if let Some(text) = t.values.get("text") {
                        if matches!(t.scope, crate::review::workflow::Scope::Segment) {
                            json!({"id":id,"text":text,"scope":"segment"})
                        } else {
                            json!({"id":id,"text":text})
                        }
                    } else {
                        json!({"id":id,"action":"approved_image"})
                    }
                })
                .collect()
        })
    }

    /// Only the host can resolve an approved graphic into an image ID.
    /// Use the original typed list, never provider-supplied fields.
    pub(super) fn apply_approved(
        &mut self,
        args: &Value,
        check: &impl Fn() -> Result<()>,
    ) -> Result<()> {
        ensure!(
            args.as_object().is_some_and(|m| m.is_empty()),
            "按清单执行时请使用空参数"
        );
        let plan = &self
            .approved_task
            .as_ref()
            .context("本轮没有附加清单")?
            .requirements;
        for t in &plan.targets {
            let old = self.base.clip(&t.id)?;
            let now = self.p.clip(&t.id)?;
            ensure!(
                self.scope.disclose(now) && old.start == now.start && old.end() == now.end(),
                "目标时段或分享范围已变化，请先撤销冲突的修改"
            );
        }
        let (draft, out) = crate::api::run_checked(&self.p, &json!({"ops":plan.actions()}), check)?;
        self.p = Arc::new(draft);
        for effect in out.effects {
            if effect.op == "setTextSpan" {
                for item in effect.after {
                    self.refs.attach(self.p.clip(&item.id)?);
                }
            }
            let verb = if effect.fields.iter().any(|field| field == "replacement") {
                "换图"
            } else {
                "改字"
            };
            self.record(&effect.id, verb);
        }
        Ok(())
    }

    pub(super) fn check_text(
        &mut self,
        args: &Value,
        check: &impl Fn() -> Result<()>,
    ) -> Result<Value> {
        let task = if let Some(task) = self.approved_task.as_ref().or(self.declared_task.as_ref()) {
            ensure!(
                args.get("targets").is_none(),
                "本轮目标已固定，请省略 targets 重新核对"
            );
            task.clone()
        } else {
            let rows = args["targets"]
                .as_array()
                .context("请先声明本轮所有改字目标")?;
            ensure!((1..=32).contains(&rows.len()), "请核对 1 至 32 处文字");
            let mut targets = vec![];
            for row in rows {
                let id = self.refs.id(&text(row, "id")?)?;
                let c = self.base.clip(&id)?;
                ensure!(
                    self.scope.disclose(c)
                        && c.object_kind() == "text"
                        && (!self.scope.sheet()
                            || self
                                .scope
                                .shots
                                .iter()
                                .any(|s| s.start <= c.start && c.end() <= s.end)),
                    "请使用本轮分享的已有文字层"
                );
                targets.push(json!({"id":id,"values":{"text":text(row,"text")?}}));
            }
            Task::parse(&json!({"schema":VERSION, "requirements":{
                "version":1, "base":self.base.revision, "source":"inferred",
                "scope":[0,self.base.duration()], "intent":"核对助手本轮声明的改字目标",
                "targets":targets
            }}))?
        };
        let stop = AtomicBool::new(false);
        let progress = |_: usize, _: usize| {
            if check().is_err() {
                stop.store(true, Ordering::Relaxed)
            }
        };
        let supplied = Some((*self.p).clone());
        let result = task.evaluate(&self.base, supplied, None, &mut self.draw, &stop, progress)?;
        check()?;
        let report = &result.report;
        let targets=report["targets"].as_array().unwrap().iter().map(|row| {
            json!({"id":self.refs.label(row["id"].as_str().unwrap()),"state":row["state"]})
        }).collect::<Vec<_>>();
        let permitted = |t: i64| self.scope.crop == [0., 0., 1., 1.] && self.scope.permits(t);
        let codes = report["issues"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|x| x["frame"].as_i64().is_none_or(permitted))
            .filter_map(|x| x["code"].as_str())
            .collect::<std::collections::BTreeSet<_>>();
        let samples = report["samples"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|x| x["frame"].as_i64().is_some_and(permitted))
            .map(|x| json!({"frame":x["frame"],"pixels":x["pixels"]}))
            .collect::<Vec<_>>();
        let risks = report["risks"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|x| {
                let t = x["range"][0].as_i64()?;
                permitted(t).then(|| json!({"frame":t,"code":x["code"]}))
            })
            .collect::<Vec<_>>();
        if self.approved_task.is_none() {
            self.declared_task = Some(task);
        }
        // Keep the label of the authorized target even if the edit split
        // out a new clip. Raw proof IDs belong to the local draft.
        let proofs = report["targets"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|row| {
                let id = self.refs.label(row["id"].as_str().unwrap());
                row["proofs"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|v| v["frame"].as_i64().is_some_and(permitted))
                    .map(move |v| json!({"id":id,"frame":v["frame"],"pixels":v["pixels"]}))
            })
            .collect::<Vec<_>>();
        let mut reply = json!({
            "ok": codes.is_empty(), "targets": targets, "issues": codes,
            "proofs": proofs, "samples": samples, "risks": risks, "edited": false,
        });
        if let Some(task) = &self.approved_task {
            // Never turn a filtered list of risks into a positive verdict.
            // With partial sharing, neither the verdict nor the note depends
            // on what (if anything) failed in unshared frames.
            let [start, end] = task.requirements.scope;
            let complete = self.scope.crop == [0., 0., 1., 1.]
                && self
                    .scope
                    .shared_ranges()
                    .iter()
                    .any(|&[a, b]| a <= start && end <= b);
            let status = if !codes.is_empty() {
                "blocked"
            } else if complete && report["status"] == "ready" {
                "ready"
            } else {
                "review"
            };
            reply["ok"] = (status == "ready").into();
            reply["basis"] = "user_list".into();
            reply["status"] = status.into();
            reply["note"] =
                "只列已授权的信息。属性符合时由用户在本机核对画面，无需扩大分享。".into();
        } else {
            reply["basis"] = "model_declaration".into();
            reply["note"] =
                "仅核对本轮已声明项，尚未独立确认要求完整性。纠正后省略 targets 再核对。".into();
        }
        Ok(reply)
    }
}
