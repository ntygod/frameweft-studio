//! An object is a set of *confirmed* appearances within one timeline.
//! A template field, a similar image and a timeline group are independent
//! of identity. Tracking, masks and style stay on the individual clip.
use crate::{
    action::{Address, Effect, Span},
    model::{Clip, Project, uid},
};
use anyhow::{Result, ensure};
use frameweft_core::objects::{self, Appearance, Change};
use serde_json::{Value, json};
use std::collections::HashMap;

mod exclusions;
pub use exclusions::{Exclusion, excluded};

impl Clip {
    pub fn object_id(&self) -> &str {
        if self.object_id.is_empty() {
            &self.id
        } else {
            &self.object_id
        }
    }
    pub fn object_kind(&self) -> &str {
        match self.kind.as_str() {
            "caption" | "text" => "text",
            "patch" if self.decal().is_some() => "graphic",
            "patch" => match self.slot.as_ref().map(|s| s.role.as_str()) {
                Some("mark") => "graphic",
                Some("inset") => "inset",
                Some("shot") => "shot",
                _ => "text",
            },
            "cutout" => "subject",
            kind => kind,
        }
    }
    fn source_id(&self) -> &str {
        if !self.parent.is_empty() {
            &self.parent
        } else if !self.origin.is_empty() {
            &self.origin
        } else {
            &self.id
        }
    }
}

pub(crate) fn validate(p: &Project) -> Result<()> {
    exclusions::check(p.clips.iter(), false)?;
    let mut kinds = HashMap::new();
    for c in p.clips.iter().filter(|c| !c.object_id.is_empty()) {
        let kind = c.object_kind();
        ensure!(
            c.object_id.len() <= 128
                && !c.object_id.chars().any(char::is_control)
                && *kinds.entry(c.object_id.as_str()).or_insert(kind) == kind,
            "对象标识或出现类型不一致"
        );
    }
    if !kinds.is_empty() {
        ensure!(
            !p.clips.iter().any(|c| kinds.contains_key(c.id.as_str())),
            "对象标识与片段标识冲突"
        );
    }
    Ok(())
}

/// No media reads, OCR or path disclosure. The order is independent of
/// hash iteration. Source-space geometry is sampled on demand in observe().
pub fn snapshot(p: &Project) -> Value {
    let mut members = p
        .clips
        .iter()
        .filter(|c| c.kind != "audio" && c.kind != "adjustment")
        .collect::<Vec<_>>();
    members.sort_unstable_by_key(|c| (c.start, c.track, &c.id));
    let mut index = HashMap::new();
    let mut rows = Vec::<Value>::new();
    for c in members {
        let i = *index.entry(c.object_id()).or_insert_with(|| {
            rows.push(json!({"objectId":c.object_id(),"kind":c.object_kind(),
                "confirmed":!c.object_id.is_empty(),"appearances":[]}));
            rows.len() - 1
        });
        rows[i]["appearances"]
            .as_array_mut()
            .unwrap()
            .push(appearance(p, c));
    }
    json!({"base":p.revision,"objects":rows})
}

pub(crate) fn appearance(p: &Project, c: &Clip) -> Value {
    let mut item = json!({"clipId":c.id,"appearanceId":c.id,"sourceId":c.source_id(),
        "start":c.start,"end":c.end(),"track":c.track,"hidden":c.hidden,
        "protected":p.protected(c),"field":c.param,"layerKind":c.kind});
    if c.object_kind() == "text" {
        item["text"] = c.text.as_str().into();
        if !c.original.is_empty() {
            item["original"] = c.original.as_str().into();
        }
    }
    let visits = c.observed_ranges();
    if visits != [[c.start, c.end()]] {
        item["visits"] = json!(visits);
    }
    item
}

/// Materialized image layer at a timeline position. This filters authored
/// visibility and missing observations. It does not infer visual occlusion.
pub fn present(p: &Project, c: &Clip, frame: Option<i64>) -> bool {
    let shown = |q: &Clip| {
        !q.hidden
            && q.len > 0
            && q.slot.as_ref().is_none_or(|s| !s.suppressed)
            && match frame {
                Some(t) => q.applies(t) && q.val("opacity", t) > 0.,
                None => q
                    .keys
                    .get("opacity")
                    .filter(|ks| !ks.is_empty())
                    .map_or(q.opacity > 0., |keys| keys.iter().any(|k| k.1 > 0.)),
            }
    };
    shown(c) && (c.parent.is_empty() || p.clip(&c.parent).is_ok_and(shown))
}

