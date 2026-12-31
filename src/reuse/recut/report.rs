//! Describe the actual layer and remeasure type on this cut. Only the
//! placement can be reused. Checks always refer to the current draft.
use super::*;

pub(super) fn work(
    row: &Item,
    answer: &Decision,
    trial: &cache::Trial,
    span: Range,
    proof: Option<&Value>,
) -> Value {
    let placement = if answer.action == Action::Keep {
        "kept"
    } else if answer.action == Action::Design {
        "existingPlane"
    } else if trial.hits.contains(&row.id) {
        "previousTrial"
    } else if row.kind == "steps" {
        "recipe"
    } else if matches!(row.kind.as_str(), "text" | "caption") {
        "title"
    } else {
        "newCut"
    };
    let alternatives: Vec<_> = row
        .options
        .iter()
        .filter_map(|s| s.new_range)
        .filter(|s| overlaps(*s, span) == 0)
        .collect();
    json!({
        "placement":placement,
        "reworded":trial.reworded.contains(&row.id),
        "checkedFrames":proof.and_then(|p| p["uniqueFrames"].as_u64()).unwrap_or(0),
        "otherRanges":alternatives
    })
}

pub(super) fn balance(c: &mut Clip, lines: u8) -> Result<()> {
    ensure!((2..=3).contains(&lines), "请将换行上限设为两行或三行");
    crate::compose::Edit {
        adapt: Some(crate::compose::Adapt::Balance),
        lines: Some(lines),
        ..Default::default()
    }
    .apply(c)?;
    Ok(())
}

// A suggestion measures this frame only. The user must request a new
// preview with the chosen line limit before any additional pixels change.
fn reflow(p: &Project, c: &Clip, t: i64, mut size: f64) -> Vec<Value> {
    let mut options = Vec::new();
    if !matches!(c.kind.as_str(), "text" | "caption")
        || c.text.contains(['\n', '\r'])
        || c.typeset
            .as_ref()
            .is_some_and(|s| s.adapt == crate::compose::Adapt::Locked)
    {
        return options;
    }
    for lines in [2, 3] {
        let mut probe = c.clone();
        if balance(&mut probe, lines).is_err() {
            continue;
        }
        let Ok(info) = crate::compose::summary(p, &probe, t) else {
            continue;
        };
        let fitted = info["size"].as_f64().unwrap_or_default();
        if fitted > size * 1.05 && info["lines"].as_u64().unwrap_or_default() > 1 {
            options.push(json!({
                "balanceLines":lines,"frame":t,"wrapped":crate::compose::wrap(&probe, &probe.text),
                "size":fitted,"emPx":info["emPx"],"bounds":info["bounds"],"notes":info["notes"]
            }));
            size = fitted;
        }
    }
    options
}

/// Report projected em size, not the height of any particular glyph. For a
/// moving surface, also check the sampled ends, where perspective may differ.
pub(super) fn layout(p: &Project, c: &Clip, proof: &mut Value) {
    if !c.lettering()
        || c.text.trim().is_empty()
        || c.decal().is_some()
        || crate::template::original_word(c)
        || !crate::compose::enabled(c)
    {
        return;
    }
    let Some(at) = proof["frame"].as_i64() else {
        return;
    };
    let mut frames = vec![at];
    if c.plane.is_some() || !c.keys.is_empty() || c.cue.is_some() {
        for sample in proof["samples"].as_array().into_iter().flatten() {
            if let Some(f) = sample["frame"].as_i64()
                && f != at
                && c.applies(f)
            {
                frames.push(f)
            }
        }
    }
    let mut samples = vec![];
    let mut risk = None;
    for f in frames {
        let info = match crate::compose::summary(p, c, f) {
            Ok(info) => info,
            Err(e) => {
                risk.get_or_insert(("type_error", f, e.to_string()));
                samples.push(json!({"frame":f,"error":e.to_string()}));
                continue;
            }
        };
        let size = info["size"].as_f64().unwrap_or(c.size);
        let limit = c.slot.as_ref().map_or(0.8, |s| s.min_scale);
        let em = info["emPx"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_f64)
            .reduce(f64::min);
        if let Some(note) = info["notes"][0].as_str() {
            risk.get_or_insert(("layout", f, note.to_owned()));
        } else if size < c.size * limit {
            risk.get_or_insert((
                "small_type",
                f,
                format!(
                    "文字缩至原字号的 {:.0}%，请检查换行或精简文案",
                    size / c.size * 100.
                ),
            ));
        } else if let Some(px) = em.filter(|x| *x < 12.) {
            risk.get_or_insert((
                "small_type",
                f,
                format!("画面上最小字号约 {px:.1} 像素，请按实际尺寸检查可读性"),
            ));
        }
        samples.push(json!({
            "frame":f,"size":size,"emPx":info["emPx"],"lines":info["lines"],
            "bounds":info["bounds"],"notes":info["notes"],"compression":info["compression"]
        }));
    }
    proof["layout"] = json!({"requestedSize":c.size,"samples":samples});
    if let Some(size) = samples[0]["size"].as_f64().filter(|s| *s < c.size * 0.8)
        && matches!(c.kind.as_str(), "text" | "caption")
    {
        proof["layout"]["alternatives"] = json!(reflow(p, c, at, size));
    }
    if let Some((code, frame, label)) = risk {
        if proof["status"] == "ready" {
            proof["status"] = "review".into();
        }
        if let Some(list) = proof["risks"].as_array_mut() {
            list.push(json!({"code":code,"frame":frame,"label":label}));
        }
    }
}
