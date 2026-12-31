use crate::{localize::*, media::*, model::*, vision::*};
use anyhow::{Result, ensure};
use serde_json::Value;
use std::path::Path;

pub mod objects;

pub fn command(p: &mut Project, v: &Value) -> Result<String> {
    if let Some(edit) = crate::action::Edit::from_wire(p, v)? {
        return Ok(edit.apply(p)?.id);
    }
    if v["op"] == "shield" {
        return Ok(crate::shield::execute(p, v, |_| Ok(()))?.id);
    }
    if v["op"] == "retouch" {
        return Ok(crate::touch::execute(p, v, |_| Ok(()))?.id);
    }
    if v["op"] == "bend" {
        return Ok(crate::bend::execute(p, v, |_| Ok(()))?.id);
    }
    if matches!(v["op"].as_str(), Some("subject" | "roto")) {
        return Ok(crate::subject::execute(p, v, None, |_, _| Ok(()))?.0.id);
    }
    domain(p, v)
}
fn domain(p: &mut Project, v: &Value) -> Result<String> {
    match text(v, "op")?.as_str() {
        "languageSettings" => {
            crate::multilingual::prefs(
                p,
                v["source"].as_str().unwrap_or(""),
                &text(v, "locale")?,
                serde_json::from_value(v["style"].clone())?,
            )?;
            Ok(String::new())
        }
        "import" => import(p, Path::new(&text(v, "path")?), v["append"] != false),
        "relink" => {
            let id = text(v, "id")?;
            let next = crate::relink::identify(Path::new(&text(v, "path")?), || Ok(()))?;
            crate::relink::bind(p, &id, next, v["policy"].as_str().unwrap_or_default())?;
            Ok(id)
        }
        "plane" | "planeKey" | "dropPlaneKey" | "planeClean" | "planeOptions" => {
            crate::plane::edit(p, v)
        }
        "liftOptions" => crate::lift::edit(p, v),
        "graphic" => Ok(
            serde_json::from_value::<crate::graphic::Graphic>(v.clone())?
                .apply(p, &mut Media::default(), |_, _| Ok(()))?
                .key,
        ),
        "fitLine" => crate::inscription::fit_line(p, v),
        "patch" if crate::typography::typed(v) => {
            crate::typography::materialize(p, v, &mut Media::default(), |_| Ok(()))
        }
        "matchStyle" => crate::typography::style(p, v),
        "patch" | "cutout" => extract(p, v),
        "anchor" | "dropAnchor" => crate::motion::anchor(p, v),
        "captions" => {
            captions(p, Path::new(&text(v, "path")?))?;
            Ok(p.clips.last().unwrap().id.clone())
        }
        "layout" => crate::template::layout(p, v),
        "unmix" => crate::template::unmix::apply(p, v, |_, _| Ok(())),
        "detachInset" | "backgroundPlate" => crate::template::detach(p, v, |_, _| Ok(())),
        "reconstruct" => crate::template::reconstruct(p, v, |_| Ok(())),
        "bind" => crate::template::bind(p, v),
        "csv" => {
            crate::template::load_table(p, Path::new(&text(v, "path")?))?;
            Ok(String::new())
        }
        "apply" => {
            let row = p
                .variants
                .get(num(v, "row", 0) as usize)
                .ok_or_else(|| anyhow::anyhow!("找不到此版本"))?;
            let (draft, warnings) = variant(p, row);
            if let Some(msg) = warnings.iter().find(|msg| msg.starts_with("素材不可用")) {
                anyhow::bail!("{msg}")
            }
            *p = draft;
            Ok(String::new())
        }
        _ => p.specialized(v),
    }
}

