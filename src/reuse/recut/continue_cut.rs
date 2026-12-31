//! Read-only continuation after another editor saves a version. Only the
//! link to an existing target can survive. A previous approval never does.
use super::*;

pub(super) fn inspect(
    old: &Project,
    accepted: &Project,
    current: &Project,
    previous: Request,
    stop: &AtomicBool,
) -> Result<Value> {
    let target = &previous.target_id;
    ensure!(
        previous.schema == SCHEMA
            && previous.origin == old.revision
            && previous.base == accepted.revision
            && previous.key
                == binding(old, accepted, &previous.source_id, target, || running(stop))?,
        "请提供采纳时保存的两个工程和对应的续做清单"
    );
    let source = |p: &Project| {
        let c = root(p, target)?;
        let video = crate::memo::visual(p, c, || running(stop))?;
        review::object_hash(&(c, video, p.width, p.height, p.overscan))
    };
    ensure!(
        source(accepted)? == source(current)?,
        "片源、画布或原片轨道已改变，请重新核对镜头"
    );
    let mut req = Request {
        source_id: previous.source_id,
        target_id: previous.target_id,
        templates: previous.templates,
        neighbors: previous.neighbors,
        ..Request::default()
    };
    let survey = survey(old, current, &req, |_| running(stop))?;
    req.origin = old.revision.clone();
    req.base = current.revision.clone();
    req.schema = SCHEMA.into();
    req.key = survey.key.clone();
    let rows = survey.items(old, current, &req)?;
    let mut carried = vec![];
    let mut changed = vec![];
    let mut pending = vec![];
    for row in rows {
        let Some(answer) = previous.decisions.get(&row.id) else {
            continue;
        };
        let mut choice = Decision::default();
        match answer.action {
            Action::Skip | Action::Reject => {
                choice.action = answer.action.clone();
                carried.push(row.id.clone());
            }
            Action::Keep if row.kind != "steps" => {
                let target = answer
                    .existing
                    .as_deref()
                    .context("找不到上次保留的图层编号")?;
                let prior = accepted.clip(target)?;
                // The same words on another copy do not constitute a link.
                // Retime, split, deletion and replacement need a fresh choice.
                let after = current.clip(target).ok().filter(|c| {
                    c.kind == prior.kind
                        && c.object_kind() == prior.object_kind()
                        && c.parent == prior.parent
                        && span(c) == span(prior)
                        && c.time_key() == prior.time_key()
                        && c.offset == prior.offset
                        && !c.hidden
                });
                if let Some(c) = after {
                    choice.action = Action::Keep;
                    choice.existing = Some(c.id.clone());
                    choice.range = Some(span(c));
                    choice.at = Some(anchor(c));
                    choice.candidate = answer.candidate;
                    if review::object_hash(c)? != review::object_hash(prior)? {
                        changed.push(json!({"id":row.id, "targetId":c.id,
                            "before":prior.text, "current":c.text,"range":span(c)}));
                    } else {
                        carried.push(row.id.clone());
                    }
                } else {
                    pending.push(row.id.clone());
                }
            }
            _ => pending.push(row.id.clone()),
        }
        req.decisions.insert(row.id, choice);
    }
    let mut result = survey.inspect(old, current, req)?;
    result["continuation"] = json!({
        "from":accepted.revision,"base":current.revision,
        "retained":carried,"edited":changed,"pending":pending
    });
    Ok(result)
}
