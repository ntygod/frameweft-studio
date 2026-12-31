//! Local, two-project handoff. A match is an observation, never an edit.
//! Recompute it from the bound sources. Keep the human answers in a separate
//! file so that retries can replace only a failed row.
use super::*;
use crate::{multilingual::transfer, pick, review};
mod artwork;
mod cache;
mod continue_cut;
mod overlay;
mod rebuild;
mod report;
pub use artwork::Layout;
use std::sync::atomic::{AtomicBool, Ordering};
type Range = [i64; 2];
type BoxUv = [f64; 4];
pub const SCHEMA: &str = "frameweft.recut/1";

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    #[default]
    Pending,
    Inherit,
    Keep,
    Skip,
    Reject,
    /// Write the old primary line and its one caption to a plane the editor
    /// rebuilt on the new cut (`existing`). Never part of a batch.
    Design,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Decision {
    pub action: Action,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub candidate: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub range: Option<Range>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rect: Option<BoxUv>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub existing: Option<String>,
    /// Only for `design`. Defaults to the old plane-relative positions.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout: Option<Layout>,
    /// Rewrap a newly inherited title without changing the underlying text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub balance_lines: Option<u8>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Template {
    pub old_range: Range,
    pub recipe: Recipe,
    #[serde(default)]
    pub words: BTreeMap<usize, String>,
    #[serde(default)]
    pub media: BTreeMap<usize, String>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Request {
    pub schema: String,
    pub origin: String,
    pub base: String,
    pub source_id: String,
    pub target_id: String,
    pub key: String,
    pub decisions: BTreeMap<String, Decision>,
    pub templates: Vec<Template>,
    pub language: transfer::Options,
    pub link_images: bool,
    pub relations: bool,
    pub neighbors: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Shot {
    old_range: Option<Range>,
    new_range: Option<Range>,
    old_uv_to_new_uv: Option<[f64; 9]>,
    status: String,
    score: Option<f64>,
    margin: Option<f64>,
    appearance_score: Option<f64>,
    motion_agreement: Option<f64>,
    registered: bool,
    time_status: String,
    time_pairs: Vec<Range>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    candidates: Vec<Shot>,
}

pub struct Survey {
    source: String,
    target: String,
    key: String,
    shots: Vec<Shot>,
    cache: cache::Cache,
}

fn root<'a>(p: &'a Project, id: &str) -> Result<&'a Clip> {
    let mut clips = p
        .clips
        .iter()
        .filter(|c| c.kind == "video" && (id.is_empty() || c.id == id));
    let c = clips.next().context("请指定视频原片")?;
    ensure!(clips.next().is_none(), "有多条原片，请先选定对应的一条视频");
    Ok(c)
}
fn contains([a, b]: Range, [l, r]: Range) -> bool {
    a <= l && l < r && r <= b
}
fn span(c: &Clip) -> Range {
    [c.start, c.end()]
}
fn overlaps([a, b]: Range, [l, r]: Range) -> i64 {
    (r.min(b) - l.max(a)).max(0)
}
fn anchor(c: &Clip) -> i64 {
    if let Some(plane) = &c.plane
        && let t = c.timeline(plane.base)
        && c.applies(t)
    {
        return t;
    }
    if let Some(t) = &c.type_track
        && let Some(k) = t.iter().find(|v| v.key && c.active(c.timeline(v.f)))
    {
        return c.timeline(k.f);
    }
    let mid = c.start + (c.len - 1) / 2;
    if !c.coverage.is_empty() && !c.applies(mid) {
        return c
            .observed_ranges()
            .into_iter()
            .map(|[a, b]| mid.clamp(a, b - 1))
            .min_by_key(|f| f.abs_diff(mid))
            .unwrap_or(mid);
    }
    mid
}
fn binding(
    old: &Project,
    p: &Project,
    source: &str,
    target: &str,
    mut check: impl FnMut() -> Result<()>,
) -> Result<String> {
    let a = old.clip(source)?;
    let b = p.clip(target)?;
    review::object_hash(&(
        review::document(old)?,
        review::document(p)?,
        source,
        target,
        crate::memo::visual(old, a, &mut check)?,
        crate::memo::visual(p, b, &mut check)?,
    ))
}

