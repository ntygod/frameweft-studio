//! Inspect one edit against the delivered composite, not against a crop or
//! an isolated layer. A zero is an observation, not an occlusion diagnosis.
use super::*;
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct TextProof {
    pub id: String,
    pub frame: i64,
    pub pixels: Option<u64>,
    pub rect: Option<[u32; 4]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<&'static str>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Inspection {
    pub deltas: Vec<Value>,
    /// One per requested region, or empty when the canvases differ.
    pub within: Vec<Difference>,
    pub targets: Vec<TextProof>,
    pub comparisons: usize,
    pub reused: bool,
}

// Local to the renderer. Retain small facts, never decoded images. Changing
// an unrelated shot does not invalidate this frame. A proxy, nested timeline
// or large mask falls back to direct composition instead of a partial key.
#[derive(Default)]
pub(crate) struct ProofCache(std::collections::VecDeque<(Key, Inspection)>);

#[derive(PartialEq)]
struct Key {
    frame: i64,
    state: Box<[u8]>,
    media: Vec<crate::memo::Identity>,
}

fn key(
    old: &Project,
    current: &Project,
    frame: i64,
    ids: &[(&str, &str)],
    areas: &[Option<[f64; 4]>],
) -> Option<Key> {
    let mut bytes = vec![0; 64 << 10];
    let mut dst = &mut bytes[..];
    let mut media = Vec::new();
    for p in [old, current] {
        if !p.reels.is_empty() || p.clips.iter().any(|c| c.subframe.is_some()) {
            return None;
        }
        for asset in &p.assets {
            if asset.preview {
                return None;
            }
            media.push(crate::memo::identity(&asset.path).ok()?);
        }
        serde_json::to_writer(
            &mut dst,
            &(
                p.width,
                p.height,
                p.rate(),
                p.overscan,
                p.duration_floor,
                &p.master,
                &p.assets,
                &p.clips,
            ),
        )
        .ok()?;
    }
    serde_json::to_writer(&mut dst, &(ids, areas)).ok()?;
    let left = dst.len();
    bytes.truncate(bytes.len() - left);
    Some(Key {
        frame,
        state: bytes.into_boxed_slice(),
        media,
    })
}

fn independent(c: &Clip) -> bool {
    (c.object_kind() == "text" || c.slot.as_ref().is_some_and(|s| s.role == "mark"))
        && !c
            .slot
            .as_ref()
            .is_some_and(|s| s.flow.is_some() || !s.group.is_empty())
        && !c.cue.as_ref().is_some_and(|q| !q.group.is_empty())
}

/// Count one edit's visible contribution in the final composite. The host
/// owns scope and sampling. All other content and transforms stay fixed.
pub fn inspect_text(
    before: &Project,
    after: &Project,
    frame: i64,
    draw: &mut Renderer,
    areas: &[Option<[f64; 4]>],
    ids: &[&str],
    stop: &AtomicBool,
) -> Result<Inspection> {
    let pairs = ids.iter().map(|&id| (id, id)).collect::<Vec<_>>();
    inspect_text_pairs(before, after, frame, draw, areas, &pairs, stop)
}

