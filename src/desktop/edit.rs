//! Only Studio knows the live selection, playhead and tool. Check the facts
//! that the project can establish, under the same editor lock as the write.
use super::Editor;
use anyhow::{Context, Result, ensure};
use frameweft::{
    action::{Edit, Effect},
    api::transaction,
    compose::Typeset,
    model::{Clip, Project, valid_rect},
};
use serde::Deserialize;
use serde_json::Value;
use std::sync::Arc;

#[cfg(test)]
#[path = "edit_tests.rs"]
mod tests;

pub(super) enum Applied {
    Delta(Effect),
    Full(String),
    Unchanged(String),
}

#[derive(Deserialize)]
struct Direct<'a> {
    epoch: &'a str,
    turn: u64,
    id: &'a str,
    t: i64,
}

#[derive(Deserialize)]
struct LetterState {
    text: String,
    typeset: Typeset,
}

// The playhead of the lettering session can differ from the frame under
// inspection. A plate samples outside the title, a region targets the title.
fn repair(p: &mut Project, id: &str, op: &Value) -> Result<bool> {
    if op.is_null() {
        return Ok(false);
    }
    let c = p.clip(id)?;
    ensure!(
        op["id"] == id
            && c.kind == "patch"
            && c.lettering()
            && c.plane.is_none()
            && c.type_track.is_none()
            && c.motion.is_empty()
            && c.rig.is_none()
            && c.warp.is_none()
            && c.cue.is_none()
            && c.tilt == 0.,
        "请在同一个静止文字层上试修"
    );
    let at = op["t"].as_i64().context("请指定试修帧")?;
    match op["op"].as_str() {
        Some("region") => {
            let rect = serde_json::from_value(op["rect"].clone())?;
            ensure!(
                c.applies(at)
                    && valid_rect(rect)
                    && op["pin"] != true
                    && op["tilt"].as_f64().unwrap_or(0.) == 0.,
                "请在字层时段内调整静止修复区"
            );
            if c.rect == rect {
                return Ok(false);
            }
        }
        Some("plate") if op["clear"] != true => {
            let parent = p.clip(&c.parent)?;
            ensure!(
                parent.active(at) && !c.applies(at),
                "请在同一原片的文字范围外选择干净帧"
            );
            if c.clean_frame == Some(parent.local(at))
                && c.clean_other.is_none()
                && c.clean_switch.is_none()
                && c.repair == "detail"
            {
                return Ok(false);
            }
        }
        _ => anyhow::bail!("仅支持调整修复区或选取干净帧"),
    }
    p.edit(op)?;
    Ok(true)
}

// Playback and inspection use the same resolved layout. Neither path writes
// to history. A later commit still computes and checks its own result.
pub(super) fn apply_lettering(p: &mut Project, id: &str, t: i64, draft: &Value) -> Result<()> {
    ensure!(draft["base"] == p.revision, "工程已变化，请重新排版");
    let state = &draft["state"];
    let transform = draft.get("transform").unwrap_or(&state["transform"]);
    let patch = frameweft::action::title_transform(p, p.clip(id)?, t, transform)?;
    let c = p
        .clips
        .iter_mut()
        .find(|c| c.id == id && c.lettering())
        .context("请选择文字")?;
    c.text = super::text(state, "text")?;
    c.typeset = serde_json::from_value(state["typeset"].clone())?;
    if let Some(patch) = patch {
        patch.apply(c);
    }
    frameweft::compose::validate(c)?;
    repair(p, id, &draft["repair"])?;
    Ok(())
}

pub(super) fn inspection(mut p: Arc<Project>, v: &Value, id: &str, t: i64) -> Result<Arc<Project>> {
    let draft = &v["draft"];
    if !draft.is_null() {
        ensure!(
            v["base"] == p.revision
                && draft["op"] == "lettering"
                && draft["id"] == id
                && p.clip(id)?.kind == "patch",
            "请选择当前修复层的排版草稿重新检查"
        );
        apply_lettering(Arc::make_mut(&mut p), id, t, draft)?;
    }
    Ok(p)
}

fn only_fields(cmd: &Value, fields: &[&str]) -> bool {
    cmd["op"] == "set"
        && cmd["values"].as_object().is_some_and(|values| {
            !values.is_empty() && values.keys().all(|k| fields.contains(&k.as_str()))
        })
}

