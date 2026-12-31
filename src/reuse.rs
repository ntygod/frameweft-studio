//! Portable edit decisions. A recipe contains only supported, data-only
//! properties, never arbitrary commands or project paths. Resolve on a single
//! snapshot. Only after checking ambiguous targets do we invoke native edits.
use crate::{
    action::{Edit, Effect, Span},
    media::Media,
    model::*,
    properties,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
mod design;
pub mod recut;
pub(crate) use design::clear_cache;
pub use design::{Placement, capture_layout};
type Fields = BTreeMap<String, Value>;
const COMMON: &str = "x y opacity scale angle fadeIn fadeOut hidden";
const SOUND: &str = "volume muted";
const LOOK: &str = "font size color bold outline shadow backdrop width align finish";
const IMAGE: &str = "brightness contrast saturation";
fn eligible(k: &str) -> bool {
    matches!(k, "dx" | "dy" | "text")
        || [COMMON, SOUND, LOOK, IMAGE]
            .iter()
            .any(|list| list.split_whitespace().any(|s| k == s))
}

#[derive(Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Scope {
    #[default]
    Instance,
    Shared,
    Pass,
}

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
struct Bind {
    kind: String,
    field: String,
    equals: String,
    screen: String,
    track: Option<i64>,
    inside: bool,
    active: bool,
    all: bool,
    asset: String,
}
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
struct Step {
    bind: Bind,
    values: Fields,
    grade: Fields,
    mix: Fields,
    keys: BTreeMap<String, Vec<(i64, f64)>>,
    length: i64,
    rate: f64,
}
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Recipe {
    name: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    steps: Vec<Step>,
    #[serde(skip_serializing_if = "Option::is_none")]
    layout: Option<design::Design>,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Region {
    rect: [f64; 4],
    t: i64,
}

#[derive(Default, Clone, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Change {
    recipe: Recipe,
    scope: Scope,
    protect: BTreeSet<String>,
    stretch: bool,
    active: bool,
    versions: Vec<usize>,
    range: Option<[i64; 2]>,
    // Explicit rebinding is session data. Never bake IDs into a saved recipe.
    bindings: BTreeMap<usize, Vec<[String; 2]>>,
    omit: BTreeSet<usize>,
    anchors: BTreeMap<usize, String>,
    regions: BTreeMap<usize, Region>,
    media: BTreeMap<usize, String>,
    words: BTreeMap<usize, String>,
    discover: bool,
}
pub fn schema() -> Value {
    json!({"change":{"recipe":{"name":"label","steps":[{"bind":"{kind?,field?,equals? (exact text),screen? (indexed original),inside?,active?,all?,track?,asset?}","values":"editable properties only, dx/dy canvas px","grade":"numeric controls","mix":"clip channel properties","keys":"property:[[relative frame,value],...]","length":"source duration frames","rate":"source fps"}]},"scope":"instance (default), pass at t, shared","protect":"properties to preserve, including grade mix keys","range":"[timeline first,end) containment","versions":"1-based text versions, excludes locked cells","stretch":"fit key times to duration","bindings":"step index (0-based) -> [[root,member or indexed field or empty]]","omit":"skip step indices","layout":"use a capture_steps layout verbatim with one target footage id; inspect first","regions":"row number -> {t:timeline frame, rect:source UV [x,y,w,h]} for a manually observed print, inset or mark","anchors":"row number (0 based) -> candidate key returned by resolve_steps","media":"row -> explicit project asset ID, never a file path","words":"row -> replacement text","discover":"local geometry if needed, no model"},"targets":"ids = selected clips. Empty selection requires field, screen, explicit filter or bindings. Multiple hits need bind.all or explicit binding."})
}

