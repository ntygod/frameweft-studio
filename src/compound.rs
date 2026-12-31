//! A compound is a clocked reference, not a second document. Only a
//! sequence's local timeline lives here. The asset library, variants,
//! delivery space, rational rate and edit history belong to the document.
use crate::{
    action::{Address, Edit, Effect, Span},
    model::*,
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    sync::Arc,
};

pub type Book = BTreeMap<String, Arc<Reel>>;
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reel {
    pub name: String,
    /// An explicit in/out selection can include intentional lead/tail gaps.
    #[serde(default)]
    pub duration_floor: i64,
    pub width: u32,
    pub height: u32,
    #[serde(
        default,
        rename = "manualTracks",
        skip_serializing_if = "crate::protect::Tracks::is_empty"
    )]
    pub manual_tracks: crate::protect::Tracks,
    pub tracks: i64,
    pub console: crate::mixer::Console,
    pub clips: Vec<Clip>,
}
impl PartialEq for Reel {
    fn eq(&self, b: &Self) -> bool {
        std::ptr::eq(self, b) || serde_json::to_vec(self).ok() == serde_json::to_vec(b).ok()
    }
}
impl Reel {
    pub fn brief(&self) -> String {
        let words = self
            .clips
            .iter()
            .filter(|v| v.lettering())
            .take(3)
            .map(|v| v.text.chars().take(25).collect::<String>())
            .collect::<Vec<_>>()
            .join(" / ");
        format!(
            "{} · {} 层 · {} 帧  {}",
            self.name,
            self.clips.len(),
            self.duration(),
            words
        )
    }
    pub fn duration(&self) -> i64 {
        self.clips
            .iter()
            .map(Clip::end)
            .max()
            .unwrap_or(0)
            .max(self.duration_floor)
    }
    fn take(p: &mut Project, name: String) -> Self {
        Self {
            name,
            duration_floor: std::mem::take(&mut p.duration_floor),
            width: p.width,
            height: p.height,
            tracks: p.tracks,
            manual_tracks: std::mem::take(&mut p.manual_tracks),
            console: std::mem::take(&mut p.console),
            clips: std::mem::take(&mut p.clips),
        }
    }
    fn put(self, p: &mut Project) {
        p.duration_floor = self.duration_floor;
        p.width = self.width;
        p.height = self.height;
        p.tracks = self.tracks;
        p.manual_tracks = self.manual_tracks;
        p.console = self.console;
        p.clips = self.clips;
    }
}
/// Navigation is session state. Saving inside a child always commits a
/// root projection and does not navigate or bake parent transforms.
#[derive(Debug, Clone)]
pub struct Level {
    pub parent: Arc<Reel>,
    pub instance: String,
    pub key: String,
    pub name: String,
    pub cursor: i64,
    pub users: usize,
}
impl Clip {
    pub(crate) fn direct_reel(&self, p: &Project, t: i64, raw: bool) -> bool {
        self.val("opacity", t) * self.fade(t) >= 1.
            && self.val("angle", t) == 0.
            && self.val("scale", t) == 1.
            && self.val("x", t) == p.width as f64 * 0.5
            && self.val("y", t) == p.height as f64 * 0.5
            && (raw
                || self.grade.is_none()
                    && self.cue.is_none()
                    && self.rect == [0., 0., 1., 1.]
                    && self.mask == "rect"
                    && self.halo == 0.
                    && self.brightness == 0.
                    && self.saturation == 1.
                    && self.contrast == 1.)
            && p.reels
                .get(&self.reel)
                .is_some_and(|r| r.width == p.width && r.height == p.height)
    }
    /// Project a member's visible half-open intervals through all outer
    /// clocks. Match the renderer's discrete, nearest child-frame rule.
    pub fn outer_ranges(&self, path: &[&Clip], limit: usize) -> Vec<[i64; 2]> {
        let mut ranges = self.visible_ranges();
        for outer in path.iter().rev() {
            ranges = ranges
                .into_iter()
                .flat_map(|[l, r]| outer.visits(l as f64 - 0.5, r as f64 - 0.5))
                .take(limit)
                .collect();
            ranges.sort_unstable();
        }
        ranges
    }
    pub fn nested(&self) -> bool {
        self.kind == "compound"
    }
}
impl Project {
    pub fn content(&self, c: &Clip) -> Result<&Arc<Reel>> {
        self.reels.get(&c.reel).context("复合片段内容不存在")
    }
    pub fn source_len(&self, c: &Clip) -> Result<i64> {
        if c.nested() {
            return Ok(self.content(c)?.duration());
        }
        Ok(self.frames(self.asset(&c.asset)?))
    }
    pub fn users(&self, key: &str) -> usize {
        self.clips
            .iter()
            .chain(self.reels.values().flat_map(|r| &r.clips))
            .chain(self.trail.iter().flat_map(|a| &a.parent.clips))
            .filter(|x| x.reel == key)
            .count()
    }
    pub fn nav_info(&self) -> Value {
        json!(
            self.trail
                .iter()
                .map(|v| json!({"id":v.instance,"name":v.name,"users":v.users,"content":v.key}))
                .collect::<Vec<_>>()
        )
    }
    pub fn enter(&mut self, id: &str, t: i64) -> Result<i64> {
        let c = self.clip(id)?;
        ensure!(
            c.nested() && self.trail.len() < 12,
            "请选中复合片段，最多嵌套 12 层"
        );
        let cursor = c.handle(t);
        let at = c.local(cursor);
        let key = c.reel.clone();
        let users = self.users(&key);
        let child = self.reels.remove(&key).context("无法进入循环引用")?;
        let name = child.name.clone();
        let parent = Arc::new(Reel::take(self, String::new()));
        self.trail.push(Level {
            parent,
            instance: id.into(),
            key,
            name,
            cursor,
            users,
        });
        // A sibling definition may reference this same child. Keep its
        // last immutable snapshot visible until leaving this edit scope.
        if self.reels.values().any(|r| {
            r.clips
                .iter()
                .any(|m| m.reel == self.trail.last().unwrap().key)
        }) {
            self.reels
                .insert(self.trail.last().unwrap().key.clone(), child.clone());
        }
        Arc::unwrap_or_clone(child).put(self);
        Ok(at.clamp(0, (self.duration() - 1).max(0)))
    }
    pub fn leave(&mut self, t: i64) -> Result<(String, i64)> {
        let Level {
            parent,
            instance,
            key,
            name,
            cursor,
            ..
        } = self.trail.pop().context("已在主时间线")?;
        let child = Reel::take(self, name);
        self.reels.insert(key, Arc::new(child));
        Arc::unwrap_or_clone(parent).put(self);
        let c = self.clip(&instance)?;
        let at = c.handle(c.visit_at(t, cursor));
        Ok((instance, at))
    }
    pub fn home(mut self) -> Result<Self> {
        while !self.trail.is_empty() {
            self.leave(0)?;
        }
        Ok(self)
    }
    pub(crate) fn keep_reels(&mut self) {
        if self.reels.is_empty() {
            return;
        }
        let mut used = HashSet::new();
        let mut queue: Vec<_> = self
            .clips
            .iter()
            .chain(self.trail.iter().flat_map(|e| &e.parent.clips))
            .filter(|c| c.nested())
            .map(|c| c.reel.as_str())
            .collect();
        // Versions may keep an alternate design not placed on this cut.
        queue.extend(
            self.variants
                .iter()
                .flat_map(|row| row.values())
                .filter(|key| self.reels.contains_key(*key))
                .map(String::as_str),
        );
        while let Some(key) = queue.pop() {
            if used.insert(key.to_owned())
                && let Some(a) = self.reels.get(key)
            {
                queue.extend(
                    a.clips
                        .iter()
                        .filter(|v| v.nested())
                        .map(|v| v.reel.as_str()),
                )
            }
        }
        self.reels.retain(|k, _| used.contains(k));
    }
    /// Build just the needed clock slice. No duplication of the timeline
    /// library, no version sheet and no media bytes in this view.
    pub(crate) fn inside(&self, key: &str, frame: Option<i64>) -> Result<Self> {
        let r = self.reels.get(key).context("复合内容不可用")?;
        let mut q = Project::new("", r.width, r.height, self.fps);
        q.frame_rate = self.frame_rate;
        q.tracks = r.tracks;
        q.duration_floor = r.duration_floor;
        q.master = self.delivery();
        q.overscan = self.overscan;
        q.dub_locale.clone_from(&self.dub_locale);
        q.language = self.language.clone();
        q.manual_tracks = r.manual_tracks.clone();
        q.console = r.console.clone();
        q.clips = r
            .clips
            .iter()
            .filter(|c| frame.is_none_or(|t| c.active(t) && c.kind != "audio"))
            .cloned()
            .collect();
        q.reels = self.reels.clone();
        q.reels.remove(key);
        q.assets = self.assets.clone();
        Ok(q)
    }
    pub(crate) fn check_reels(&self) -> Result<()> {
        fn walk<'a>(
            p: &'a Project,
            key: &'a str,
            path: &mut Vec<&'a str>,
            height: &mut BTreeMap<&'a str, usize>,
        ) -> Result<usize> {
            if let Some(&h) = height.get(key) {
                return Ok(h);
            }
            ensure!(
                path.len() < 12 && !path.contains(&key),
                "复合片段不能循环引用，最多嵌套 12 层"
            );
            path.push(key);
            let mut h = 1;
            let r = p.reels.get(key).context("缺失复合内容")?;
            for c in r.clips.iter().filter(|v| v.nested()) {
                h = h.max(1 + walk(p, &c.reel, path, height)?)
            }
            path.pop();
            ensure!(h <= 12, "复合片段最多嵌套 12 层");
            height.insert(key, h);
            Ok(h)
        }
        let mut height = BTreeMap::new();
        for (key, r) in &self.reels {
            ensure!(
                !key.is_empty()
                    && key.len() < 100
                    && r.name.chars().count() <= 120
                    && (0..=20_000_000).contains(&r.duration_floor),
                "内容名称或标识无效"
            );
            walk(self, key, &mut vec![], &mut height)?;
        }
        for key in self.reels.keys() {
            self.inside(key, None)?.check_scope()?;
        }
        Ok(())
    }
    pub fn has_audio_member(&self, c: &Clip) -> bool {
        crate::mixer::is_sound(self, c)
    }
    pub fn reel_info(&self, c: &Clip) -> Result<Value> {
        let r = self.content(c)?;
        Ok(
            json!({"id":c.reel,"name":r.name,"audio":self.has_audio_member(c),"uses":self.users(&c.reel),"len":r.duration(),"w":r.width,"h":r.height,
            "layers":r.clips.len(),"fields":r.clips.iter().filter(|x|!x.param.is_empty()).map(|x|&x.param).collect::<Vec<_>>()}),
        )
    }
    /// One definition per shared content, with scoped IDs for all uses.
    pub fn reel_index(&self) -> Value {
        let mut placements = BTreeMap::<&str, Vec<Value>>::new();
        for (scope, members) in std::iter::once(("", &self.clips))
            .chain(self.reels.iter().map(|(key, r)| (key.as_str(), &r.clips)))
        {
            for c in members.iter().filter(|v| v.nested()) {
                placements.entry(&c.reel).or_default().push(json!({
                    "scope":scope,"id":c.id,"track":c.track,"timeline":[c.start,c.end()],
                    "offset":c.offset,"passes":c.clock_sections(),"overrides":c.swaps
                }));
            }
        }
        json!(self.reels.iter().map(|(id,r)|{
            let refs=placements.remove(id.as_str()).unwrap_or_default();
            json!({"id":id,"name":r.name,"duration":r.duration(),"size":[r.width,r.height],
            "instances":refs.len(),"placements":refs,"members":r.clips.iter().map(|v|json!({"id":v.id,"kind":v.kind,"span":[v.start,v.end()],"field":v.param,"reel":v.reel,"track":v.track,"text":v.text.chars().take(128).collect::<String>()})).collect::<Vec<_>>() })
        }).collect::<Vec<_>>())
    }
    /// Drill down at the actual placement/time of this instance. Member
    /// addresses are scoped to its content, not to the document root.
    pub fn inspect_reel(&self, id: &str, t: i64, point: Option<[f64; 2]>) -> Result<Value> {
        use crate::coords::{CanvasPx, Placement, SourceUv};
        let c = self.clip(id)?;
        let info = self.reel_info(c)?;
        let transform = Placement::displayed(self, c, t)?;
        let quad =
            [[0., 0.], [1., 0.], [1., 1.], [0., 1.]].map(|uv| transform.canvas(SourceUv(uv)).0);
        let (q, at) = self.local_frame(c, t)?;
        let local = point.map(|xy| {
            let [u, v] = transform.source(CanvasPx(xy)).0;
            [u * q.width as f64, v * q.height as f64]
        });
        let mut layers = q.clips.iter().filter(|v| v.applies(at)).collect::<Vec<_>>();
        layers.sort_by_key(|m| {
            let track = q.clip(&m.parent).map_or(m.track, |v| v.track);
            (track, !m.parent.is_empty(), m.track)
        });
        layers.reverse();
        let hit = local.and_then(|xy| {
            layers
                .iter()
                .find(|m| {
                    !m.hidden && m.val("opacity", at) * m.fade(at) > 0. && member_hit(&q, m, at, xy)
                })
                .map(|m| m.id.clone())
        });
        Ok(
            json!({"id":c.id,"content":info,"frame":t,"source":c.position(t),"local":at,
            "quad":quad,"localPoint":local,"hit":hit,
            "members":layers.into_iter().map(|m|json!({"id":m.id,"kind":m.kind,
            "track":m.track,"source":m.position(at),"visible":!m.hidden,"content":m.reel,
            "overridden":c.swaps.contains_key(&m.id),"text":m.text.chars().take(180).collect::<String>(),
            "timeline":m.outer_ranges(&[c],256)})).collect::<Vec<_>>()}),
        )
    }
}
pub(crate) fn member_hit(p: &Project, m: &Clip, at: i64, xy: [f64; 2]) -> bool {
    use crate::coords::{CanvasPx, Placement};
    let [x, y] = xy;
    if m.lettering()
        && m.decal().is_none()
        && !m.text.is_empty()
        && let Ok(v) = crate::compose::summary(p, m, at)
        && let Ok([l, t, r, b]) = serde_json::from_value::<[f64; 4]>(v["bounds"].clone())
    {
        return l <= x && x <= r && t <= y && y <= b;
    }
    let (base, rect) = if m.kind == "patch" {
        let Ok(v) = p.clip(&m.parent) else {
            return false;
        };
        (v, m.region(at))
    } else if m.kind == "cutout" {
        (m, crate::coords::silhouette(m, at))
    } else if m.nested() {
        (m, m.rect)
    } else if m.visual() {
        (m, [0., 0., 1., 1.])
    } else {
        return false;
    };
    let Ok(place) = Placement::displayed(p, base, at) else {
        return false;
    };
    let [u, v] = place.source(CanvasPx(xy)).0;
    let [l, t, w, h] = rect;
    if m.mask == "ellipse" {
        ((u - l) / w - 0.5).powi(2) + ((v - t) / h - 0.5).powi(2) <= 0.25
    } else {
        l <= u && u < l + w && t <= v && v < t + h
    }
}