pub fn survey(
    old: &Project,
    p: &Project,
    request: &Request,
    mut progress: impl FnMut(f64) -> Result<()>,
) -> Result<Survey> {
    let a = root(old, &request.source_id)?;
    let b = root(p, &request.target_id)?;
    let key = binding(old, p, &a.id, &b.id, || progress(0.))?;
    if !request.key.is_empty() {
        ensure!(
            key == request.key && request.base == p.revision && request.origin == old.revision,
            "旧片、新片或素材已变化，请重新核对对应关系"
        );
    }
    progress(0.02)?;
    let mut data = crate::migration::compare(old, &a.id, p, &b.id, |f| progress(0.02 + f * 0.98))?;
    let shots = serde_json::from_value(data["shots"].take()).context("无法读取镜头对应")?;
    Ok(Survey {
        source: a.id.clone(),
        target: b.id.clone(),
        key,
        shots,
        cache: cache::Cache::default(),
    })
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Item {
    id: String,
    kind: String,
    label: String,
    text: Option<String>,
    object_kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    field: Option<String>,
    object_id: Option<String>,
    bind_only: bool,
    projected: bool,
    preserve: bool,
    original: Option<String>,
    old_range: Range,
    old_at: i64,
    old_rect: Option<BoxUv>,
    #[serde(skip_serializing_if = "Option::is_none")]
    graphic: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    recovery: Option<overlay::Recovery>,
    #[serde(skip_serializing_if = "Option::is_none")]
    design: Option<artwork::Offer>,
    locales: Vec<String>,
    shot: Option<usize>,
    options: Vec<Shot>,
    status: String,
    range: Option<Range>,
    at: Option<i64>,
    rect: Option<BoxUv>,
    detail: String,
}

fn time(slot: &Shot, source: Range, at: i64, edges: bool) -> Option<i64> {
    let [a, b] = source;
    let [l, r] = slot.new_range?;
    if b <= a || r <= l || !(a..=b).contains(&at) {
        return None;
    }
    if !edges && let Some(&[_, frame]) = slot.time_pairs.iter().find(|pair| pair[0] == at) {
        return Some(frame);
    }
    if slot.time_status != "aligned" {
        return None;
    }
    let dt = (at - a) as f64 * (r - l) as f64 / (b - a) as f64;
    Some((l + dt.round() as i64).min(if edges { r } else { r - 1 }))
}

impl Survey {
    pub fn target_id(&self) -> &str {
        &self.target
    }
    fn item(
        &self,
        source: Option<&Clip>,
        key: String,
        range: Range,
        label: String,
        old: &Project,
        answer: &Decision,
    ) -> Result<Item> {
        let old_at = source.map(anchor).unwrap_or((range[0] + range[1] - 1) / 2);
        let old_rect = source
            .filter(|c| matches!(c.kind.as_str(), "patch" | "cutout"))
            .map(|c| c.region(old_at));
        let mut row = Item {
            id: key,
            kind: source.map_or("steps", |c| c.kind.as_str()).into(),
            label,
            text: source
                .filter(|c| c.object_kind() == "text")
                .map(|c| c.text.clone()),
            object_kind: source.map(|c| c.object_kind().to_owned()),
            field: source
                .filter(|c| c.kind == "patch" && !c.param.is_empty())
                .map(|c| c.param.clone()),
            object_id: source
                .filter(|c| !c.object_id.is_empty())
                .map(|c| c.object_id.clone()),
            bind_only: source.is_some_and(|c| {
                c.shield.is_some()
                    || c.kind == "cutout" && graphic_mode(c).is_none()
                    || c.plane.is_some() && !crate::migration::supports_plane(c)
                    || c.kind == "patch" && c.object_kind() != "text" && !rebuild::mark(c)
            }),
            projected: source.is_some_and(crate::migration::supports_plane),
            preserve: source
                .is_some_and(|c| c.text == c.original && crate::template::observed_text(c)),
            old_range: range,
            old_at,
            old_rect,
            graphic: source.and_then(graphic_mode).map(str::to_owned),
            recovery: None,
            design: source.and_then(artwork::offer),
            original: source
                .filter(|c| !c.original.is_empty())
                .map(|c| c.original.clone()),
            locales: source
                .map(|c| transfer::available(old, c))
                .unwrap_or_default(),
            shot: None,
            options: vec![],
            status: "review".into(),
            range: answer.range,
            rect: answer.rect,
            at: answer.at,
            detail: "需要手动指定新片位置".into(),
        };
        let primary = self
            .shots
            .iter()
            .enumerate()
            .filter_map(|(i, s)| {
                let n = overlaps(s.old_range?, range);
                (n > 0).then_some((n, i, s))
            })
            .max_by_key(|x| x.0);
        if let Some((_, i, m)) = primary {
            let from = m.old_range.unwrap();
            row.shot = Some(i);
            row.status = m.status.clone();
            row.detail = match m.status.as_str() {
                "deleted" => "旧镜头已删除，保留原决定",
                "matched" => "镜头对应待确认",
                _ => "有相似镜头，请核对画面",
            }
            .into();
            if m.new_range.is_some() {
                row.options.push(Shot {
                    candidates: vec![],
                    ..m.clone()
                });
            }
            row.options.extend(
                m.candidates
                    .iter()
                    .filter(|s| s.new_range.is_some() && s.new_range != m.new_range)
                    .cloned(),
            );
            if let Some(index) = answer.candidate {
                ensure!(index < row.options.len(), "镜头候选已变化，请重新选择");
            }
            if let Some(choice) = row
                .options
                .get(answer.candidate.unwrap_or(0))
                .filter(|_| answer.candidate.is_some() || m.new_range.is_some())
            {
                if !contains(from, range) || choice.time_status != "aligned" {
                    row.status = "review".into();
                    row.detail = "跨镜头或时序不确定，请确认新时段".into()
                } else if row.range.is_none() {
                    row.range = time(choice, from, range[0], true)
                        .zip(time(choice, from, range[1], true))
                        .filter(|(l, r)| l < r)
                        .map(|(l, r)| [l, r])
                }
                if row.at.is_none() {
                    row.at = time(choice, from, old_at, false);
                }
                if row.rect.is_none()
                    && let Some(rect) = old_rect
                {
                    row.rect = choice
                        .old_uv_to_new_uv
                        .filter(|_| choice.registered)
                        .and_then(|matrix| crate::migration::project_rect(matrix, rect))
                        .filter(|&r| valid_rect(r));
                    if row.rect.is_none() {
                        row.status = "review".into();
                        row.detail = "选区可能被裁切，请在新片重新框选".into();
                    }
                }
            }
        }
        if let Some([a, b]) = row.range
            && answer.at.is_none()
        {
            row.at = Some(
                row.at
                    .filter(|t| (a..b).contains(t))
                    .unwrap_or(a + (b - a - 1) / 2),
            );
        }
        if row.status == "matched" && row.projected {
            row.detail = "核对原字，重新跟踪四角".into();
        }
        if row.status == "matched" && row.preserve {
            row.detail = "在新片重新建层，未改字时保留原片画面".into();
        }
        if row.status == "matched" && row.graphic.as_deref() == Some("replace") {
            row.detail = "在新片重新定位，沿用同一张替换图".into();
        }
        if row.bind_only && row.status != "deleted" {
            row.status = "review".into();
            row.detail = "原蒙版、前景或平面已失效，请重新选择新片图层".into()
        }
        if let Some(c) = source
            && c.slot.as_ref().and_then(|s| s.recovered()).is_some()
        {
            row.graphic = Some("recover".into());
            if overlay::locate(&self.shots, old.clip(&self.source)?, c, answer, &mut row).is_none()
            {
                row.status = "review".into();
                row.bind_only = true;
                row.detail = "图形位置、时段或露底参考无法完整沿用，请在新片重新提取后绑定".into();
            }
        }
        Ok(row)
    }

    fn items(&self, old: &Project, p: &Project, req: &Request) -> Result<Vec<Item>> {
        let source = old.clip(&self.source)?;
        let target = p.clip(&self.target)?;
        let mut rows = vec![];
        let blank = Decision::default();
        for choice in req.decisions.values() {
            ensure!(
                choice.range.is_none_or(|r| contains(span(target), r))
                    && choice.at.is_none_or(|f| target.active(f))
                    && choice.rect.is_none_or(valid_rect),
                "请检查新片时段、锚点或选区"
            );
        }
        for c in &old.clips {
            if !matches!(c.kind.as_str(), "text" | "caption" | "patch" | "cutout")
                || c.len <= 0
                || overlaps(span(source), span(c)) == 0
                || !c.parent.is_empty() && c.parent != source.id
                || c.kind == "cutout" && !same_source(old, source, c)
                || c.binding.as_ref().is_some_and(|b| b.video != source.id)
            {
                continue;
            }
            let label = if let Some(mode) = graphic_mode(c) {
                match mode {
                    "replace" => "替换图形",
                    "remove" => "移除图形",
                    _ => "分离图形",
                }
                .into()
            } else if !c.text.is_empty() {
                c.text.clone()
            } else if !c.original.is_empty() {
                c.original.clone()
            } else {
                c.slot
                    .as_ref()
                    .map(|s| s.label.clone())
                    .unwrap_or_else(|| c.kind.clone())
            };
            rows.push(self.item(
                Some(c),
                c.id.clone(),
                span(c),
                label,
                old,
                req.decisions.get(&c.id).unwrap_or(&blank),
            )?);
        }
        for (n, template) in req.templates.iter().enumerate() {
            ensure!(
                contains(span(source), template.old_range),
                "模板的原时段超出旧原片"
            );
            let key = format!("steps/{n}");
            ensure!(old.clip(&key).is_err(), "步骤与已有位置的标识冲突");
            rows.push(self.item(
                None,
                key.clone(),
                template.old_range,
                template.recipe.name.clone(),
                old,
                req.decisions.get(&key).unwrap_or(&blank),
            )?)
        }
        rows.sort_by_key(|r| r.old_range);
        let known = rows.iter().map(|r| &r.id).collect::<BTreeSet<_>>();
        ensure!(
            req.decisions.keys().all(|k| known.contains(k)),
            "清单含有旧片中不存在的决定，请刷新"
        );
        Ok(rows)
    }

    fn validate(&self, old: &Project, p: &Project, req: &Request) -> Result<()> {
        ensure!(
            req.schema == SCHEMA
                && req.origin == old.revision
                && req.base == p.revision
                && req.source_id == self.source
                && req.target_id == self.target
                && req.key == self.key,
            "对应清单未绑定当前两个工程，请重新分析"
        );
        Ok(())
    }

    pub fn inspect(&self, old: &Project, p: &Project, mut req: Request) -> Result<Value> {
        if req.key.is_empty() {
            ensure!(
                req.decisions.is_empty() && (req.schema.is_empty() || req.schema == SCHEMA),
                "先获取新旧对应清单，再逐项确认"
            );
            req.schema = SCHEMA.into();
            req.origin = old.revision.clone();
            req.base = p.revision.clone();
            req.source_id = self.source.clone();
            req.target_id = self.target.clone();
            req.key = self.key.clone();
        }
        self.validate(old, p, &req)?;
        let rows = self.items(old, p, &req)?;
        // Only untouched, unambiguous rows may enter the optional batch.
        // A suggestion carries no decision, proof or right to overwrite a layer.
        let suggested = rows
            .iter()
            .filter(|r| {
                if r.status != "matched"
                    || r.bind_only
                    || req.decisions.contains_key(&r.id)
                    || r.kind == "steps"
                    || r.kind == "cutout"
                {
                    return false;
                }
                let (Some(range), Some(shot), Ok(source)) = (
                    r.range,
                    r.shot.and_then(|i| self.shots.get(i)),
                    old.clip(&r.id),
                ) else {
                    return false;
                };
                !source.hidden
                    && !old.protected(source)
                    && shot.registered
                    && shot.time_status == "aligned"
                    && !p.clips.iter().any(|c| {
                        (c.parent == self.target || c.parent.is_empty())
                            && c.object_kind() == source.object_kind()
                            && overlaps(range, span(c)) > 0
                    })
            })
            .map(|r| &r.id)
            .collect::<Vec<_>>();
        let mut rejected = vec![];
        let relevant = rows.iter().map(|r| &r.id).collect::<BTreeSet<_>>();
        let marked = old
            .clips
            .iter()
            .filter(|c| !c.exclusions.is_empty() && relevant.contains(&c.id))
            .collect::<Vec<_>>();
        for (i, a) in marked.iter().enumerate() {
            for b in &marked[i + 1..] {
                if crate::objects::excluded(a, b) {
                    rejected.push([&a.id, &b.id]);
                }
            }
        }
        let locales = rows
            .iter()
            .flat_map(|r| r.locales.iter())
            .collect::<BTreeSet<_>>();
        Ok(
            json!({"schema":SCHEMA,"request":req,"shots":self.shots,"rows":rows,"locales":locales,"suggested":suggested,
            "exclusions":rejected,"oldRange":span(old.clip(&self.source)?),"newRange":span(p.clip(&self.target)?),
            "invalidated":["motion","mask","background","alignment","frameChecks"]}),
        )
    }
}

fn active_target<'a>(
    p: &'a Project,
    root: &str,
    row: &Item,
    answer: &Decision,
) -> Result<&'a Clip> {
    let c = p.clip(
        answer
            .existing
            .as_deref()
            .context("请选择新片对应的已有图层")?,
    )?;
    ensure!(
        c.kind == row.kind
            && Some(c.object_kind()) == row.object_kind.as_deref()
            && (c.parent.is_empty() || c.parent == root)
            && c.binding.as_ref().is_none_or(|b| b.video == root)
            && contains(span(p.clip(root)?), span(c)),
        "已有图层的种类或原片不符"
    );
    if c.kind == "cutout" {
        ensure!(same_source(p, p.clip(root)?, c), "蒙版并非此原片");
    }
    let range = row.range.context("请指定对应图层的时间范围")?;
    ensure!(contains(range, span(c)), "已有图层跨越指定区间");
    Ok(c)
}

