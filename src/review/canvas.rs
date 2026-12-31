//! One canvas gesture is one atomic edit, even if a cutout, its repair and
//! the replacement glyphs all contribute to the picture. Keep that distinction
//! from an independent counterfactual for an existing text layer.
use crate::{
    audit,
    model::{Project, valid_rect},
    objects, quality,
    ranges::{self, Span},
    render::Renderer,
};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{sync::atomic::AtomicBool, time::Instant};

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Selection {
    pub source_id: String,
    pub frame: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rect: Option<[f64; 4]>,
    pub evidence: String,
    pub goal: Goal,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum Goal {
    Text {
        range: Span,
        original: String,
        text: String,
    },
    KeepText {
        range: Span,
        original: String,
    },
    Graphic {
        remove: bool,
    },
    ReplaceMark {
        range: Span,
        replacement: String,
    },
    RecoverMark {
        visits: Vec<Span>,
        replacement: String,
    },
    Foreground {
        range: Span,
        mask: String,
    },
    Title {
        range: Span,
        text: String,
    },
    Segment {
        range: Span,
        text: String,
    },
}

/// Freeze a local interval before executing. Only the single transaction's
/// authoritative before/after addresses may be sent to the pair inspector.
pub fn segment(p: &Project, cmd: &Value) -> Result<(Selection, Project, crate::api::Outcome)> {
    use anyhow::Context;
    ensure!(
        cmd["op"] == "setTextSpan" && cmd.get("ops").is_none(),
        "请提供一次局部改字事务"
    );
    let c = p.clip(cmd["id"].as_str().context("缺少文字层")?)?;
    let bounds = [c.start, c.end()];
    let seen = objects::coverage(p, &c.id, bounds)?;
    let (range, text) = frameweft_core::objects::text_interval(
        &p.revision,
        cmd,
        bounds,
        seen.visits.iter().map(|v| v.range),
    )?;
    ensure!(text != c.text, "文字没有改变，无需切分");
    let reference = cmd["visit"].as_i64();
    let selection = Selection {
        source_id: c.id.clone(),
        frame: reference.unwrap_or((range[0] + range[1] - 1) / 2),
        rect: None,
        evidence: if reference.is_some() {
            "visit"
        } else {
            "range"
        }
        .into(),
        goal: Goal::Segment {
            range,
            text: text.to_owned(),
        },
    };
    let (draft, out) = crate::api::run(p, cmd)?;
    let [effect] = out.effects.as_slice() else {
        anyhow::bail!("请单独核对选中时段")
    };
    ensure!(
        effect.op == "setTextSpan"
            && effect.before.len() == 1
            && effect.before[0].id == c.id
            && effect
                .after
                .iter()
                .any(|a| a.id == effect.id && [a.timeline.0, a.timeline.1] == range),
        "未能核对选中段的来源和结果"
    );
    Ok((selection, draft, out))
}

impl Selection {
    pub fn read(p: &Project, v: &Value) -> Result<Option<Self>> {
        let Some(goal) = v.get("selection") else {
            return Ok(None);
        };
        let selection: Self = serde_json::from_value(goal.clone())?;
        let c = p.clip(&selection.source_id)?;
        ensure!(
            v["base"] == p.revision
                && c.active(selection.frame)
                && selection.rect.is_some_and(valid_rect)
                && !matches!(
                    selection.goal,
                    Goal::Segment { .. }
                        | Goal::Title { .. }
                        | Goal::ReplaceMark { .. }
                        | Goal::RecoverMark { .. }
                ),
            "点选已变化，请重新选取"
        );
        match &selection.goal {
            Goal::Text { range, .. }
            | Goal::KeepText { range, .. }
            | Goal::Foreground { range, .. }
            | Goal::Title { range, .. }
            | Goal::ReplaceMark { range, .. }
            | Goal::Segment { range, .. } => {
                ensure!(
                    c.start <= range[0] && range[0] < range[1] && range[1] <= c.end(),
                    "指定的编辑区间超出了原片"
                );
            }
            Goal::Graphic { .. } | Goal::RecoverMark { .. } => {}
        }
        Ok(Some(selection))
    }

    /// A chosen pair of neighbors is a candidate, not evidence that either
    /// one actually supplied pixels. Check just the anchor on interactive
    /// drafts. The full interval audit remains an explicit, separate action.
    pub fn check_anchor(&self, p: &Project, id: &str, proof: &mut Value) -> Result<()> {
        if !matches!(self.goal, Goal::Text { .. }) {
            return Ok(());
        }
        let c = p.clip(id)?;
        let at = self.frame;
        if c.plane.is_some() || c.repair != "detail" || c.clean_frame.is_none() || !c.applies(at) {
            return Ok(());
        }
        let start = Instant::now();
        let source = crate::retouch::sample(p, id, at)?;
        proof["cost"]["anchorMs"] = json!(start.elapsed().as_micros() as f64 / 1_000.);
        let fields = [
            "frame",
            "method",
            "sourceFrame",
            "sourceFrames",
            "pixels",
            "mae",
            "reused",
            "localFlow",
            "protection",
            "protectedPixels",
            "conflictPixels",
            "estimatedPixels",
            "needsReview",
            "reason",
        ];
        proof["anchor"] = Value::Object(
            fields
                .into_iter()
                .map(|field| (field.into(), source[field].clone()))
                .collect(),
        );
        if source["needsReview"] == true {
            let reason = source["reason"]
                .as_str()
                .unwrap_or("未能用实帧还原背景，请核对补绘");
            proof["risks"].as_array_mut().unwrap().push(json!({
                "code":"check_background","frame":at,"label":reason
            }));
            if proof["status"] == "ready" {
                proof["status"] = json!("review");
            }
        }
        Ok(())
    }

    pub fn inspect(
        &self,
        base: &Project,
        after: &Project,
        id: &str,
        draw: &mut Renderer,
        stop: &AtomicBool,
    ) -> Result<Value> {
        let start = Instant::now();
        let c = after.clip(id)?;
        let span = [c.start, c.end()];
        let src = base.clip(&self.source_id)?;
        let recovered = matches!(self.goal, Goal::RecoverMark { .. });
        let preserve = matches!(self.goal, Goal::KeepText { .. })
            || matches!(&self.goal,Goal::RecoverMark{replacement,..} if replacement.is_empty());
        let (intent, changed) = match &self.goal {
            Goal::KeepText { range, original } => {
                ensure!(
                    c.kind == "patch"
                        && c.parent == src.id
                        && *range == span
                        && c.original == *original
                        && crate::template::uses_original(c),
                    "原片、文字或时段与建层要求不符"
                );
                ("保留原片建文字层", false)
            }
            Goal::Text { range, text, .. } => {
                ensure!(
                    c.kind == "patch" && c.parent == src.id && *range == span && text == &c.text,
                    "原片、文字或时段与要求不符，请回到选框核对"
                );
                (
                    if text.is_empty() {
                        "擦除文字"
                    } else {
                        "替换文字"
                    },
                    true,
                )
            }
            Goal::RecoverMark {
                visits,
                replacement,
            } => {
                ensure!(
                    c.kind == "patch"
                        && c.parent == src.id
                        && c.applies(self.frame)
                        && c.observed_ranges() == *visits
                        && c.slot.as_ref().is_some_and(
                            |s| s.recovered().is_some() && s.replacement == *replacement
                        ),
                    "图形、露底帧或出现时段与选择不符"
                );
                if preserve {
                    ("保留原片建图形层", false)
                } else {
                    ("替换透明图形", true)
                }
            }
            Goal::ReplaceMark { range, replacement } => {
                ensure!(
                    c.kind == "patch"
                        && c.parent == src.id
                        && *range == span
                        && c.slot
                            .as_ref()
                            .is_some_and(|s| s.role == "mark" && s.replacement == *replacement),
                    "替换图形、所在原片或时段与选择不符"
                );
                ("替换图形", true)
            }
            Goal::Graphic { remove } => {
                let mode = if *remove { "remove" } else { "lift" };
                ensure!(
                    c.kind == "cutout"
                        && c.asset == src.asset
                        && c.active(self.frame)
                        && src.start <= span[0]
                        && span[1] <= src.end()
                        && c.lift.as_ref().is_some_and(|l| l.mode == mode),
                    "图形分离的内容或范围与选取不符"
                );
                (
                    if *remove {
                        "移除图形"
                    } else {
                        "分离图形"
                    },
                    *remove,
                )
            }
            Goal::Foreground { range, mask } => {
                ensure!(
                    c.kind == "cutout"
                        && c.muted
                        && c.asset == src.asset
                        && Some(c.rect) == self.rect
                        && c.mask == *mask
                        && c.active(self.frame)
                        && span == *range
                        && c.lift.is_none(),
                    "前景选区、形状或时段与要求不符"
                );
                ("保护前景", false)
            }
            Goal::Title { range, text } => {
                ensure!(
                    matches!(c.kind.as_str(), "text" | "caption")
                        && *range == span
                        && text == &c.text,
                    "新标题的文字或时段与试迁移不一致"
                );
                ("新片标题", true)
            }
            Goal::Segment { range, text } => {
                ensure!(
                    *range == span && text == &c.text,
                    "选中时段与实际改字结果不一致"
                );
                ("局部改字", text != &src.text)
            }
        };
        // Use the timeline, not the source media clock. In particular, held
        // and reversed passes can visit one decoded picture multiple times.
        let coverage = objects::coverage(after, id, span)?;
        let visits = coverage.visits.iter().map(|v| v.range).collect::<Vec<_>>();
        let at = self.frame.clamp(span[0], span[1] - 1);
        // After a cut, a deliberate hole is just as important as the two
        // exterior guards. Don't treat missing tracking evidence as a hole.
        let holes = coverage.gaps.iter().take(if recovered { 4 } else { 0 });
        let guards = [span[0] - 1, span[1]]
            .into_iter()
            .chain(holes.flat_map(|&[a, b]| [a, b - 1]))
            .filter(|&t| t >= 0 && t < base.duration())
            .collect::<Vec<_>>();
        let explicit = guards
            .iter()
            .copied()
            .chain([at, span[0], span[1] - 1])
            .collect::<Vec<_>>();
        let frames = audit::sample_visits(std::slice::from_ref(&visits), &explicit, 7);
        let mut samples = Vec::with_capacity(frames.len());
        let mut issues = vec![];
        let mut risks = vec![];
        let mut reused = 0;
        let paired = matches!(self.goal, Goal::Segment { .. });
        let pair = [(self.source_id.as_str(), id)];
        for &t in &frames {
            let ids = if paired && c.active(t) {
                pair.as_slice()
            } else {
                &[]
            };
            let check = audit::inspect_text_pairs(base, after, t, draw, &[None], ids, stop)?;
            let mut delta = check.deltas.into_iter().next().unwrap();
            if check.reused {
                reused += 1;
            }
            let same = preserve || guards.contains(&t);
            let pixels = delta["pixels"].as_u64();
            let visible = if let Some(proof) = check.targets.first() {
                delta["proof"] = json!(proof);
                proof.pixels
            } else {
                pixels
            };
            delta["expect"] = json!(if same {
                "same"
            } else if changed {
                "changed"
            } else {
                "inspect"
            });
            if same && pixels.is_some_and(|n| n > 0) {
                issues.push(if preserve && !guards.contains(&t) {
                    json!({"code":"source_changed","frame":t,"label":"建层改变了原画面"})
                } else {
                    json!({"code":"outside_span","frame":t,"label":"相邻画面有变化"})
                });
            } else if visible.is_none() || (!same && changed && visible == Some(0)) {
                risks.push(json!({"code":"unseen","frame":t,"label":"未见可确认的画面变化"}));
            }
            samples.push(delta);
        }
        let mut unchecked = vec![];
        for &[a, b] in &visits {
            if !frames.iter().any(|t| (a..b).contains(t)) {
                unchecked.push([a, b]);
                risks.push(json!({"code":"unsampled","frame":a,"label":"这次经过尚未抽查"}));
            }
        }
        for &gap in &coverage.gaps {
            if !recovered {
                risks.push(json!({"code":"observation_gap","frame":gap[0],"range":gap,"label":"未匹配，保留原片"}));
            } else if !guards.contains(&gap[0]) {
                risks.push(json!({"code":"unsampled","frame":gap[0],"range":gap,"label":"图形间隔尚未抽查"}));
            }
        }
        if matches!(self.goal, Goal::Text { .. })
            && src.kind == "video"
            && c.repair == "detail"
            && c.plane.is_none()
            && c.clean_frame.is_none()
        {
            risks.push(json!({"code":"no_reference","frame":at,"range":span,
                "label":"无背景参考，需核对补绘与遮挡"}));
        }
        if matches!(self.goal, Goal::Text { .. })
            && let Some(plane) = &c.plane
            && plane.atlas.used < plane.atlas.pixels
        {
            let label = if plane.atlas.paint_area.is_some() {
                "漆面由原片颜色估算，请检查旧字残影和边线"
            } else {
                "平面补底包含估算区域，请检查背景和原字边缘"
            };
            risks.push(json!({"code":"estimated_surface","frame":at,"range":span,"label":label}));
        }
        if recovered && changed {
            risks.push(json!({"code":"mark_estimated","frame":at,"range":span,
                "label":"请检查图形边缘和恢复的背景"}));
        }
        if matches!(self.goal, Goal::ReplaceMark { .. })
            || matches!(self.goal, Goal::Graphic { .. })
                && c.lift.as_ref().is_some_and(|l| l.book.overlay)
        {
            risks.push(json!({"code":"drawn_plate","frame":at,"range":span,
                "label":"图形下方为补绘，请核对边线和背景纹理"}));
        }
        for q in quality::tracking(after, c) {
            if let Some(&r) = q.ranges.first() {
                risks.push(json!({"code":q.code,"frame":r[0],"range":r,"label":q.message}));
            }
        }
        let checked = frames.iter().map(|&f| [f, f + 1]).collect::<Vec<_>>();
        let remaining = ranges::subtract(&[span], &checked);
        let state = if !issues.is_empty() {
            "blocked"
        } else if !risks.is_empty() {
            "review"
        } else {
            "ready"
        };
        let requirements = json!({"version":1,"base":base.revision,"intent":intent,
            "source":"selection","selection":self,"scope":[src.start,src.end()]});
        Ok(
            json!({"schema":"frameweft.canvas/1","requirements":requirements,"requirementKey":super::object_hash(&requirements)?,
            "id":id,"appearanceId":id,"range":span,"frame":at,"coverage":coverage,
            "untested":remaining,"unchecked":unchecked,"issues":issues,"risks":risks,"status":state,
            "level":if preserve{"preserve"}else if paired{"appearance"}else{"group"},"samples":samples,"uniqueFrames":frames.len(),
            "cost":{"reusedFrames":reused,"elapsedMs":start.elapsed().as_millis()}}),
        )
    }
}