/// Match a selected segment to its own pre-split baseline. Pairs are
/// (original appearance, resulting piece) from the transaction receipt.
/// Never substitute another member of a confirmed object or template.
pub fn inspect_text_pairs(
    before: &Project,
    after: &Project,
    frame: i64,
    draw: &mut Renderer,
    areas: &[Option<[f64; 4]>],
    ids: &[(&str, &str)],
    stop: &AtomicBool,
) -> Result<Inspection> {
    let running = || -> Result<()> {
        anyhow::ensure!(!stop.load(Ordering::Relaxed), "核对已取消");
        Ok(())
    };
    running()?;
    let mut targets: Vec<_> = ids
        .iter()
        .map(|&(_, id)| TextProof {
            id: id.to_string(),
            frame,
            pixels: None,
            rect: None,
            reason: None,
        })
        .collect();
    if (after.width, after.height) != (before.width, before.height) {
        for target in &mut targets {
            target.reason = Some("canvas_changed");
        }
        let (deltas, _) = compare_areas(before, after, frame, draw, areas)?;
        return Ok(Inspection {
            deltas,
            within: Vec::new(),
            targets,
            comparisons: 0,
            reused: false,
        });
    }

    let old = before.frame_view(frame);
    let mut current = after.frame_view(frame);
    let stamp = key(&old, &current, frame, ids, areas);
    if let Some(k) = &stamp
        && let Some((_, proof)) = draw.proofs.0.iter().find(|(prev, _)| prev == k)
    {
        return Ok(Inspection {
            comparisons: 0,
            reused: true,
            ..proof.clone()
        });
    }
    let missing = old
        .assets
        .iter()
        .chain(&current.assets)
        .any(|a| !a.online());
    let mut probes = Vec::with_capacity(ids.len());
    for (slot, row) in targets.iter_mut().enumerate() {
        let Ok(base) = old.clip(ids[slot].0) else {
            row.reason = Some("no_baseline");
            continue;
        };
        let Some(index) = current.clips.iter().position(|c| c.id == row.id) else {
            row.reason = Some("no_observation");
            continue;
        };
        let c = &current.clips[index];
        if missing {
            row.reason = Some("media_missing");
        } else if !base.applies(frame) || !c.applies(frame) {
            row.reason = Some("no_observation");
        } else if base.kind != c.kind
            || base.parent != c.parent
            || (base.id != c.id
                && (base.track != c.track
                    || base.start > c.start
                    || base.end() < c.end()
                    || base.local(frame) != c.local(frame)))
            || c.object_kind() != base.object_kind()
            || !independent(c)
            || !independent(base)
        {
            row.reason = Some("not_independent");
        } else if c.object_kind() == "graphic" {
            let from = &base.slot.as_ref().unwrap().replacement;
            let to = &c.slot.as_ref().unwrap().replacement;
            if from == to {
                row.reason = Some("unchanged_graphic");
                row.pixels = Some(0);
            } else {
                // A replacement can be the only reference to an asset in
                // this frame. Reattach the original for the isolated render.
                if !from.is_empty() && !current.assets.iter().any(|a| a.id == *from) {
                    current.assets.push(old.asset(from)?.clone());
                }
                probes.push((slot, index, base));
            }
        } else if base.text == c.text {
            row.reason = Some("unchanged_text");
            row.pixels = Some(0);
        } else {
            probes.push((slot, index, base));
        }
    }

    let original = draw.frame(&old, frame, false)?;
    running()?;
    // Reuse the lowest editable title's underlay. A patch instead reuses
    // decoded repair support. Managed stacks and interleaved video use the
    // full renderer. frame() above discarded any previous gesture cache.
    let anchor = probes
        .iter()
        .filter(|(_, _, c)| c.object_kind() == "text")
        .map(|&(_, i, _)| (i, &current.clips[i]))
        .min_by_key(|(i, c)| (c.kind != "patch", c.track, *i))
        .filter(|(_, c)| c.kind == "patch" || !current.managed())
        .map(|(_, c)| c.id.clone());
    // A reverted graphic may be below the text cache or change the plate.
    // Finish the text probes first and use full composition for graphics.
    probes.sort_by_key(|(_, _, c)| c.object_kind() == "graphic");
    let mut render = |p: &Project, graphic: bool| match &anchor {
        Some(id) if !graphic => draw.type_drag(p, frame, id),
        _ => draw.frame(p, frame, false),
    };
    let candidate = render(&current, false)?;
    let (deltas, within) = compare_pixels(&original, &candidate, frame, areas);
    drop(original);
    for &(slot, index, base) in &probes {
        running()?;
        let c = &mut current.clips[index];
        let other = if base.object_kind() == "graphic" {
            let original = base.slot.as_ref().unwrap().replacement.clone();
            let value = std::mem::replace(&mut c.slot.as_mut().unwrap().replacement, original);
            let other = render(&current, true)?;
            current.clips[index].slot.as_mut().unwrap().replacement = value;
            other
        } else {
            // Compose remaps attributed runs. Restore the original runs
            // explicitly instead of trying to infer them from two edits.
            let text = std::mem::replace(&mut c.text, base.text.clone());
            let typeset = std::mem::replace(&mut c.typeset, base.typeset.clone());
            let other = render(&current, false)?;
            let c = &mut current.clips[index];
            c.text = text;
            c.typeset = typeset;
            other
        };
        let (delta, _) = difference(&other, &candidate, &[]);
        targets[slot].pixels = Some(delta.pixels);
        targets[slot].rect = delta.rect;
    }
    running()?;
    let report = Inspection {
        deltas,
        within,
        targets,
        comparisons: probes.len(),
        reused: false,
    };
    if let Some(k) = stamp {
        draw.proofs.0.retain(|(prev, _)| prev.frame != frame);
        draw.proofs.0.push_front((k, report.clone()));
        draw.proofs.0.truncate(48);
    }
    Ok(report)
}
