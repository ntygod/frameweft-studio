//! Text and graphic review. The host freezes requirements before
//! planning. Only the proposed IDs/operations can be retried by a tool.
use super::*;
use crate::ranges::{self, Span};
use std::time::Instant;

pub const VERSION: &str = "frameweft.workflow/2";

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Task {
    pub schema: String,
    pub requirements: Requirements,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate: Option<Candidate>,
    #[serde(default = "default_budget")]
    pub budget: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub probes: Vec<i64>,
}
fn default_budget() -> usize {
    12
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Requirements {
    pub version: u32,
    pub base: String,
    pub intent: String,
    pub scope: Span,
    pub source: Source,
    pub targets: Vec<Target>,
    #[serde(default)]
    pub preserve: Vec<String>,
    #[serde(default)]
    pub exclude: Vec<String>,
    #[serde(default)]
    pub uncertain: Vec<String>,
    #[serde(default)]
    pub checks: Vec<Check>,
    #[serde(default)]
    pub foreground: Vec<Guard>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search: Option<Search>,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Selection,
    List,
    Search,
    Inferred,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Search {
    pub query: String,
    pub analyzed: Vec<Span>,
    #[serde(default)]
    pub unread: Vec<Span>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Guard {
    pub id: String,
    pub range: Span,
    pub area: [f64; 4],
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Candidate {
    pub targets: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ops: Option<Vec<Value>>,
}

fn inside([a, b]: Span, [l, r]: Span) -> bool {
    l <= a && a < b && b <= r
}
fn contains([a, b]: Span, t: i64) -> bool {
    (a..b).contains(&t)
}

impl Task {
    pub fn parse(v: &Value) -> Result<Self> {
        let task: Self = serde_json::from_value(v.clone())
            .context("请检查 workflow/2 的要求清单、候选和抽查设置")?;
        ensure!(task.schema == VERSION, "不支持的核对版本");
        Ok(task)
    }

    /// Exhaustive review is the ordinary probe path with every frame
    /// requested. It never expands a task or changes its requirement key.
    pub fn probe_all(&mut self) -> Result<()> {
        let [a, b] = self.requirements.scope;
        ensure!(
            a >= 0 && a < b && b - a <= 512,
            "逐帧核对一次最多 512 帧。请缩短任务范围，或用 audit --range 比较长片"
        );
        ensure!(
            self.probes.len() <= 512 && self.probes.iter().all(|&t| a <= t && t < b),
            "原有补查帧超出任务范围或预算"
        );
        self.probes = (a..b).collect();
        Ok(())
    }

    pub fn key(&self) -> Result<String> {
        super::super::object_hash(&self.requirements)
    }

    /// Resolve an explicit appearance list once. Expanding an object or field
    /// after this point would change the authority of a saved task.
    pub fn validate(&self, p: &Project, grant: Option<Span>) -> Result<()> {
        let r = &self.requirements;
        let window = grant.unwrap_or([0, p.duration()]);
        ensure!(
            r.version > 0 && inside(r.scope, window),
            "请核对任务版本与授权范围"
        );
        ensure!(
            (1..=512).contains(&self.budget)
                && self.probes.len() <= 512
                && self.probes.iter().all(|&t| contains(r.scope, t)),
            "请限定补查帧和核对预算"
        );
        ensure!(r.base == p.revision, "工程修订已变，请重新定位");
        ensure!(
            !r.intent.trim().is_empty()
                && r.intent.chars().count() <= 480
                && !r.intent.contains('\0'),
            "请输入 1–480 字的目标"
        );
        ensure!(
            (1..=MAX_EDITS).contains(&r.targets.len()) && r.checks.len() <= 48,
            "一次可核对 1–512 个目标和至多 48 帧"
        );
        for check in &r.checks {
            ensure!(
                contains(r.scope, check.frame) && check.area.is_none_or(valid_rect),
                "检查帧或画布区域超出范围"
            );
        }
        let mut members = BTreeSet::new();
        let mut images = BTreeSet::new();
        for t in &r.targets {
            ensure!(
                t.id != "$last" && t.values.len() == 1,
                "请明确每个目标的图层和要修改的内容"
            );
            ensure!(
                members.insert(t.id.as_str()),
                "多个目标指向了同一处，请合并目标值"
            );
            let c = p.clip(&t.id)?;
            ensure!(!p.protected(c), "目标含只允许手工修改的图层");
            let full = [c.start, c.end()];
            ensure!(inside(full, r.scope), "任务范围须包含完整图层");
            for (name, value) in &t.before {
                ensure!(
                    properties::reviewable(name)
                        && properties::read(c, name).is_some_and(|v| equal(&v, value)),
                    "目标的当前值与 before 不一致，请重新定位"
                );
            }
            if matches!(t.scope, Scope::Segment) {
                let range = t.range.context("局部改字需要明确的时间线范围")?;
                ensure!(
                    inside(range, full) && range != full,
                    "局部时段须在层内，整层修改请用本次出现"
                );
                ensure!(grant.is_none(), "时段授权不允许拆分图层");
                ensure!(
                    t.values
                        .get("text")
                        .and_then(Value::as_str)
                        .is_some_and(|s| s != c.text),
                    "局部改字需指定不同的新文字"
                );
            } else if let Some(range) = t.range {
                ensure!(
                    inside(range, r.scope) && inside(full, range),
                    "目标不完全位于指定区间。只改部分文字请选用 segment"
                );
            }
            if let Some(id) = t.values.get("replacement").and_then(Value::as_str) {
                ensure!(grant.is_none(), "时段授权不能读取或替换素材");
                let slot = c
                    .slot
                    .as_ref()
                    .filter(|s| s.role == "mark" && !s.suppressed)
                    .context("请在未移除的图形槽位上指定替换图片")?;
                for key in [slot.replacement.as_str(), id] {
                    if key.is_empty() || !images.insert(key) {
                        continue;
                    }
                    let a = p.asset(key).context("请先将目标图片导入工程")?;
                    ensure!(
                        a.kind == "image" && !a.preview && !a.digest.is_empty(),
                        "换图核对需要工程内已登记内容指纹的原始图片"
                    );
                    ensure!(
                        crate::memo::file(&a.path, || Ok(()))? == a.digest,
                        "图片内容已变化，请重新定位并确认要求"
                    );
                }
            } else {
                ensure!(
                    t.values.get("text").is_some_and(Value::is_string) && c.object_kind() == "text",
                    "请在文字层指定 text，图形层指定 replacement"
                );
            }
        }
        for id in r.preserve.iter().chain(&r.exclude) {
            let c = p.clip(id)?;
            ensure!(
                !members.contains(id.as_str()) && inside([c.start, c.end()], r.scope),
                "保留或排除项与目标冲突，或超出范围"
            );
        }
        ensure!(r.foreground.len() <= 48, "请分批确认保护区");
        for g in &r.foreground {
            let c = p.clip(&g.id)?;
            ensure!(
                (members.contains(g.id.as_str()) || r.preserve.contains(&g.id))
                    && inside(g.range, [c.start, c.end()])
                    && inside(g.range, r.scope)
                    && valid_rect(g.area),
                "请核对前景保护范围"
            );
        }
        if let Some(search) = &r.search {
            ensure!(grant.is_none(), "局部授权不能使用全片检索信息");
            ensure!(
                !search.query.trim().is_empty()
                    && search
                        .analyzed
                        .iter()
                        .chain(&search.unread)
                        .all(|&s| inside(s, r.scope)),
                "请核对查找词与已查时段"
            );
        }
        ensure!(
            r.source != Source::Search || r.search.is_some(),
            "按范围查找时请记录查询及覆盖区间"
        );
        if let Some(c) = &self.candidate {
            ensure!(
                c.targets.len() <= MAX_EDITS
                    && c.targets.iter().collect::<BTreeSet<_>>().len() == c.targets.len(),
                "请合并重复的计划目标"
            );
            // Candidate operations must never widen the authorized timeline.
            for op in c.ops.iter().flatten() {
                let target = p.clip(&text(op, "id")?)?;
                ensure!(
                    inside([target.start, target.end()], r.scope),
                    "候选超出任务范围"
                );
            }
        }
        Ok(())
    }

    pub fn evaluate(
        &self,
        p: &Project,
        provided: Option<Project>,
        grant: Option<Span>,
        draw: &mut Renderer,
        stop: &AtomicBool,
        progress: impl FnMut(usize, usize),
    ) -> Result<Evaluation> {
        self.validate(p, grant)?;
        let ops = self.candidate.as_ref().map(|c| {
            if let Some(ops) = &c.ops {
                return ops.clone();
            }
            let ids = c
                .targets
                .iter()
                .map(String::as_str)
                .collect::<BTreeSet<_>>();
            self.requirements
                .actions()
                .into_iter()
                .filter(|op| ids.contains(op["id"].as_str().unwrap()))
                .collect()
        });
        self.requirements.evaluate_using(
            p,
            provided,
            ops.as_deref(),
            stop,
            progress,
            Inspector {
                task: self,
                draw,
                restricted: grant.is_some(),
            },
        )
    }
}

pub(super) struct Inspector<'a> {
    task: &'a Task,
    draw: &'a mut Renderer,
    restricted: bool,
}

/// The same task document is used by the CLI, clients and desktop.
/// A time-limited MCP grant exposes only whole, visible text appearances.
pub fn schema(limited: bool) -> Value {
    let mut schema: Value =
        serde_json::from_str(include_str!("workflow.schema.json")).expect("built-in task schema");
    if limited {
        let r = &mut schema["properties"]["requirements"]["properties"];
        r.as_object_mut().unwrap().remove("search");
        r["source"]["enum"] = json!(["selection", "list", "inferred"]);
        let row = &mut r["targets"]["items"];
        row.as_object_mut().unwrap().remove("if");
        row.as_object_mut().unwrap().remove("then");
        let fields = &mut row["properties"];
        fields["scope"]["enum"] = json!(["appearance"]);
        fields["range"]["description"] =
            json!("Containment guard [start,end) for the whole layer. Does not trim.");
        fields["before"]["propertyNames"] =
            json!({"enum":BEFORE_FIELDS.split_ascii_whitespace().collect::<Vec<_>>()});
        fields["values"] = fields["values"]["oneOf"][0].take();
        let op = &mut schema["properties"]["candidate"]["properties"]["ops"]["items"];
        *op = op["oneOf"][0].take();
        op["properties"]["values"]["propertyNames"] =
            json!({"enum":properties::RANGE_FIELDS.split_ascii_whitespace().collect::<Vec<_>>()});
    }
    schema
}

pub(super) struct Facts {
    pub targets: Vec<Value>,
    pub spans: Vec<Span>,
    pub problems: Vec<Value>,
    pub risks: Vec<Value>,
    pub count: usize,
    pub priority: Vec<i64>,
}

struct Line {
    portions: Vec<Span>,
    covered: Vec<Span>,
    proofs: Vec<crate::audit::TextProof>,
}

fn flag(code: &str, id: &str, range: Span, label: &str) -> Value {
    json!({"code":code,"id":id,"range":range,"label":label,"action":"inspect","level":"review"})
}

impl Inspector<'_> {
    pub(super) fn finish(
        self,
        p: &Project,
        actual: &Project,
        facts: Facts,
        stop: &AtomicBool,
        mut progress: impl FnMut(usize, usize),
    ) -> Result<Value> {
        let start = Instant::now();
        let task = self.task;
        let r = &task.requirements;
        let Facts {
            mut targets,
            spans,
            mut problems,
            mut risks,
            count,
            priority,
        } = facts;
        let omitted = count - risks.len();
        let wanted = r
            .targets
            .iter()
            .map(|t| t.id.as_str())
            .collect::<BTreeSet<_>>();
        let planned = task.candidate.as_ref().map_or_else(
            || wanted.clone(),
            |c| c.targets.iter().map(String::as_str).collect(),
        );
        if planned.difference(&wanted).next().is_some() {
            problems.push(json!({"code":"unrequested_plan","label":"计划包含要求之外的目标"}));
        }
        if r.source == Source::Inferred || !r.uncertain.is_empty() {
            risks.push(flag(
                "unconfirmed_scope",
                "",
                r.scope,
                "请核对从说明推断的目标和仍有歧义的内容",
            ));
        }
        if let Some(s) = &r.search {
            let covered = ranges::subtract(
                &ranges::union(s.analyzed.clone()),
                &ranges::union(s.unread.clone()),
            );
            for gap in ranges::subtract(&[r.scope], &covered) {
                risks.push(flag("unsearched", "", gap, "尚未查找或没有可用的识读结果"));
            }
            let query = s.query.trim().to_lowercase();
            for c in &p.clips {
                if c.object_kind() == "text"
                    && c.start < r.scope[1]
                    && c.end() > r.scope[0]
                    && c.text.to_lowercase().contains(&query)
                    && !wanted.contains(c.id.as_str())
                    && !r.exclude.contains(&c.id)
                    && !r.preserve.contains(&c.id)
                {
                    risks.push(flag(
                        "unresolved_match",
                        &c.id,
                        [c.start.max(r.scope[0]), c.end().min(r.scope[1])],
                        "找到同名文字，请明确修改或排除",
                    ));
                }
            }
        }
        let mut lines = Vec::new();
        let mut schedule = Vec::new();
        let mut edges = Vec::new();
        let mut forced = r.checks.iter().map(|c| c.frame).collect::<BTreeSet<_>>();
        // Union is useful for splitting visits, but adjacent or nested guards
        // can protect different pixels. Every original rule keeps its edges,
        // including those of a target deferred or already accepted by the user.
        for g in &r.foreground {
            let clip = p.clip(&g.id)?;
            let [a, b] = g.range;
            for at in [a - 1, a, b - 1, b] {
                if contains([clip.start, clip.end()], at) && contains(r.scope, at) {
                    forced.insert(at);
                }
            }
        }
        for (t, row) in r.targets.iter().zip(&mut targets) {
            let id = t.id.as_str();
            let range = t.interval(p.clip(id)?);
            let visits = crate::objects::coverage(p, id, range)?;
            if matches!(t.scope, Scope::Segment) {
                let [a, b] = range;
                for at in [a - 1, b, a, b - 1] {
                    if contains(r.scope, at) && edges.last() != Some(&(id, at)) {
                        edges.push((id, at));
                    }
                }
            }
            let affected = serde_json::from_value::<Vec<Span>>(row["affected"].clone())?;
            let mut portions = Vec::new();
            let covered = ranges::union(
                r.foreground
                    .iter()
                    .filter(|g| g.id == id)
                    .map(|g| g.range)
                    .collect(),
            );
            for visit in visits.visits {
                for segment in ranges::intersect(&[visit.range], &affected) {
                    portions.extend(ranges::subtract(&[segment], &covered));
                    portions.extend(ranges::intersect(&[segment], &covered));
                }
            }
            portions.sort_unstable();
            row["gaps"] = json!(&visits.gaps);
            row["planned"] = json!(planned.contains(id));
            row["source"] = json!(r.source);
            row["kind"] = json!(if t.values.contains_key("replacement") {
                "graphic"
            } else {
                "text"
            });
            if !planned.contains(id) {
                let at = r
                    .checks
                    .iter()
                    .find(|c| c.expect == Expected::Changed && contains(range, c.frame))
                    .map_or(range[0] + (range[1] - range[0] - 1) / 2, |q| q.frame);
                problems.retain(|q| q["id"] != id || q["code"] != "missed");
                problems.push(json!({"code":"missing_plan","id":id,"frame":at,"range":range,"label":"尚未加入计划"}));
            }
            if row["state"] == "matched" {
                for gap in visits.gaps {
                    risks.push(flag(
                        "observation_gap",
                        id,
                        gap,
                        "这段缺少有效观测，请核对范围",
                    ));
                }
            }
            schedule.push(portions.clone());
            lines.push(Line {
                portions,
                covered,
                proofs: vec![],
            });
        }
        let explicit = forced.into_iter().collect::<Vec<_>>();
        let mut frames = audit::sample_visits(&schedule, &explicit, task.budget)
            .into_iter()
            .collect::<BTreeSet<_>>();
        for t in edges
            .iter()
            .map(|(_, t)| *t)
            .chain(priority)
            .chain(spans.iter().flat_map(|&[a, b]| [a - 1, b]))
        {
            if frames.len() >= task.budget {
                break;
            }
            if contains(r.scope, t) {
                frames.insert(t);
            }
        }
        // A request to inspect one more frame must not evict an automatic
        // observation, especially an occlusion found on a previous pass.
        frames.extend(task.probes.iter().copied());
        for (id, at) in edges {
            if !frames.contains(&at) {
                risks.push(flag(
                    "unchecked_boundary",
                    id,
                    [at, at + 1],
                    "局部改字的边界尚未抽查，请增加预算或补查这一帧",
                ));
            }
        }
        let mut samples = vec![];
        let mut comparisons = 0;
        let mut reused = 0;
        let mut guards = Vec::new();
        for (n, &frame) in frames.iter().enumerate() {
            running(stop)?;
            progress(n, frames.len());
            let mut rules = r
                .checks
                .iter()
                .filter(|c| c.frame == frame)
                .cloned()
                .collect::<Vec<_>>();
            if rules.is_empty() {
                rules.push(Check {
                    frame,
                    expect: Expected::Inspect,
                    area: None,
                });
            }
            let active = r
                .foreground
                .iter()
                .filter(|g| contains(g.range, frame))
                .collect::<Vec<_>>();
            let areas = rules
                .iter()
                .map(|c| c.area)
                .chain(active.iter().map(|g| Some(g.area)))
                .collect::<Vec<_>>();
            let slots = lines
                .iter()
                .enumerate()
                .filter_map(|(i, line)| {
                    line.portions
                        .iter()
                        .any(|&s| contains(s, frame))
                        .then_some(i)
                })
                .collect::<Vec<_>>();
            let ids = slots
                .iter()
                .map(|&i| {
                    let id = r.targets[i].id.as_str();
                    (id, targets[i]["resultId"].as_str().unwrap_or(id))
                })
                .collect::<Vec<_>>();
            let seen = audit::inspect_text_pairs(p, actual, frame, self.draw, &areas, &ids, stop)
                .context("无法合成核对画面，请检查原件")?;
            reused += usize::from(seen.reused);
            comparisons += seen.comparisons;
            for (i, proof) in slots.into_iter().zip(seen.targets) {
                lines[i].proofs.push(proof);
            }
            for (i, g) in active.iter().enumerate() {
                let part = seen.within.get(rules.len() + i);
                if part.is_none_or(|d| d.pixels != 0) {
                    problems.push(json!({"code":"foreground_changed","id":g.id,"frame":frame,
                        "label":"前景变化或无法比较，请还原受保护的画面"}));
                }
                guards.push(json!({"frame":frame,"id":g.id,"area":g.area,"within":part}));
            }
            let covered = spans.iter().any(|&s| contains(s, frame));
            for (check, mut delta) in rules.iter().zip(seen.deltas) {
                let mut codes = vec![];
                let px = delta["pixels"].as_u64();
                if px.is_none() {
                    codes.push(("incomparable", "画面无法比较"));
                }
                if px == Some(0) && check.expect == Expected::Changed {
                    codes.push(("missing_pixels", "指定帧未见变化"));
                }
                if px.is_some_and(|x| x > 0) && (!covered || check.expect == Expected::Same) {
                    codes.push(("unexpected_pixels", "应保留的画面出现变化"));
                }
                if delta["outside"].as_u64().is_some_and(|x| x > 0) {
                    codes.push(("outside_area", "允许范围外出现变化"));
                }
                for (code, label) in &codes {
                    problems.push(json!({"code":code,"label":label,"frame":frame}));
                }
                delta["codes"] = json!(codes.iter().map(|x| x.0).collect::<Vec<_>>());
                delta["expected"] = json!(check.expect);
                delta["inTarget"] = json!(covered);
                samples.push(delta);
            }
        }
        running(stop)?;
        for ((row, t), line) in targets.iter_mut().zip(&r.targets).zip(lines) {
            let mut coverage = vec![];
            let mut missing = vec![];
            let mut visible = false;
            let id = &t.id;
            let matched = row["state"] == "matched";
            for part in line.portions {
                let probes = line
                    .proofs
                    .iter()
                    .filter(|x| contains(part, x.frame))
                    .collect::<Vec<_>>();
                let protected = line.covered.iter().any(|&s| contains(s, part[0]));
                let checked = probes
                    .iter()
                    .map(|x| [x.frame, x.frame + 1])
                    .collect::<Vec<_>>();
                let untested = ranges::subtract(&[part], &checked);
                let state = if probes.is_empty() {
                    missing.push(part);
                    if matched {
                        risks.push(flag("unsampled", id, part, "这段尚未抽查，继续核对"));
                    }
                    "unsampled"
                } else if protected {
                    "preserve"
                } else {
                    let mut state = "changed";
                    for proof in probes {
                        let at = [proof.frame, proof.frame + 1];
                        if proof.pixels.is_none() {
                            state = "unknown";
                            if matched {
                                risks.push(flag(
                                    "unattributed",
                                    id,
                                    at,
                                    "联动或缺少独立证据，请查看画面",
                                ));
                            }
                        } else if proof.pixels == Some(0) {
                            state = "unseen";
                            if matched {
                                risks.push(flag(
                                    "no_contribution",
                                    id,
                                    at,
                                    "未见独立变化，请核对遮挡或补查露出时刻",
                                ));
                            }
                        } else {
                            visible = true;
                        }
                    }
                    state
                };
                coverage.push(json!({"range":part,"state":state,"checked":checked.iter().map(|s|s[0]).collect::<Vec<_>>(),"untested":untested}));
            }
            if matched && !visible && coverage.iter().all(|s| s["state"] == "preserve") {
                risks.push(flag(
                    "never_exposed",
                    id,
                    t.interval(p.clip(id)?),
                    "目标没有可核实的露出画面",
                ));
            }
            row["sampleCount"] = json!(line.proofs.len());
            row["coverage"] = json!(coverage);
            row["unchecked"] = json!(missing);
            row["proofs"] = json!(line.proofs);
            row["quality"] = json!("human_review");
        }
        let status = if !problems.is_empty() {
            "blocked"
        } else if !risks.is_empty() || omitted > 0 {
            "review"
        } else {
            "ready"
        };
        let partial = task.candidate.is_none()
            && omitted == 0
            && risks.is_empty()
            && targets.iter().any(|x| x["state"] == "missed")
            && targets.iter().any(|x| x["state"] == "matched")
            && problems.iter().all(|x| {
                x["code"] == "missed"
                    || x["code"] == "missing_pixels"
                        && x["frame"].as_i64().is_some_and(|at| {
                            targets.iter().any(|t| {
                                t["state"] == "missed"
                                    && t["range"][0].as_i64().unwrap() <= at
                                    && at < t["range"][1].as_i64().unwrap()
                            })
                        })
            });
        let examined = frames.iter().map(|&t| [t, t + 1]).collect::<Vec<_>>();
        let untested = ranges::subtract(&[r.scope], &examined);
        let mut report = json!({"schema":VERSION,"ok":status=="ready","status":status,
            "base":r.base,"version":r.version,"scope":r.scope,"source":r.source,"canAcceptSelection":partial,
            "targets":targets,"spans":spans,"issues":problems,"risks":risks,"riskCount":risks.len()+omitted,
            "samples":samples,"protected":guards,"sampling":"per_visit","uniqueFrames":frames.len(),
            "scopeCoverage":{"total":r.scope[1]-r.scope[0],"checked":frames.len(),
                "complete":untested.is_empty(),"untested":untested},
            "ruleCount":samples.len()+guards.len(),"budget":task.budget,"quality":"human_review",
            "cost":{"comparisons":comparisons,"reusedFrames":reused,"elapsedMs":start.elapsed().as_millis()}});
        // Only host-owned requirements are ever replayed. No candidate can
        // weaken the independent assertions by deleting its own operations.
        if !self.restricted {
            let mut replay = task.clone();
            replay.candidate = None;
            report["task"] = json!(replay);
            report["requirementKey"] = json!(task.key()?);
            report["intent"] = json!(r.intent);
        }
        Ok(report)
    }
}
