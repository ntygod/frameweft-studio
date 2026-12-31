//! Diagnostics of the source patch, before parent grading or upper layers.
//! A registration decision is not evidence of a visible edit in the composite.
use super::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct Decision {
    method: String,
    reason: Option<String>,
    source_frames: Vec<i64>,
    local_flow: bool,
    protection: String,
    needs_review: bool,
}

fn decision(data: &Value, guard: &foreground::Guard, c: &Clip, t: i64) -> Decision {
    let method = data["method"].as_str().unwrap_or("skip");
    let mut reason = data["reason"].as_str().map(str::to_owned);
    let protected = !guard.pixels.is_empty();
    let protection = if guard.uncertain {
        "uncertain"
    } else if protected {
        "source"
    } else {
        "none"
    };
    let used = matches!(method, "plate" | "reveal") && data["pixels"] != 0;
    if reason.is_none() {
        reason = if guard.uncertain {
            Some("前景边界不确定")
        } else if data["pixels"] == 0 {
            Some("未找到可修复的笔画")
        } else if c.word_pose(t).score < 0.68 {
            Some("文字位置的匹配度偏低")
        } else if data["estimatedPixels"].as_u64().unwrap_or(0) * 20
            > data["pixels"].as_u64().unwrap_or(0)
        {
            Some("部分笔画下的背景主要靠周边推算")
        } else if data["conflictPixels"].as_u64().unwrap_or(0) * 20
            > data["pixels"].as_u64().unwrap_or(0)
        {
            Some("两侧背景不一致")
        } else if data["mae"].as_f64().is_some_and(|v| v > 6.5) {
            Some("背景配准残差偏高")
        } else {
            None
        }
        .map(str::to_owned);
    }
    let source_frames = if used {
        data["sourceFrames"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_i64)
            .collect()
    } else {
        Vec::new()
    };
    Decision {
        method: method.into(),
        needs_review: !used || reason.is_some() || guard.uncertain,
        reason,
        source_frames,
        local_flow: data["localFlow"] == true,
        protection: protection.into(),
    }
}

#[derive(Serialize, Deserialize)]
struct Row {
    signature: String,
    decision: Decision,
    pixels: u64,
    protected: usize,
    conflicts: u64,
    estimated: u64,
    mae: Option<f64>,
    trace: Vec<u8>,
}

// Keep the dependency of each observation separate from the page containing
// it. A correction to one pose must not decode the other 127 frames.
fn signature(parent: &Clip, c: &Clip, t: i64) -> Result<String> {
    if !c.applies(t) {
        return Ok(String::new());
    }
    let clock = parent
        .read_at(t)
        .map(|r| (r.time, r.end, r.reverse, r.sampling, r.hold));
    let mut key = serde_json::to_string(&(
        parent.local(t),
        clock,
        c.word_pose(t),
        c.val("opacity", t) * c.fade(t),
        Plan::new(parent, c, t),
    ))?;
    if c.slot.as_ref().is_some_and(|s| !s.ink.is_empty())
        && let Some(mask) = crate::template::ink_at(c, t)
    {
        key.push_str(&crate::review::object_hash(mask)?);
    }
    if let Some(view) = reveal::at(c, t) {
        key.push_str(&crate::review::object_hash(view)?);
    }
    Ok(key)
}

// A newly created draft may have a different layer id on each keystroke.
// Only the source, retained ink, geometry and actual erase inputs matter.
fn basis(
    p: &Project,
    parent: &Clip,
    c: &Clip,
    check: impl FnMut() -> Result<()>,
) -> Result<String> {
    let asset = p.asset(&parent.asset)?;
    let source = crate::memo::visual(p, parent, check)?;
    let mut slot = c.slot.clone();
    if let Some(s) = &mut slot {
        s.ink.clear(); // Timed repairs participate only in their own row keys.
        s.reveals.clear();
    }
    crate::review::object_hash(&(
        "retouch-audit-11",
        source,
        asset.rate,
        fit(p, asset),
        (
            &c.ink_color,
            c.tolerance,
            c.ink_tail,
            c.halo,
            &c.ink_support,
            &c.finish,
            slot,
        ),
        // Reuse the solve across translations if their retained source
        // glyphs cover the same intervals.
        (c.original.is_empty(), c.size, c.plane.is_some(), c.len >= 3),
        crate::compose::band(c).map(|mut mask| mask.intervals().to_vec()),
    ))
}

type Page = std::collections::BTreeMap<i64, Row>;
const PAGE: usize = 128;

