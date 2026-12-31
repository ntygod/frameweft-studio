//! Versioned goals for existing-layer edits. The goal and the candidate are
//! independent inputs. Compare their actual model effects, then inspect the
//! composed images. A successful report is a proposal, never an adoption.
use super::{
    Base, Group, MAX_EDITS, Proposal, check_disk, load_project, read_json, safe_action, windows,
};
use crate::{api, audit, model::*, properties, quality, render::Renderer};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

#[path = "candidates.rs"]
mod candidates;
#[path = "segments.rs"]
mod segments;
pub use candidates::{evidence, local_search};
#[path = "task.rs"]
pub mod task;

pub(crate) const BEFORE_FIELDS: &str = "text color size x y angle opacity scale";

pub(crate) fn needs_time(c: &Clip, op: &Value) -> bool {
    let keyed = |k: &str| c.keys.get(k).is_some_and(|v| !v.is_empty());
    op["key"] == true
        || op["values"].as_object().is_some_and(|m| {
            m.keys().any(|k| {
                keyed(k)
                    || matches!(k.as_str(), "dx" | "dy" | "pivot") && (keyed("x") || keyed("y"))
            })
        })
}

/// Search only authored, visible lines. Raw readings stay behind the
/// separate, explicitly authorized text_index tools. Never choose a match.
pub fn locate(
    p: &Project,
    args: &Value,
    allowed: impl Fn(&Clip, Option<i64>) -> bool,
) -> Result<Value> {
    locate_layers(p, args, allowed, false, false)
}

/// Only the local editor may search by an imported image's name.
pub fn locate_editor(p: &Project, args: &Value) -> Result<Value> {
    locate_layers(
        p,
        args,
        |_, _| true,
        args["graphics"] == true,
        args["context"] == true,
    )
}

