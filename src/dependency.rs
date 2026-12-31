//! Source-dependent work must not be keyed by the UI revision. Keys are
//! local-only, never sent to a provider or written to an edit receipt.
use crate::model::*;
use anyhow::{Context, Result, ensure};

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Source {
    stamp: crate::memo::Identity,
    digest: String,
    rate: String,
    size: (u32, u32),
    rotation: Option<i64>,
}
impl Source {
    pub fn of(p: &Project, c: &Clip) -> Result<Self> {
        let asset = p.asset(&c.asset)?;
        Ok(Self {
            stamp: crate::memo::identity(&asset.path).context("源素材不可用，请重新定位")?,
            digest: asset.digest.clone(),
            rate: p.rate().to_string(),
            size: (asset.w, asset.h),
            rotation: asset.display_rotation,
        })
    }
}
#[derive(Clone, PartialEq, Eq)]
pub struct Input {
    pub clip: String,
    pub source: Source,
    pub timing: (i64, i64, i64),
    warp: String,
    canvas: (u32, u32, bool),
}
impl Input {
    pub fn of(p: &Project, id: &str) -> Result<Self> {
        let c = p.clip(id)?;
        Ok(Self {
            clip: id.into(),
            source: Source::of(p, c)?,
            timing: (c.start, c.offset, c.len),
            warp: c.time_key(),
            canvas: (p.width, p.height, p.overscan),
        })
    }
    pub fn check(&self, p: &Project) -> Result<()> {
        ensure!(
            Self::of(p, &self.clip)? == *self,
            "源片段已裁剪、移动或换源，请在新范围重开分析"
        );
        Ok(())
    }
}
/// A job reads selected source samples plus any manual constraints it
/// consumes. Position, gain, style, and the active selection are independent
/// of source-pixel computation. Writes are merged by the normal review code.
pub struct Analysis {
    pub base: std::sync::Arc<Project>,
    source: Input,
    target: String,
    keys: &'static [&'static str],
}
impl Analysis {
    pub fn start(base: std::sync::Arc<Project>, id: &str, op: &str) -> Result<Self> {
        let clip = base.clip(id)?;
        let origin = if clip.parent.is_empty() {
            id
        } else {
            &clip.parent
        };
        let source = Input::of(&base, origin)?;
        let keys: &'static [&'static str] = match op {
            "lettering" | "planar" | "track" => &[
                "rect",
                "tilt",
                "motion",
                "pins",
                "inkColor",
                "halo",
                "coverage",
                "original",
                "cleanFrame",
                "cleanOther",
            ],
            "roto" | "lift" | "follow" => &[
                "rect",
                "pins",
                "mask",
                "matte",
                "motion",
                "coverage",
                "rawMotion",
                "alphaBias",
                "spill",
            ],
            "autoframe" => &["camera", "scale", "x", "y", "angle", "slot", "catalog"],
            "traceAnimation" => &[
                "rect",
                "cue",
                "tilt",
                "motion",
                "pins",
                "typeTrack",
                "original",
                "inkColor",
                "slot",
            ],
            "detachInset" | "unmix" => &["rect", "motion", "pins", "coverage"],
            _ => &[],
        };
        Ok(Self {
            base,
            source,
            target: id.into(),
            keys,
        })
    }
    pub fn finish(self, current: &Project, result: Project) -> Result<(Project, bool)> {
        let base = &self.base;
        self.source.check(current)?;
        if current.revision == base.revision {
            return Ok((result, false));
        }
        let a = base.clip(&self.target)?;
        let b = current.clip(&self.target)?;
        ensure!(
            a.parent == b.parent
                && a.asset == b.asset
                && a.warp == b.warp
                && (a.start, a.offset, a.len) == (b.start, b.offset, b.len),
            "目标已裁剪、移位或换源，请在新的范围继续"
        );
        if !self.keys.is_empty() {
            ensure!(
                shared(&a.plane, &b.plane)
                    && shared(&a.cue, &b.cue)
                    && shared(&a.rig, &b.rig)
                    && shared(&a.touch, &b.touch)
                    && shared(&a.shield, &b.shield)
                    && shared(&a.type_track, &b.type_track)
                    && self.keys.iter().all(|k| value(a, k) == value(b, k)),
                "参考帧或轮廓已经更新，已保留手动修改，请从新参考帧继续"
            )
        }
        let groups = crate::review::reconcile::groups(base, &result)?;
        let merged = crate::review::reconcile::select(base, current, &groups, None, None)?;
        if let Some(row) = merged.rows.iter().find(|r| r["selected"] != true) {
            let reason = row["blocked"]
                .as_str()
                .filter(|s| !s.is_empty())
                .or_else(|| row["conflicts"][0].as_str())
                .unwrap_or("目标属性已变化");
            anyhow::bail!("本次分析与手动修改冲突 · {reason}。已保留当前工程，请重新选择范围")
        }
        Ok((merged.project, true))
    }
}
pub(crate) fn shared<T>(a: &Option<std::sync::Arc<T>>, b: &Option<std::sync::Arc<T>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}
fn value(c: &Clip, k: &str) -> serde_json::Value {
    use serde_json::json;
    match k {
        "motion" => json!(c.motion),
        "cleanFrame" => json!(c.clean_frame),
        "cleanOther" => json!(c.clean_other),
        _ => crate::properties::read(c, k).unwrap_or_default(),
    }
}
pub fn clear() {
    crate::av::pcm::reset();
    crate::wave::clear();
    crate::locate::clear();
    crate::scenes::clear();
    crate::framing::clear();
    crate::reading::clear_cache();
    crate::reuse::clear_cache();
    crate::typography::clear_cache();
}