// A duplicate or moved shot can reuse source observations. Index the page
// by its first source exposure and store only offsets inside it. The
// signature still checks the actual clock, pose and plate on every frame.
// Rebuild timing, contiguous spans and temporal evidence for each visit.
fn read_page(basis: &str, source: i64) -> (String, Page) {
    let key = crate::memo::key(&format!("{basis}:{source}"));
    let page = crate::memo::get(&key)
        .and_then(|b| serde_json::from_slice::<Page>(&b).ok())
        .unwrap_or_default();
    (key, page)
}

fn observe(
    p: &Project,
    parent: &Clip,
    c: &Clip,
    t: i64,
    media: &mut Media,
    signature: String,
) -> Result<Row> {
    let mut trace = vec![];
    let (data, guard) = if signature.is_empty() {
        (
            json!({"method":"gap","reason":"无匹配，保留原画面"}),
            foreground::Guard::default(),
        )
    } else {
        let bg = plates::load(media, p, parent, c, t)?;
        let mut frame = media.take_source(p, parent, t)?;
        let guard = foreground::detect(&frame, c, t);
        let measure = guard.pixels.is_empty() && !guard.uncertain && c.len >= 3;
        let axes = c.word_pose(t).axes(frame.width(), frame.height());
        if measure {
            trace = temporal::sample(&frame, axes);
        }
        let data = apply_inner(
            &mut frame,
            c,
            t,
            bg.inputs(&guard.pixels),
            !measure,
            None,
            None,
        );
        if measure {
            temporal::repaired(&mut trace, &frame, axes);
        }
        (data, guard)
    };

    Ok(Row {
        signature,
        decision: decision(&data, &guard, c, t),
        pixels: data["pixels"].as_u64().unwrap_or_default(),
        protected: guard.pixels.len(),
        conflicts: data["conflictPixels"].as_u64().unwrap_or_default(),
        estimated: data["estimatedPixels"].as_u64().unwrap_or_default(),
        mae: data["mae"].as_f64(),
        trace,
    })
}

/// Source evidence for one active text repair. Share the audit's compact
/// observation, never the preview image or any cross-frame conclusion.
pub fn sample(p: &Project, id: &str, t: i64) -> Result<Value> {
    let c = p.clip(id)?;
    ensure!(
        c.kind == "patch" && c.repair == "detail" && c.applies(t),
        "请先定位到笔画修复的有效帧"
    );
    let parent = p.clip(&c.parent)?;
    let basis = basis(p, parent, c, || Ok(()))?;
    let offset = (t - c.start) % PAGE as i64;
    let (key, mut page) = read_page(&basis, parent.local(t - offset));
    let signature = signature(parent, c, t)?;
    let reused = page.get(&offset).is_some_and(|r| r.signature == signature);
    if !reused {
        page.insert(
            offset,
            observe(p, parent, c, t, &mut Media::default(), signature)?,
        );
        crate::memo::put(&key, &serde_json::to_vec(&page)?);
    }
    let row = &page[&offset];
    let mut report = serde_json::to_value(&row.decision)?;
    report["frame"] = t.into();
    report["sourceFrame"] = parent.local(t).into();
    report["pixels"] = row.pixels.into();
    report["protectedPixels"] = row.protected.into();
    report["conflictPixels"] = row.conflicts.into();
    report["estimatedPixels"] = row.estimated.into();
    report["mae"] = row.mae.into();
    report["reused"] = reused.into();
    Ok(report)
}

