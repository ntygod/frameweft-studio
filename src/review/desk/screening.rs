//! Desktop-only decisions on weak tracking. There is no agent capability
//! or serialised permission here. Keep the ordinary review status intact.
use crate::{
    model::Project,
    preview,
    ranges::{self, Span},
    render::Renderer,
    review::workflow::task::{Source, Task},
};
use anyhow::{Result, ensure};
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeSet;

#[derive(Serialize)]
pub struct Screening {
    id: String,
    #[serde(rename = "resultId")]
    pub result_id: String,
    pub range: Span,
    windows: Vec<Span>,
    gaps: Vec<Span>,
    weak: Vec<Span>,
    #[serde(skip)]
    rect: [u32; 4],
    #[serde(skip)]
    shown: BTreeSet<i64>,
}

impl Screening {
    pub(super) fn for_report(task: &Task, report: &Value) -> Option<Self> {
        let req = &task.requirements;
        let risks = report["risks"].as_array()?;
        let [target] = report["targets"].as_array()?.as_slice() else {
            return None;
        };
        let id = target["id"].as_str()?;
        if req.source != Source::Selection
            || report["status"] != "review"
            || report["scopeCoverage"]["complete"] != true
            || target["state"] != "matched"
            || target["kind"] != "text"
            || risks.is_empty()
            || report["riskCount"] != risks.len()
            || target["coverage"]
                .as_array()?
                .iter()
                .any(|c| c["state"] != "changed")
        {
            return None;
        }
        let [start, end]: Span = serde_json::from_value(target["range"].clone()).ok()?;
        let mut weak = Vec::new();
        let mut gaps = Vec::new();
        for item in risks {
            let span @ [a, b]: Span = serde_json::from_value(item["range"].clone()).ok()?;
            if item["id"] != id || a < start || a >= b || b > end {
                return None;
            }
            match item["code"].as_str()? {
                "track_weak" => weak.push(span),
                "track_gap" | "observation_gap" => gaps.push(span),
                _ => return None,
            }
        }
        let gaps = ranges::union(gaps);
        let weak = ranges::union(weak);
        let affected: Vec<Span> = serde_json::from_value(target["affected"].clone()).ok()?;
        if !ranges::intersect(&gaps, &affected).is_empty() {
            return None;
        }
        // Watch each transition with a short lead-in and tail. Adjacent
        // warnings on the same crossing belong in a single comparison.
        let windows = ranges::union(
            gaps.iter()
                .chain(&weak)
                .map(|&[a, b]| [(a - 2).max(req.scope[0]), (b + 2).min(req.scope[1])])
                .collect(),
        );
        // Keep a stable viewport while the occluder passes. Only the bounds
        // of actually changed pixels, never a nominal text box, drive it.
        let mut rect = [u32::MAX, u32::MAX, 0, 0];
        for proof in target["proofs"].as_array()? {
            let [l, t, r, b]: [u32; 4] = serde_json::from_value(proof["rect"].clone()).ok()?;
            rect = [
                rect[0].min(l),
                rect[1].min(t),
                rect[2].max(r),
                rect[3].max(b),
            ];
        }
        if rect[0] >= rect[2] || rect[1] >= rect[3] {
            return None;
        }
        Some(Self {
            id: id.to_owned(),
            result_id: target["resultId"].as_str().unwrap_or(id).to_owned(),
            range: [start, end],
            windows,
            gaps,
            weak,
            rect,
            shown: BTreeSet::new(),
        })
    }

    pub(super) fn accepted(&self, value: &Value) -> bool {
        value == &serde_json::json!(self.windows)
            && self
                .windows
                .iter()
                .all(|&[a, b]| (a..b).all(|f| self.shown.contains(&f)))
    }

    /// One packed, synchronised pair. Full-resolution rendering precedes
    /// the crop. Playback has bounded memory even at the end of the review.
    pub fn pair(
        &mut self,
        base: &Project,
        draft: &Project,
        at: i64,
        full: bool,
        draw: &mut Renderer,
    ) -> Result<Vec<u8>> {
        ensure!(
            self.windows.iter().any(|&[a, b]| (a..b).contains(&at)),
            "请查看当前待审片段中的画面"
        );
        let (w, h) = (base.width, base.height);
        let [l, t, r, b] = self.rect;
        let span = |lo: u32, hi: u32, min: u32, max: u32| {
            let size = (hi - lo).saturating_mul(3).div_ceil(2).max(min).min(max);
            let offset = ((lo + hi) / 2).saturating_sub(size / 2).min(max - size);
            (offset, size)
        };
        let (x, width) = span(l, r, 280, w);
        let (y, height) = span(t, b, 142, h);
        let area = if full {
            [0, 0, w, h]
        } else {
            [x, y, width, height]
        };
        let k = (800. / area[2] as f32).min(480. / area[3] as f32).min(1.);
        let [dw, dh] = [area[2], area[3]].map(|n| (n as f32 * k).round().max(1.) as u32);
        let mut out = Vec::with_capacity(8 + 8 * dw as usize * dh as usize);
        out.extend_from_slice(&dw.to_le_bytes());
        out.extend_from_slice(&dh.to_le_bytes());
        for p in [base, draft] {
            let image = draw.frame(&p.frame_view(at), at, false)?;
            out.extend_from_slice(&preview::region(&image, area, dw, dh));
        }
        self.shown.insert(at);
        Ok(out)
    }
}