fn template_change(
    p: &Project,
    template: &Template,
    range: Range,
    choice: &Decision,
    root: &str,
) -> Result<(Change, Vec<String>)> {
    let mut change = Change {
        recipe: template.recipe.clone(),
        range: Some(range),
        stretch: true,
        media: template.media.clone(),
        words: template.words.clone(),
        ..Default::default()
    };
    let mut ids = vec![root.to_owned()];
    if change.recipe.layout.is_none() {
        let c = p.clip(
            choice
                .existing
                .as_deref()
                .context("属性步骤需绑定新片的一个已有图层")?,
        )?;
        ensure!(
            contains(range, span(c)) && !p.protected(c),
            "目标图层受保护或超出时段"
        );
        ids = vec![c.id.clone()];
    } else {
        change.discover = true;
    }
    Ok((change, ids))
}

fn title_change(old: &Project, c: &Clip, range: Range, choice: &Decision) -> Result<Change> {
    // Capture a single selected appearance, not a transitive timeline group.
    let recipe = super::design::capture_one(old, c)?;
    let mut change = Change {
        recipe,
        range: Some(range),
        stretch: true,
        ..Default::default()
    };
    if let Some(word) = &choice.text {
        change.words.insert(0, word.clone());
    }
    Ok(change)
}

// A plain printed emblem carries an edit decision. Its outline, repair,
// motion and reference frames are evidence from the old film only.
fn graphic_mode(c: &Clip) -> Option<&str> {
    if rebuild::mark(c) {
        return Some("replace");
    }
    let lift = c.lift.as_ref()?;
    (c.kind == "cutout"
        && lift.book.overlay
        && matches!(lift.mode.as_str(), "remove" | "lift")
        && c.plane.is_none()
        && c.touch.is_none()
        && c.rig.is_none()
        && c.keys.is_empty())
    .then_some(lift.mode.as_str())
}

