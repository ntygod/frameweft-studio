//! Original-media identity. A move retains source evidence, a different
//! recording never inherits tracking or separation from its predecessor.
use crate::{media, memo, model::*};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{collections::HashSet, path::Path, sync::Arc};

impl Asset {
    // Synchronous inspector state must never hash a source on a cache miss.
    // Decoders and persistent output always use the authoritative check below.
    pub fn presence(&self) -> Option<bool> {
        if !self.path.is_file() {
            return Some(false);
        }
        if self.digest.is_empty() {
            return Some(true);
        }
        memo::known(&self.path).map(|d| d == self.digest)
    }
    pub fn online(&self) -> bool {
        if self.digest.is_empty() {
            return self.path.is_file();
        }
        memo::file(&self.path, || Ok(())).is_ok_and(|v| v == self.digest)
    }
    pub fn require_original(&self) -> Result<()> {
        ensure!(!self.preview, "预览代理不能用于导出或持久化");
        ensure!(
            self.online(),
            "请重新定位原始素材「{}」，文件已移位或内容已变化",
            self.name
        );
        Ok(())
    }
}
pub fn identify(path: &Path, mut check: impl FnMut() -> Result<()>) -> Result<Asset> {
    let before = memo::identity(path)?;
    let mut a = media::probe(path)?;
    a.digest = memo::file(&a.path, &mut check)?;
    ensure!(memo::identity(path)? == before, "读取期间素材已变化");
    Ok(a)
}
fn dependencies(clips: &[Clip], id: &str) -> HashSet<String> {
    let main: HashSet<_> = clips
        .iter()
        .filter(|c| c.asset == id)
        .map(|c| &c.id)
        .collect();
    clips
        .iter()
        .filter(|c| {
            main.contains(&c.parent)
                || c.asset == id && c.kind == "cutout"
                || c.binding.as_ref().is_some_and(|b| main.contains(&b.video))
                    && (c.rig.is_some()
                        || c.touch.is_some()
                        || c.cue.as_ref().is_some_and(|q| q.source.is_some()))
        })
        .map(|c| c.id.clone())
        .collect()
}
/// Without a stored content identity, matching dimensions alone are
/// insufficient. Only a user who has inspected the original can attest it.
pub fn preview(p: &Project, id: &str, candidate: &Asset) -> Result<Value> {
    let old = p.asset(id)?;
    ensure!(old.kind == candidate.kind, "新素材类型和原素材不同");
    let same_shape = (old.w, old.h, old.audio) == (candidate.w, candidate.h, candidate.audio)
        && (old.seconds - candidate.seconds).abs() < 0.002
        && (old.rate - candidate.rate).abs() < 0.002;
    let certain = if !old.digest.is_empty() {
        Some(old.digest == candidate.digest)
    } else if old.path.is_file() && old.path != candidate.path {
        Some(memo::file(&old.path, || Ok(()))? == candidate.digest)
    } else {
        None
    };
    let mut impacts = 0;
    let mut removed = 0;
    for clips in std::iter::once(&p.clips).chain(p.reels.values().map(|r| &r.clips)) {
        let children = dependencies(clips, id);
        removed += children.len();
        impacts += clips
            .iter()
            .filter(|c| c.uses_asset(id) || children.contains(&c.id))
            .count();
    }
    Ok(
        json!({"name":candidate.name,"kind":candidate.kind,"width":candidate.w,"height":candidate.h,"seconds":candidate.seconds,"status":match certain{Some(true)=>"identical",Some(false)=>"changed",None if same_shape=>"unknown",None=>"changed"},"affected":impacts,"retire":removed}),
    )
}

fn reset(clips: &mut Vec<Clip>, id: &str) -> Result<()> {
    let derived = dependencies(clips, id);
    for c in clips.iter_mut() {
        if c.asset == id {
            c.catalog = None;
            c.camera = None;
            if let Some(slot) = c.slot.as_mut() {
                slot.stamp = None;
                slot.bottom = None;
                slot.transfer = None;
                slot.raw_style = None;
            }
            c.touch = None;
            c.alignment = None;
            if c.cue.as_ref().is_some_and(|q| q.source.is_some()) {
                c.cue = None
            }
            c.pins.clear();
            c.motion.clear();
            c.coverage.clear();
            c.rig = None;
            c.lift = None;
            c.type_track = None;
            c.matte = None;
            c.clean_frame = None;
            c.clean_other = None;
            c.clean_switch = None;
        }
        if c.alignment.as_ref().is_some_and(|a| a.asset == id) {
            c.alignment = None
        }
        if c.touch
            .as_ref()
            .is_some_and(|s| s.donors().any(|k| k == id))
        {
            anyhow::bail!("此文件还在用作修复取样。请先更换该笔画的来源")
        }
        if c.swaps.keys().any(|k| derived.contains(k)) {
            anyhow::bail!("复合实例仍有针对旧片的局部改动，请先解除覆盖")
        }
    }
    clips.retain(|c| !derived.contains(&c.id));
    Ok(())
}

