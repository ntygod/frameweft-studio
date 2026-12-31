//! Author's exclusions for proposals and automated edits. These are not a
//! visibility or mix flag. Direct work in the editor stays available.
use crate::{compound::Reel, mixer::Console, model::*};
use anyhow::{Context, Result, ensure};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

pub type Tracks = BTreeSet<i64>;
impl Reel {
    pub fn protected(&self, c: &Clip) -> bool {
        c.manual_only || self.manual_tracks.contains(&c.track)
    }
}
impl Project {
    pub fn protected(&self, c: &Clip) -> bool {
        c.manual_only || self.manual_tracks.contains(&c.track)
    }
    pub(crate) fn automatic_enabled(&self) -> Result<()> {
        for step in &self.trail {
            ensure!(
                !step.parent.clips.iter().any(|p| step.parent.protected(p)
                    && p.nested()
                    && self.includes_reel(&p.reel, &step.key)),
                "上级受保护实例引用了这组内容。请先解除保护或分离实例"
            );
        }
        Ok(())
    }
    pub(crate) fn exclusions(&self) -> bool {
        !self.trail.is_empty()
            || !self.manual_tracks.is_empty()
            || self.clips.iter().any(|c| c.manual_only)
            || self
                .reels
                .values()
                .any(|s| !s.manual_tracks.is_empty() || s.clips.iter().any(|c| c.manual_only))
    }
    // Check actual changes, not just requested IDs: splits, shared definitions,
    // field aliases, buses and children can all have indirect writers.
    pub(crate) fn allow_automation(&self, after: &Project) -> Result<()> {
        if !self.exclusions() && !after.exclusions() {
            return Ok(());
        }
        self.automatic_enabled()?;
        let mut checked = HashSet::new();
        let mut fields = BTreeSet::new();
        let mut pending = vec![(Level::root(self), Level::root(after))];
        while let Some((old, new)) = pending.pop() {
            ensure!(old.tracks == new.tracks, "自动编辑不能更改轨道保护");
            for track in old.tracks {
                ensure!(
                    old.console.get(track) == new.console.get(track),
                    "轨道 {} 已保护，不可改动混音",
                    track + 1
                );
            }
            let before: HashMap<_, _> = old.clips.iter().map(|c| (&c.id, c)).collect();
            let updated: HashMap<_, _> = new.clips.iter().map(|c| (&c.id, c)).collect();
            for c in new.clips {
                if new.held(c) {
                    ensure!(
                        before
                            .get(&c.id)
                            .is_some_and(|b| b.track == c.track && b.manual_only == c.manual_only),
                        "轨道 {} 或目标图层已保护，无法自动插入或移入",
                        c.track + 1
                    );
                }
            }
            for c in old.clips {
                let next = updated.get(&c.id).copied();
                if old.held(c) {
                    let other = next.context("自动编辑不能移除受保护图层")?;
                    ensure!(
                        crate::review::delta(c, other)?.is_none(),
                        "轨道 {} 上的图层已保护，请在时间线上右键解除",
                        c.track + 1
                    );
                    if !c.param.is_empty() {
                        fields.insert(&c.param);
                    }
                    if c.nested() {
                        for (key, source) in &self.reels {
                            if self.includes_reel(&c.reel, key) {
                                ensure!(
                                    after.reels.get(key) == Some(source),
                                    "受保护实例引用此内容。请改用单个实例"
                                );
                                fields.extend(
                                    source
                                        .clips
                                        .iter()
                                        .map(|c| &c.param)
                                        .filter(|s| !s.is_empty()),
                                );
                            }
                        }
                    }
                }
                if !c.nested() {
                    continue;
                }
                let Some(src) = self.reels.get(&c.reel) else {
                    continue;
                };
                let other = next.filter(|m| m.nested());
                let target = other.and_then(|m| after.reels.get(&m.reel));
                if let Some(inst) = other
                    && inst.swaps != c.swaps
                {
                    for layer in src.clips.iter().filter(|v| src.protected(v)) {
                        ensure!(
                            inst.swaps.get(&layer.id) == c.swaps.get(&layer.id),
                            "不能覆盖受保护的内部图层"
                        );
                    }
                }
                // A detached instance may have a new definition key. Walk
                // the same stable member IDs in both definitions once.
                if let Some(dest) = target {
                    if checked.insert((&c.reel, &other.unwrap().reel))
                        && (!Arc::ptr_eq(src, dest)
                            || self.variants != after.variants
                            || src.clips.iter().any(Clip::nested))
                    {
                        pending.push((Level::from(src.as_ref()), Level::from(dest.as_ref())));
                    }
                } else {
                    ensure!(
                        !src.clips.iter().any(|x| src.protected(x)),
                        "复合内容中有受保护图层"
                    );
                }
            }
        }
        if !fields.is_empty() && self.variants != after.variants {
            for k in fields {
                for i in 0..self.variants.len().max(after.variants.len()) {
                    let cell = |v: &Map| v.get(k).cloned();
                    ensure!(
                        self.variants.get(i).and_then(cell) == after.variants.get(i).and_then(cell),
                        "版本 {} 包含受保护的模板字段",
                        i + 1
                    );
                }
            }
        }
        Ok(())
    }
}
struct Level<'a> {
    clips: &'a [Clip],
    tracks: &'a Tracks,
    console: &'a Console,
}
impl<'a> Level<'a> {
    fn root(p: &'a Project) -> Self {
        Self {
            clips: &p.clips,
            tracks: &p.manual_tracks,
            console: &p.console,
        }
    }
    fn held(&self, c: &Clip) -> bool {
        c.manual_only || self.tracks.contains(&c.track)
    }
}
impl<'a> From<&'a Reel> for Level<'a> {
    fn from(r: &'a Reel) -> Self {
        Self {
            clips: &r.clips,
            tracks: &r.manual_tracks,
            console: &r.console,
        }
    }
}