fn same_source(p: &Project, source: &Clip, c: &Clip) -> bool {
    if c.asset != source.asset {
        return false;
    }
    if !c.origin.is_empty() {
        return c.origin == source.id || c.origin == source.origin;
    }
    // Older documents without lineage can only bind one occurrence.
    !p.clips.iter().any(|v| {
        v.kind == "video"
            && v.asset == c.asset
            && v.id != source.id
            && overlaps(span(v), span(c)) > 0
    })
}

fn graphic(
    old: &Project,
    p: &mut Project,
    req: &Request,
    row: &Item,
    media: &mut Media,
    stop: &AtomicBool,
) -> Result<(String, Option<review::canvas::Selection>)> {
    let src = old.clip(&row.id)?;
    let remove = graphic_mode(src).context("请先在新片建立前景或蒙版，再绑定")? == "remove";
    let rect = row.rect.context("请在新片框选原图形")?;
    let t = row.at.context("请指定新片中的图形参考帧")?;
    let [l, r] = row.range.context("请指定图形在新片中的时段")?;
    let view = p.clip(&req.target_id)?;
    ensure!(
        !p.clips.iter().any(|c| c.kind == "cutout"
            && c.active(t)
            && same_source(p, view, c)
            && crate::ocr::overlap(c.region(t), rect) >= 0.8),
        "此处已有分离或保护层，请核对并绑定已有图层"
    );
    let mut settings = json!({"remove":remove});
    if !remove {
        let from = old.clip(&req.source_id)?;
        let at = row.old_at;
        let [x, y, w, h] = src.region(at);
        let [a, b] = crate::coords::Placement::displayed(old, from, at)?
            .canvas(crate::coords::SourceUv([x + w * 0.5, y + h * 0.5]))
            .0;
        let (cx, cy) =
            crate::coords::subject_center(crate::media::fit(old, old.asset(&src.asset)?), src, at);
        settings["dx"] = json!((cx - a) * p.width as f64 / old.width as f64);
        settings["dy"] = json!((cy - b) * p.height as f64 / old.height as f64);
        settings["scale"] = json!(src.val("scale", at) / from.val("scale", at));
    }
    let op = crate::graphic::Graphic::guided(
        req.target_id.clone(),
        t,
        rect,
        Some(Span::new(l, r)?),
        &settings,
    )?;
    let output = op.apply(p, media, |_, _| running(stop))?;
    ensure!(
        contains([l, r], output.span) && crate::ocr::overlap(rect, output.rect) >= 0.75,
        "分离出的图形偏离指定位置，请重新框选"
    );
    let goal = review::canvas::Selection {
        source_id: req.target_id.clone(),
        frame: t,
        rect: Some(output.rect),
        evidence: "rebound".into(),
        goal: review::canvas::Goal::Graphic { remove },
    };
    Ok((output.key, Some(goal)))
}

fn native_line(p: &Project, root: &str, t: i64, rect: BoxUv) -> Result<BoxUv> {
    let view = p.clip(root)?;
    let xy = crate::coords::Placement::displayed(p, view, t)?
        .canvas(crate::coords::SourceUv([
            rect[0] + rect[2] * 0.5,
            rect[1] + rect[3] * 0.5,
        ]))
        .0;
    let found = pick::pick(p, t, xy, Some(root))?;
    let lines = found["candidates"]
        .as_array()
        .context("原片未返回候选")?
        .iter()
        .filter(|v| v["role"] == "text")
        .map(|v| serde_json::from_value::<BoxUv>(v["rect"].clone()))
        .collect::<Result<Vec<_>, _>>()?;
    // A single word inside the old line is a different edit target.
    // Authorize only one full-size native hit inside the projected area.
    let mut same = lines.into_iter().filter(|r| {
        let area = r[2] * r[3];
        let was = rect[2] * rect[3];
        crate::ocr::overlap(rect, *r) >= 0.8 && area.min(was) >= 0.55 * area.max(was)
    });
    let line = same
        .next()
        .context("原片没有与原位置吻合的整行文字，请重新框选")?;
    ensure!(
        same.next().is_none(),
        "原片有多个接近的整行候选，请重新框选"
    );
    Ok(line)
}

fn printed(
    p: &mut Project,
    root: &str,
    source: &Clip,
    row: &Item,
    answer: &Decision,
    neighbors: bool,
    media: &mut Media,
    mut progress: impl FnMut(f64) -> Result<()>,
) -> Result<(String, Option<review::canvas::Selection>)> {
    ensure!(
        source.object_kind() == "text" && source.plane.is_none() && source.decal().is_none(),
        "请用已重新定位的图层绑定平面或图形"
    );
    let t = row.at.context("请指定新片参考帧")?;
    let mut rect = row.rect.context("请选择新片中的原字范围")?;
    let view = p.clip(root)?;
    ensure!(view.active(t), "参考帧在原片之外");
    // A projected old box is only a hit seed. Prefer a fresh single native
    // stroke candidate. Never reuse the old word samples as a trajectory.
    if answer.rect.is_none() {
        rect = native_line(p, root, t, rect)?;
    }
    let mut hit = pick::text_span(p, root, t, rect, || progress(0.12))?;
    ensure!(hit["linked"].is_null(), "新片此处已有修改，请绑定现有图层");
    ensure!(
        hit["reason"] != "ambiguous",
        "此处有多个字行或改字层，请重新框选或绑定已有图层"
    );
    let solved = [
        hit["start"].as_i64().context("缺少开始帧")?,
        hit["end"].as_i64().context("缺少结束帧")?,
    ];
    let area = answer.range.unwrap_or(solved);
    ensure!(
        contains(span(view), area) && (area[0]..area[1]).contains(&t),
        "原字定位与指定时段不一致"
    );
    if answer.range.is_none() {
        let shot = row
            .options
            .get(answer.candidate.unwrap_or(0))
            .and_then(|o| o.new_range)
            .context("请指定新片时段")?;
        ensure!(contains(shot, area), "定位超出对应镜头，请重新确认时段");
        if let Some(expected) = row.range {
            ensure!(
                overlaps(expected, area) * 2 >= (expected[1] - expected[0]).max(area[1] - area[0]),
                "新定位与预计时段差异过大，请确认时段和选框"
            );
        }
    }
    let original = answer.original.as_ref().unwrap_or(&source.original);
    if let Some(known) = hit["original"].as_str().filter(|s| !s.trim().is_empty()) {
        ensure!(known == original, "新片原文不同，请确认这次替换的原文");
    }
    let text = answer
        .text
        .as_ref()
        .unwrap_or(if row.preserve { original } else { &source.text });
    let mut cmd = json!({"op":"patch","id":root,"rect":rect,"t":t,"start":area[0],"end":area[1],
        "original":original,"text":text,"fitStyle":!original.trim().is_empty(),"repair":"detail"});
    if neighbors
        && answer.range.is_none()
        && hit["openEdge"] != true
        && !original.trim().is_empty()
        && let Some([l, r]) = row
            .options
            .get(answer.candidate.unwrap_or(0))
            .and_then(|o| o.new_range)
    {
        let refs = [area[0] - 1, area[1]]
            .into_iter()
            .filter(|&f| view.active(f) && (l..r).contains(&f))
            .collect::<Vec<_>>();
        if !refs.is_empty() {
            cmd["neighbors"] = json!(refs);
        }
    }
    if hit["moving"] == true {
        ensure!(
            contains(solved, area),
            "运动轨迹没有覆盖指定时段，请重新定位或校正"
        );
        let mut path = hit["path"].take();
        path.as_array_mut().context("运动位置缺失")?.retain(|v| {
            v[0].as_i64()
                .is_some_and(|f| (area[0]..area[1]).contains(&f))
        });
        cmd["moving"] = true.into();
        cmd["path"] = path;
        cmd["motionScore"] = hit["motionScore"].take();
    }
    let out = crate::api::execute(p, &[cmd], media, |s, _| progress(0.3 + 0.7 * s))?;
    let goal = review::canvas::Selection {
        source_id: root.into(),
        frame: t,
        rect: Some(rect),
        evidence: "rebound".into(),
        goal: rebuild::text_goal(p, &out.id, source, area, original, text)?,
    };
    Ok((out.id, Some(goal)))
}

