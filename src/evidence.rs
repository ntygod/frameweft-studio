//! Scope of a local visual analysis. The detector consumes consecutive source
//! exposures, but only observations on the selected edit may become proof.
use crate::model::*;
use anyhow::{Result, ensure};
use serde_json::{Value, json};

/// Bound retained pose data, not the duration of the shot. A simple
/// quad track is much cheaper than one displacement at every mesh node.
pub(crate) fn track_budget(frames: i64, bytes: usize) -> Result<()> {
    let size = (frames.max(0) as usize).saturating_mul(bytes);
    ensure!(
        size <= 128 << 20,
        "预计运动数据约 {} MiB，超过单层 128 MiB。请降低网格密度或缩短局部求解范围",
        size >> 20
    );
    Ok(())
}
/// Persist observations, never the edited layer. Motion values in these
/// blocks are source-local, unaffected by translations or timeline trims.
pub(crate) fn track_cache<T: serde::Serialize + serde::de::DeserializeOwned>(
    key: &str,
    mut compute: impl FnMut() -> Result<Vec<T>>,
) -> Result<Vec<T>> {
    let part = |i: usize| crate::memo::key(&format!("track-a|{key}|{i}"));
    if let Some(count) = crate::memo::get(key)
        .and_then(|v| v.try_into().ok())
        .map(u64::from_le_bytes)
    {
        let mut all = vec![];
        for i in 0..(count as usize).div_ceil(512) {
            let Some(raw) = crate::memo::get(&part(i)) else {
                break;
            };
            let Ok(data) = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(&raw, 16 << 20)
            else {
                break;
            };
            let Ok(batch) = serde_json::from_slice::<Vec<T>>(&data) else {
                break;
            };
            all.extend(batch);
        }
        if all.len() == count as usize {
            return Ok(all);
        }
    }
    let items = compute()?;
    let mut size = 0;
    for (i, batch) in items.chunks(512).enumerate() {
        let raw = serde_json::to_vec(batch)?;
        if raw.len() > 16 << 20 {
            return Ok(items);
        }
        let data = miniz_oxide::deflate::compress_to_vec_zlib(&raw, 1);
        size += data.len();
        if size > 64 << 20 {
            return Ok(items);
        }
        crate::memo::put(&part(i), &data);
    }
    crate::memo::put(key, &(items.len() as u64).to_le_bytes());
    Ok(items)
}
pub(crate) struct Window {
    pub edit: Clip,
    pub film: Clip,
}
impl Window {
    pub fn new(c: &Clip, l: i64, r: i64) -> Result<Self> {
        ensure!(
            c.start <= l && l < r && r <= c.end(),
            "分析范围须在所选片段内"
        );
        let mut edit = c.clone();
        edit.offset = c.raw(l);
        edit.start = l;
        edit.len = r - l;
        let (a, b) = edit.bounds();
        let mut film = c.clone();
        film.start = a;
        film.offset = a;
        film.len = b - a;
        film.warp = None;
        film.binding = None;
        film.subframe = None;
        Ok(Self { edit, film })
    }
    pub fn project(&self, p: &Project) -> Project {
        let mut local = p.layer_view(&self.edit.id);
        local.clips = vec![self.film.clone()];
        local
    }
    pub fn stamp(&self, v: &mut Value) {
        v["basis"] = json!({"evidence":"source","coordinates":"source-normalized","source":[self.film.start,self.film.end()],
            "timeline":[self.edit.start,self.edit.end()],"occurrences":self.edit.passes()});
    }
}
pub(crate) fn tracked(c: &Clip, parent: &Clip, lo: i64, hi: i64, mut info: Value) -> Result<Value> {
    let origin = parent.local(c.start) - c.local(c.start);
    info["sourceUpdated"] = json!([origin + lo, origin + hi]);
    info["visits"] = json!(c.visits(lo as f64 - 0.5, hi as f64 - 0.5));
    Ok(info)
}
fn tick(v: &Value) -> i64 {
    v.as_i64().unwrap_or_default()
}

// Geometry and opacity are curves; observed pixels and OCR evidence are
// discrete facts. A 3x edit may skip every other control knot. Sample the
// curve at representable neighbours without inventing new evidence frames.
fn resample(from: &Clip, to: &Clip, x: i64, y: i64, list: &mut Vec<Value>) {
    fn mix(a: &Value, b: &Value, k: f64) -> Value {
        match (a, b) {
            (Value::Array(a), Value::Array(b)) if a.len() == b.len() => {
                Value::Array(a.iter().zip(b).map(|(a, b)| mix(a, b, k)).collect())
            }
            _ => match (a.as_f64(), b.as_f64()) {
                (Some(a), Some(b)) => json!(a + (b - a) * k),
                _ => {
                    if k < 0.5 {
                        a.clone()
                    } else {
                        b.clone()
                    }
                }
            },
        }
    }
    if list.is_empty() {
        return;
    }
    let mut src = std::mem::take(list)
        .into_iter()
        .map(|v| (from.local(tick(&v[0])), v))
        .collect::<Vec<_>>();
    src.sort_by_key(|(f, _)| *f);
    src.dedup_by_key(|(f, _)| *f);
    let samples = to.control_times(x, y, &src);
    for at in samples {
        let k = to.position(at);
        let i = src.partition_point(|v| (v.0 as f64) < k);
        let (f, l) = &src[i.saturating_sub(1)];
        let (g, r) = &src[i.min(src.len() - 1)];
        let mut row = if f == g {
            l.clone()
        } else {
            mix(l, r, ((k - *f as f64) / (*g - *f) as f64).clamp(0., 1.))
        };
        row[0] = at.into();
        list.push(row)
    }
}

