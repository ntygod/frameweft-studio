//! A static translucent mark may be split across several reordered shots.
//! Project *evidence* into the new film. Never copy the old inverse or a
//! brush stroke whose coordinates were measured against another encoding.
use super::*;
use crate::review::canvas::{Goal, Selection};
use crate::template::unmix;
use image::{RgbaImage, imageops};

#[derive(Clone, Serialize)]
pub(super) struct Recovery {
    pub(super) visits: Vec<Range>,
    pairs: Vec<Range>,
}

fn fixed(c: &Clip, slot: &crate::template::Slot) -> bool {
    c.shield.is_none()
        && c.plane.is_none()
        && c.touch.is_none()
        && c.warp.is_none()
        && c.motion.is_empty()
        && c.keys.is_empty()
        && c.x == 0.
        && c.y == 0.
        && c.scale == 1.
        && c.angle == 0.
        && c.tilt == 0.
        && c.opacity == 1.
        && c.fade_in == 0
        && c.fade_out == 0
        && !slot.suppressed
        && slot.dock.is_none()
        && slot.bottom.is_none()
        && slot.tint.is_empty()
        && slot.visible.is_empty()
        && slot.border.is_none()
}

fn matched(s: &Shot) -> bool {
    s.status == "matched" && s.registered && s.time_status == "aligned"
}

pub(super) fn locate(
    shots: &[Shot],
    parent: &Clip,
    src: &Clip,
    answer: &Decision,
    row: &mut Item,
) -> Option<()> {
    let slot = src.slot.as_ref()?;
    let refs = slot.recovered()?.untrimmed_pairs()?;
    if !fixed(src, slot) || parent.warp.is_some() || answer.candidate.is_some() {
        return None;
    }
    let mut mapped = Vec::new();
    let mut boxes = Vec::new();
    for [start, end] in src.observed_ranges() {
        let mut cursor = start;
        for s in shots {
            let Some([l, r]) = s.old_range else { continue };
            let (a, b) = (l.max(start), r.min(end));
            if a >= b {
                continue;
            }
            if a != cursor || !matched(s) {
                return None;
            }
            cursor = b;
            let from = time(s, [l, r], a, true)?;
            let to = time(s, [l, r], b, true)?;
            if from >= to {
                return None;
            }
            mapped.push([from, to]);
            boxes.push(crate::migration::project_rect(
                s.old_uv_to_new_uv?,
                src.rect,
            )?);
        }
        if cursor != end {
            return None;
        }
    }
    // The overlay is stationary in canvas coordinates. Shot-dependent
    // reframing requires separate layers, even when every match is unique.
    if boxes.is_empty() {
        return None;
    }
    let mut rect = [0.; 4];
    for k in 0..4 {
        let mid = boxes.len() / 2;
        boxes.select_nth_unstable_by(mid, |a, b| a[k].total_cmp(&b[k]));
        rect[k] = boxes[mid][k];
    }
    if !valid_rect(rect)
        || boxes.iter().any(|b| {
            (0..2).any(|i| {
                (rect[i] - b[i]).abs().max((rect[i + 2] - b[i + 2]).abs()) > rect[i + 2] * 0.025
            })
        })
    {
        return None;
    }
    mapped.sort_unstable();
    if mapped.windows(2).any(|w| w[0][1] > w[1][0]) {
        return None;
    }
    let visits = crate::ranges::union(mapped);
    let range = [visits.first()?[0], visits.last()?[1]];
    let within = |t| visits.iter().any(|&[a, b]| (a..b).contains(&t));
    let map = |f| {
        let s = shots
            .iter()
            .find(|s| s.old_range.is_some_and(|[a, b]| (a..b).contains(&f)))?;
        if !matched(s) {
            return None;
        }
        time(s, s.old_range?, f, false)
    };
    let at = map(row.old_at)?;
    if !within(at)
        || answer.range.is_some_and(|r| r != range)
        || answer.at.is_some_and(|t| t != at)
        || answer.rect.is_some_and(|r| r != rect)
    {
        return None;
    }
    let mut pairs = Vec::with_capacity(refs.len());
    for [seen, clear] in refs {
        let on = map(parent.timeline(seen))?;
        let off = map(parent.timeline(clear))?;
        if !within(on) || within(off) {
            return None;
        }
        pairs.push([on, off]);
    }
    row.shot = shots.iter().position(|s| {
        s.old_range
            .is_some_and(|[a, b]| (a..b).contains(&row.old_at))
    });
    row.options.clear();
    row.bind_only = false;
    row.status = "matched".into();
    row.range = Some(range);
    row.at = Some(at);
    row.rect = Some(rect);
    let keep = slot.replacement.is_empty();
    row.graphic = Some(if keep { "recover" } else { "replace" }.into());
    row.detail = if keep {
        "用新版露底帧重新提取，保留原画面"
    } else {
        "重新提取透明度后沿用替换图"
    }
    .into();
    row.recovery = Some(Recovery { visits, pairs });
    Some(())
}

