//! A strict local text change may introduce two extra clips. Compare a
//! replay with the proposed pieces *before* reducing it to one logical
//! property edit. A valid proposal can come from another process, so child
//! IDs and a newly allocated identity will differ. Every other field,
//! including timing, source bindings, matte, style and position, must match.
use super::{BTreeMap, BTreeSet, Group, Project, Result, api, json};
use crate::review::{Delta, delta};

pub(super) type Pieces = BTreeMap<String, String>;

pub(super) fn reduce(
    base: &Project,
    reference: &Project,
    proposed: &Project,
    receipt: &api::Outcome,
    changes: &mut [Group],
) -> Result<Pieces> {
    let mut pieces = Pieces::new();
    let mut children = BTreeSet::new();
    'each: for fx in receipt.effects.iter().filter(|e| e.op == "setTextSpan") {
        let id = &fx.before[0].id;
        let source = base.clip(id)?;
        let Some(start) = proposed.clips.iter().position(|c| c.id == *id) else {
            continue;
        };
        let end = start + fx.after.len();
        let Some(slice) = proposed.clips.get(start..end) else {
            continue;
        };
        if source.object_id.is_empty() {
            let name = &slice[0].object_id;
            if name.is_empty()
                || base
                    .clips
                    .iter()
                    .chain(&proposed.clips[..start])
                    .chain(&proposed.clips[end..])
                    .any(|c| c.object_id() == name)
            {
                continue;
            }
        }
        let mut result = None;
        for (i, (address, c)) in fx.after.iter().zip(slice).enumerate() {
            if i > 0 && base.clip(&c.id).is_ok() {
                continue 'each;
            }
            let expected = reference.clip(&address.id)?;
            if address.id == fx.id {
                result = Some(c)
            }
            if std::ptr::eq(c, expected) {
                continue;
            }
            let mut check = expected.clone();
            check.id.clone_from(&c.id);
            if source.object_id.is_empty() {
                check.object_id.clone_from(&slice[0].object_id)
            }
            if address.id == fx.id && expected.text != c.text {
                // A different replacement remains a wrong_value, not
                // permission to change the attributed runs arbitrarily.
                check.typeset = source.typeset.clone();
                check.text.clone_from(&source.text);
                crate::compose::replace(&mut check, c.text.clone());
            }
            if c.kind != check.kind || c.asset != check.asset || delta(&check, c)?.is_some() {
                continue 'each;
            }
        }
        if let Some(result) = result {
            pieces.insert(id.clone(), result.id.clone());
            children.extend(slice[1..].iter().map(|c| c.id.as_str()));
        }
    }
    if !pieces.is_empty() {
        for group in changes {
            group.edits.retain(|edit| {
                !matches!(edit, Delta::Insert { clip, .. } if children.contains(clip.0.id.as_str()))
            });
            for edit in &mut group.edits {
                if let Delta::Update { id, fields } = edit
                    && let Some(next) = pieces.get(id)
                {
                    *fields = BTreeMap::from([("text".into(), json!(proposed.clip(next)?.text))]);
                }
            }
        }
    }
    Ok(pieces)
}