// A preview belongs to one new document. Undo is handled by the same
// single Project commit as any other desktop edit.
pub struct Draft {
    pub project: Project,
    pub report: Value,
    pub resume: Request,
    // Inputs added to this candidate in addition to the two compared sources.
    assets: BTreeMap<String, String>,
}

impl Draft {
    pub fn check_assets(&self, stop: &AtomicBool) -> Result<()> {
        for (id, digest) in &self.assets {
            let a = self.project.asset(id)?;
            let current = crate::memo::file(&a.path, || running(stop))
                .with_context(|| format!("无法核对「{}」，请恢复素材后重试", a.name))?;
            ensure!(
                current == *digest,
                "「{}」内容已变化，请恢复后重试或重新试迁移",
                a.name
            );
        }
        Ok(())
    }
}

struct Written {
    id: String,
    all: Vec<String>,
    proof: Option<Value>,
    assets: BTreeMap<String, String>,
    design: Option<Value>,
}

fn install(
    old: &Project,
    p: &mut Project,
    root: &str,
    row: &Item,
    answer: &Decision,
    req: &Request,
    media: &mut Media,
    draw: &mut crate::render::Renderer,
    trial: &mut cache::Trial,
    stop: &AtomicBool,
    mut progress: impl FnMut(f64) -> Result<()>,
) -> Result<Written> {
    let range = row.range.context("请指定新片时段")?;
    if answer.balance_lines.is_some() {
        ensure!(
            matches!(row.kind.as_str(), "text" | "caption"),
            "换行只适用于新建标题或字幕，原画文字要先核对可用高度"
        );
    }
    if let Some(index) = answer.candidate
        && row.recovery.is_none()
        && let Some(shot) = row.options.get(index).and_then(|s| s.new_range)
    {
        ensure!(
            contains(shot, range),
            "指定时段超出已选镜头，请核对候选和时段"
        );
    }
    let t = row.at.context("请指定新片参考帧")?;
    ensure!(
        (range[0]..range[1]).contains(&t),
        "参考帧应落在这次指定的时段内"
    );
    if matches!(row.status.as_str(), "deleted" | "review") {
        ensure!(
            answer.candidate.is_some() || answer.range.is_some(),
            "请选择一个候选或明确新时段"
        );
    }
    ensure!(
        !row.bind_only,
        "请先在新片重新建立平面或蒙版，再绑定已有图层"
    );
    let mut scratch = p.clone();
    let mut assets = BTreeMap::new();
    let mut region = None;
    let cache_key = trial.key(p, req, row, answer)?;
    let mut hit = None;
    let (id, mut all, goal) = if let Some((layer, changed)) = trial.find(&cache_key, row, answer) {
        if let review::canvas::Goal::ReplaceMark { replacement, .. } = &layer.goal.goal {
            let src = old.clip(&row.id)?;
            let image = old.asset(&src.slot.as_ref().unwrap().replacement)?;
            let key =
                transfer::link_image(&mut scratch, image, req.link_images, || progress(0.03))?;
            ensure!(key == *replacement, "图片绑定已变化，请重新核对");
            assets.insert(key, image.digest.clone());
        }
        region = layer.region;
        let mut selection = layer.goal;
        let id = scratch.push(layer.clip);
        if changed {
            let c = scratch.clip(&id)?;
            let (range, original, text) = (span(c), c.original.clone(), c.text.clone());
            selection.goal = rebuild::text_goal(
                &mut scratch,
                &id,
                old.clip(&row.id)?,
                range,
                &original,
                &text,
            )?;
        }
        hit = Some(changed);
        (id, vec![], Some(selection))
    } else if row.kind == "steps" {
        let index: usize = row.id["steps/".len()..].parse()?;
        let (change, ids) = template_change(&scratch, &req.templates[index], range, answer, root)?;
        let out = change.apply(&mut scratch, &ids, t, media, |f| progress(f * 0.88))?;
        ensure!(
            out.before
                .iter()
                .all(|a| Some(&a.id) == answer.existing.as_ref()),
            "步骤会覆盖新片已有图层，请先在复用编辑中确认绑定"
        );
        (out.id, out.after.into_iter().map(|a| a.id).collect(), None)
    } else {
        let src = old.clip(&row.id)?;
        ensure!(answer.existing.is_none(), "已选图层请使用保留或重新选择");
        ensure!(!src.hidden, "已隐藏的图层不自动恢复");
        ensure!(
            row.text.is_some() || (answer.text.is_none() && answer.original.is_none()),
            "图形和前景不能套用文字替换，请重新确认这一项"
        );
        if matches!(row.kind.as_str(), "text" | "caption") {
            let change = title_change(old, src, range, answer)?;
            let out = change.apply(&mut scratch, &[root.to_owned()], t, media, |f| {
                progress(f * 0.72)
            })?;
            ensure!(out.before.is_empty(), "此处已有标题，请绑定已有图层");
            let dest = scratch
                .clips
                .iter_mut()
                .find(|c| c.id == out.id)
                .context("新标题未生成")?;
            if row.kind == "caption"
                && let Some(ref script) = src.script
            {
                crate::captiming::script(dest).speaker = script.speaker.clone();
            }
            if let Some(lines) = answer.balance_lines {
                report::balance(dest, lines)?;
            }
            let text = answer.text.clone().unwrap_or_else(|| src.text.clone());
            let goal = review::canvas::Selection {
                source_id: root.into(),
                frame: t,
                rect: None,
                evidence: "recut".into(),
                goal: review::canvas::Goal::Title { range, text },
            };
            (out.id, vec![], Some(goal))
        } else if let Some(recovery) = &row.recovery {
            let (id, goal, local) = overlay::install(
                old,
                src,
                &mut scratch,
                root,
                row,
                recovery,
                &mut assets,
                req.link_images,
                |f| progress(f * 0.86),
            )?;
            region = Some(local);
            (id, vec![], Some(goal))
        } else if row.projected || row.graphic.as_deref() == Some("replace") {
            let (id, goal, local) = rebuild::install(
                old,
                src,
                &mut scratch,
                root,
                row,
                answer,
                media,
                &mut assets,
                req.link_images,
                |f| progress(f * 0.86),
            )?;
            region = Some(local);
            (id, vec![], Some(goal))
        } else if row.graphic.is_some() {
            let (id, goal) = graphic(old, &mut scratch, req, row, media, stop)?;
            (id, vec![], goal)
        } else {
            ensure!(
                row.kind == "patch",
                "请先在新片创建对应的蒙版或分离层，再绑定"
            );
            let (id, goal) = printed(
                &mut scratch,
                root,
                src,
                row,
                answer,
                req.neighbors,
                media,
                |f| progress(f * 0.72),
            )?;
            (id, vec![], goal)
        }
    };
    progress(0.88)?;
    if all.is_empty() {
        all.push(id.clone());
    }
    if row.kind == "steps" {
        for id in &all {
            let clip = scratch.clip(id)?;
            if clip.asset.is_empty() || assets.contains_key(&clip.asset) {
                continue;
            }
            let a = scratch.asset(&clip.asset)?;
            let sum = crate::memo::file(&a.path, || running(stop))?;
            ensure!(
                a.digest.is_empty() || a.digest == sum,
                "请重新定位「{}」",
                a.name
            );
            assets.insert(a.id.clone(), sum);
        }
    }
    let limit = span(scratch.clip(root)?);
    ensure!(
        all.iter().all(|id| scratch
            .clip(id)
            .is_ok_and(|c| c.id != root && contains(limit, span(c)))),
        "新位置超出了原片时段"
    );
    // A local similarity cannot disambiguate another copy of the same
    // title. Only compare after the shot and action have been chosen.
    if region.is_none()
        && let (Some(a), Some(b)) = (row.old_rect, goal.as_ref().and_then(|s| s.rect))
    {
        // The saved repair box also covers antialiasing and shadows. Compare
        // stroke to stroke, not this larger repair mask to a fresh line hit.
        let source_rect = if row.kind == "patch" {
            native_line(old, &req.source_id, row.old_at, a)
                .ok()
                .filter(|r| {
                    r[0] >= a[0]
                        && r[1] >= a[1]
                        && r[0] + r[2] <= a[0] + a[2]
                        && r[1] + r[3] <= a[1] + a[3]
                })
                .unwrap_or(a)
        } else {
            a
        };
        let verdict = crate::migration::compare_region(
            old,
            &req.source_id,
            row.old_at,
            source_rect,
            p,
            root,
            t,
            b,
        )?;
        ensure!(
            verdict["status"] != "different",
            "新旧轮廓不一致，请重新框选或绑定已重建的图层"
        );
        region = Some(verdict);
    }
    running(stop)?;
    let mut proof = goal
        .as_ref()
        .map(|s| s.inspect(p, &scratch, &id, draw, stop))
        .transpose()?;
    if let (Some(local), Some(receipt)) = (&region, &mut proof) {
        if local["status"] != "matched" && receipt["status"] == "ready" {
            receipt["status"] = "review".into();
        }
        receipt["region"] = local.clone();
    }
    if req.neighbors
        && row.kind == "patch"
        && !row.projected
        && row.graphic.is_none()
        && let Some(ref mut v) = proof
    {
        let repair = crate::retouch::audit(&scratch, &id, |f| progress(0.88 + f * 0.12))?;
        if repair["reviewFrames"].as_u64().unwrap_or_default() > 0 && v["status"] == "ready" {
            v["status"] = "review".into();
        }
        v["repair"] = repair;
    }
    ensure!(
        proof.as_ref().is_none_or(|v| v["status"] != "blocked"),
        "目标之外的相邻画面有变化，请缩小修改范围"
    );
    scratch.check()?;
    if let (Some(key), Some(selection)) = (cache_key, goal)
        && scratch.clips.len() == p.clips.len() + 1
        && let Some(c) = scratch
            .clips
            .last()
            .filter(|c| c.id == id && c.kind == "patch")
    {
        trial.remember(key, c, region, selection, &row.id, hit);
    }
    *p = scratch;
    Ok(Written {
        id,
        all,
        proof,
        assets,
        design: None,
    })
}