pub fn audit(p: &Project, id: &str, mut progress: impl FnMut(f64) -> Result<()>) -> Result<Value> {
    let c = p.clip(id)?;
    if c.kind == "patch" && c.plane.is_some() {
        return crate::surface::inspection::audit(p, c, progress);
    }
    ensure!(
        c.kind == "patch" && c.repair == "detail",
        "请先选择笔画修复图层"
    );
    let parent = p.clip(&c.parent)?;
    let basis = basis(p, parent, c, || progress(0.))?;
    let mut media = Media::default();
    let mut stats = std::collections::BTreeMap::<String, usize>::new();
    let mut bands = Vec::<Value>::new();
    let mut last = None;
    let (mut reused, mut review, mut estimated) = (0, 0, 0);
    let mut temporal = temporal::Monitor::default();
    let mut previous = Vec::new();
    let mut pending: Option<Row> = None;
    let mut record = |t: i64, mut row: Row, next: &[u8]| -> Result<()> {
        if temporal.observe(t, &previous, &row.trace, next) == Some(true) {
            row.decision.needs_review = true;
            if row.decision.reason.is_none() {
                row.decision.reason = Some(temporal::REASON.into());
            }
        }
        previous = row.trace;
        estimated += i64::from(row.estimated > 0);
        let decision = row.decision;
        *stats.entry(decision.method.clone()).or_default() += 1;
        review += i64::from(decision.needs_review);
        if last.as_ref() == Some(&decision) {
            bands.last_mut().unwrap()["end"] = (t + 1).into();
        } else {
            let mut band = serde_json::to_value(&decision)?;
            band["start"] = t.into();
            band["end"] = (t + 1).into();
            bands.push(band);
            last = Some(decision);
        }
        Ok(())
    };
    for start in (c.start..c.end()).step_by(PAGE) {
        progress((start - c.start) as f64 / c.len as f64)?;
        let stop = (start + PAGE as i64).min(c.end());
        let (key, mut page) = read_page(&basis, parent.local(start));
        let mut changed = false;
        for t in start..stop {
            let signature = signature(parent, c, t)?;
            let offset = t - start;
            if page
                .get(&offset)
                .is_some_and(|row| row.signature == signature)
            {
                reused += 1;
            } else {
                progress((t - c.start) as f64 / c.len as f64)?;
                page.insert(offset, observe(p, parent, c, t, &mut media, signature)?);
                changed = true;
            }
        }
        if changed {
            crate::memo::put(&key, &serde_json::to_vec(&page)?);
        }
        for (offset, row) in page.into_iter().take_while(|(i, _)| *i < stop - start) {
            let t = start + offset;
            if let Some(prior) = pending.take() {
                record(t - 1, prior, &row.trace)?;
            }
            pending = Some(row);
        }
    }
    if let Some(row) = pending {
        record(c.end() - 1, row, &[])?;
    }
    progress(1.)?;
    Ok(json!({
        "id":id, "counts":stats, "spans":bands, "total":c.len, "reusedFrames":reused,
        "reviewFrames":review, "framesWithEstimates":estimated, "temporal":temporal.summary(), "worstFrames":temporal.worst(),
        "cleanSourceFrame":c.clean_frame, "alternateSourceFrame":c.clean_other,
        "switchSourceFrame":c.clean_switch
    }))
}

pub fn inspect(p: &Project, id: &str, t: i64, mode: &str) -> Result<(Value, RgbaImage)> {
    let c = p.clip(id)?;
    ensure!(
        c.kind == "patch" && c.applies(t),
        "请先定位到已匹配的画面改字帧"
    );
    if mode == "samples" {
        return reveal::samples::inspect(p, c, t);
    }
    let parent = p.clip(&c.parent)?;
    let mut media = Media::default();
    let mut im = media.take_source(p, parent, t)?;
    let bg = plates::load(&mut media, p, parent, c, t)?;
    let guard = foreground::detect(&im, c, t);
    let preserved = guard.pixels.len();
    let raw = (mode == "original").then(|| im.clone());
    let foreground = if matches!(mode, "original" | "plate") {
        None
    } else {
        guard.capture(&im, None)
    };
    let mut data = apply_inner(
        &mut im,
        c,
        t,
        bg.inputs(&guard.pixels),
        mode == "mask",
        None,
        None,
    );
    let row = decision(&data, &guard, c, t);
    if mode == "plate" {
        im = Arc::unwrap_or_clone(bg.first.ok_or_else(|| anyhow::anyhow!("尚未设置背景帧"))?);
    } else if let Some(original) = raw {
        im = original;
    } else if let Some(fg) = foreground {
        fg.restore(&mut im, None);
    }
    if let Value::Object(entry) = serde_json::to_value(row)? {
        data.as_object_mut().unwrap().extend(entry);
    }
    data["protectedPixels"] = json!(preserved);
    if data.get("conflictPixels").is_none() {
        data["conflictPixels"] = json!(0);
    }
    if data.get("estimatedPixels").is_none() {
        data["estimatedPixels"] = json!(0);
    }
    if data.get("mae").is_none() {
        data["mae"] = Value::Null;
    }
    let pose = c.word_pose(t);
    let rect = pose
        .axes(im.width(), im.height())
        .bounds(im.width(), im.height(), 24.);
    data["crop"] = json!(rect);
    data["pose"] = json!(pose);
    data["frame"] = json!(t);
    data["sourceFrame"] = json!(parent.local(t));
    data["cleanSourceFrame"] = json!(source_frame(parent, c, t));
    if !c.text.is_empty() {
        data["fontPx"] = json!(crate::letters::raster(c)?.fitted);
    }
    Ok((data, im))
}
