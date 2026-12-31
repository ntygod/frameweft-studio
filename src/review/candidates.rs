//! Read-only local search. An observed visit, an OCR reading and the user's
//! decision are different things. Never pass this report into a write path.
use super::*;
use crate::ranges::{intersect, subtract, union};

type Span = [i64; 2];

#[path = "example.rs"]
mod example;
#[path = "sequence.rs"]
mod sequence;

/// Searching the original footage is an explicit local operation. Keep it
/// separate from layer lookup in the editor and in restricted tool sessions.
pub fn local_search(p: &Project, args: &Value) -> Result<Value> {
    if args.get("example").is_some() {
        example::search(p, args)
    } else {
        locate_editor(p, args)
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Options {
    ordinal: Option<usize>,
    exclude: BTreeSet<String>,
    skip: Vec<Span>,
    anchor: Option<String>,
    budget: Option<usize>,
    probes: Vec<i64>,
}
struct Visit<'a> {
    clip: &'a Clip,
    range: Span,
    observations: Vec<Span>,
    reverse: bool,
    excluded: Option<&'static str>,
}

fn visits<'a>(
    p: &'a Project,
    found: &[&'a Clip],
    opts: &Options,
    frame: Option<i64>,
) -> Result<Vec<Visit<'a>>> {
    let anchor = opts.anchor.as_deref().map(|id| p.clip(id)).transpose()?;
    let mut out = Vec::new();
    for &clip in found {
        let ranges = windows(clip);
        for (start, end, reverse) in clip.passes() {
            let observed = intersect(&ranges, &[[start, end]]);
            let (Some(first), Some(last)) = (observed.first(), observed.last()) else {
                continue;
            };
            if frame.is_some_and(|t| !observed.iter().any(|[l, r]| *l <= t && t < *r)) {
                continue;
            }
            let range = [first[0], last[1]];
            let excluded = if opts.exclude.contains(&clip.id) {
                Some("已指定排除这个图层")
            } else if anchor.is_some_and(|a| crate::objects::excluded(a, clip)) {
                Some("用户已标为不同对象")
            } else if frame.is_some_and(|t| opts.skip.iter().any(|[a, b]| *a <= t && t < *b))
                || subtract(&observed, &opts.skip).is_empty()
            {
                Some("位于跳过的时段")
            } else {
                None
            };
            out.push(Visit {
                clip,
                range,
                observations: observed,
                reverse,
                excluded,
            });
        }
    }
    out.sort_by_key(|v| (v.range[0], v.clip.track));
    Ok(out)
}

// This search only reads catalogues the editor has already made. A missing
// or stale catalogue is unknown coverage, never evidence of absence.
fn readings(p: &Project, query: &str, frame: Option<i64>) -> Value {
    let mut observed = vec![];
    let (mut unindexed, mut stale, mut pending, mut hits, mut indexed) = (0, 0, 0, 0, 0);
    for c in p.clips.iter().filter(|c| {
        matches!(c.kind.as_str(), "video" | "image") && api::objects::present(p, c, frame)
    }) {
        if c.catalog.is_none() {
            unindexed += 1;
            continue;
        }
        let Ok(data) = crate::text_index::query(p, &c.id, "", frame) else {
            stale += 1;
            continue;
        };
        indexed += 1;
        pending += data["pendingRows"].as_array().map_or(0, Vec::len);
        for row in data["ops"].as_array().into_iter().flatten() {
            let Some(text) = row["original"].as_str() else {
                continue;
            };
            if !text.to_lowercase().contains(query) {
                continue;
            }
            hits += 1;
            if observed.len() < 64 {
                observed.push(json!({"clip":c.id,"text":text,"range":[row["start"],row["end"]],
                    "frame":row["t"],"linked":row["targetId"],"needsReview":row["needsReview"]==true}));
            }
        }
    }
    json!({"observed":observed,"indexed":indexed,"unindexed":unindexed,"outdated":stale,
        "pending":pending,"matches":hits})
}