// Don't silently accept the old inspector wire shape if a caller drops
// the context. Language tables use untimed sets. Visibility toggles, repairs,
// explicit batches and the front view each have their own targeting rules.
fn needs_direct(p: &Project, cmd: &Value) -> bool {
    cmd["op"] == "typeset"
        || (cmd["op"] == "set"
            && cmd.get("t").is_some()
            && !only_fields(cmd, &["hidden", "muted"])
            && cmd["id"]
                .as_str()
                .and_then(|id| p.clip(id).ok())
                .is_some_and(|c| c.lettering() && !c.slot.as_ref().is_some_and(|s| s.window())))
}

impl Editor {
    pub(super) fn travel(&mut self, redo: bool) -> Result<()> {
        self.h.travel(redo)?;
        self.edit_turn += 1;
        Ok(())
    }

    fn check_direct(&self, v: &Value, cmds: &[Value]) -> Result<()> {
        let p = &*self.h.p;
        let Some(value) = v.get("direct") else {
            ensure!(
                !matches!(cmds, [cmd] if needs_direct(p, cmd)),
                "缺少直接编辑的目标和帧，请重新选择图层"
            );
            return Ok(());
        };
        let [cmd] = cmds else {
            anyhow::bail!("直接编辑只能针对一个图层执行一项操作");
        };
        match cmd["op"].as_str() {
            Some("set" | "key" | "unkey" | "region") => {
                ensure!(cmd.get("t").is_some(), "操作与所选帧不一致");
            }
            Some("typeset") if !cmd["transform"].is_null() => {
                ensure!(cmd.get("t").is_some(), "请指定标题变换所在帧");
            }
            Some("typeset" | "delete") => {}
            _ => anyhow::bail!("这项操作不支持画面直接编辑"),
        }
        self.check_target(&v["base"], value, cmd)
    }

    pub(super) fn check_letter_view(&self, v: &Value) -> Result<()> {
        if let Some(value) = v.get("direct") {
            ensure!(v.get("t").is_some(), "缺少文字预览帧");
            self.check_target(&v["base"], value, v)?;
        }
        Ok(())
    }

    fn check_target(&self, base: &Value, value: &Value, cmd: &Value) -> Result<()> {
        let p = &*self.h.p;
        let direct = Direct::deserialize(value).context("直接编辑的目标或帧无效")?;
        ensure!(direct.epoch == self.epoch, "已切换工程，请重新选择图层");
        ensure!(
            *base == p.revision && direct.turn == self.edit_turn,
            "工程已变化，请重新确认当前画面"
        );
        ensure!(cmd["id"] == direct.id, "操作与所选图层不一致");
        let t = direct.t;
        ensure!(
            cmd.get("t").is_none_or(|f| f.as_i64() == Some(t)),
            "操作与所选帧不一致"
        );

        // The timeline instant identifies the visit even if the same local
        // frame occurs twice. Never clamp to a nearby observation.
        let c = p.clip(direct.id)?;
        ensure!(t >= 0 && c.active(t), "所选图层不在当前时段");
        ensure!(!c.hidden, "所选图层已隐藏");
        ensure!(c.applies(t), "所选图层在此帧没有跟踪结果，请先补参考");
        ensure!(frameweft::lift::foreground(c, t), "所选前景在此帧未显示");
        ensure!(
            !c.slot.as_ref().is_some_and(|s| s.suppressed),
            "所选内容已移除"
        );
        if !c.parent.is_empty() {
            let parent = p.clip(&c.parent)?;
            ensure!(
                !parent.hidden
                    && parent.applies(t)
                    && parent.val("opacity", t) * parent.fade(t) > 0.,
                "所选图层的原片在当前帧不可见"
            );
        }
        // A manual-only layer still permits a person's own edits. Automatic
        // edits keep their separate dependency checks in Project::allow_automation.
        ensure!(
            !frameweft::cue::occluded(c, t) && c.cue_at(t).show > 0.,
            "所选动画在当前帧未显示"
        );
        ensure!(
            c.val("opacity", t) * c.fade(t) > 0.
                || only_fields(cmd, &["opacity", "fadeIn", "fadeOut"]),
            "所选图层在当前帧完全透明"
        );
        Ok(())
    }