fn apply_relations(
    old: &Project,
    p: &mut Project,
    links: &BTreeMap<String, String>,
) -> Result<Vec<Value>> {
    let mut groups: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    let mut exclusions = vec![];
    let mut changed = vec![];
    for (from, to) in links {
        let source = old.clip(from)?;
        if !source.object_id.is_empty() {
            groups
                .entry(&source.object_id)
                .or_default()
                .push(to.clone());
        }
        if !source.exclusions.is_empty() {
            for (other, next) in links.range(..from.clone()) {
                if crate::objects::excluded(source, old.clip(other)?)
                    && !crate::objects::excluded(p.clip(to)?, p.clip(next)?)
                {
                    exclusions.push([to, next]);
                }
            }
        }
    }
    for ids in groups.values().filter(|ids| ids.len() > 1) {
        let shared = p.clip(&ids[0])?.object_id();
        if ids
            .iter()
            .all(|k| p.clip(k).is_ok_and(|c| c.object_id() == shared))
        {
            continue;
        }
        ensure!(
            ids.iter()
                .all(|k| p.clip(k).is_ok_and(|c| c.object_id.is_empty())),
            "新片已有关联，请单独确认身份"
        );
        let cmd = json!({"op":"linkObject","ids":ids});
        crate::objects::execute(p, &cmd)?;
        changed.push(cmd);
    }
    for ids in exclusions {
        let cmd = json!({"op":"setObjectExclusion","ids":ids,"excluded":true});
        let effect = crate::objects::execute(p, &cmd)?;
        ensure!(
            effect
                .after
                .iter()
                .all(|a| links.values().any(|id| id == &a.id)),
            "排除会波及未确认的位置，请单独处理"
        );
        changed.push(cmd);
    }
    Ok(changed)
}