fn locate_layers(
    p: &Project,
    args: &Value,
    allowed: impl Fn(&Clip, Option<i64>) -> bool,
    graphics: bool,
    context: bool,
) -> Result<Value> {
    let query = text(args, "query")?.trim().to_lowercase();
    ensure!(
        !query.is_empty() || args["all"] == true,
        "请输入要查找的文字"
    );
    let frame = args
        .get("frame")
        .map(|f| {
            f.as_i64()
                .filter(|t| (0..p.duration()).contains(t))
                .context("请检查帧号")
        })
        .transpose()?;
    let offset = args
        .get("offset")
        .map_or(Ok(0), |n| n.as_u64().context("请输入有效偏移"))? as usize;
    let mut found = p
        .clips
        .iter()
        .filter(|c| {
            let matches = if let Some(s) = c.slot.as_ref().filter(|s| s.role == "mark") {
                graphics
                    && (query.is_empty()
                        || "图形".contains(&query)
                        || s.label.to_lowercase().contains(&query)
                        || p.asset(&s.replacement)
                            .is_ok_and(|a| a.name.to_lowercase().contains(&query)))
            } else {
                c.object_kind() == "text"
                    && (c.text.to_lowercase().contains(&query)
                        || context && c.original.to_lowercase().contains(&query))
            };
            matches && allowed(c, frame) && api::objects::present(p, c, frame)
        })
        .collect::<Vec<_>>();
    found.sort_by_key(|c| (c.start, c.track));
    // The desktop playhead shortcut opens the page containing its layer.
    // Resolve within the filtered set so this cannot widen the search.
    let offset = args["focus"]
        .as_str()
        .and_then(|id| found.iter().position(|c| c.id == id))
        .map_or(offset, |i| i / 64 * 64);
    let items = found
        .iter()
        .skip(offset)
        .take(64)
        .map(|c| {
            let mut item = json!({"id":c.id,"appearanceId":c.id,"kind":c.kind,"text":c.text,
                "exact":c.text.trim().to_lowercase()==query,"range":[c.start,c.end()],
                "visits":windows(c),"editable":!p.protected(c)});
            if graphics && let Some(s) = c.slot.as_ref().filter(|s| s.role == "mark") {
                item["replacement"] = json!(s.replacement);
            }
            item
        })
        .collect::<Vec<_>>();
    let mut result = json!({"base":p.revision,"total":found.len(),"offset":offset,"items":items});
    if context {
        candidates::describe(p, args, &found, frame, &mut result)?;
    }
    Ok(result)
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    #[default]
    Appearance,
    Segment,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub id: String,
    #[serde(default)]
    pub scope: Scope,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<[i64; 2]>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub before: BTreeMap<String, Value>,
    pub values: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub(super) enum Expected {
    #[default]
    Inspect,
    Changed,
    Same,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Check {
    pub frame: i64,
    #[serde(default)]
    pub(super) expect: Expected,
    /// Normalized canvas xywh. Engine output bounds are half-open pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    area: Option<[f64; 4]>,
}

pub struct Evaluation {
    pub draft: Project,
    pub report: Value,
}

impl Evaluation {
    pub fn passed(&self) -> bool {
        self.report["ok"] == true
    }
}

fn running(stop: &AtomicBool) -> Result<()> {
    ensure!(!stop.load(Ordering::Relaxed), "已取消，保留原草稿");
    Ok(())
}

fn equal(a: &Value, b: &Value) -> bool {
    a == b
        || a.as_f64()
            .zip(b.as_f64())
            .is_some_and(|(a, b)| (a - b).abs() < 1e-8)
}

impl Target {
    // Appearance ranges are containment guards. Only a segment trims the layer.
    fn interval(&self, clip: &Clip) -> [i64; 2] {
        match self.scope {
            Scope::Appearance => [clip.start, clip.end()],
            Scope::Segment => self.range.expect("validated segment"),
        }
    }
}

impl task::Requirements {
    pub(crate) fn actions(&self) -> Vec<Value> {
        self.targets.iter().map(|t| match t.scope {
            Scope::Appearance => json!({"op":"set","id":t.id,"values":t.values}),
            Scope::Segment => json!({"op":"setTextSpan","id":t.id,"range":t.range,"text":t.values.get("text")}),
        }).collect()
    }

    fn evaluate_using(
        &self,
        p: &Project,
        provided: Option<Project>,
        candidate: Option<&[Value]>,
        stop: &AtomicBool,
        progress: impl FnMut(usize, usize),
        inspector: task::Inspector<'_>,
    ) -> Result<Evaluation> {
        running(stop)?;
        let apply = |ops: &[Value]| -> Result<(Project, api::Outcome)> {
            ensure!(ops.len() <= MAX_EDITS, "操作过多，请分批");
            for op in ops {
                if op["op"] == "setTextSpan" {
                    let id = text(op, "id")?;
                    ensure!(
                        op.as_object().is_some_and(|o| o.len() == 4)
                            && op["text"].is_string()
                            && self.targets.iter().any(|t| t.id == id
                                && matches!(t.scope, Scope::Segment)
                                && op["range"] == json!(t.range)),
                        "局部改字只能使用清单指定的文字层和时段"
                    );
                    continue;
                }
                ensure!(
                    op["op"] == "set" && op["id"].as_str().is_some_and(|s| s != "$last"),
                    "工作流候选使用明确的 set。结构修改请通过提案接口单独审阅"
                );
                safe_action(p, op)?;
                let c = p.clip(&text(op, "id")?)?;
                let fields = op["values"].as_object().context("请提供要修改的属性")?;
                if fields.keys().any(|k| {
                    matches!(
                        k.as_str(),
                        "text"
                            | "size"
                            | "font"
                            | "color"
                            | "bold"
                            | "width"
                            | "shadow"
                            | "outline"
                            | "backdrop"
                            | "align"
                    )
                }) {
                    ensure!(c.object_kind() == "text", "文字和字体只能用于可编辑文字层")
                }
                if let Some(t) = op.get("t") {
                    ensure!(t.as_i64().is_some_and(|t| c.applies(t)), "操作不在有效帧");
                }
                ensure!(
                    !needs_time(c, op) || op.get("t").is_some(),
                    "编辑已有动画或添加关键帧需要明确时间 t"
                );
            }
            api::run_checked(p, &json!({"base":p.revision,"ops":ops}), || running(stop))
        };
        let (expected, out) = apply(&self.actions())?;
        let actual = match (provided, candidate) {
            (Some(q), _) => Some(q),
            (None, Some(ops)) if !ops.is_empty() => Some(apply(ops)?.0),
            (None, Some(_)) => Some(p.clone()),
            _ => None,
        };
        let report = self.assess(
            p,
            (&expected, &out),
            actual.as_ref(),
            stop,
            progress,
            inspector,
        )?;
        Ok(Evaluation {
            draft: actual.unwrap_or(expected),
            report,
        })
    }

    fn assess(
        &self,
        p: &Project,
        (expected, out): (&Project, &api::Outcome),
        supplied: Option<&Project>,
        stop: &AtomicBool,
        progress: impl FnMut(usize, usize),
        inspector: task::Inspector<'_>,
    ) -> Result<Value> {
        let limit = self.scope;
        let actual = supplied.unwrap_or(expected);
        let mut desired = super::diff(p, expected)?;
        let mut other = supplied.map(|q| super::diff(p, q)).transpose()?;
        let resolved = segments::reduce(p, expected, expected, out, &mut desired)?;
        let pieces = match &mut other {
            Some(changes) => segments::reduce(p, expected, actual, out, changes)?,
            None => resolved,
        };
        let candidate = other.as_deref().unwrap_or(&desired);
        let mut problems = vec![];
        let planned = updates(&desired)?;
        let mut edits = BTreeMap::new();
        let mut structural = false;
        for change in candidate.iter().flat_map(|g| &g.edits) {
            if let super::Delta::Update { id, fields } = change {
                edits.insert(id.as_str(), fields);
            } else {
                structural = true
            }
        }
        if structural {
            problems.push(
                json!({"code":"unexpected_structure","label":"候选还修改了结构、时间线或版本表"}),
            )
        }
        // Patch::affected accounts for adjacent keys and repeated passages.
        // Intersect its support with the actual observations of each layer.
        let supports = out
            .effects
            .iter()
            .filter_map(|fx| {
                fx.affected.as_ref().map(|t| {
                    let id = if fx.op == "setTextSpan" {
                        &fx.before[0].id
                    } else {
                        &fx.id
                    };
                    (id.as_str(), [t.0, t.1])
                })
            })
            .collect::<BTreeMap<_, _>>();
        let wanted = self
            .targets
            .iter()
            .map(|t| t.id.as_str())
            .collect::<BTreeSet<_>>();
        let mut targets = vec![];
        let mut affected = vec![];
        for &id in edits.keys() {
            if !wanted.contains(id) {
                problems.push(
                    json!({"code":"unexpected_target","id":id,"label":"改到了目标清单之外的图层"}),
                );
            }
        }
        for t in &self.targets {
            let id = t.id.as_str();
            let expected = planned.get(id);
            let observed = edits.get(id);
            let segment = matches!(t.scope, Scope::Segment);
            let (state, fields) = match (expected, observed) {
                (_, Some(_)) if segment && !pieces.contains_key(id) => {
                    problems.push(json!({"code":"wrong_segment","id":id,"range":t.range,
                        "label":"分段与清单不符，或选中时段之外的图层属性已变化"}));
                    ("mismatch", vec![])
                }
                (None, None) => ("already", vec![]),
                (Some(_), None) => {
                    problems.push(json!({"code":"missed","id":id,"label":"这处尚未修改"}));
                    ("missed", vec![])
                }
                (a, Some(b)) => {
                    let mut bad = vec![];
                    for k in b.keys() {
                        if a.is_none_or(|m| !m.contains_key(k)) {
                            bad.push(k.clone());
                            problems.push(json!({"code":"unexpected_field","id":id,"field":k,"label":"改到了目标以外的属性"}))
                        }
                    }
                    for (k, v) in a.into_iter().flat_map(|m| m.iter()) {
                        if b.get(k).is_none_or(|other| !equal(v, other)) {
                            bad.push(k.clone());
                            problems.push(json!({"code":if b.contains_key(k){"wrong_value"}else{"missed_field"},"id":id,"field":k,"label":"属性未达到指定值"}))
                        }
                    }
                    (
                        if bad.is_empty() {
                            "matched"
                        } else {
                            "mismatch"
                        },
                        b.keys().cloned().collect(),
                    )
                }
            };
            let c = p.clip(id)?;
            let range = t.interval(c);
            let visits = crate::ranges::intersect(&windows(c), &[range]);
            let spans = if expected.is_none() {
                vec![]
            } else if let Some(range) = supports.get(id) {
                crate::ranges::intersect(&visits, &[*range])
            } else {
                visits.clone()
            };
            if expected.is_some() {
                if spans.is_empty() {
                    problems.push(json!({"code":"no_observation","id":id,"label":"无可见的跟踪时段，请先校正"}));
                }
                affected.extend_from_slice(&spans);
            }
            let mut row = json!({"id":id,"state":state,"fields":fields,"range":range,"visits":visits,"affected":spans});
            if segment {
                row["resultId"] = json!(pieces.get(id));
                row["preserved"] = json!(crate::ranges::subtract(&[[c.start, c.end()]], &[range]));
            }
            targets.push(row);
        }
        if planned.keys().any(|id| !wanted.contains(*id)) {
            problems.push(
                json!({"code":"indirect_target","label":"动作会联动清单外的目标，请先核对关联"}),
            );
        }
        if candidate.is_empty() {
            problems.push(json!({"code":"no_edits","label":"没有可提审的实际改动"}))
        }
        running(stop)?;
        let spans = crate::ranges::union(affected);
        let mut priority = vec![];
        let mut risks = vec![];
        let mut count = 0;
        let mut selected = wanted;
        let mut originals = BTreeMap::new();
        for (id, result) in &pieces {
            if id != result {
                selected.remove(id.as_str());
                selected.insert(result.as_str());
                originals.insert(result.as_str(), id.as_str());
            }
        }
        for finding in quality::selected(actual, &selected) {
            if finding.level == "info" {
                continue;
            }
            for [a, b] in finding.ranges {
                let at = a.max(limit[0]);
                let end = b.min(limit[1]);
                if at >= end {
                    continue;
                }
                count += 1;
                if risks.len() < 96 {
                    let clip = finding.clip.as_str();
                    let id = originals.get(clip).copied().unwrap_or(clip);
                    risks.push(json!({"code":finding.code,"id":id,"level":finding.level,"range":[at,end],"action":finding.action}));
                    if priority.len() < 4 && !priority.contains(&at) {
                        priority.push(at)
                    }
                }
            }
        }
        inspector.finish(
            p,
            actual,
            task::Facts {
                targets,
                spans,
                problems,
                risks,
                count,
                priority,
            },
            stop,
            progress,
        )
    }
}

fn updates<'a>(groups: &'a [Group]) -> Result<BTreeMap<&'a str, &'a BTreeMap<String, Value>>> {
    let mut result = BTreeMap::new();
    for group in groups {
        result.extend(group.updates()?)
    }
    Ok(result)
}

pub fn run(args: &[String]) -> Result<Value> {
    let arg = |n: usize| {
        args.get(n)
            .map(String::as_str)
            .context("请提供工程和工作流 JSON")
    };
    let stop = AtomicBool::new(false);
    let path = Path::new(arg(1)?);
    let p = load_project(path)?;
    let input = read_json(arg(2)?)?;
    let mut task = task::Task::parse(&input)?;
    let mut tail = args[3..].iter().filter(|x| x.as_str() != "--all-frames");
    if args[3..].iter().any(|x| x == "--all-frames") {
        task.probe_all()?;
    }
    let mut destination = None;
    let mut for_review = false;
    let mut review = None;
    let mut selected = None;
    let supplied = if arg(0)? == "workflow-check" {
        let file = tail.next().context("请提供一份提案和可选的分组列表")?;
        let proposal = Proposal::open(&p, read_json(file)?, &stop)?;
        let ids = tail
            .next()
            .filter(|x| *x != "all")
            .map(|x| x.split(',').map(str::to_owned).collect::<Vec<_>>());
        ensure!(tail.next().is_none(), "只接受一份提案和可选的分组列表");
        let q = proposal.select(&p, ids.as_deref())?;
        selected = ids;
        review = Some(proposal);
        Some(q)
    } else {
        for name in tail {
            if name == "--for-review" {
                for_review = true;
            } else if name == "--repair" {
                task.candidate = None;
            } else {
                ensure!(
                    destination.is_none() && !name.starts_with("--"),
                    "请指定一个新的 .fwp 文件"
                );
                destination = Some(Path::new(name));
            }
        }
        None
    };
    ensure!(
        !for_review || destination.is_some(),
        "--for-review 需要 workflow/2 目标和一个新的 .fwp 文件"
    );
    let mut result = task.evaluate(
        &p,
        supplied,
        None,
        &mut Renderer::default(),
        &stop,
        |_, _| {},
    )?;
    // Only an explicit handoff can persist a reviewable candidate. Keep the
    // failing exit code and risk evidence, even when a proposal was written.
    let pending = for_review && result.report["status"] == "review";
    if (result.passed() || pending) && review.is_none() {
        let intent = if pending {
            format!("待人工复核 · {}", task.requirements.intent)
                .chars()
                .take(480)
                .collect()
        } else {
            task.requirements.intent.clone()
        };
        review = Some(Proposal::compare(
            &p,
            &result.draft,
            &intent,
            Base::capture(&p, &stop)?,
        )?);
    }
    check_disk(&p, path)?;
    if let Some(d) = review {
        result.report["groups"] = json!(
            d.groups
                .iter()
                .map(|g| json!({"id":g.id,"objects":g.objects,"spans":g.spans,
                    "selected":selected.as_ref().is_none_or(|ids|ids.contains(&g.id))}))
                .collect::<Vec<_>>()
        );
        if let Some(output) = destination {
            d.save(output)?;
            result.report["file"] = json!(output);
        }
    }
    Ok(result.report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyframe_support_stops_at_the_neighbouring_keys() -> Result<()> {
        let mut p = Project::new("motion", 640, 360, 30);
        let mut c = p.title("text", "U", 0, 30);
        c.keys
            .insert("x".into(), vec![(0, 100.), (14, 112.), (29, 140.)]);
        let id = p.push(c);
        let mut op = json!({"op":"set","id":id,"values":{"x":215.}});
        assert!(needs_time(p.clip(&id)?, &op));
        op["t"] = json!(14);
        let (_, out) = api::run_checked(&p, &json!({"base":p.revision,"ops":[op]}), || Ok(()))?;
        let span = out.effects[0].affected.as_ref().unwrap();
        assert_eq!([span.0, span.1], [1, 29]);
        Ok(())
    }

    #[test]
    fn confirmed_targets_do_not_follow_later_field_membership() -> Result<()> {
        let mut p = Project::new("titles", 640, 360, 30);
        for t in [0, 20] {
            let mut c = p.title("text", "起点", t, 20);
            c.param = "shared".into();
            p.push(c);
        }
        let stop = AtomicBool::new(false);
        let targets: Vec<_> = api::objects::related(&p, &p.clips[0].id, "field")?
            .iter()
            .map(|c| json!({"id":c.id,"before":{"text":"起点"},"values":{"text":"终点"}}))
            .collect();
        let task = task::Task::parse(&json!({"schema":task::VERSION, "requirements":{
            "version":1, "source":"selection", "base":p.revision, "scope":[0,40],
            "intent":"所选字段", "targets":targets
        }}))?;
        let run = |p: &Project, draft| {
            task.evaluate(p, draft, None, &mut Renderer::default(), &stop, |_, _| {})
        };
        let mut result = run(&p, None)?;
        assert!(result.passed());
        assert_eq!(result.report["targets"].as_array().unwrap().len(), 2);
        result.draft.push(p.title("text", "多余图层", 0, 5));
        let report = run(&p, Some(result.draft))?.report;
        assert_eq!(report["targets"][0]["state"], "matched");
        assert!(
            report["issues"]
                .as_array()
                .unwrap()
                .iter()
                .any(|x| x["code"] == "unexpected_structure")
        );
        let mut added = p.title("text", "后来加入", 40, 20);
        added.param = "shared".into();
        p.push(added);
        assert_eq!(run(&p, None)?.draft.clips[2].text, "后来加入");
        p.clips[1].manual_only = true;
        assert!(run(&p, None).is_err());
        assert_eq!(p.clips[0].text, "起点");
        Ok(())
    }
}