    // Apply once on a private copy. A preview is evidence to compare with the
    // replayed steps, never the replacement for the command or the saved clip.
    fn typeset(&mut self, v: &Value, cmd: &Value, group: &str) -> Result<Applied> {
        let fix = &cmd["repair"];
        ensure!(
            v["expected"]["repair"] == *fix,
            "试修与核对稿不一致，请重新预览"
        );
        let mut draft = (*self.h.p).clone();
        let action = if !fix.is_null()
            && cmd["transform"].is_null()
            && cmd["steps"].as_array().is_some_and(Vec::is_empty)
        {
            Edit::Typeset(super::text(cmd, "id")?, Vec::new(), None)
        } else {
            Edit::from_wire(&draft, cmd)?.context("无法解析文字排版")?
        };
        let effect = action.apply(&mut draft)?;
        let repaired = repair(&mut draft, &effect.id, fix)?;
        let changed = draft.clip(&effect.id)?;
        let default_style = Typeset::default();
        let style = changed.typeset.as_deref().unwrap_or(&default_style);
        if let Some(expected) = v.get("expected") {
            let view = LetterState::deserialize(expected).context("文字预览数据无效")?;
            ensure!(
                view.text == changed.text
                    && view.typeset == *style
                    && expected["transform"] == cmd["transform"],
                "文字或排版与预览不一致，请重新预览"
            );
        }
        let old = self.h.p.clip(&effect.id)?;
        if !repaired
            && old.text == changed.text
            && same_style(old, style)
            && (old.x, old.y, old.scale, old.angle, &old.align, &old.keys)
                == (
                    changed.x,
                    changed.y,
                    changed.scale,
                    changed.angle,
                    &changed.align,
                    &changed.keys,
                )
        {
            return Ok(Applied::Unchanged(effect.id));
        }
        self.h.commit(draft, group)?;
        if v["delta"] == true && fix.is_null() {
            Ok(Applied::Delta(effect))
        } else {
            Ok(Applied::Full(effect.id))
        }
    }

    pub(super) fn apply_edit(&mut self, v: &Value) -> Result<Applied> {
        let cmds = v["ops"].as_array().context("缺少编辑命令")?;
        self.check_direct(v, cmds)?;
        for cmd in cmds {
            ensure!(
                !matches!(
                    cmd["op"].as_str(),
                    Some("import" | "csv" | "captions" | "relink")
                ),
                "请使用素材对话框"
            )
        }
        let group = v["group"].as_str().unwrap_or("");
        if v.get("direct").is_some()
            && let [cmd] = cmds.as_slice()
        {
            if cmd["op"] == "typeset" {
                return self.typeset(v, cmd, group);
            }
            if only_fields(cmd, &["text"]) {
                let c = self.h.p.clip(cmd["id"].as_str().context("缺少图层")?)?;
                if cmd["values"]["text"] == c.text {
                    Edit::from_wire(&self.h.p, cmd)?;
                    return Ok(Applied::Unchanged(c.id.clone()));
                }
            }
        }
        if v["delta"] == true
            && let [cmd] = cmds.as_slice()
            && (matches!(cmd["op"].as_str(), Some("set" | "key" | "unkey" | "grade"))
                || cmd["op"] == "mix"
                    && cmd["change"]["camera"].is_null()
                    && cmd["id"].as_str().is_some_and(|id| !id.is_empty()))
            && cmd["values"].get("rawMotion").is_none()
        {
            ensure!(v["base"] == self.h.p.revision, "工程已变化，请刷新后重试");
            let action = Edit::from_wire(&self.h.p, cmd)?.context("无法解析图层属性")?;
            return self.h.gesture(action, group).map(Applied::Delta);
        }
        let (draft, id) = transaction(&self.h.p, v)?;
        self.h.commit(draft, group)?;
        Ok(Applied::Full(id))
    }
}

// Opening and closing the input on a legacy layer materializes the default
// paragraph in the preview. Don't migrate the saved layer on an empty edit.
fn same_style(old: &Clip, style: &Typeset) -> bool {
    old.typeset.as_deref().unwrap_or(&Typeset::default()) == style
}