impl Survey {
    pub fn fresh(&self, old: &Project, p: &Project, stop: &AtomicBool) -> Result<()> {
        ensure!(
            binding(old, p, &self.source, &self.target, || running(stop))? == self.key,
            "工程或源文件已变化，请重新分析"
        );
        Ok(())
    }
    pub fn stage(
        &self,
        old: &Project,
        base: &Project,
        req: &Request,
        stop: &AtomicBool,
        mut progress: impl FnMut(f64) -> Result<()>,
    ) -> Result<Draft> {
        self.validate(old, base, req)?;
        self.fresh(old, base, stop)?;
        let rows = self.items(old, base, req)?;
        let mut trial = self.cache.begin(base);
        let mut media = Media::default();
        let mut draw = crate::render::Renderer::default();
        let mut resume = req.clone();
        let mut p = base.clone();
        let mut links = BTreeMap::new();
        let mut fields = BTreeMap::new();
        let mut used = BTreeSet::new();
        let mut results = vec![];
        let mut seals = vec![];
        let mut assets = BTreeMap::new();
        let mut applied = 0;
        let mut failed = 0;
        let mut pending = 0;
        let mut kept = 0;
        let mut unchecked = 0;
        let mut changed = false;
        let mut focus = None;
        let blank = Decision::default();
        for (i, row) in rows.iter().enumerate() {
            let mut update = |f: f64| {
                running(stop)?;
                progress(0.8 * (i as f64 + f) / rows.len() as f64)
            };
            update(0.)?;
            let answer = req.decisions.get(&row.id).unwrap_or(&blank);
            let mut result =
                json!({"id":row.id,"oldRange":row.old_range,"range":row.range,"at":row.at});
            let (state, note) = match answer.action {
                Action::Skip => ("skipped", "按选择跳过".to_owned()),
                Action::Reject => ("rejected", "已排除此处对应".to_owned()),
                Action::Pending => {
                    pending += 1;
                    ("pending", row.detail.clone())
                }
                Action::Keep if row.kind == "steps" => {
                    kept += 1;
                    ("kept", "保留上次套用的步骤".into())
                }
                Action::Keep | Action::Inherit | Action::Design => {
                    let effect = if answer.action == Action::Keep {
                        active_target(base, &self.target, row, answer).and_then(|c| {
                            ensure!(!used.contains(&c.id), "这个新位置已配给另一项");
                            Ok(Written {
                                id: c.id.clone(),
                                all: vec![c.id.clone()],
                                proof: None,
                                assets: BTreeMap::new(),
                                design: None,
                            })
                        })
                    } else if answer.action == Action::Design {
                        // Only the editor's choice resolves a repeated or unclear shot.
                        let shot = row
                            .shot
                            .and_then(|i| self.shots.get(i))
                            .map(|s| s.status.as_str());
                        update(0.1)?;
                        artwork::install(
                            old,
                            &mut p,
                            &self.target,
                            &self.source,
                            row,
                            answer,
                            req.link_images,
                            shot,
                            &used,
                            &mut media,
                            &mut draw,
                            stop,
                        )
                        .map(|done| Written {
                            id: done.id.clone(),
                            all: vec![done.id],
                            proof: Some(done.proof),
                            assets: done.assets,
                            design: Some(done.report),
                        })
                    } else {
                        install(
                            old,
                            &mut p,
                            &self.target,
                            row,
                            answer,
                            req,
                            &mut media,
                            &mut draw,
                            &mut trial,
                            stop,
                            &mut update,
                        )
                    };
                    running(stop)?;
                    match effect {
                        Err(e) => {
                            failed += 1;
                            if let Some(u) = e.downcast_ref::<artwork::Unplaced>() {
                                result["design"] = json!({"placed": false, "report": u.report});
                            }
                            ("retry", format!("{e:#}"))
                        }
                        Ok(Written {
                            id,
                            all,
                            proof,
                            assets: bound,
                            design,
                        }) => {
                            assets.extend(bound);
                            let c = p.clip(&id)?;
                            let range = span(c);
                            let at = proof
                                .as_ref()
                                .and_then(|v| v["frame"].as_i64())
                                .unwrap_or_else(|| anchor(c));
                            if matches!(answer.action, Action::Inherit | Action::Design)
                                || focus.is_none()
                            {
                                focus = Some(at);
                            }
                            result["targetId"] = json!(id);
                            result["targets"] = json!(all);
                            result["range"] = json!(range);
                            result["at"] = json!(at);
                            result["work"] = report::work(row, answer, &trial, range, proof.as_ref());
                            let mut positions = vec![];
                            for k in all {
                                ensure!(used.insert(k.clone()), "两项会修改同一位置，请先拆开确认");
                                let child = p.clip(&k)?;
                                positions.push(json!([
                                    child.kind,
                                    span(child),
                                    child.track,
                                    child.text,
                                    child.original,
                                    child.rect,
                                    child.font,
                                    child.size,
                                    child.color,
                                    child.x,
                                    child.y,
                                    child.width,
                                    child.scale
                                ]));
                            }
                            if design.is_some() {
                                // Bind approval to the exact words, styles and layout shown.
                                let artwork = c.plane.as_ref().map(|a| &a.artwork);
                                positions.push(json!(["design", c.angle, artwork]));
                            }
                            seals.push(positions);
                            if let Some(mut v) = proof {
                                report::layout(&p, c, &mut v);
                                result["proof"] = v;
                            }
                            let next = resume.decisions.get_mut(&row.id).unwrap();
                            next.action = Action::Keep;
                            next.layout = None;
                            next.balance_lines = None;
                            if row.kind != "steps" {
                                links.insert(row.id.clone(), id.clone());
                                next.existing = Some(id);
                                next.range = Some(range);
                                next.at = Some(at);
                            }
                            if answer.action == Action::Inherit {
                                if let Some(field) = row.field.as_deref() {
                                    fields.insert(c.id.clone(), (i, field));
                                }
                                applied += 1;
                                changed = true;
                                if result["proof"]["status"] != "ready" {
                                    unchecked += 1;
                                }
                                ("inherited", "已用新片重新生成，请核对画面".to_string())
                            } else if let Some(report) = design {
                                applied += 1;
                                changed = true;
                                if result["proof"]["status"] != "ready" {
                                    unchecked += 1;
                                }
                                let art = if report["layout"] == "graphic" { "图案" } else { "副标题" };
                                let primary = if report["source"]["kept"] == true { "" } else { "主文和" };
                                result["design"] = json!({"placed": true, "report": report});
                                ("inherited", format!("已在新片平面写入旧版{primary}{art}，请核对正视图和镜头画面"))
                            } else {
                                kept += 1;
                                ("kept", "保留新片现值".to_string())
                            }
                        }
                    }
                }
            };
            result["status"] = state.into();
            result["detail"] = note.into();
            results.push(result);
        }
        running(stop)?;
        rebuild::fields(&mut p, fields, &mut results);
        let mut issue = String::new();
        let mut relations = vec![];
        if req.relations && links.len() > 1 {
            let mut work = p.clone();
            match apply_relations(old, &mut work, &links) {
                Ok(changes) => {
                    if !changes.is_empty() {
                        p = work;
                        relations = changes;
                        changed = true
                    }
                }
                Err(e) => issue = e.to_string(),
            }
        }
        let mut entries =
            transfer::apply(&mut p, old, &links, &req.language, req.link_images, |f| {
                running(stop)?;
                progress(0.8 + 0.18 * f)
            })?;
        let mut language_pending = 0;
        for x in &mut results {
            if let Some(events) = entries.remove(x["id"].as_str().unwrap()) {
                for e in events
                    .iter()
                    .filter(|e| e.kind == "voice" && e.status == "inherited")
                {
                    let c = p.clip(x["targetId"].as_str().context("未绑定字幕")?)?;
                    let take = crate::dub::take(c, &e.locale).context("请重新绑定录音")?;
                    for part in &take.parts {
                        let a = p.asset(&part.asset)?;
                        assets.insert(a.id.clone(), a.digest.clone());
                    }
                }
                for e in events
                    .iter()
                    .filter(|e| e.kind == "graphic" && !e.pending())
                {
                    let c = p.clip(x["targetId"].as_str().context("未绑定图形")?)?;
                    if let Some(value) = crate::multilingual::value(&p, c, &e.locale)
                        && !value.is_empty()
                    {
                        let a = crate::template::row_asset(&p, "media", value)
                            .context("缺少版本图片")?;
                        assets.insert(a.id.clone(), a.digest.clone());
                    }
                }
                language_pending += events.iter().filter(|e| e.pending()).count();
                x["language"] = json!(events);
            }
        }
        p.check()?;
        self.fresh(old, base, stop)?;
        if !changed {
            changed = review::document(&p)? != review::document(base)?;
        }
        // A repeat CLI dry run may allocate different new clip IDs. Bind
        // approval to the inputs, resolved positions and evidence, excluding
        // ephemeral runtime costs and identities of freshly created clips.
        let summary = json!({"applied":applied,"retry":failed,"pending":pending,"kept":kept,
            "languagePending":language_pending,"review":unchecked,"relations":relations.len()});
        let evidence = results
            .iter()
            .map(|v| {
                let samples = v["proof"]["samples"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|s| json!([s["frame"], s["pixels"], s["expect"]]))
                    .collect::<Vec<_>>();
                json!([
                    v["id"],
                    v["status"],
                    v["detail"],
                    v["field"],
                    v["range"],
                    v["at"],
                    v["language"],
                    v["proof"]["status"],
                    v["proof"]["region"],
                    v["proof"]["repair"]["reviewFrames"],
                    v["proof"]["repair"]["framesWithEstimates"],
                    v["proof"]["repair"]["temporal"]["samples"],
                    v["proof"]["repair"]["worstFrames"],
                    v["proof"]["risks"],
                    v["proof"]["layout"],
                    samples,
                    v["design"]
                ])
            })
            .collect::<Vec<_>>();
        let token = review::object_hash(&(req, &summary, evidence, seals, &issue, &assets))?;
        let linked_images: Vec<_> = p
            .assets
            .iter()
            .skip(base.assets.len())
            .filter(|a| a.kind == "image")
            .map(|a| json!({"id":a.id,"name":a.name,"width":a.w,"height":a.h}))
            .collect();
        let report = json!({"schema":SCHEMA,"summary":summary,"changed":changed,"linkedImages":linked_images,
            "reusedLayers":trial.hits,"rewordedLayers":trial.reworded,
            "rows":results,"relations":relations,"relationIssue":issue,"focus":focus,
            "token":token,"status":if failed+language_pending>0 || !issue.is_empty() {"conflict"}
                else if pending>0 {"partial"} else {"review"}});
        progress(1.)?;
        self.cache.finish(trial);
        Ok(Draft {
            project: p,
            report,
            resume,
            assets,
        })
    }
}

