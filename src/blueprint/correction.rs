//! Changes to an uncommitted match. Times here are on the timeline;
//! reconstruct maps them to the source clock exactly once at adoption.
use super::{Clip, Project, Rect, Result, Value, ensure, json, num, text, valid_rect};
use anyhow::Context;
use std::collections::BTreeMap;

pub fn correct(p: &Project, v: &Value) -> Result<Vec<Value>> {
    ensure!(v["base"] == p.revision, "候选已过期，请重新查找");
    let c = p.clip(&text(v, "id")?)?;
    let row = &v["layer"];
    let (start, end, t) = (num(row, "start", -1), num(row, "end", -1), num(v, "t", -1));
    ensure!(
        matches!(row["role"].as_str(), Some("mark" | "inset"))
            && c.start <= start
            && start < end
            && end <= c.end()
            && c.active(t),
        "请先核对候选时段"
    );
    let path = Clip {
        kind: "patch".into(),
        start,
        len: end - start,
        offset: start,
        rect: serde_json::from_value(row["rect"].clone())?,
        motion: row
            .get("motion")
            .map(|m| serde_json::from_value(m.clone()))
            .transpose()?
            .unwrap_or_default(),
        ..Default::default()
    };
    let rect = || -> Result<Rect> {
        let r = serde_json::from_value(v["rect"].clone())?;
        ensure!(valid_rect(r), "请在原片内框选");
        Ok(r)
    };
    let mode = text(v, "mode")?;
    if mode == "missing" {
        let mut item = row.clone();
        let obj = item.as_object_mut().context("请选择参考图形")?;
        for k in [
            "opacity",
            "fade",
            "motion",
            "confidence",
            "matchedRange",
            "samples",
            "peak",
            "silhouette",
        ] {
            obj.remove(k);
        }
        let mut next = json!({"start":t,"end":t+1,"t":t,"rect":rect()?,"reference":false,
            "ambiguous":false,"manual":true,"needsReview":true,"enabled":true,"motionFit":false});
        obj.append(next.as_object_mut().unwrap());
        return Ok(vec![item]);
    }
    ensure!((start..end).contains(&t), "播放头不在当前候选内");
    let mut item = row.clone();
    if mode == "pin" {
        // Preserve interpolated positions immediately on either side even
        // for a stationary item or a sparse key list.
        let mut points = path.motion.iter().copied().collect::<BTreeMap<_, _>>();
        for f in [t - 1, t + 1] {
            if (start..end).contains(&f) {
                points.insert(f, path.region(f));
            }
        }
        let r = rect()?;
        points.insert(t, r);
        item["motion"] = json!(points.into_iter().collect::<Vec<_>>());
        if row["t"] == t {
            item["rect"] = json!(r)
        }
        item["motionFit"] = false.into();
        item["corrected"] = true.into();
        return Ok(vec![item]);
    }
    ensure!(mode == "omit", "不支持的校正方式");
    let until = num(v, "end", t + 1);
    ensure!(
        t < until && until <= end && (start < t || until < end),
        "请在此段内指定遮挡范围。整段跳过可取消勾选"
    );
    let mut parts = Vec::new();
    for (a, b) in [(start, t), (until, end)] {
        if a >= b {
            continue;
        }
        let mut part = row.clone();
        let anchor = num(row, "t", a).clamp(a, b - 1);
        part["start"] = a.into();
        part["end"] = b.into();
        part["t"] = anchor.into();
        part["rect"] = json!(path.region(anchor));
        part["reference"] = json!(row["reference"] == true && row["t"] == anchor);
        part["corrected"] = true.into();
        part["motionFit"] = false.into();
        let mut trimmed = path
            .motion
            .iter()
            .copied()
            .filter(|(f, _)| (a..b).contains(f))
            .collect::<BTreeMap<_, _>>();
        for f in [a, b - 1] {
            trimmed.insert(f, path.region(f));
        }
        part["motion"] = json!(trimmed.into_iter().collect::<Vec<_>>());
        if let Some([l, r]) = serde_json::from_value::<[i64; 2]>(row["matchedRange"].clone()).ok() {
            part["matchedRange"] = if l.max(a) < r.min(b) {
                json!([l.max(a), r.min(b)])
            } else {
                Value::Null
            };
        }
        if let Some(f) = part["fade"].as_array_mut().filter(|f| f.len() == 2) {
            if a > start {
                f[0] = 0.into()
            }
            if b < end {
                f[1] = 0.into()
            }
        }
        parts.push(part)
    }
    Ok(parts)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repair_preserves_neighbors_and_skips_occlusion() -> Result<()> {
        let mut p = Project::new("review", 960, 540, 24);
        p.clips.push(Clip {
            id: "source".into(),
            kind: "video".into(),
            len: 40,
            ..Default::default()
        });
        let mut v = json!({"base":p.revision,"id":"source","layer":{"role":"mark","start":10,"end":20,"t":13,
            "rect":[0.3,0.2,0.1,0.1],"motion":[[10,[0.1,0.2,0.1,0.1]],[18,[0.5,0.2,0.1,0.1]]]},
            "mode":"pin","t":14,"rect":[0.8,0.7,0.1,0.1]});
        let item = correct(&p, &v)?.remove(0);
        for (i, x) in [(1usize, 0.25), (2, 0.8), (3, 0.35)] {
            assert!((item["motion"][i][1][0].as_f64().unwrap() - x).abs() < 1e-6)
        }
        v["mode"] = "omit".into();
        v["end"] = 17.into();
        let parts = correct(&p, &v)?;
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0]["end"], 14);
        assert_eq!(parts[1]["start"], 17);
        v["base"] = "older".into();
        assert!(correct(&p, &v).is_err());
        Ok(())
    }
}
