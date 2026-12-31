//! Shared Studio, workflow and whole-project MCP projection. Build JSON for
//! at most one page. IDs, families and visit windows come from the editor.
use crate::model::{Clip, Project};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

pub use crate::objects::{present, snapshot};

pub fn related<'a>(p: &'a Project, id: &str, scope: &str) -> Result<Vec<&'a Clip>> {
    let source = p.clip(id)?;
    let mut rows = match scope {
        "appearance" => vec![source],
        "field" => {
            ensure!(!source.param.is_empty(), "此处没有模板字段");
            p.clips
                .iter()
                .filter(|c| c.param == source.param && c.object_kind() == source.object_kind())
                .collect()
        }
        "object" if source.object_id.is_empty() => vec![source],
        "object" => p
            .clips
            .iter()
            .filter(|c| c.object_id == source.object_id)
            .collect(),
        _ => anyhow::bail!("请选择本次出现、已确认对象或同模板字段"),
    };
    rows.sort_unstable_by_key(|c| (c.start, c.track, &c.id));
    Ok(rows)
}

/// Only answer a question about two explicitly supplied addresses.
pub fn pair(p: &Project, a: &str, b: &str) -> Result<Value> {
    let (left, right) = (p.clip(a)?, p.clip(b)?);
    ensure!(
        a != b && left.object_kind() == right.object_kind(),
        "请选择同类的两个位置"
    );
    Ok(
        json!({"base": p.revision, "same": left.object_id() == right.object_id(),
        "excluded": crate::objects::excluded(left, right)}),
    )
}

pub fn page(p: &Project, args: &Value) -> Result<Value> {
    let offset = args
        .get("offset")
        .map_or(Ok(0), |v| v.as_u64().context("offset 需为非负整数"))? as usize;
    let frame = args
        .get("frame")
        .map(|v| v.as_i64().context("请输入时间线帧号"))
        .transpose()?;
    ensure!(
        frame.is_none_or(|t| (0..p.duration()).contains(&t)),
        "帧号超出工程范围"
    );
    let mut rows = if let Some(id) = args.get("id") {
        let scope = args["scope"].as_str().unwrap_or("appearance");
        related(p, id.as_str().context("请输入图层 ID")?, scope)?
    } else {
        ensure!(args.get("scope").is_none(), "请指定出现位置");
        let mut rows: Vec<_> = p.clips.iter().collect();
        rows.sort_unstable_by_key(|c| (c.start, c.track, &c.id));
        rows
    };
    rows.retain(|c| c.len > 0 && !matches!(c.kind.as_str(), "audio" | "adjustment"));
    let total = rows.len();
    let mut items = Vec::with_capacity(total.saturating_sub(offset).min(64));
    for c in rows.into_iter().skip(offset).take(64) {
        let mut item = crate::objects::appearance(p, c);
        if item.get("visits").is_none() {
            item["visits"] = json!([[c.start, c.end()]]);
        }
        item["coverage"] = json!(crate::objects::coverage(p, &c.id, [c.start, c.end()])?);
        item["objectId"] = c.object_id().into();
        item["confirmed"] = (!c.object_id.is_empty()).into();
        item["kind"] = c.object_kind().into();
        item["family"] = c.object_kind().into();
        item["risks"] = risks(p, c, 0)["items"].take();
        if let Some(t) = frame {
            item["observation"] = crate::objects::observation(p, c, t);
        }
        items.push(item);
    }
    Ok(json!({"base":p.revision,"durable":true,"offset":offset,"total":total,"items":items}))
}

pub fn risks(p: &Project, c: &Clip, offset: usize) -> Value {
    let findings = crate::quality::tracking(p, c);
    let all = findings
        .iter()
        .flat_map(|e| e.ranges.iter().map(move |r| (e, r)));
    let total = all.clone().count();
    let items = all
        .skip(offset)
        .take(32)
        .map(|(e, r)| json!({"range":r,"code":e.code,"action":e.action,"label":e.message}))
        .collect::<Vec<_>>();
    json!({"base":p.revision,"id":c.id,"offset":offset,"total":total,"items":items})
}