pub fn running(stop: &AtomicBool) -> Result<()> {
    ensure!(!stop.load(Ordering::Relaxed), "已停止");
    Ok(())
}

pub fn resume(old: &Project, p: &Project, mut req: Request, stop: &AtomicBool) -> Result<Request> {
    req.base = p.revision.clone();
    req.key = binding(old, p, &req.source_id, &req.target_id, || running(stop))?;
    Ok(req)
}

pub fn cli(base: &Project, args: &[String], stop: &AtomicBool) -> Result<Value> {
    use std::path::Path;
    ensure!(
        args.len() == 4 || args.len() == 7 && args[5] == "--accept"
            || args.len() == 6 && args[4] == "--after",
        "请先用 fw recut 新工程.fw 旧工程.fw 清单.json|- ，确认试迁移后追加 新文件.fw --accept 预览凭据"
    );
    let old_path = Path::new(&args[2]);
    let old = review::load_project(old_path)?;
    let input = review::read_json(&args[3])?;
    if args.len() == 6 {
        let accepted = review::load_project(Path::new(&args[5]))?;
        let request = input.get("resume").cloned().unwrap_or(input);
        return continue_cut::inspect(&old, &accepted, base, serde_json::from_value(request)?, stop);
    }
    if input.is_array() {
        // Keep one bound survey while comparing alternatives. Each entry
        // starts at the same document, never the preceding draft.
        ensure!(args.len() == 4, "多稿比较只供预览，请单独提交选中的一稿");
        let trials: Vec<Request> = serde_json::from_value(input)?;
        let first = trials.first().context("请提供至少一份重剪清单")?;
        let survey = survey(&old, base, first, |_| running(stop))?;
        let mut reports = Vec::new();
        for req in &trials {
            let timer = std::time::Instant::now();
            let mut report = survey
                .stage(&old, base, req, stop, |_| running(stop))?
                .report;
            report["elapsedMs"] = json!(timer.elapsed().as_secs_f64() * 1000.);
            reports.push(report);
        }
        return Ok(Value::Array(reports));
    }
    let req: Request = serde_json::from_value(input)?;
    let survey = survey(&old, base, &req, |_| running(stop))?;
    let mut result = survey.inspect(&old, base, req.clone())?;
    if req.key.is_empty() || req.decisions.is_empty() {
        ensure!(args.len() == 4, "请先获取并确认对应关系");
        return Ok(result);
    }
    let draft = survey.stage(&old, base, &req, stop, |_| running(stop))?;
    if args.len() == 7 {
        ensure!(draft.report["changed"] == true, "没有可采纳的变化");
        ensure!(
            draft.report["token"] == args[6],
            "清单或试迁移结果已变化，请重新确认"
        );
        draft.check_assets(stop)?;
        review::check_disk(&old, old_path)?;
        review::check_disk(base, Path::new(&args[1]))?;
        let mut p = draft.project;
        p.revision = uid();
        result["revision"] = json!(p.revision);
        result["resume"] = json!(resume(&old, &p, draft.resume, stop)?);
        let (path, data) = p.into_file_bytes(Path::new(&args[4]))?;
        running(stop)?;
        review::write_new(&path, &data, "fw")?;
    }
    result["preview"] = draft.report;
    Ok(result)
}
