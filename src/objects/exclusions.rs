//! A saved rejection belongs to the two appearances (including their
//! split pieces), independent of grouping or a later change in wording.
//! The tag is opaque. Neither half stores the other appearance's ID.
use super::*;
use anyhow::Context;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Exclusion {
    key: String,
    side: bool,
}

fn opposite<'a>(a: &'a Clip, b: &'a Clip) -> impl Iterator<Item = &'a str> {
    a.exclusions.iter().filter_map(move |left| {
        b.exclusions
            .iter()
            .any(|right| left.key == right.key && left.side != right.side)
            .then_some(left.key.as_str())
    })
}

pub fn excluded(a: &Clip, b: &Clip) -> bool {
    opposite(a, b).next().is_some()
}

pub(super) fn check<'a>(clips: impl Iterator<Item = &'a Clip>, merging: bool) -> Result<()> {
    let mut sides = HashMap::new();
    for c in clips {
        for mark in &c.exclusions {
            let identity = if merging { "" } else { c.object_id() };
            ensure!(
                !mark.key.is_empty()
                    && mark.key.len() <= 128
                    && *sides.entry((identity, &mark.key)).or_insert(mark.side) == mark.side,
                "已排除的出现位置不能关联，请先取消排除"
            );
        }
    }
    Ok(())
}

pub(super) fn set(p: &mut Project, v: &Value) -> Result<Effect> {
    if let Some(base) = v.get("base") {
        ensure!(base == &p.revision, "工程已变化，请刷新对象列表");
    }
    let [left, right]: [String; 2] =
        serde_json::from_value(v["ids"].clone()).context("请指定两个出现位置")?;
    let exclude = v["excluded"].as_bool().context("请明确是否排除")?;
    let a = p.clip(&left)?;
    let b = p.clip(&right)?;
    ensure!(a.object_id() != b.object_id(), "同一个对象请先拆开");
    ensure!(
        a.object_kind() == b.object_kind() && !matches!(a.object_kind(), "audio" | "adjustment"),
        "请选择同一类别的画面对象"
    );
    ensure!(!p.protected(a) && !p.protected(b), "该图层已设为仅手工编辑");
    let keys = opposite(a, b).map(str::to_owned).collect::<Vec<_>>();
    let mut effect = Effect::new("setObjectExclusion", left.clone());
    if keys.is_empty() == exclude {
        // Revocation removes the original relation, including pieces cut
        // since it was created. Check the entire change before mutating.
        let mut selected = Vec::new();
        for (i, c) in p.clips.iter().enumerate() {
            let touched = if exclude {
                c.id == left || c.id == right
            } else {
                c.exclusions.iter().any(|m| keys.contains(&m.key))
            };
            if touched {
                ensure!(!p.protected(c), "排除关系包含仅限手工编辑的图层");
                selected.push(i);
                effect.before.push(Address::of(p, c));
            }
        }
        effect.fields.push("exclusions".into());
        let key = exclude.then(uid);
        for i in selected {
            let c = &mut p.clips[i];
            if let Some(key) = &key {
                c.exclusions.push(Exclusion {
                    key: key.clone(),
                    side: c.id == right,
                });
            } else {
                c.exclusions.retain(|m| !keys.contains(&m.key));
            }
            effect.after.push(Address::of(p, &p.clips[i]));
        }
    }
    effect.observation = Some(json!({"excluded":exclude, "updated":effect.after.len()}));
    Ok(effect)
}
