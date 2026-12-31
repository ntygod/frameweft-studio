//! Resolve an edit against a single revision, before mutating any row.
//! The host supplies effective protection (including tracks) and generates
//! a new identity only after all addressed appearances have been checked.
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy)]
pub struct Appearance<'a> {
    pub id: &'a str,
    /// Empty for an independent appearance, whose public identity is its id.
    pub group: &'a str,
    pub kind: &'a str,
    pub protected: bool,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Change {
    Link { existing: Option<String> },
    Unlink,
    Text(String),
}
#[derive(Debug, Eq, PartialEq)]
pub struct Plan {
    /// Indices into the supplied slice. Links preserve the caller's order.
    pub targets: Vec<usize>,
    pub change: Change,
}

/// Resolve exactly one appearance-local edit. Visits must be sorted,
/// non-overlapping and split at changes of clock direction. Touching visits
/// are intentionally distinct even if they show the same source frame.
pub fn text_interval<'a>(
    revision: &str,
    request: &'a Value,
    [start, end]: [i64; 2],
    visits: impl Iterator<Item = [i64; 2]>,
) -> Result<([i64; 2], &'a str)> {
    if let Some(base) = request.get("base") {
        ensure!(base == revision, "工程已变化，请刷新对象列表");
    }
    let text = request["text"].as_str().context("请指定替换内容")?;
    ensure!(text.len() < 100_000, "文字内容过长");
    let range = match (request.get("range"), request.get("visit")) {
        (Some(v), None) => {
            let [a, b]: [i64; 2] =
                serde_json::from_value(v.clone()).context("请提供时间线帧区间 [start, end)")?;
            ensure!(start <= a && a < b && b <= end, "范围必须在选中的文字层内");
            [a, b]
        }
        (None, Some(v)) => {
            let t = v.as_i64().context("请用时间线帧指定一次经过")?;
            visits
                .into_iter()
                .find(|[a, b]| *a <= t && t < *b)
                .context("这一帧没有该文字的有效观测")?
        }
        _ => bail!("请只指定 range 或 visit 其中一项"),
    };
    Ok((range, text))
}

pub fn plan<'a>(
    revision: &str,
    rows: impl Iterator<Item = Appearance<'a>> + Clone,
    request: &Value,
) -> Result<Plan> {
    if let Some(base) = request.get("base") {
        ensure!(base == revision, "工程已变化，请刷新对象列表");
    }
    let link = match request["op"].as_str() {
        Some("linkObject") => true,
        Some("unlinkObject") => false,
        Some("setObjectText") => {
            let id = request["objectId"].as_str().context("缺少 objectId")?;
            let content = request["text"].as_str().context("请指定替换内容")?;
            ensure!(content.len() < 100_000, "文字内容过长");
            let only = match request["scope"].as_str() {
                Some("appearance") => Some(
                    request["appearanceId"]
                        .as_str()
                        .context("缺少 appearanceId")?,
                ),
                Some("allConfirmedAppearances" | "object") => None,
                _ => bail!("请选择本次出现或已确认的同一对象"),
            };
            let mut targets = vec![];
            for (i, c) in rows.enumerate() {
                let object = if c.group.is_empty() { c.id } else { c.group };
                if object == id && only.is_none_or(|a| a == c.id) {
                    ensure!(c.kind == "text" && !c.protected, "需要可编辑的文字对象");
                    targets.push(i);
                }
            }
            ensure!(!targets.is_empty(), "对象或出现位置已变化");
            return Ok(Plan {
                targets,
                change: Change::Text(content.into()),
            });
        }
        _ => bail!("未知对象操作"),
    };
    let ids = request["ids"].as_array().context("请指定出现位置")?;
    ensure!(
        ids.len() >= if link { 2 } else { 1 },
        "请指定不同的出现位置"
    );
    let mut selected = HashMap::with_capacity(ids.len());
    for (i, id) in ids.iter().enumerate() {
        let id = id.as_str().context("无效的出现位置")?;
        ensure!(selected.insert(id, i).is_none(), "请指定不同的出现位置");
    }
    let mut targets = vec![usize::MAX; ids.len()];
    let mut groups = HashSet::new();
    let mut kind = None;
    let mut existing = None;
    for (i, c) in rows.clone().enumerate() {
        let Some(&slot) = selected.get(c.id) else {
            continue;
        };
        ensure!(!c.protected, "该图层已设为仅手工编辑");
        if link {
            ensure!(
                !matches!(c.kind, "audio" | "adjustment") && *kind.get_or_insert(c.kind) == c.kind,
                "只能关联同一类别的画面对象"
            );
            if !c.group.is_empty() {
                groups.insert(c.group);
                if existing.is_none_or(|(first, _)| slot < first) {
                    existing = Some((slot, c.group));
                }
            }
        }
        targets[slot] = i;
    }
    ensure!(!targets.contains(&usize::MAX), "出现位置已失效，请重新选择");
    if !groups.is_empty() {
        ensure!(
            rows.into_iter()
                .all(|c| !groups.contains(c.group) || selected.contains_key(c.id)),
            "请选中已有对象的全部出现位置，或先拆开"
        );
    }
    let change = if link {
        Change::Link {
            existing: existing.map(|(_, s)| s.to_owned()),
        }
    } else {
        Change::Unlink
    };
    Ok(Plan { targets, change })
}