fn thumbnail(layer: &unmix::Layer) -> RgbaImage {
    let mut im = layer.artwork();
    for p in im.pixels_mut() {
        let a = p[3] as u16;
        for q in &mut p.0[..3] {
            *q = ((*q as u16 * a + 127) / 255) as u8;
        }
    }
    imageops::resize(&im, 96, 96, imageops::FilterType::Triangle)
}

fn compare(old: &unmix::Layer, new: &unmix::Layer) -> Result<Value> {
    let (a, b) = (thumbnail(old), thumbnail(new));
    let (mut shared, mut total, mut error) = (0u64, 0u64, 0u64);
    for (p, q) in a.pixels().zip(b.pixels()) {
        shared += p[3].min(q[3]) as u64;
        total += p[3].max(q[3]) as u64;
        for k in 0..3 {
            error += p[k].abs_diff(q[k]) as u64;
        }
    }
    let overlap = shared as f64 / total.max(1) as f64;
    let difference = error as f64 / (3 * total.max(1)) as f64;
    ensure!(
        overlap > 0.65 && difference < 0.32,
        "新旧图形的透明度或颜色不一致，请在新版重新提取后绑定"
    );
    let check = new.needs_review() || overlap < 0.86 || difference > 0.15;
    Ok(
        json!({"status":if check {"review"}else{"matched"},"score":overlap,
        "reason":if check {"请核对半透明边缘和背景"}else{"透明图形重新提取"},
        "method":"paired-backgrounds","premultipliedDifference":difference,"recovery":new.report()}),
    )
}

pub(super) fn install(
    old: &Project,
    src: &Clip,
    p: &mut Project,
    root: &str,
    row: &Item,
    recovery: &Recovery,
    assets: &mut BTreeMap<String, String>,
    link_images: bool,
    mut progress: impl FnMut(f64) -> Result<()>,
) -> Result<(String, Selection, Value)> {
    let slot = src.slot.as_ref().unwrap();
    let rect = row.rect.unwrap();
    let [start, end] = row.range.unwrap();
    ensure!(
        p.clip(root)?.warp.is_none(),
        "请在新片变速前重新提取透明图形"
    );
    ensure!(
        !p.clips.iter().any(|c| c.parent == root
            && c.object_kind() == src.object_kind()
            && recovery.visits.iter().any(|&v| overlaps(span(c), v) > 0
                && crate::ocr::overlap(c.region(v[0].max(c.start)), rect) > 0.5)),
        "该位置已有图形，请绑定新版图层"
    );
    let replacement = if slot.replacement.is_empty() {
        String::new()
    } else {
        let asset = old.asset(&slot.replacement)?;
        let id = transfer::link_image(p, asset, link_images, || progress(0.03))?;
        assets.insert(id.clone(), asset.digest.clone());
        id
    };
    let cmd = json!({"id":root,"start":start,"end":end,"rect":rect,"pairs":recovery.pairs,
        "blend":slot.recovered().and_then(unmix::Layer::blend_request)});
    let id = unmix::solve_visits(p, &cmd, &recovery.visits, |t, _| progress(0.05 + 0.9 * t))?;
    let c = p.clips.iter_mut().find(|c| c.id == id).unwrap();
    let s = c.slot.as_mut().unwrap();
    s.fit.clone_from(&slot.fit);
    s.focus = slot.focus;
    s.label.clone_from(&slot.label);
    s.replacement.clone_from(&replacement);
    let verdict = compare(slot.recovered().unwrap(), s.recovered().unwrap())?;
    let goal = Goal::RecoverMark {
        visits: recovery.visits.clone(),
        replacement,
    };
    Ok((
        id,
        Selection {
            source_id: root.into(),
            frame: row.at.unwrap(),
            rect: Some(rect),
            evidence: "paired-backgrounds".into(),
            goal,
        },
        verdict,
    ))
}
