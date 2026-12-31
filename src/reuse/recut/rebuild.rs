//! Reacquire source geometry on the new cut. Only an editing decision
//! (wording or a replacement image) may survive the original observation.
use super::*;
use crate::review::canvas::{Goal, Selection};

// New patches in one trial can share a template input, independently of
// object identity. Never attach them to a field in the destination by name.
pub(super) fn fields(
    p: &mut Project,
    targets: BTreeMap<String, (usize, &str)>,
    report: &mut [Value],
) {
    if targets.is_empty() {
        return;
    }
    let mut patches = Vec::with_capacity(targets.len());
    for (i, c) in p.clips.iter_mut().enumerate() {
        if let Some(&(row, key)) = targets.get(&c.id) {
            // A new motif has a provisional name assigned by the detector.
            c.param.clear();
            patches.push((i, row, key));
        }
    }
    let mut taken: BTreeSet<_> = crate::template::fields(p)
        .into_keys()
        .chain(p.variants.iter().flat_map(|r| r.keys().cloned()))
        .collect();
    taken.insert("name".into());
    let mut names = BTreeMap::new();
    for (i, row, key) in patches {
        let c = &mut p.clips[i];
        let field = names
            .entry((key, crate::template::input(c)))
            .or_insert_with(|| {
                if taken.insert(key.to_owned()) {
                    return key.to_owned();
                }
                let stem = &key[..key.floor_char_boundary(232)];
                (2..)
                    .map(|n| format!("{stem}_{n}"))
                    .find(|k| taken.insert(k.clone()))
                    .unwrap()
            });
        c.param.clone_from(field);
        report[row]["field"] = json!(field);
    }
}

pub(super) fn mark(c: &Clip) -> bool {
    c.kind == "patch"
        && c.plane.is_none()
        && c.touch.is_none()
        && c.keys.is_empty()
        && c.slot.as_ref().is_some_and(|s| {
            s.role == "mark"
                && s.recovered().is_none()
                && !s.replacement.is_empty()
                && !s.suppressed
                && s.bottom.is_none()
                && s.tint.is_empty()
                && s.visible.is_empty()
        })
}

/// Capture the newly fitted style on this cut. A replacement remains
/// editable, and clearing it restores this cut's own original pixels.
pub(super) fn text_goal(
    p: &mut Project,
    id: &str,
    source: &Clip,
    range: Range,
    original: &str,
    text: &str,
) -> Result<Goal> {
    if crate::template::observed_text(source) {
        let c = p
            .clips
            .iter_mut()
            .find(|c| c.id == id)
            .context("未找到新建的文字层")?;
        crate::template::remember_text(c);
        if original == text {
            return Ok(Goal::KeepText {
                range,
                original: original.to_owned(),
            });
        }
    }
    Ok(Goal::Text {
        range,
        original: original.to_owned(),
        text: text.to_owned(),
    })
}

pub(super) fn install(
    old: &Project,
    src: &Clip,
    p: &mut Project,
    root: &str,
    row: &Item,
    answer: &Decision,
    media: &mut Media,
    assets: &mut BTreeMap<String, String>,
    link_images: bool,
    mut progress: impl FnMut(f64) -> Result<()>,
) -> Result<(String, Selection, Value)> {
    let range = row.range.context("请确认在新片中的时段")?;
    let t = row.at.context("请指定新版参考帧")?;
    let rect = row.rect.context("请在新版原片上重新框选")?;
    ensure!(
        !p.clips.iter().any(|c| c.parent == root
            && c.kind == "patch"
            && c.applies(t)
            && crate::ocr::overlap(rect, c.region(t)) >= 0.65),
        "此处已有修复，请核对并绑定已有图层"
    );
    let (id, goal, verdict) = if let Some(plane) = &src.plane {
        let (quad, verdict) =
            crate::migration::plane_seed(old, &src.id, row.old_at, p, root, t, rect)?;
        progress(0.1)?;
        let original = answer.original.as_ref().unwrap_or(&src.original);
        ensure!(!original.trim().is_empty(), "请确认平面上的原文");
        let text = answer
            .text
            .as_ref()
            .unwrap_or(if row.preserve { original } else { &src.text });
        // The board already includes its coloured rim. A second letter
        // search inside it can drift onto the background at every recut.
        let registered_board = plane.auto_paint_area().is_some() && verdict["status"] == "matched";
        let cmd = json!({"op":"patch","id":root,"t":t,"rect":crate::plane::rect(quad),"quad":quad,
            "manual":registered_board,
            "projected":true,"fitStyle":true,"start":range[0],"end":range[1],
            "text":text,"original":original,"method":plane.method});
        let out = crate::api::execute(p, &[cmd], media, |s, _| progress(0.1 + 0.9 * s))?;
        let goal = text_goal(p, &out.id, src, range, original, text)?;
        (out.id, goal, verdict)
    } else {
        let slot = src.slot.as_ref().context("缺少替换图形")?;
        let image = old.asset(&slot.replacement)?;
        let replacement = transfer::link_image(p, image, link_images, || progress(0.03))?;
        assets.insert(replacement.clone(), image.digest.clone());
        let verdict = crate::migration::compare_region(
            old,
            &src.parent,
            row.old_at,
            src.region(row.old_at),
            p,
            root,
            t,
            rect,
        )?;
        ensure!(
            verdict["status"] == "matched",
            "原图形轮廓未对应，请重新框选或绑定"
        );
        let sample = json!({"id":root,"t":t,"start":range[0],"end":range[1],"rect":rect});
        let mut plan = crate::blueprint::search(p, &sample, |s| progress(0.1 + s * 0.7))?;
        let layers = plan["layers"].as_array_mut().context("新片中未找到图形")?;
        layers.retain(|v| {
            v["enabled"] == true
                && v["role"] == "mark"
                && v["reference"] == true
                && v["ambiguous"] != true
                && v["matchedRange"] == json!(range)
        });
        ensure!(
            layers.len() == 1,
            "图形存在副本或时段不完整，请确认选区和时段"
        );
        layers[0]["replacement"] = json!(replacement);
        layers[0]["fit"] = json!(slot.fit);
        let id = crate::template::reconstruct(p, &plan, |s| progress(0.8 + s * 0.2))?;
        (id, Goal::ReplaceMark { range, replacement }, verdict)
    };
    let selection = Selection {
        source_id: root.into(),
        frame: t,
        rect: Some(rect),
        evidence: "rebound".into(),
        goal,
    };
    Ok((id, selection, verdict))
}