pub(super) fn describe(
    p: &Project,
    args: &Value,
    found: &[&Clip],
    frame: Option<i64>,
    result: &mut Value,
) -> Result<()> {
    let mut opts: Options = serde_json::from_value(args.clone())?;
    let budget = opts.budget.unwrap_or(6);
    ensure!(
        budget <= 48 && opts.ordinal != Some(0),
        "出现序号从 1 开始，预览帧数可选 0–48"
    );
    ensure!(
        opts.skip
            .iter()
            .all(|&[a, b]| 0 <= a && a < b && b <= p.duration()),
        "请核对跳过的起止帧"
    );
    opts.skip = union(opts.skip);
    let query = text(args, "query")?.trim().to_lowercase();
    let mut context = readings(p, &query, frame);
    let visits = visits(p, found, &opts, frame)?;
    let mut groups = BTreeMap::<&str, Vec<Value>>::new();
    let mut starts = BTreeMap::<i64, usize>::new();
    for v in &visits {
        if v.excluded.is_none() {
            *starts.entry(v.range[0]).or_default() += 1;
        }
    }
    let order: BTreeMap<_, _> = starts
        .keys()
        .enumerate()
        .map(|(n, &t)| (t, n + 1))
        .collect();
    let page: BTreeSet<_> = result["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["id"].as_str())
        .collect();
    let mut samples = BTreeSet::new();
    let mut requested: BTreeSet<_> = opts.probes.into_iter().collect();
    ensure!(requested.len() <= budget, "追加的抽样帧数超过预算");
    let mut allowed = BTreeSet::new();
    for v in &visits {
        let c = v.clip;
        let n = order
            .get(&v.range[0])
            .copied()
            .filter(|_| v.excluded.is_none());
        let available = subtract(&v.observations, &opts.skip);
        let sample = if let Some(t) = frame {
            available
                .iter()
                .any(|[a, b]| *a <= t && t < *b)
                .then_some(t)
        } else {
            available
                .iter()
                .max_by_key(|[l, r]| r - l)
                .map(|[l, r]| l + (r - l - 1) / 2)
        };
        let (status, reason) = if let Some(reason) = v.excluded {
            ("excluded", reason)
        } else if p.protected(c) {
            ("protected", "图层或轨道仅允许手动编辑")
        } else if opts.ordinal.is_some() && n != opts.ordinal {
            ("excluded", "不在指定的出现顺序")
        } else if starts.get(&v.range[0]).is_some_and(|count| *count > 1) {
            ("review", "同一时刻有多处匹配，请确认对象")
        } else if c
            .slot
            .as_ref()
            .is_some_and(|s| s.role == "mark" && !s.replacement.is_empty())
        {
            ("review", "已有图形替换，请对照上一稿")
        } else if !c.original.is_empty() && c.text != c.original {
            ("review", "已修改过，请对照原字与上稿")
        } else if available != v.observations || v.observations.len() > 1 {
            ("review", "经过中有跳过时段或跟踪空缺")
        } else if !query.is_empty() && c.text.trim().to_lowercase() != query {
            ("review", "部分匹配，请核对上下文")
        } else {
            ("candidate", "按可见字层和时间顺序找到，待选择")
        };
        if page.contains(c.id.as_str())
            && matches!(status, "candidate" | "review")
            && let Some(t) = sample
        {
            samples.insert(t);
            for &[a, b] in &available {
                allowed.extend(
                    requested
                        .range(a..b)
                        .copied()
                        .filter(|&x| frame.is_none_or(|t| t == x)),
                );
            }
        }
        groups
            .entry(&c.id)
            .or_default()
            .push(json!({"n":n,"range":v.range,
            "observed":v.observations,"available":available,"frame":sample,"reverse":v.reverse,
            "status":status,"reason":reason}));
    }
    for row in result["items"].as_array_mut().unwrap() {
        let id = row["id"].as_str().unwrap();
        let c = p.clip(id)?;
        let events = groups.remove(id).unwrap_or_default();
        let (status, reason) = match events.as_slice() {
            [] => ("review", "此处没有可核对的观测"),
            [event] => (
                event["status"].as_str().unwrap(),
                event["reason"].as_str().unwrap(),
            ),
            _ if p.protected(c) => ("protected", "图层或轨道仅允许手动编辑"),
            _ if events.iter().all(|e| e["status"] == "excluded") => {
                ("excluded", "各次经过均已排除")
            }
            _ => ("review", "同一图层经过多次，整层修改会影响其他经过"),
        };
        row["status"] = json!(status);
        row["reason"] = json!(reason);
        row["original"] = json!(c.original);
        row["object"] = json!(c.object_id());
        row["events"] = Value::Array(events);
    }
    ensure!(allowed == requested, "追加的帧必须在候选可看的时段内");
    samples.retain(|t| !requested.contains(t));
    let extra = budget - requested.len();
    context["unplanned"] = json!(samples.len().saturating_sub(extra));
    requested.extend(samples.into_iter().take(extra));
    context["samples"] = json!(requested);
    context["budget"] = json!(budget);
    context["visits"] = json!(visits.len());
    context["order"] = json!(order.len());
    context["network"] = false.into();
    result["context"] = context;
    Ok(())
}

// Local evidence exchange for comparing the same search with a recorded
// answer. No file paths, project IDs or user text in the picture key.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Recorded {
    key: String,
    status: String,
    #[serde(default)]
    decisions: Vec<Opinion>,
    #[serde(default)]
    request_frames: Vec<i64>,
    usage: Option<Usage>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Usage {
    elapsed_ms: Option<u64>,
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    charge: Option<String>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Opinion {
    target: usize,
    verdict: String,
    reason: String,
}

#[derive(Serialize)]
struct Label {
    target: usize,
    shots: Vec<usize>,
    available: Vec<Span>,
}

/// Produce a contact sheet on explicit local request and/or check a saved
/// response. Decisions annotate observed events. They never modify the search
/// result's eligibility, let alone authorize a workflow or a project write.
pub fn evidence(
    p: &Project,
    args: &Value,
    report: &mut Value,
    sheet: Option<&Path>,
    sequence_path: Option<&Path>,
    answer: Option<Value>,
) -> Result<()> {
    use crate::scenes::{Shot, board};
    let frames: Vec<i64> = serde_json::from_value(report["context"]["samples"].clone())?;
    let mut targets = vec![];
    let mut labels = vec![];
    for row in report["items"].as_array().unwrap() {
        for (i, event) in row["events"].as_array().unwrap().iter().enumerate() {
            if !matches!(event["status"].as_str(), Some("candidate" | "review")) {
                continue;
            }
            let ranges: Vec<Span> = serde_json::from_value(event["available"].clone())?;
            let shots = frames
                .iter()
                .enumerate()
                .filter(|(_, t)| ranges.iter().any(|[a, b]| a <= *t && *t < b))
                .map(|(n, _)| n + 1)
                .collect::<Vec<_>>();
            if shots.is_empty() {
                continue;
            }
            let target = labels.len() + 1;
            labels.push(Label {
                target,
                shots,
                available: ranges,
            });
            targets.push(json!({"target":target,"id":row["id"],"event":i}));
        }
    }
    let mut parent = args.clone();
    let motion = parent.as_object_mut().unwrap().remove("motion");
    let scope = (&p.revision, &parent, &frames, &labels, &targets);
    let mut key = if let Some(sample) = report["context"].get("example") {
        super::super::object_hash(&(scope, sample, &report["items"]))?
    } else {
        super::super::object_hash(&scope)?
    };
    let sequence = if let Some(data) = motion {
        ensure!(sheet.is_none(), "要查看拼图请使用原始样例请求");
        let c = sequence::source(p, report)?;
        let plan = sequence::Sequence::plan(p, c, &data, &key, &labels)?;
        key = super::super::object_hash(&(&key, &plan))?;
        Some((plan, c))
    } else {
        ensure!(
            sequence_path.is_none(),
            "请先检索原片样例，再用 motion 指定目标、时段和裁切范围"
        );
        None
    };
    let mut evidence = json!({"packet":{"key":key,"frames":frames,"targets":labels},
        "bindings":targets,"pending":targets.len(),"network":false});
    if let Some(data) = answer {
        let reply: Recorded = serde_json::from_value(data)?;
        ensure!(
            reply.key == key,
            "录制的建议不属于本次查找，请检查工程和抽样条件"
        );
        ensure!(
            reply.status == "ok"
                || (matches!(
                    reply.status.as_str(),
                    "timeout" | "offline" | "budget" | "declined"
                ) && reply.decisions.is_empty()
                    && reply.request_frames.is_empty()),
            "未完成的响应不能夹带建议"
        );
        let mut seen = BTreeSet::new();
        for op in &reply.decisions {
            ensure!(
                (1..=targets.len()).contains(&op.target)
                    && seen.insert(op.target)
                    && matches!(op.verdict.as_str(), "include" | "exclude" | "unsure"),
                "只可对已给出的目标各建议一次"
            );
        }
        // A request for another frame is not a grant to render that frame.
        // Re-enter it as a probe to spend the user's next local budget.
        for &t in &reply.request_frames {
            ensure!(
                args["frame"].as_i64().is_none_or(|f| f == t)
                    && labels
                        .iter()
                        .any(|s| s.available.iter().any(|&[a, b]| a <= t && t < b)),
                "追加帧不在已有候选可看的时段内"
            );
        }
        evidence["pending"] = json!(
            targets.len()
                - reply
                    .decisions
                    .iter()
                    .filter(|d| d.verdict != "unsure")
                    .count()
        );
        evidence["recording"] = json!(reply);
    }
    if let Some(path) = sheet {
        let shots = frames
            .iter()
            .enumerate()
            .map(|(n, &t)| Shot {
                n: n + 1,
                start: t,
                end: t + 1,
                t,
                movement: 0.,
                split: false,
            })
            .collect::<Vec<_>>();
        let image = if report["context"].get("example").is_some() {
            example::board(p, report)?
        } else {
            board(p, &shots)?
        };
        let bytes = crate::media::jpeg(&image, 90)?;
        super::super::write_new(path, &bytes, "jpg")?;
        evidence["sheet"] = json!({"frames":shots.len(),"width":image.width(),"height":image.height(),"bytes":bytes.len()});
    }
    if let Some((plan, c)) = sequence {
        if let Some(path) = sequence_path {
            evidence["sequence"] = plan.render(p, c, path)?;
        }
        evidence["packet"]["sequence"] = json!(plan);
    }
    report["evidence"] = evidence;
    Ok(())
}