pub fn bind(p: &mut Project, id: &str, mut next: Asset, policy: &str) -> Result<()> {
    ensure!(p.trail.is_empty(), "请回到主时间线再重连工程素材");
    next.require_original()?;
    let report = preview(p, id, &next)?;
    let same =
        report["status"] == "identical" || report["status"] == "unknown" && policy == "confirm";
    if same {
        let old = p.asset(id)?;
        // Keep authored signal interpretation and the old display name.
        next = Asset {
            path: next.path,
            digest: next.digest,
            ..old.clone()
        };
        let repair = |c: &mut Clip| {
            if c.asset == id {
                crate::text_index::relocated(c, &next)
            }
        };
        p.clips.iter_mut().for_each(repair);
        for r in p
            .reels
            .values_mut()
            .filter(|r| r.clips.iter().any(|c| c.asset == id && c.catalog.is_some()))
        {
            Arc::make_mut(r).clips.iter_mut().for_each(repair)
        }
    } else {
        ensure!(
            policy == "replace",
            "未能确认同一原片。请检查素材后选择重连旧片或替换并重置来源分析"
        );
        let before = p.exclusions().then(|| p.clone());
        if p.asset(id)?.audio || next.audio {
            p.speech_task = None
        }
        reset(&mut p.clips, id)?;
        for reel in p
            .reels
            .values_mut()
            .filter(|r| r.clips.iter().any(|c| c.uses_asset(id)))
        {
            reset(&mut Arc::make_mut(reel).clips, id)?;
        }
        if let Some(prev) = before {
            prev.allow_automation(p)?
        }
        ensure!(
            !p.clips.iter().any(|c| p.protected(c) && c.uses_asset(id))
                && !p
                    .reels
                    .values()
                    .any(|r| r.clips.iter().any(|c| r.protected(c) && c.uses_asset(id))),
            "该素材关联已保护的图层，请先解除保护"
        );
        if p.master.legacy() && next.signal.as_ref().is_some_and(|s| s.hdr() || s.depth > 8) {
            p.master = crate::grade::Master::Sdr10
        }
    }
    next.id = id.to_string();
    *p.assets
        .iter_mut()
        .find(|a| a.id == id)
        .context("素材已移除")? = next;
    p.check()
}
/// Only try exact names in a user-picked folder. No recursive search, no
/// inference that matching names constitute matching content.
pub fn folder(
    p: &mut Project,
    dir: &Path,
    mut progress: impl FnMut(f64, &str) -> Result<()>,
) -> Result<Value> {
    let dir = canonical(dir)?;
    let todo = p
        .assets
        .iter()
        .filter(|a| !a.online())
        .cloned()
        .collect::<Vec<_>>();
    let mut found = std::collections::HashMap::new();
    let mut pending = vec![];
    for (i, a) in todo.iter().enumerate() {
        let label = format!("核对 {}/{} · {}", i + 1, todo.len(), a.name);
        progress(i as f64 / todo.len() as f64, &label)?;
        let check = || progress(i as f64 / todo.len() as f64, &label);
        let item = (|| -> Result<()> {
            ensure!(!a.digest.is_empty(), "旧工程没有原片指纹，请单独确认");
            let path = dir.join(a.path.file_name().context("缺文件名")?);
            ensure!(path.is_file(), "目录里未找到同名文件");
            let path = canonical(&path)?;
            ensure!(memo::file(&path, check)? == a.digest, "同名但内容不同");
            // Byte-identical originals retain their metadata. No re-probe,
            // clip scan or project validation per file.
            found.insert(a.id.clone(), Asset { path, ..a.clone() });
            Ok(())
        })();
        match item {
            Ok(()) => (),
            Err(e) => pending.push(json!({"id":a.id,"name":a.name,"reason":e.to_string()})),
        }
    }
    progress(1., "核对完成")?;
    let mut linked = vec![];
    if !found.is_empty() {
        let repair = |c: &mut Clip| {
            if let Some(a) = found.get(&c.asset) {
                crate::text_index::relocated(c, a);
            }
        };
        p.clips.iter_mut().for_each(repair);
        for reel in p.reels.values_mut().filter(|r| {
            r.clips
                .iter()
                .any(|c| c.catalog.is_some() && found.contains_key(&c.asset))
        }) {
            Arc::make_mut(reel).clips.iter_mut().for_each(repair)
        }
        for a in &mut p.assets {
            if let Some(next) = found.remove(&a.id) {
                linked.push(a.id.clone());
                *a = next;
            }
        }
        p.check()?;
    }
    Ok(json!({"linked":linked,"pending":pending}))
}