/// Sparse instance patches, not copies of member clips or mask data.
/// Their clock is still the content clock. Moving/trimming the outside
/// never changes the stored text range, animation, or inner edit.
#[derive(Default, Clone, Serialize, Deserialize, Debug, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Override {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asset: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume: Option<f64>,
}
impl Override {
    fn put(&self, c: &mut Clip) {
        if let Some(s) = &self.text {
            crate::compose::replace(c, s.clone())
        }
        if let Some(s) = &self.font {
            c.font.clone_from(s)
        }
        if let Some(s) = &self.color {
            c.color.clone_from(s)
        }
        if let Some(s) = self.size {
            c.size = s
        }
        if let Some(s) = &self.asset {
            c.asset.clone_from(s)
        }
        if let Some(x) = self.hidden {
            c.hidden = x
        }
        if let Some(x) = self.volume {
            c.volume = x
        }
    }
}
impl Project {
    pub(crate) fn materialize(&self, c: &Clip, frame: Option<i64>) -> Result<Self> {
        let mut q = self.inside(&c.reel, frame)?;
        for m in &mut q.clips {
            if let Some(o) = c.swaps.get(&m.id) {
                o.put(m)
            }
        }
        Ok(q)
    }
    pub(crate) fn local_frame(&self, c: &Clip, t: i64) -> Result<(Self, i64)> {
        let f = c.local(t);
        let mut q = self.materialize(c, Some(f))?;
        if let Some(k) = c.read_at(t) {
            let dt = if k.sampling == crate::retime::Sampling::Flow {
                c.position(t) - f as f64
            } else {
                0.
            };
            if dt.abs() > 1e-7 || k.reverse {
                for child in &mut q.clips {
                    child.sample_in(f, dt, k.reverse)
                }
            }
        }
        Ok((q, f))
    }
    pub(crate) fn check_instance(&self, c: &Clip) -> Result<()> {
        ensure!(c.nested() == !c.reel.is_empty(), "图层与复合内容不符");
        if !c.nested() {
            ensure!(c.swaps.is_empty(), "仅复合片段可覆盖内部字段");
            return Ok(());
        }
        let r = self.content(c)?;
        ensure!(
            valid_rect(c.rect)
                && matches!(c.mask.as_str(), "ellipse" | "rect")
                && c.asset.is_empty()
                && c.alignment.is_none(),
            "复合片段的裁切范围或素材无效"
        );
        if !c.swaps.is_empty() {
            let q = self.materialize(c, None)?;
            for (k, o) in &c.swaps {
                let m = q
                    .clip(k)
                    .context("请先清除该成员的实例覆盖，再删除或替换成员")?;
                ensure!(
                    o.text.is_none() && o.size.is_none() && o.color.is_none() && o.font.is_none()
                        || m.lettering(),
                    "请指定文字成员"
                );
                if o.asset.is_some() {
                    ensure!(
                        matches!(m.kind.as_str(), "video" | "image" | "audio")
                            && m.camera.is_none()
                            && m.touch.is_none()
                            && m.catalog.is_none()
                            && !r.clips.iter().any(|x| x.linked(m)),
                        "已有跟踪或修复，请进入内容单独替换并校正"
                    );
                }
                if let Some(color) = &o.color {
                    ensure!(
                        color.len() == 7
                            && color.starts_with('#')
                            && color[1..].bytes().all(|v| v.is_ascii_hexdigit()),
                        "颜色应为 #RRGGBB"
                    )
                }
                q.check_clip(m)?;
            }
        }
        Ok(())
    }
    fn detach_instance(&mut self, id: &str) -> Result<()> {
        let c = self.clip(id)?;
        let name = self.content(c)?.name.clone();
        if !self.embedded_edit && self.users(&c.reel) == 1 && c.swaps.is_empty() {
            return Ok(());
        }
        let mut view = self.materialize(c, None)?;
        let key = uid();
        let copy = Reel::take(
            &mut view,
            format!("{} · 独立", name.chars().take(110).collect::<String>()),
        );
        self.reels.insert(key.clone(), Arc::new(copy));
        let v = self.clips.iter_mut().find(|v| v.id == id).unwrap();
        v.reel = key;
        v.swaps.clear();
        self.keep_reels();
        Ok(())
    }
    fn isolate_ancestors(&mut self) -> Result<()> {
        // An instance inside a shared parent is itself shared. Fork just
        // the ancestors on this path, leaving siblings and media shared.
        if self.trail.iter().any(|v| v.users > 1) {
            let path = self
                .trail
                .iter()
                .map(|v| (v.instance.clone(), v.cursor))
                .collect::<Vec<_>>();
            while !self.trail.is_empty() {
                self.leave(0)?;
            }
            for (i, t) in path {
                self.detach_instance(&i)?;
                self.enter(&i, t)?;
            }
        }
        Ok(())
    }
    pub fn isolate(&mut self, id: &str) -> Result<()> {
        self.isolate_ancestors()?;
        self.detach_instance(id)
    }
}
fn related(x: &Clip, y: &Clip) -> bool {
    x.linked(y)
        || !x.group.is_empty() && x.group == y.group
        || x.script.as_ref().is_some_and(|s| s.link == y.id)
        || x.slot.as_ref().is_some_and(|s| {
            !s.group.is_empty() && y.slot.as_ref().is_some_and(|v| v.group == s.group)
        })
        || x.cue.as_ref().is_some_and(|a| {
            !a.group.is_empty() && y.cue.as_ref().is_some_and(|b| a.group == b.group)
        })
        || (y.kind == "cutout" && {
            let m = y.matte_id();
            x.mask_link(m)
                || x.lift.as_ref().is_some_and(|l| l.guard == m)
                || x.touch.as_ref().is_some_and(|s| s.guards(m))
                || x.plane
                    .as_ref()
                    .and_then(|s| s.mesh.as_ref())
                    .is_some_and(|s| s.guard == m)
        })
}
pub(crate) fn members(p: &Project, ids: &[String]) -> Result<HashSet<String>> {
    members_in(p, ids, None)
}
fn members_in(p: &Project, ids: &[String], window: Option<(i64, i64)>) -> Result<HashSet<String>> {
    // A split preserves the group identifier. Limit the closure to this
    // window so neither adjacent half can be pulled back into the reel.
    let mut wanted: HashSet<_> = ids.iter().map(String::as_str).collect();
    let mut todo = vec![];
    let mut remaining = vec![];
    for c in &p.clips {
        if window.is_some_and(|(l, r)| c.start < l || c.end() > r) {
            continue;
        }
        if wanted.remove(c.id.as_str()) {
            todo.push(c)
        } else {
            remaining.push(c)
        }
    }
    ensure!(wanted.is_empty(), "选区有片段不存在或超出所选时段");
    let mut chosen = HashSet::new();
    while let Some(v) = todo.pop() {
        chosen.insert(v.id.clone());
        remaining.retain(|&m| {
            if related(v, m) || related(m, v) {
                todo.push(m);
                false
            } else {
                true
            }
        });
    }
    ensure!(!chosen.is_empty(), "请在时间线上选择要复合的图层");
    Ok(chosen)
}
pub(crate) fn collect(
    p: &mut Project,
    ids: &[String],
    name: &str,
    window: Option<(i64, i64)>,
) -> Result<String> {
    let set = members_in(p, ids, window)?;
    let mut start = i64::MAX;
    let mut end = 0;
    let mut track = 64;
    let mut top = 0;
    let mut first = None;
    let mut audio_tracks = HashSet::new();
    for (i, c) in p
        .clips
        .iter()
        .enumerate()
        .filter(|(_, v)| set.contains(&v.id))
    {
        first.get_or_insert(i);
        start = start.min(c.start);
        end = end.max(c.end());
        if c.parent.is_empty() {
            track = track.min(c.track);
            top = top.max(c.track)
        }
        if crate::mixer::is_sound(p, c) {
            audio_tracks.insert(c.track);
        }
    }
    ensure!(end > start && track < 64, "复合需要有时长的独立图层");
    if let Some((l, r)) = window {
        start = l;
        end = r;
    }
    ensure!(
        !p.clips.iter().any(|c| !set.contains(&c.id)
            && c.parent.is_empty()
            && !c.hidden
            && c.kind != "audio"
            && c.start < end
            && c.end() > start
            && c.track > track
            && c.track < top),
        "所选图层夹着其他可见图层。请一同选择或先调整层叠顺序"
    );
    // Keep the receiving channel on the outside. Other selected buses
    // keep their automation in local coordinates.
    let mut console = crate::mixer::Console::new();
    for (&n, s) in &p.console {
        if n >= 0 && n != track && audio_tracks.contains(&n) {
            let mut v = s.clone();
            let strip = Arc::make_mut(&mut v);
            let initial = strip.trim(start as f64);
            strip.keys.retain(|k| k.0 > start);
            for k in &mut strip.keys {
                k.0 -= start;
            }
            strip.keys.insert(0, (0, initial));
            console.insert(n, v);
        }
    }
    let mut clips = vec![];
    let mut outside = Vec::with_capacity(p.clips.len() + 1 - set.len());
    for mut c in std::mem::take(&mut p.clips) {
        if set.contains(&c.id) {
            c.start -= start;
            clips.push(c)
        } else {
            outside.push(c)
        }
    }
    let key = uid();
    let id = uid();
    let name = if name.trim().is_empty() {
        format!("复合片段 {}", p.reels.len() + 1)
    } else {
        name.trim().into()
    };
    p.reels.insert(
        key.clone(),
        Arc::new(Reel {
            manual_tracks: p
                .manual_tracks
                .iter()
                .filter(|n| clips.iter().any(|c| c.track == **n))
                .copied()
                .collect(),
            duration_floor: window.map_or(0, |(l, r)| r - l),
            name,
            width: p.width,
            height: p.height,
            tracks: p.tracks,
            clips,
            console,
        }),
    );
    outside.insert(
        first.unwrap(),
        Clip {
            kind: "compound".into(),
            halo: 0.,
            reel: key,
            id: id.clone(),
            x: p.width as f64 * 0.5,
            y: p.height as f64 * 0.5,
            track,
            len: end - start,
            start,
            ..Default::default()
        },
    );
    p.clips = outside;
    Ok(id)
}
pub(crate) fn isolate_pass(p: &mut Project, id: &str, t: i64) -> Result<String> {
    let c = p.clip(id)?;
    ensure!(c.active(t), "请把播放头放到要独立编辑的那一次");
    let pass = c
        .passes()
        .into_iter()
        .find(|&(l, r, _)| l <= t && t < r)
        .context("此处没有可用时间段")?;
    let [l, r] = c
        .visible_ranges()
        .into_iter()
        .find(|[l, r]| *l <= t && t < *r)
        .context("这次出现的范围不可见")?;
    let (l, r) = (l.max(pass.0), r.min(pass.1));
    let start = c.start;
    ensure!(l > start || r < c.end(), "当前只有一次出现");
    if r < c.end() {
        p.split(id, r)?;
    }
    let current = if l > start {
        p.split(id, l)?
    } else {
        id.to_owned()
    };
    if p.clip(&current)?.nested() {
        p.isolate(&current)?;
    }
    let selected = p.clips.iter_mut().find(|c| c.id == current).unwrap();
    selected.group.clear();
    if let Some(cue) = &mut selected.cue {
        Arc::make_mut(cue).group.clear();
    }
    Ok(current)
}
fn cut_range(p: &mut Project, ids: &[String], l: i64, r: i64) -> Result<Vec<String>> {
    ensure!(l >= 0 && r > l && r <= 20_000_000, "请选择有效时间范围");
    let tracks = if ids.is_empty() {
        None
    } else {
        Some(
            members(p, ids)?
                .iter()
                .map(|i| p.clip(i).unwrap().track)
                .collect::<HashSet<_>>(),
        )
    };
    let chosen = |c: &Clip| tracks.as_ref().is_none_or(|set| set.contains(&c.track));
    for t in [r, l] {
        let mut candidates = p
            .clips
            .iter()
            .filter(|c| chosen(c) && c.parent.is_empty() && c.start < t && c.end() > t)
            .map(|c| (c.kind != "video", c.id.clone()))
            .collect::<Vec<_>>();
        candidates.sort_by_key(|k| k.0);
        for (_, id) in candidates {
            if p.clip(&id)?.end() > t {
                crate::sequence::split(p, &id, t, false)?
            }
        }
    }
    Ok(p.clips
        .iter()
        .filter(|c| chosen(c) && c.parent.is_empty() && c.start >= l && c.end() <= r)
        .map(|c| c.id.clone())
        .collect())
}
fn expand(p: &mut Project, id: &str) -> Result<String> {
    let pos = p
        .clips
        .iter()
        .position(|c| c.id == id)
        .context("请选择复合片段")?;
    let c = &p.clips[pos];
    let mut q = p.materialize(c, None)?;
    ensure!(
        c.warp.is_none()
            && c.keys.is_empty()
            && c.opacity == 1.
            && c.halo == 0.
            && c.brightness == 0.
            && c.contrast == 1.
            && c.saturation == 1.
            && c.fade_in + c.fade_out == 0
            && c.angle == 0.
            && c.scale == 1.
            && c.grade.is_none()
            && c.strip.is_none()
            && c.mix_out == 0
            && c.cue.is_none()
            && c.mask == "rect"
            && c.rect == [0., 0., 1., 1.]
            && q.width == p.width
            && q.height == p.height
            && q.console.get(&-1).is_none(),
        "外层还有独立效果或时间映射。请双击进入内容继续编辑，保留外部效果"
    );
    let (dx, dy) = (c.x - p.width as f64 * 0.5, c.y - p.height as f64 * 0.5);
    if c.offset > 0 || c.len < q.duration() {
        cut_range(&mut q, &[], c.offset, c.offset + c.len)?;
        q.clips
            .retain(|v| v.start >= c.offset && v.end() <= c.offset + c.len);
    }
    let min = q
        .clips
        .iter()
        .filter(|x| x.parent.is_empty())
        .map(|v| v.track)
        .min()
        .unwrap_or(0);
    let dt = c.start - c.offset;
    let tracks = c.track - min;
    let mut mapping = BTreeMap::new();
    for v in &q.clips {
        if p.clip(&v.id).is_ok() {
            mapping.insert(v.id.clone(), uid());
        }
    }
    let remap = |s: &mut String| {
        if let Some(k) = mapping.get(s) {
            s.clone_from(k)
        }
    };
    let mut groups = BTreeMap::new();
    let mut separate = |k: &mut String| {
        if !k.is_empty() {
            *k = groups.entry(k.clone()).or_insert_with(uid).clone()
        }
    };
    for v in &mut q.clips {
        remap(&mut v.id);
        remap(&mut v.parent);
        remap(&mut v.origin);
        remap(&mut v.matte_origin);
        if let Some(b) = &mut v.binding {
            remap(&mut b.video)
        }
        if let Some(g) = &mut v.grade {
            remap(&mut g.mask)
        }
        if let Some(l) = &mut v.lift {
            remap(&mut l.guard)
        }
        if let Some(g) = &mut v.plane
            && let Some(m) = &mut Arc::make_mut(g).mesh
        {
            remap(&mut m.guard)
        }
        if let Some(g) = &mut v.touch {
            Arc::make_mut(g).remap_guards(&mapping)
        }
        if let Some(s) = &mut v.script {
            remap(&mut Arc::make_mut(s).link)
        }
        if !mapping.is_empty() {
            separate(&mut v.group);
            if let Some(g) = &mut v.cue {
                separate(&mut Arc::make_mut(g).group)
            }
            if let Some(g) = &mut v.slot {
                separate(&mut g.group)
            }
        }
        v.start += dt;
        v.track = (v.track + tracks).max(0);
        if v.parent.is_empty() {
            ensure!(v.track < 64, "上方轨道不足");
            if dx != 0. || dy != 0. {
                ensure!(
                    v.camera.is_none() && v.kind != "adjustment",
                    "取景或调整层仍需保留外层位移，请进入复合内容编辑"
                );
                v.x += dx;
                v.y += dy;
                for (prop, d) in [("x", dx), ("y", dy)] {
                    if let Some(keys) = v.keys.get_mut(prop) {
                        for k in keys {
                            k.1 += d
                        }
                    }
                }
            }
            v.hidden |= c.hidden;
            v.muted |= c.muted;
            v.volume *= c.volume;
            if let Some(keys) = v.keys.get_mut("volume") {
                for k in keys {
                    k.1 *= c.volume
                }
            }
        }
    }
    let id = q
        .clips
        .first()
        .context("该区间没有可展开的图层")?
        .id
        .clone();
    p.tracks = p
        .tracks
        .max(q.clips.iter().map(|x| x.track + 1).max().unwrap_or(1));
    p.clips.splice(pos..=pos, q.clips);
    p.keep_reels();
    Ok(id)
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields, default, rename_all = "camelCase")]
pub struct Change {
    mode: String,
    name: String,
    from: String,
    member: String,
    shared: bool,
    start: Option<i64>,
    end: Option<i64>,
    track: Option<i64>,
    values: Option<Override>,
    replace_values: bool,
    ops: Vec<Value>,
    rect: Option<[f64; 4]>,
    ellipse: bool,
    softness: f64,
}
pub fn schema() -> Value {
    json!({"mode":"collect|copy|detach|expand|replace|edit|override|mask|pass|rename","collect":"ids or change.start,end exclusive for selected tracks (omit ids for all), name optional","copy":"id, optional start,track. Linked by default; detach for independent content","replace":"from = existing compound instance id","edit":"ops in content frames, shared:false forks this instance first. Explicit shared:true updates all instances.","override":"member id + values {text,color,size,font,asset,hidden,volume}, omit values to clear; others continue to follow","mask":"rect [x,y,w,h] normalized, ellipse boolean, softness in pixels","pass":"id and t, isolate just this pass for subsequent editing","expand":"return neutral instances to editable layers; retained effects require entering content instead"})
}
impl Change {
    pub fn apply(self, p: &mut Project, ids: Vec<String>, t: i64) -> Result<Effect> {
        let id = ids.first().cloned().unwrap_or_default();
        let mut out = Effect::new("compound", id.clone());
        let mut result = id.clone();
        // Editing a nested instance through an outer linked container
        // must respect the chosen scope; record actual instance targets.
        if self.mode == "edit" || self.mode == "rename" {
            let before = p.content(p.clip(&id)?)?.clone();
            if !self.shared {
                p.isolate(&id)?;
            }
            let key = p.clip(&id)?.reel.clone();
            if self.mode == "rename" {
                ensure!(!self.name.trim().is_empty(), "请输入名称");
                Arc::make_mut(p.reels.get_mut(&key).unwrap()).name = self.name;
            } else {
                ensure!(
                    !self.ops.is_empty() && self.ops.len() <= 128,
                    "需要内部操作列表"
                );
                let mut q = p.inside(&key, None)?;
                q.embedded_edit = true;
                q.keep_reels();
                for v in self.ops {
                    let op = Edit::from_wire(&q, &v)?.context("该操作不能用于复合内容")?;
                    ensure!(
                        !matches!(op, Edit::Table(..) | Edit::Versions(..) | Edit::Master(..)),
                        "版本与交付设置请在主时间线修改"
                    );
                    op.apply(&mut q)?;
                }
                let updated = Reel::take(&mut q, before.name.clone());
                p.reels.extend(q.reels);
                p.reels.insert(key.clone(), Arc::new(updated));
                p.keep_reels();
            }
            for c in p.clips.iter().filter(|v| p.includes_reel(&v.reel, &key)) {
                out.after.push(Address::of(p, c));
            }
            out.fields.push("reels".into());
        } else {
            if !self.shared && matches!(self.mode.as_str(), "override" | "pass") {
                p.isolate_ancestors()?;
            }
            crate::sequence::record(p, &mut out, |p| {
                match self.mode.as_str() {
                    "collect" => {
                        ensure!(
                            self.start.is_some() == self.end.is_some(),
                            "请选择完整的起止范围"
                        );
                        let window = self.start.zip(self.end);
                        let list = if let Some((l, r)) = window {
                            cut_range(p, &ids, l, r)?
                        } else {
                            ids
                        };
                        result = collect(p, &list, &self.name, window)?;
                    }
                    "pass" => result = isolate_pass(p, &id, t)?,
                    "copy" => {
                        let mut d = p.clip(&id)?.clone();
                        p.content(&d)?;
                        d.id = uid();
                        d.object_id.clear();
                        d.exclusions.clear();
                        d.group.clear();
                        d.start = self.start.unwrap_or_else(|| d.end());
                        d.track = self
                            .track
                            .unwrap_or_else(|| p.free_track(d.track, d.start, d.end()));
                        p.tracks = p.tracks.max(d.track + 1);
                        result = p.push(d);
                    }
                    "expand" => result = expand(p, &id)?,
                    "detach" => p.isolate(&id)?,
                    "replace" | "override" | "mask" => {
                        let from = if self.mode == "replace" {
                            Some(p.clip(&self.from)?.reel.clone())
                        } else {
                            None
                        };
                        let i = p
                            .clips
                            .iter()
                            .position(|v| v.id == id)
                            .context("请选择复合片段")?;
                        let c = &mut p.clips[i];
                        ensure!(c.nested(), "此操作用于复合片段");
                        if let Some(key) = from {
                            ensure!(!key.is_empty(), "替换来源应为复合片段");
                            c.reel = key;
                            c.swaps.clear();
                            ensure!(
                                c.bounds().1 <= p.source_len(&p.clips[i])?,
                                "替换内容不足以覆盖现有时间映射，请先缩短外层"
                            );
                            p.keep_reels();
                        } else if self.mode == "mask" {
                            ensure!(
                                self.softness >= 0. && self.softness <= 512.,
                                "羽化范围 0–512 像素"
                            );
                            c.rect = self.rect.unwrap_or([0., 0., 1., 1.]);
                            c.mask = if self.ellipse { "ellipse" } else { "rect" }.into();
                            c.halo = self.softness;
                        } else if let Some(mut o) = self.values {
                            if !self.replace_values
                                && let Some(prev) = c.swaps.remove(&self.member)
                            {
                                o.text = o.text.or(prev.text);
                                o.color = o.color.or(prev.color);
                                o.size = o.size.or(prev.size);
                                o.font = o.font.or(prev.font);
                                o.asset = o.asset.or(prev.asset);
                                o.hidden = o.hidden.or(prev.hidden);
                                o.volume = o.volume.or(prev.volume);
                            }
                            c.swaps.insert(self.member, o);
                        } else if self.member.is_empty() {
                            c.swaps.clear()
                        } else {
                            c.swaps.remove(&self.member);
                        }
                    }
                    _ => bail!("未知复合片段操作"),
                }
                Ok(())
            })?;
        }
        out.id = result;
        if out.after.is_empty()
            && let Ok(c) = p.clip(&out.id)
        {
            out.after.push(Address::of(p, c))
        }
        out.affected = out
            .after
            .iter()
            .chain(&out.before)
            .map(|v| v.timeline)
            .reduce(|a, b| Span(a.0.min(b.0), a.1.max(b.1)));
        p.check()?;
        Ok(out)
    }
}
impl Project {
    pub fn includes_reel(&self, root: &str, key: &str) -> bool {
        let mut queue = vec![root];
        let mut seen = HashSet::new();
        while let Some(k) = queue.pop() {
            if k == key {
                return true;
            }
            if seen.insert(k)
                && let Some(r) = self.reels.get(k)
            {
                queue.extend(
                    r.clips
                        .iter()
                        .filter(|v| v.nested())
                        .map(|v| v.reel.as_str()),
                );
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn title(p: &mut Project) -> Result<(String, String)> {
        let mut line = p.title("text", "original", 0, 6);
        line.param = "copy".into();
        let id = p.push(line);
        let instance = collect(p, std::slice::from_ref(&id), "title", None)?;
        Ok((instance, id))
    }

    #[test]
    fn return_clock_and_local_edits() -> Result<()> {
        let mut p = Project::new("", 1280, 720, 30);
        let (id, member) = title(&mut p)?;
        p.edit(&json!({"op":"retime","id":id,"change":{
            "pins":[[0,0],[6,6],[9,6],[15,0],[21,6]],"smooth":false
        }}))?;
        let c = p.clip(&id)?;
        let samples = |p: &Project| {
            (0..21)
                .map(|t| p.clips.iter().find(|v| v.active(t)).unwrap().local(t))
                .collect::<Vec<_>>()
        };
        let expected = vec![
            0, 1, 2, 3, 4, 5, 5, 5, 5, 5, 4, 3, 2, 1, 0, 0, 1, 2, 3, 4, 5,
        ];
        assert_eq!(samples(&p), expected);
        assert_eq!(c.visits(2., 4.), [[2, 4], [11, 13], [17, 19]]);
        let mut ink = p.title("text", "ink", 2, 2);
        let old = Clip {
            id: id.clone(),
            len: 6,
            ..Default::default()
        };
        ink.project_source(&old, c);
        assert_eq!(ink.visible_ranges(), [[2, 4], [11, 13], [17, 19]]);
        assert!(!ink.active(14));
        let mut pause = p.clone();
        pause.edit(&json!({"op":"retime","id":id,"change":{"hold":[11,3]}}))?;
        assert!((11..=14).all(|t| pause.clip(&id).unwrap().local(t) == 3));
        let mut slower = p.clone();
        slower.edit(&json!({"op":"retime","id":id,"change":{"duration":42}}))?;
        assert_eq!(slower.clip(&id)?.passes().len(), 4);
        // A local correction to the return pass must stay local after
        // changing the entire clock, even when old content reappears.
        let mut isolated = p.clone();
        let layer = isolated.push(ink);
        let selected = isolate_pass(&mut isolated, &layer, 11)?;
        for x in isolated.clips.iter_mut().filter(|x| x.id != id) {
            x.project_source(c, slower.clip(&id)?);
        }
        assert_eq!(isolated.clip(&selected)?.visible_ranges(), [[22, 26]]);
        for t in 0..42 {
            let count = isolated
                .clips
                .iter()
                .filter(|x| x.id != id && x.active(t))
                .count();
            assert_eq!(
                count,
                usize::from((2.0..4.0).contains(&slower.clip(&id)?.position(t))),
                "t={t}"
            );
        }
        let mut h = History::new(p);
        assert_eq!(h.navigate(&id, 12, false)?.1, 2);
        assert_eq!(h.navigate("", 2, false)?.1, 12);
        let mut p = (*h.p).clone();
        let mask = p.edit(&json!({"op":"compound","id":id,"t":11,"change":{"mode":"pass"}}))?;
        assert_eq!(samples(&p), expected);
        assert_eq!(p.users(&p.clip(&mask)?.reel), 1);
        p.edit(&json!({"op":"compound","id":mask,"change":{"mode":"edit","shared":true,"ops":[{"op":"set","id":member,"values":{"text":"once"}}]}}))?;
        for c in &p.clips {
            assert_eq!(
                p.content(c)?.clips[0].text,
                if c.id == mask { "once" } else { "original" }
            );
        }
        Ok(())
    }

    #[test]
    fn instance_overrides_and_history_follow_scope() -> Result<()> {
        let mut p = Project::new("", 1280, 720, 30);
        let (id, m) = title(&mut p)?;
        let copy = p.edit(&json!({"op":"compound","id":id,"change":{"mode":"copy"}}))?;
        let mut program = p.clone();
        let top = collect(&mut program, std::slice::from_ref(&copy), "single", None)?;
        program.edit(&json!({"op":"compound","id":top,"change":{"mode":"edit","ops":[
            {"op":"compound","id":copy,"change":{"mode":"edit","ops":[{"op":"set","id":m,"values":{"text":"instance"}}]}}
        ]}}))?;
        assert_eq!(
            program.content(program.clip(&id)?)?.clips[0].text,
            "original"
        );
        let q = program.materialize(program.clip(&top)?, None)?;
        assert_eq!(q.content(q.clip(&copy)?)?.clips[0].text, "instance");
        p.edit(&json!({"op":"compound","id":copy,"change":{"mode":"override","member":m,"values":{"text":"private"}}}))?;
        let wrap = collect(&mut p, &[id.clone(), copy.clone()], "double", None)?;
        let wrap2 = p.edit(&json!({"op":"compound","id":wrap,"change":{"mode":"copy"}}))?;
        let mut h = History::new(p);
        h.navigate(&wrap, 7, false)?;
        h.navigate(&copy, 7, true)?;
        assert_eq!(h.p.clip(&m)?.text, "private");
        let mut q = (*h.p).clone();
        q.edit(&json!({"op":"set","id":m,"values":{"text":"second"}}))?;
        h.commit(q, "")?;
        h.navigate("", 1, false)?;
        h.navigate("", 7, false)?;
        h.travel(false)?;
        assert!(h.p.trail.is_empty());
        h.travel(true)?;
        let restored: Project = serde_json::from_slice(&serde_json::to_vec(&*h.p)?)?;
        restored.check()?;
        let open = |k: &str| restored.materialize(restored.clip(k)?, None);
        let q = open(&wrap)?;
        assert_eq!(
            q.materialize(q.clip(&copy)?, None)?.clip(&m)?.text,
            "second"
        );
        let q = open(&wrap2)?;
        assert_eq!(
            q.materialize(q.clip(&copy)?, None)?.clip(&m)?.text,
            "private"
        );
        assert_eq!(
            q.materialize(q.clip(&id)?, None)?.clip(&m)?.text,
            "original"
        );
        let (row, _) = crate::template::variant_inner(
            &restored,
            &Map::from([("copy".into(), "variant".into())]),
            false,
        );
        let q = row.materialize(row.clip(&wrap2)?, None)?;
        assert_eq!(q.materialize(q.clip(&id)?, None)?.clip(&m)?.text, "variant");
        assert_eq!(
            q.materialize(q.clip(&copy)?, None)?.clip(&m)?.text,
            "private"
        );
        Ok(())
    }
}