/// Project observations between two clocks, not just the end points. Most
/// importantly a held frame is one observation and a title on a return leg
/// is a distinct editable occurrence. Never stretch a row across a gap.
pub(crate) fn project(from: &Clip, to: &Clip, v: &mut Value) -> Result<()> {
    let visits = |a, b| {
        let (l, r) = from.source_window(a, b);
        to.visits(l as f64 - 0.5, r as f64 - 0.5)
    };
    let spans = visits(tick(&v["start"]), tick(&v["end"]));
    ensure!(!spans.is_empty(), "索引在裁剪范围之外，请重新分析");
    let l = spans[0][0];
    let r = spans.last().unwrap()[1];
    let points = |f: i64| {
        let k = from.local(f) as f64;
        to.visits(k - 0.5, k + 0.5)
    };
    let mut cuts = vec![];
    if let Some(list) = v["cuts"].as_array() {
        for t in list {
            let boundary = from.edge(tick(t));
            // A cut is an edge, including when the original cut frame
            // itself is dropped on fast playback.
            for [a, b] in to.visits(boundary - 0.5, f64::INFINITY) {
                cuts.extend([a, b].into_iter().filter(|x| *x > l && *x < r));
            }
        }
    }
    cuts.sort_unstable();
    cuts.dedup();
    for field in ["ops", "pendingRows", "layers", "events"] {
        let Some(rows) = v.get_mut(field).and_then(Value::as_array_mut) else {
            continue;
        };
        let mut seen = std::collections::HashSet::new();
        for row in std::mem::take(rows) {
            if row["kind"] == "cut" {
                continue;
            }
            let a = tick(&row["start"]);
            let b = tick(&row["end"]);
            if a >= b {
                continue;
            }
            for [x, y] in visits(a, b) {
                let (x, y) = (x.max(l), y.min(r));
                if x >= y {
                    continue;
                }
                if row["readId"].is_number()
                    && !seen.insert((
                        x,
                        y,
                        tick(&row["readId"]),
                        row["rect"].to_string(),
                        row["original"].to_string(),
                    ))
                {
                    continue;
                }
                let mut q = row.clone();
                q["start"] = x.into();
                q["end"] = y.into();
                if let Some(fade) = row["fade"].as_array().filter(|f| f.len() == 2) {
                    let mut edge = [0, 0];
                    for (u, w) in [(a, a + tick(&fade[0])), (b - tick(&fade[1]), b)] {
                        if u >= w {
                            continue;
                        }
                        for [i, j] in visits(u, w) {
                            if i <= x && x < j {
                                edge[0] = j.min(y) - x
                            } else if i < y && j >= y {
                                edge[1] = y - i.max(x)
                            }
                        }
                    }
                    q["fade"] = json!(edge);
                }
                let anchor = |t| {
                    points(t)
                        .into_iter()
                        .find_map(|[i, j]| (i < y && j > x).then_some(i.max(x)))
                };
                if let Some(old) = row["t"].as_i64() {
                    if let Some(f) = anchor(old) {
                        q["t"] = f.into();
                    } else {
                        q["needsReview"] = true.into();
                        q["t"] = if field == "layers" {
                            (x + (y - x) / 2).into()
                        } else {
                            (x - 1).into()
                        };
                    }
                }
                for key in [
                    "path",
                    "anim",
                    "motion",
                    "opacity",
                    "verified",
                    "evidence",
                    "neighbors",
                ] {
                    let Some(list) = q.get_mut(key).and_then(Value::as_array_mut) else {
                        continue;
                    };
                    if matches!(key, "motion" | "opacity" | "anim" | "path") {
                        resample(from, to, x, y, list);
                        continue;
                    }
                    let get = |z: &Value| match key {
                        "evidence" => tick(&z["frame"]),
                        "verified" => tick(&z["f"]),
                        "neighbors" => tick(z),
                        _ => tick(&z[0]),
                    };
                    for pt in std::mem::take(list) {
                        for [i, j] in points(get(&pt)) {
                            if key == "neighbors" {
                                if (l..r).contains(&i) && !(x..y).contains(&i) {
                                    list.push(i.into())
                                }
                                continue;
                            }
                            let (i, j) = (i.max(x), j.min(y));
                            if i >= j {
                                continue;
                            }
                            let mut item = pt.clone();
                            match key {
                                "evidence" => item["frame"] = i.into(),
                                "verified" => item["f"] = i.into(),
                                _ => item[0] = i.into(),
                            }
                            list.push(item)
                        }
                    }
                    list.sort_by_key(get);
                    list.dedup_by_key(|z| get(z));
                }
                rows.push(q)
            }
        }
        if field == "events" {
            rows.extend(cuts.iter().map(|&k| json!({"kind":"cut","t":k})))
        }
        rows.sort_by_key(|q| q["start"].as_i64().unwrap_or_else(|| tick(&q["t"])));
    }
    if v["layers"].is_array() {
        cuts.insert(0, l);
        cuts.push(r)
    }
    v["cuts"] = json!(cuts);
    v["start"] = l.into();
    v["end"] = r.into();
    v["sourceOrigin"] = (to.start - to.offset).into();
    v["analysisClock"] = json!(to.warp);
    Ok(())
}