#[derive(Default, serde::Serialize)]
pub struct Outcome {
    pub id: String,
    pub effects: Vec<crate::action::Effect>,
    pub unmatched: usize,
}
/// Execute on a private working copy. The caller owns commit/rollback. Keep
/// the decoder hot across a batch, including mixtures of new and linked rows.
pub fn execute(
    p: &mut Project,
    items: &[Value],
    media: &mut Media,
    mut progress: impl FnMut(f64, &str) -> Result<()>,
) -> Result<Outcome> {
    dispatch(p, items, media, &mut progress)
}
fn dispatch(
    p: &mut Project,
    items: &[Value],
    media: &mut Media,
    progress: &mut dyn FnMut(f64, &str) -> Result<()>,
) -> Result<Outcome> {
    use crate::{
        action::{Edit, Effect},
        typography,
    };
    let first = p.clips.len();
    let expanded;
    let items = if items.iter().any(|a| a["op"] == "reading") {
        expanded = crate::reading::resolve_edits(p, items)?;
        expanded.as_slice()
    } else {
        items
    };
    let strips = typography::prepare(p, items, |f| progress(f * 0.15, "读取原字和无字背景"))?;
    let mut out = Outcome::default();
    for (i, (action, strip)) in items.iter().zip(strips).enumerate() {
        let resolved;
        let op = if action["id"] == "$last" {
            let mut v = action.clone();
            v["id"] = out.id.clone().into();
            resolved = v;
            &resolved
        } else {
            action
        };
        let mut step = |s: f64| {
            progress(
                0.15 + 0.85 * (i as f64 + s) / items.len() as f64,
                &format!("处理图层 · {} / {}", i + 1, items.len()),
            )
        };
        step(0.)?;
        let effect = if let Some(edit) = Edit::from_wire(p, op)? {
            if let Edit::Solve(id, t, change) = edit {
                change.apply(p, &id, t, |f, _| step(f))?
            } else if let Edit::Reuse(ids, t, change) = edit {
                change.apply(p, &ids, t, media, step)?
            } else {
                edit.apply(p)?
            }
        } else if matches!(op["op"].as_str(), Some("linkObject" | "unlinkObject" | "setObjectText" | "setTextSpan" | "setObjectExclusion")) {
            crate::objects::execute(p, op)?
        } else if op["op"] == "layout" {
            crate::template::layout_effect(p, op)?
        } else if op["op"] == "unmix" {
            let before = p.clip(&text(op, "id")?)?;
            let previous = (before.kind != "video").then(|| crate::action::Address::of(p, before));
            let id = crate::template::unmix::apply(p, op, |f, _| step(f))?;
            let mut effect = Effect::created(p, "unmix", id);
            effect.before.extend(previous);
            effect.fields.push("slot".into());
            effect
        } else if op["op"] == "reconstruct" {
            let first = p.clips.len();
            let id = crate::template::reconstruct(p, op, step)?;
            Effect::created_layers(p, "reconstruct", id, &p.clips[first..])
        } else if op["op"] == "shield" {
            crate::shield::execute(p, op, step)?
        } else if op["op"] == "retouch" {
            crate::touch::execute(p, op, step)?
        } else if op["op"] == "bend" {
            crate::bend::execute(p, op, step)?
        } else if matches!(op["op"].as_str(), Some("subject" | "roto")) {
            crate::subject::execute(p, op, None, |s, _| step(s))?.0
        } else if op["op"] == "patch" && typography::typed(op) {
            let id = typography::materialize_prepared(p, op, media, &strip, step)?;
            if op["versionOnly"] == true {
                let clip = p.clips.iter_mut().find(|c| c.id == id).unwrap();
                clip.hidden = true;
                crate::captiming::script(clip).version_only = true;
            }
            let patch = p.clip(&id)?;
            if let Some(a) = &patch.plane {
                out.unmatched += patch.len as usize - a.frames.len().min(patch.len as usize);
            }
            Effect::created(p, "patch", id)
        } else {
            let id = domain(p, op)?;
            Effect::created(p, op["op"].as_str().unwrap_or_default(), id)
        };
        out.id.clone_from(&effect.id);
        out.effects.push(effect);
        // New or adjusted layers only depend on their own parent and
        // assets. Do not walk every previous trajectory per line of text.
        if matches!(
            op["op"].as_str(),
            Some("patch" | "set" | "key" | "unkey" | "text" | "caption")
        ) {
            p.check_clip(p.clip(&out.id)?)?;
        } else if i + 1 < items.len() {
            p.check()?
        }
    }
    if items.iter().any(|v| v["versionOnly"] == true) {
        crate::dialogue::link_existing(p, first)?;
    }
    p.check()?;
    progress(1., "完成")?;
    Ok(out)
}

/// Indexed rows and hand-selected edits share the same association rules.
/// Keep a linked layer's style, keys and user timing on subsequent edits.
pub fn text_edits(
    p: &mut Project,
    id: &str,
    rows: &[Value],
    media: &mut Media,
    progress: impl FnMut(f64, &str) -> Result<()>,
) -> Result<Outcome> {
    let mut seen = std::collections::HashSet::new();
    let items = rows
        .iter()
        .map(|row| {
            ensure!(row["op"] == "patch" && row["id"] == id, "文字不属于此素材");
            if let Some(op) = crate::reading::replacement(p, row)? {
                ensure!(
                    seen.insert(text(&op, "id")?),
                    "多个条目绑定同一图层，请只选一个"
                );
                Ok(op)
            } else {
                Ok(row.clone())
            }
        })
        .collect::<Result<Vec<_>>>()?;
    execute(p, &items, media, progress)
}
pub fn run(p: &Project, v: &Value) -> Result<(Project, Outcome)> {
    run_checked(p, v, || Ok(()))
}
pub(crate) fn run_checked(
    p: &Project,
    v: &Value,
    mut check: impl FnMut() -> Result<()>,
) -> Result<(Project, Outcome)> {
    let (draft, out) = run_inner(p, v, &mut check)?;
    p.allow_automation(&draft)?;
    Ok((draft, out))
}
// Direct controls remain available for protected layers. External callers
// and proposals are checked against the final dependency set above.
fn run_inner(
    p: &Project,
    v: &Value,
    mut check: impl FnMut() -> Result<()>,
) -> Result<(Project, Outcome)> {
    check()?;
    if let Some(base) = v.get("base") {
        ensure!(base == &p.revision, "工程已变化，请刷新后重试")
    }
    let items = v["ops"]
        .as_array()
        .or_else(|| v.as_array())
        .map(Vec::as_slice)
        .unwrap_or_else(|| std::slice::from_ref(v));
    let mut draft = p.clone();
    let out = execute(&mut draft, items, &mut Media::default(), |_, _| check())?;
    check()?;
    Ok((draft, out))
}
pub fn transaction(p: &Project, v: &Value) -> Result<(Project, String)> {
    let (draft, out) = run_inner(p, v, || Ok(()))?;
    Ok((draft, out.id))
}