/// Capture the authored animation, not camera, cue or retiming effects.
/// Subdivide a curved clock only where a straight replay visibly differs.
fn sampled(c: &Clip, k: &str, points: &[(i64, f64)]) -> Vec<(i64, f64)> {
    if points.is_empty() {
        return vec![];
    }
    if c.warp.is_none() && points[0].0 >= c.offset && points.last().unwrap().0 < c.offset + c.len {
        return points.iter().map(|(f, v)| (f - c.offset, *v)).collect();
    }
    let mut times = c.control_times(c.start, c.end(), points);
    if c.warp.as_ref().is_some_and(|w| w.smooth) {
        let epsilon = match k {
            "x" | "y" => 0.18,
            "angle" => 0.05,
            _ => 0.001,
        };
        let mut spans: Vec<_> = times
            .iter()
            .copied()
            .zip(times.iter().copied().skip(1))
            .collect();
        while let Some((a, b)) = spans.pop() {
            if b - a < 2 {
                continue;
            }
            let (x, y) = (c.base_val(k, a), c.base_val(k, b));
            if (x - y).abs() < epsilon {
                continue;
            }
            for i in [2, 1, 3] {
                let f = a + (b - a) * i / 4;
                let d = x + (y - x) * (f - a) as f64 / (b - a) as f64;
                if f > a && f < b && (d - c.base_val(k, f)).abs() > epsilon {
                    times.insert(f);
                    spans.extend([(a, f), (f, b)]);
                    break;
                }
            }
        }
    }
    times
        .into_iter()
        .filter(|&t| c.applies(t))
        .map(|t| (t - c.start, c.base_val(k, t)))
        .collect()
}
fn values(c: &Clip, prior: Option<&Clip>, p: &Project) -> Step {
    let mut s = Step::default();
    s.bind.kind = if prior.is_none() && c.lettering() && c.decal().is_none() {
        "lettering".into()
    } else {
        c.kind.clone()
    };
    s.length = c.len;
    s.rate = p.rate().hz();
    let letters = c.lettering() && c.decal().is_none();
    let sound = crate::mixer::is_sound(p, c);
    for list in [
        COMMON,
        if letters { LOOK } else { "" },
        if sound { SOUND } else { "" },
        if c.visual() { IMAGE } else { "" },
        if prior.is_some() && letters {
            "text"
        } else {
            ""
        },
    ] {
        for k in list.split_whitespace() {
            let Some(v) = properties::read(c, k) else {
                continue;
            };
            if prior.is_none_or(|old| properties::read(old, k).as_ref() != Some(&v))
                && (!v.is_null() || prior.is_some())
            {
                s.values.insert(k.into(), v);
            }
        }
    }
    if let Some(g) = &c.grade {
        for (k, v) in &g.values {
            if prior.and_then(|q| q.grade.as_ref()?.values.get(k)) != Some(v) {
                s.grade.insert(k.name()[6..].into(), json!(v));
            }
        }
    }
    if sound && let Some(strip) = &c.strip {
        let cur = json!(strip);
        let old = json!(prior.and_then(|b| b.strip.as_ref()));
        for (k, v) in cur.as_object().unwrap() {
            if old[k] != *v && allowed_mix(k) && !v.is_null() {
                s.mix.insert(k.clone(), v.clone());
            }
        }
    }
    for (k, a) in &c.keys {
        if !matches!(
            k.as_str(),
            "x" | "y" | "scale" | "angle" | "opacity" | "volume"
        ) || prior.is_some_and(|old| old.keys.get(k) == Some(a))
        {
            continue;
        }
        let curve = sampled(c, k, a);
        if !curve.is_empty() {
            s.keys.insert(k.clone(), curve);
            s.values.remove(k);
        }
    }
    if !c.param.is_empty() {
        s.bind.field = c.param.clone()
    }
    s
}
fn allowed_mix(k: &str) -> bool {
    matches!(
        k,
        "db" | "pan"
            | "width"
            | "mute"
            | "hp"
            | "low"
            | "mid"
            | "frequency"
            | "q"
            | "high"
            | "threshold"
            | "ratio"
            | "attack"
            | "release"
            | "voice"
            | "duckDb"
            | "ceiling"
    )
}
impl Recipe {
    /// Keep history and donor data inside Rust. The assistant can refer to
    /// an approved look by name, never retrieve previous copy or bindings.
    pub(crate) fn appearance(self, groups: &[Value]) -> Result<Value> {
        let mut choice = None;
        let has = |k: &str| groups.iter().any(|g| g == k);
        for mut s in self.steps {
            s.values.retain(|k, _| match k.as_str() {
                "x" | "y" | "angle" | "scale" | "opacity" | "fadeIn" | "fadeOut" => {
                    has("transform")
                }
                "volume" => has("mix"),
                "brightness" | "contrast" | "saturation" => has("grade"),
                _ => has("style") && LOOK.split_whitespace().any(|a| a == k),
            });
            s.bind = Default::default();
            if !has("keys") {
                s.keys.clear()
            }
            if s.keys.is_empty() {
                s.rate = 0.;
                s.length = 0
            }
            if !has("grade") {
                s.grade.clear()
            }
            if !has("mix") {
                s.mix.clear()
            }
            if s.empty() {
                continue;
            }
            let step = json!(s);
            ensure!(
                choice.as_ref().is_none_or(|v| v == &step),
                "上次修改含多种不同外观，请指定一个来源图层"
            );
            choice = Some(step);
        }
        choice.context("这次修改不含所选的外观、混音或关键帧。请指定来源层")
    }
}
impl Step {
    fn empty(&self) -> bool {
        self.values.is_empty()
            && self.grade.is_empty()
            && self.mix.is_empty()
            && self.keys.is_empty()
    }
}
// A return pass is isolated by splitting. New addresses on either side
// are still the same authored clip. Capture its edit, not the split seam.
fn predecessor<'a>(p: &Project, old: &'a Project, c: &Clip) -> Option<&'a Clip> {
    old.clip(&c.id).ok().or_else(|| {
        old.clips.iter().find(|b| {
            b.track == c.track
                && b.kind == c.kind
                && b.start < c.start
                && b.end() >= c.end()
                && b.asset == c.asset
                && b.param == c.param
                && b.raw(c.start) == c.offset
                && b.warp == c.warp
                && p.clip(&b.id).is_ok_and(|left| left.end() <= c.start)
        })
    })
}
pub fn capture(p: &Project, previous: Option<&Project>, ids: &[String]) -> Result<Recipe> {
    if let Some(prev) = previous {
        ensure!(
            p.trail
                .iter()
                .map(|x| &x.key)
                .eq(prev.trail.iter().map(|x| &x.key)),
            "上一步位于另一层时间线，请复制当前图层属性"
        );
    }
    let mut steps = vec![];
    let mut take = |p: &Project, c: &Clip, b: Option<&Clip>, inside: bool| {
        let mut s = values(c, b, p);
        if let Some(old) = b {
            if old.start < c.start && c.fade_in == 0 {
                s.values.remove("fadeIn");
            }
            if old.end() > c.end() && c.fade_out == 0 {
                s.values.remove("fadeOut");
            }
            if !inside
                && c.kind == "patch"
                && !c.original.is_empty()
                && s.values.contains_key("text")
                && s.values.len() == 1
                && s.mix.is_empty()
                && s.grade.is_empty()
                && s.keys.is_empty()
                && p.clip(&c.parent)
                    .is_ok_and(|source| source.catalog.is_some())
            {
                s.bind = Bind {
                    screen: c.original.clone(),
                    ..Default::default()
                }
            } else if !inside
                && c.lettering()
                && s.bind.field.is_empty()
                && s.values.contains_key("text")
            {
                s.bind.equals = old.text.clone();
            }
        }
        if s.empty() {
            return;
        }
        s.bind.inside = inside;
        if inside
            && s.bind.field.is_empty()
            && let Some(old) = b
            && old.lettering()
        {
            s.bind.equals = old.text.clone();
        }
        if previous.is_none() {
            s.bind.field.clear()
        }
        steps.push(s)
    };
    if previous.is_none() {
        ensure!(!ids.is_empty(), "先选择要复制属性的图层")
    }
    for c in &p.clips {
        if previous.is_none() && !ids.contains(&c.id) {
            continue;
        }
        let b = previous.and_then(|old| predecessor(p, old, c));
        if previous.is_none() || b.is_some() {
            take(p, c, b, false)
        }
        if let Some(prev) = previous
            && c.nested()
        {
            let prior = b.filter(|b| b.nested()).or_else(|| {
                prev.clips
                    .iter()
                    .find(|k| k.nested() && k.track == c.track && k.active(c.start))
            });
            if let Some(prior) = prior {
                if prior.reel == c.reel
                    && c.swaps == prior.swaps
                    && p.reels
                        .get(&c.reel)
                        .zip(prev.reels.get(&prior.reel))
                        .is_some_and(|(a, b)| std::sync::Arc::ptr_eq(a, b))
                {
                    continue;
                }
                let now = p.materialize(c, None)?;
                let old = prev.materialize(prior, None)?;
                for child in &now.clips {
                    if let Ok(before) = old.clip(&child.id) {
                        take(&now, child, Some(before), true)
                    }
                }
            }
        }
    }
    if let Some(prev) = previous {
        for layer in p.clips.iter().filter(|c| {
            c.kind == "patch"
                && c.decal().is_none()
                && !c.original.is_empty()
                && c.text != c.original
                && predecessor(p, prev, c).is_none()
        }) {
            if !steps.iter().any(|s| {
                s.bind.screen == layer.original && s.values.get("text") == Some(&json!(layer.text))
            }) {
                steps.push(Step {
                    bind: Bind {
                        screen: layer.original.clone(),
                        ..Default::default()
                    },
                    values: Fields::from([("text".into(), json!(layer.text))]),
                    ..Default::default()
                })
            }
        }
    }
    ensure!(
        !steps.is_empty(),
        "这一步没有可复用的属性。可选择图层，改用当前外观。"
    );
    Ok(Recipe {
        name: if previous.is_some() {
            "上次修改"
        } else {
            "图层属性"
        }
        .into(),
        steps,
        layout: None,
    })
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Match {
    protected: BTreeSet<usize>,
    versions: BTreeSet<usize>,
    root: String,
    member: String,
    kind: String,
    label: String,
    spans: Vec<[i64; 2]>,
    track: i64,
    selected: bool,
    issue: String,
}
// Exact per-target visits. They deliberately exclude the unmodified
// handles created when isolating a pass. Used by both preview and Agent.
#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Target {
    pub origin: String,
    pub members: BTreeSet<String>,
    pub spans: Vec<[i64; 2]>,
    pub versions: BTreeSet<usize>,
    pub protected: BTreeSet<usize>,
}
impl Target {
    /// Display-only. Never include layer text in a solver receipt.
    pub(crate) fn words(
        &self,
        base: &Project,
        draft: &Project,
        id: &str,
    ) -> Option<(String, String)> {
        let before = base.clip(&self.origin).ok()?;
        let after = draft.clip(id).ok()?;
        if let Some(&i) = self.versions.first() {
            let get = |p: &Project| {
                p.variants
                    .get(i - 1)
                    .and_then(|row| row.get(&after.param))
                    .cloned()
                    .unwrap_or_else(|| after.text.clone())
            };
            return Some((get(base), get(draft)));
        }
        if after.nested() {
            let mut different = None;
            for key in &self.members {
                let get = |p: &Project, instance: &Clip| -> Option<String> {
                    let c = p
                        .content(instance)
                        .ok()?
                        .clips
                        .iter()
                        .find(|m| &m.id == key && m.lettering())?;
                    Some(
                        instance
                            .swaps
                            .get(key)
                            .and_then(|s| s.text.clone())
                            .unwrap_or_else(|| c.text.clone()),
                    )
                };
                if let (Some(l), Some(r)) = (get(base, before), get(draft, after)) {
                    if l != r {
                        return Some((l, r));
                    }
                    different = Some((l, r))
                }
            }
            return different;
        }
        if !after.lettering() {
            return None;
        }
        Some((
            if before.lettering() {
                before.text.clone()
            } else {
                after.original.clone()
            },
            after.text.clone(),
        ))
    }
}
pub(crate) type Targets = BTreeMap<String, Target>;
pub(crate) fn targets(e: &Effect) -> Targets {
    e.observation
        .as_ref()
        .and_then(|v| v.get("targets"))
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default()
}
fn record(map: &mut Targets, id: &str, m: &Match) {
    let item = map.entry(id.into()).or_default();
    item.origin = m.root.clone();
    if !m.member.is_empty() {
        item.members.insert(m.member.clone());
    }
    item.spans.extend(&m.spans);
    item.protected.extend(&m.protected);
    item.versions.extend(&m.versions);
}
impl Bind {
    fn fits(&self, c: &Clip) -> bool {
        (self.kind.is_empty() || self.kind == c.kind || self.kind == "lettering" && c.lettering())
            && (self.field.is_empty() || self.field == c.param)
            && (self.equals.is_empty() || self.equals == c.text)
            && (self.asset.is_empty() || self.asset == c.asset)
            && self.track.is_none_or(|x| x == c.track)
    }
}
impl Change {
    pub(crate) fn from_selection(
        p: &Project,
        selected: &str,
        root: &str,
        pass: bool,
        discover: bool,
        protect: BTreeSet<String>,
    ) -> Result<Self> {
        let c = p.clip(selected)?;
        ensure!(
            selected != root
                && c.parent != root
                && matches!(p.clip(root)?.kind.as_str(), "video" | "image"),
            "请选择另一段原片作为目标"
        );
        Ok(Self {
            recipe: capture_layout(p, std::slice::from_ref(&c.id))?,
            scope: if pass { Scope::Pass } else { Scope::Instance },
            stretch: true,
            discover,
            protect,
            ..Default::default()
        })
    }
    pub(crate) fn attached_layout(&self) -> bool {
        self.recipe.layout.is_some() && self.recipe.steps.is_empty()
    }
    pub(crate) fn excludes(&self, n: usize) -> bool {
        self.omit.contains(&n)
    }
    pub(crate) fn pin(&mut self, n: usize, key: String) -> Result<()> {
        ensure!(
            self.anchors.get(&n).is_none_or(|k| k == &key),
            "请保留用户已选位置"
        );
        self.anchors.insert(n, key);
        Ok(())
    }
    pub(crate) fn skip(&mut self, n: usize) {
        self.omit.insert(n);
    }
    fn find(&self, p: &Project, ids: &[String], t: i64, n: usize) -> Result<Vec<Match>> {
        let s = &self.recipe.steps[n];
        let b = &s.bind;
        let explicit = self.bindings.get(&n);
        ensure!(
            !ids.is_empty()
                || explicit.is_some()
                || self.active
                || self.range.is_some()
                || b.active
                || b.track.is_some()
                || !b.screen.is_empty()
                || !b.field.is_empty()
                || !b.equals.is_empty()
                || !b.asset.is_empty()
                || !b.kind.is_empty(),
            "请选择对象或指定筛选条件"
        );
        let mut matches = vec![];
        for root in &p.clips {
            if explicit.is_none() && !ids.is_empty() && !ids.contains(&root.id) {
                continue;
            }
            if explicit.is_some_and(|pairs| !pairs.iter().any(|pair| pair[0] == root.id)) {
                continue;
            }
            let current = self.active || b.active || self.scope == Scope::Pass;
            if current && !root.applies(t) {
                continue;
            }
            let pass = if self.scope == Scope::Pass {
                root.passes().into_iter().find(|&(a, e, _)| a <= t && t < e)
            } else {
                None
            };
            let mut add = |c: &Clip, member: &str, label: &str, mut spans: Vec<[i64; 2]>| {
                if let Some(pairs) = explicit
                    && !pairs.iter().any(|k| k[0] == root.id && k[1] == member)
                {
                    return;
                }
                if current && !spans.iter().any(|[x, y]| *x <= t && t < *y) {
                    return;
                }
                if let Some((a, e, _)) = pass {
                    for range in &mut spans {
                        range[0] = range[0].max(a);
                        range[1] = range[1].min(e)
                    }
                    spans.retain(|v| v[0] < v[1])
                }
                if spans.is_empty() {
                    return;
                }
                let mut issue = String::new();
                if self
                    .range
                    .is_some_and(|[l, r]| spans.iter().any(|[x, y]| *x < l || *y > r))
                {
                    issue = "超出限定时段".into()
                }
                if self.scope == Scope::Shared && self.range.is_some() {
                    issue = "限定时段内请改用单个实例".into()
                }
                let mut protected = BTreeSet::new();
                let mut versions = BTreeSet::new();
                if !self.versions.is_empty() {
                    if b.inside
                        || self.scope == Scope::Pass
                        || !s.values.contains_key("text")
                        || !c.lettering()
                        || !b.screen.is_empty()
                    {
                        issue = "版本值需要主时间线上的文字图层".into()
                    }
                    for &k in &self.versions {
                        let Some(row) = k.checked_sub(1).and_then(|i| p.variants.get(i)) else {
                            issue = "版本不存在".into();
                            break;
                        };
                        if let Some(lang) = row.get("name")
                            && !c.param.is_empty()
                            && row.contains_key(&c.param)
                            && p.clips
                                .iter()
                                .chain(p.reels.values().flat_map(|q| q.clips.iter()))
                                .filter(|other| other.param == c.param)
                                .any(|other| {
                                    let st = crate::multilingual::state(p, other, lang);
                                    st.locked || st.approved
                                })
                        {
                            protected.insert(k);
                        } else {
                            versions.insert(k);
                        }
                    }
                    if issue.is_empty() && versions.is_empty() {
                        issue = "所选版本已手调、锁定或确认".into()
                    }
                }
                if p.protected(root)
                    || s.bind.inside && p.content(root).is_ok_and(|r| r.protected(c))
                {
                    issue = "已设为仅手工编辑".into()
                }
                if let Err(e) = p.automatic_enabled() {
                    issue = e.to_string()
                }
                matches.push(Match {
                    protected,
                    versions,
                    root: root.id.clone(),
                    member: member.into(),
                    kind: c.kind.clone(),
                    label: label.chars().take(80).collect(),
                    spans,
                    track: root.track,
                    selected: false,
                    issue,
                });
            };
            if !b.screen.is_empty() {
                if root.catalog.is_some() {
                    for row in crate::text_index::query(
                        p,
                        &root.id,
                        &b.screen,
                        current.then_some(t),
                    )?["ops"]
                        .as_array()
                        .into_iter()
                        .flatten()
                    {
                        if row["original"] == b.screen {
                            add(
                                root,
                                &text(row, "param")?,
                                &b.screen,
                                vec![[num(row, "start", 0), num(row, "end", 0)]],
                            )
                        }
                    }
                }
            } else if b.inside {
                if !root.nested() {
                    continue;
                }
                let q = p.materialize(root, None)?;
                for c in &q.clips {
                    if b.fits(c) {
                        add(c, &c.id, &c.text, c.outer_ranges(&[root], 4096))
                    }
                }
            } else if b.fits(root) {
                add(root, "", &root.text, root.visible_ranges())
            }
        }
        let unambiguous = matches.len() == 1
            || b.all
            || explicit.is_some()
            || (!b.inside && b.screen.is_empty() && !ids.is_empty());
        for m in &mut matches {
            m.selected = unambiguous && m.issue.is_empty()
        }
        if let Some(pairs) = explicit {
            ensure!(matches.len() == pairs.len(), "绑定的目标已改变，请重新选择")
        }
        Ok(matches)
    }
    pub fn inspect(&self, p: &Project, ids: &[String], t: i64) -> Result<Value> {
        self.inspect_with(p, ids, t, |_| Ok(()))
    }
    pub fn inspect_with(
        &self,
        p: &Project,
        ids: &[String],
        t: i64,
        progress: impl FnMut(f64) -> Result<()>,
    ) -> Result<Value> {
        if let Some(layout) = &self.recipe.layout {
            return layout.inspect(self, p, ids, t, progress);
        }
        ensure!(
            !self.recipe.steps.is_empty() && self.recipe.steps.len() <= 256,
            "请选择 1–256 项编辑"
        );
        let mut rows = vec![];
        for n in 0..self.recipe.steps.len() {
            match self.find(p, ids, t, n) {
                Ok(m) => {
                    let msg = if m.is_empty() {
                        "未匹配到目标"
                    } else if m.iter().all(|j| !j.selected) {
                        "请选择一处或多处"
                    } else {
                        ""
                    };
                    rows.push(json!({"n":n,"targets":m,"issue":msg}));
                }
                Err(e) => rows.push(json!({"n":n,"targets":[],"issue":e.to_string()})),
            }
        }
        Ok(json!({"steps":rows,"base":p.revision}))
    }
    fn operations(&self, s: &Step, c: &Clip, p: &Project, t: i64) -> Result<Vec<Value>> {
        let mut ops = vec![];
        let mut values = s.values.clone();
        let mut grade = s.grade.clone();
        let mut mix = s.mix.clone();
        let mut keys = s.keys.clone();
        for k in &self.protect {
            values.remove(k);
            keys.remove(k);
            match k.as_str() {
                "grade" => grade.clear(),
                "mix" => mix.clear(),
                "keys" => keys.clear(),
                "x" => {
                    values.remove("dx");
                }
                "y" => {
                    values.remove("dy");
                }
                _ => {
                    grade.remove(k);
                    mix.remove(k);
                }
            }
        }
        let at = if c.applies(t) {
            t
        } else {
            c.visible_ranges().first().context("图层不在可见范围")?[0]
        };
        ensure!(c.applies(at), "播放头不在目标内");
        for k in values.keys() {
            ensure!(eligible(k), "不能复用属性 {k}");
            if LOOK.split_whitespace().any(|v| v == k) || k == "text" {
                ensure!(c.lettering() && c.decal().is_none(), "目标不支持文字属性")
            }
            if SOUND.split_whitespace().any(|v| v == k) {
                ensure!(crate::mixer::is_sound(p, c), "目标不含声音")
            }
        }
        if !values.is_empty() {
            ops.push(json!({"op":"set","id":c.id,"values":values,"t":at}));
        }
        if !grade.is_empty() {
            ops.push(json!({"op":"grade","id":c.id,"change":{"values":grade},"t":at}));
        }
        if !mix.is_empty() {
            ensure!(
                mix.keys().all(|v| allowed_mix(v)),
                "不能搬移录音同步点或跨轨设置"
            );
            ops.push(json!({"op":"mix","id":c.id,"change":{"scope":"clip","set":mix},"t":at}));
        }
        if !keys.is_empty() {
            ensure!(s.length > 0 && s.rate > 0., "需要原时长和帧率");
            let ratio = if self.stretch {
                (c.len - 1) as f64 / (s.length - 1).max(1) as f64
            } else {
                p.rate().hz() / s.rate
            };
            let mut curves = properties::Curves::new();
            for (k, curve) in keys {
                let mut points = BTreeMap::new();
                for (dt, y) in curve {
                    ensure!((0..s.length).contains(&dt), "曲线超出原片段");
                    let dt = (dt as f64 * ratio).round() as i64;
                    if dt < c.len && c.applies(c.start + dt) {
                        points.insert(c.start + dt, y);
                    }
                }
                if !points.is_empty() {
                    curves.insert(k, points.into_iter().collect());
                }
            }
            if !curves.is_empty() {
                ops.push(json!({"op":"keyframes","id":c.id,"values":curves}));
            }
        }
        ensure!(!ops.is_empty(), "没有未保护的属性或可用关键帧");
        Ok(ops)
    }
    pub fn apply(
        &self,
        p: &mut Project,
        ids: &[String],
        t: i64,
        media: &mut Media,
        mut progress: impl FnMut(f64) -> Result<()>,
    ) -> Result<Effect> {
        if let Some(layout) = &self.recipe.layout {
            return layout.apply(self, p, ids, t, media, progress);
        }
        let mut result = Effect::new("reuse", String::new());
        let mut plan = vec![];
        ensure!(
            (1..=256).contains(&self.recipe.steps.len()),
            "请选择 1–256 项编辑"
        );
        for (i, step) in self.recipe.steps.iter().enumerate() {
            if self.omit.contains(&i) {
                continue;
            }
            let targets = self.find(p, ids, t, i)?;
            ensure!(!targets.is_empty(), "第 {} 项没有匹配对象", i + 1);
            for m in targets {
                ensure!(m.issue.is_empty(), "第 {} 项 · {}", i + 1, m.issue);
                ensure!(
                    m.selected,
                    "第 {} 项有多处匹配，请选择对象或明确全部",
                    i + 1
                );
                plan.push((i, step, m));
            }
        }
        ensure!(!plan.is_empty(), "请至少选择一项");
        let mut swaps = BTreeMap::new();
        let mut variants: BTreeMap<usize, Vec<(String, String)>> = BTreeMap::new();
        let mut applied = vec![];
        let run = |applied: &mut Vec<Effect>, p: &mut Project, op: Value| -> Result<String> {
            let e = Edit::from_wire(p, &op)?.context("未知属性")?.apply(p)?;
            let id = e.id.clone();
            applied.push(e);
            Ok(id)
        };
        let mut resolved = Targets::new();
        let mut reads = vec![];
        let mut found = vec![];
        let mut seen = BTreeSet::new();
        for (j, &(index, s, ref m)) in plan.iter().enumerate() {
            progress(0.28 * j as f64 / plan.len() as f64)?;
            let mut id = m.root.clone();
            if !s.bind.screen.is_empty() {
                ensure!(!self.protect.contains("text"), "文字已受保护");
                let replacement = s
                    .values
                    .get("text")
                    .and_then(Value::as_str)
                    .context("请指定新文字")?;
                ensure!(
                    s.values.len() == 1
                        && s.grade.is_empty()
                        && s.keys.is_empty()
                        && s.mix.is_empty(),
                    "画面原字仅可替换文字，样式由原图估计"
                );
                let mut op = json!({"op":"reading","id":id,"param":m.member,"text":replacement});
                if self.scope == Scope::Pass {
                    op["visit"] = t.into();
                }
                reads.push(op);
                found.push(m);
                result.ranges.extend(&m.spans);
                continue;
            }
            if !self.versions.is_empty() {
                ensure!(!self.protect.contains("text"), "文字已受保护");
                let v = s
                    .values
                    .get("text")
                    .and_then(Value::as_str)
                    .context("请选择可写入的文字")?;
                let c = p.clip(&id)?;
                ensure!(
                    c.param.is_empty()
                        || p.clips
                            .iter()
                            .all(|k| k.param != c.param
                                || plan.iter().any(|(_, _, a)| a.root == k.id)),
                    "字段还与其它图层绑定。请同时选择或先解除绑定"
                );
                record(&mut resolved, &id, m);
                for &n in &m.versions {
                    variants.entry(n).or_default().push((id.clone(), v.into()))
                }
                result.ranges.extend(&m.spans);
                continue;
            }
            if self.scope == Scope::Pass {
                if let Some(scoped) = swaps.get(&id) {
                    id = String::clone(scoped)
                } else {
                    let c = p.clip(&id)?;
                    if c.passes().len() > 1 || c.visible_ranges().len() > 1 {
                        let new = run(
                            &mut applied,
                            p,
                            json!({"op":"compound","id":id,"t":t,"change":{"mode":"pass"}}),
                        )?;
                        swaps.insert(id, new.clone());
                        id = new;
                    }
                }
            }
            record(&mut resolved, &id, m);
            if s.bind.inside {
                let root = p.clip(&id)?;
                let q = p.materialize(root, None)?;
                let c = q.clip(&m.member)?;
                if self.scope == Scope::Shared {
                    ensure!(
                        !root.swaps.contains_key(&m.member),
                        "本实例已单独修改此层，请切回单个实例或先还原覆盖"
                    );
                    if !seen.insert((root.reel.clone(), m.member.clone(), index)) {
                        continue;
                    }
                }
                let inner = self.operations(s, c, &q, root.local(t))?;
                let action = if self.scope != Scope::Shared
                    && inner.len() == 1
                    && inner[0]["op"] == "set"
                    && inner[0]["key"] != true
                    && inner[0]["values"].as_object().is_some_and(|a| {
                        a.keys().all(|k| {
                            matches!(
                                k.as_str(),
                                "text" | "size" | "color" | "font" | "volume" | "hidden"
                            )
                        })
                    }) {
                    json!({"mode":"override","member":m.member,"values":inner[0]["values"]})
                } else {
                    json!({"mode":"edit","shared":self.scope==Scope::Shared,"ops":inner})
                };
                run(
                    &mut applied,
                    p,
                    json!({"op":"compound","id":id,"t":t,"change":action}),
                )?;
                if self.scope == Scope::Shared {
                    for x in &p.clips {
                        if x.reel == p.clip(&id)?.reel && !x.swaps.contains_key(&m.member) {
                            let mut other = m.clone();
                            other.spans = c.outer_ranges(&[x], 4096);
                            other.root = x.id.clone();
                            if !other.spans.is_empty() {
                                record(&mut resolved, &x.id, &other);
                            }
                            result.ranges.extend(&other.spans)
                        }
                    }
                }
            } else {
                for v in self.operations(s, p.clip(&id)?, p, t)? {
                    run(&mut applied, p, v)?;
                }
            }
            result.ranges.extend(&m.spans);
        }
        if !variants.is_empty() {
            applied.push(
                Edit::Versions(
                    variants
                        .into_iter()
                        .map(|(n, cells)| crate::action::Version {
                            number: Some(n),
                            name: String::new(),
                            cells,
                        })
                        .collect(),
                )
                .apply(p)?,
            );
        }
        if !reads.is_empty() {
            let mut ops = crate::reading::resolve_edits(p, &reads)?;
            // An already linked correction can cross a turn. Split its actual
            // layer first, or refuse if the requested visit cannot be isolated.
            for (i, op) in ops.iter_mut().enumerate() {
                if op["op"] == "set" && self.scope == Scope::Pass {
                    let target = text(op, "id")?;
                    let current = p.clip(&target)?;
                    let [l, r] = found[i].spans[0];
                    if current.start < l || current.end() > r {
                        let selected = run(
                            &mut applied,
                            p,
                            json!({"op":"compound","id":target,"t":t,"change":{"mode":"pass"}}),
                        )?;
                        let layer = p.clip(&selected)?;
                        ensure!(
                            layer.start >= l && layer.end() <= r,
                            "原图层跨越多个时段。请选择该图层再编辑"
                        );
                        op["id"] = selected.into();
                    }
                }
            }
            let out = crate::api::execute(p, &ops, media, |f, _| progress(0.28 + 0.72 * f))?;
            for (e, m) in out.effects.iter().zip(found) {
                record(&mut resolved, &e.id, m);
            }
            applied.extend(out.effects)
        }
        for dest in resolved.values_mut() {
            dest.spans.sort_unstable();
            dest.spans.dedup();
        }
        result.observation = Some(json!({"targets":resolved,"scope":self.scope}));
        for e in applied {
            result.before.extend(e.before);
            result.after.extend(e.after);
            result.fields.extend(e.fields);
            result.variants.extend(e.variants);
            if !e.id.is_empty() {
                result.id = e.id
            }
        }
        // Split followed by set has two receipts for the same object. The
        // final address (and its new source clock) is the one shown in review.
        let mut refs = std::collections::HashSet::new();
        result.after.reverse();
        result.after.retain(|a| refs.insert(a.id.clone()));
        for a in [&mut result.before, &mut result.after] {
            a.sort_by(|x, y| x.id.cmp(&y.id));
            a.dedup_by(|x, y| x.id == y.id)
        }
        result.fields.sort();
        result.fields.dedup();
        result.ranges.sort_unstable();
        result.ranges.dedup();
        result.affected = result
            .ranges
            .iter()
            .map(|&[l, r]| Span(l, r))
            .reduce(|l, r| Span(l.0.min(r.0), l.1.max(r.1)));
        if result.id.is_empty()
            && let Some(c) = result.after.first()
        {
            result.id = c.id.clone()
        }
        progress(1.)?;
        Ok(result)
    }
}