/// Report raw-source geometry only when the frame has evidence. A gap must
/// not silently turn into the reference rectangle after a cut or occlusion.
pub fn observe(p: &Project, appearance: &str, t: i64) -> Result<Value> {
    Ok(observation(p, p.clip(appearance)?, t))
}

/// A continuous visit on one leg of the clip clock. Source endpoints are
/// samples at range[0] and range[1]-1, not the bounds of a linear mapping.
#[derive(Clone, Copy, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Visit {
    pub range: [i64; 2],
    pub direction: i8,
    pub first_source: i64,
    pub last_source: i64,
}

#[derive(Debug, serde::Serialize)]
pub struct Coverage {
    pub visits: Vec<Visit>,
    pub gaps: Vec<[i64; 2]>,
}

/// Clip the observation intervals before returning any timing information.
/// Deliberately preserve touching forward, held and reverse passes. A gap is
/// absence of track data, not proof that another layer occluded the target.
pub fn coverage(p: &Project, id: &str, window: [i64; 2]) -> Result<Coverage> {
    let c = p.clip(id)?;
    let scope = crate::ranges::intersect(&[[c.start, c.end()]], &[window]);
    let valid = crate::ranges::intersect(&scope, &c.observed_ranges());
    let gaps = crate::ranges::subtract(&scope, &valid);
    let mut sections = c.clock_sections();
    if c.warp.is_none() {
        sections.push((c.start, c.end(), 1, 1.));
    }
    let mut visits = Vec::new();
    let mut n = 0;
    for (a, b, direction, _) in sections {
        while n < valid.len() && valid[n][1] <= a {
            n += 1;
        }
        for &[x, y] in &valid[n..] {
            if x >= b {
                break;
            }
            let range = [x.max(a), y.min(b)];
            visits.push(Visit {
                range,
                direction,
                first_source: c.local(range[0]),
                last_source: c.local(range[1] - 1),
            });
        }
    }
    Ok(Coverage { visits, gaps })
}
pub(crate) fn observation(p: &Project, c: &Clip, t: i64) -> Value {
    let mut v = json!({"base":p.revision,"objectId":c.object_id(),"appearanceId":c.id,
        "sourceId":c.source_id(),"frame":t,"kind":c.object_kind()});
    if !c.applies(t) {
        v["state"] = if c.active(t) { "gap" } else { "outside" }.into();
        return v;
    }
    v["state"] = if present(p, c, Some(t)) {
        "present"
    } else {
        "hidden"
    }
    .into();
    let f = c.local(t);
    if let Some(h) = c.plane.as_ref().and_then(|a| a.sample(c, t)) {
        v["quad"] = json!(h.q);
        v["tracking"] = json!({"score":h.score,"support":h.support,"anchor":h.key});
    } else if let Some(rig) = &c.rig {
        if let Some(h) = rig.sample(c, t) {
            v["tracking"] = json!({"score":h.score,"support":h.support,"shape":h.key,
                "anchor":rig.shapes.iter().any(|s| s.f == f && s.id == h.key)});
        }
    } else if c.type_track.is_some()
        && let Some(h) = c.word_hit(t)
    {
        v["tracking"] = json!({"score":h.score,"support":h.support,"anchor":h.key,
            "tilt":h.tilt,"zoom":h.zoom});
    }
    if matches!(c.kind.as_str(), "patch" | "cutout") {
        v["rect"] = json!(c.region(t));
    }
    v
}

/// Project adapters share one scope resolver. The receipt contains every
/// appearance and its disjoint visits, even when the caller uses only $last.
pub fn execute(p: &mut Project, v: &Value) -> Result<Effect> {
    if v["op"] == "setObjectExclusion" {
        return exclusions::set(p, v);
    }
    if v["op"] == "setTextSpan" {
        return edit_span(p, v);
    }
    let plan = objects::plan(
        &p.revision,
        p.clips.iter().map(|c| Appearance {
            id: &c.id,
            group: &c.object_id,
            kind: c.object_kind(),
            protected: p.protected(c),
        }),
        v,
    )?;
    let mut effect = Effect::new(
        v["op"].as_str().unwrap(),
        p.clips[plan.targets[0]].id.clone(),
    );
    let mut ranges = Vec::with_capacity(plan.targets.len());
    for &i in &plan.targets {
        let c = &p.clips[i];
        let mut row = Address::of(p, c);
        let visits = c.observed_ranges();
        ranges.extend_from_slice(&visits);
        if visits != [[c.start, c.end()]] {
            row.visible = Some(visits);
        }
        effect.before.push(row);
    }
    match plan.change {
        Change::Text(content) => {
            effect.fields.push("text".into());
            for &i in &plan.targets {
                let c = &mut p.clips[i];
                if c.kind == "caption" && c.script.is_none() {
                    crate::captiming::script(c);
                }
                crate::compose::replace(c, content.clone());
            }
        }
        change => {
            let identity = if let Change::Link { existing } = change {
                exclusions::check(plan.targets.iter().map(|&i| &p.clips[i]), true)?;
                existing.unwrap_or_else(|| format!("obj-{}", uid()))
            } else {
                String::new()
            };
            effect.fields.push("objectId".into());
            for &i in &plan.targets {
                p.clips[i].object_id.clone_from(&identity);
            }
        }
    }
    // Identity and content changes preserve each appearance's clock.
    for (i, before) in plan.targets.into_iter().zip(&effect.before) {
        let mut row = Address::of(p, &p.clips[i]);
        row.visible.clone_from(&before.visible);
        effect.after.push(row);
    }
    effect.ranges = crate::ranges::union(ranges);
    if let (Some(a), Some(b)) = (effect.ranges.first(), effect.ranges.last()) {
        effect.affected = Some(Span(a[0], b[1]));
    }
    Ok(effect)
}

fn edit_span(p: &mut Project, v: &Value) -> Result<Effect> {
    let id = crate::model::text(v, "id")?;
    let c = p.clip(&id)?;
    ensure!(
        c.object_kind() == "text" && !p.protected(c),
        "需要可编辑的文字层"
    );
    let bounds = [c.start, c.end()];
    let evidence = coverage(p, &id, bounds)?;
    let ([a, b], text) = objects::text_interval(
        &p.revision,
        v,
        bounds,
        evidence.visits.iter().map(|s| s.range),
    )?;
    let ranges = crate::ranges::subtract(&[[a, b]], &evidence.gaps);
    ensure!(!ranges.is_empty(), "选中时段没有可编辑的文字观测");
    let mut effect = Effect::new("setTextSpan", id.clone());
    effect.before.push(Address::of(p, c));
    effect.fields.push("text".into());
    effect.affected = Some(Span(a, b));
    effect.ranges = ranges;
    // Split the tail first so the selected piece always has a single address.
    // A split retains the source clock, masks and confirmed identity. Never
    // infer identity from a matching template, spelling or neighbouring layer.
    let i = p.clips.iter().position(|c| c.id == id).unwrap();
    if bounds != [a, b] {
        effect
            .fields
            .extend(["start".into(), "len".into(), "offset".into()]);
        if p.clips[i].object_id.is_empty() {
            p.clips[i].object_id = format!("obj-{}", uid());
            effect.fields.push("objectId".into());
        }
    }
    let tail = if b < bounds[1] {
        Some(p.split(&id, b)?)
    } else {
        None
    };
    if a > bounds[0] {
        effect.id = p.split(&id, a)?;
    }
    let selected = &mut p.clips[i + usize::from(a > bounds[0])];
    if selected.kind == "caption" && selected.script.is_none() {
        crate::captiming::script(selected);
    }
    crate::compose::replace(selected, text.into());
    let last = tail.as_ref().unwrap_or(&effect.id);
    for piece in &p.clips[i..] {
        let mut row = Address::of(p, piece);
        let visits = piece.observed_ranges();
        if visits != [[piece.start, piece.end()]] {
            row.visible = Some(visits);
        }
        effect.after.push(row);
        if piece.id == *last {
            break;
        }
    }
    Ok(effect)
}

pub fn apply(p: &mut Project, v: &Value) -> Result<String> {
    Ok(execute(p, v)?.id)
}
