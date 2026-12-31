//! A protection stroke belongs to one patch and one visit to its parent.
//! Save the observed source time as well as the presentation clock so that
//! a new speed curve can never silently turn a stroke into a different one.
use crate::{
    action::{Address, Effect, Span},
    cue::Matte,
    media::Media,
    model::*,
};
use anyhow::{Context, Result, ensure};
use image::RgbaImage;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;

mod brush;
mod inspect;
pub use inspect::{scan, view};
mod track;
pub(crate) use brush::{capture, footprint, preview};
pub const ARGS: &str = "id t action points radius softness edges start end follow stroke";
const MAX_AREA: u32 = 1_500_000;
type Point = [f32; 2];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Pose {
    time: f64,
    pace: f64,
    flow: bool,
    shift: Point,
    error: f32,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Dab {
    grid: [u32; 2],
    rect: [u32; 4],
    alpha: Matte,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    edge: Option<Matte>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Stroke {
    id: String,
    source: String,
    keep: bool,
    anchor: i64,
    first: i64,
    path: Vec<Pose>,
    dab: Dab,
    stops: [Option<String>; 2],
}
impl Stroke {
    fn last(&self) -> i64 {
        self.first + self.path.len() as i64
    }
    fn valid(&self) -> bool {
        let [l, t, w, h] = self.dab.rect;
        let [sw, sh] = self.dab.grid;
        (1..=8192).contains(&sw)
            && (1..=8192).contains(&sh)
            && l < sw
            && t < sh
            && w > 0
            && h > 0
            && w <= sw - l
            && h <= sh - t
            && w * h <= MAX_AREA
            && (w * h) as usize == self.dab.alpha.len()
            && self
                .dab
                .edge
                .as_ref()
                .is_none_or(|m| m.len() == self.dab.alpha.len())
            && self.first.abs_diff(0) <= 40_000_000
            && !self.id.is_empty()
            && (self.first..self.last()).contains(&self.anchor)
            && self.path.len() <= 241
            && self
                .path
                .iter()
                .all(|s| s.shift.iter().all(|v| v.abs() <= 16384.))
    }
    fn span(&self, c: &Clip) -> [i64; 2] {
        let d = c.start - c.offset;
        [self.first + d, self.last() + d]
    }
    fn pose(&self, parent: &Clip, source: &str, t: i64) -> Option<&Pose> {
        if self.source != source {
            return None;
        }
        let pose = self.path.get((parent.raw(t) - self.first) as usize)?;
        let speed = parent.edge(t + 1) - parent.edge(t);
        ((parent.position(t) - pose.time).abs() < 0.0001
            && (speed - pose.pace).abs() < 0.0001
            && parent.blend_at(t).is_some() == pose.flow)
            .then_some(pose)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Shield(Vec<Arc<Stroke>>);

fn fingerprint(a: &Asset) -> &str {
    if a.digest.is_empty() {
        &a.id
    } else {
        &a.digest
    }
}

impl Shield {
    pub(crate) fn valid(&self) -> bool {
        self.0.len() <= 512 && self.0.iter().all(|s| s.valid())
    }
    pub(crate) fn bytes(&self) -> usize {
        self.0
            .iter()
            .map(|s| {
                size_of::<Stroke>()
                    + s.dab.alpha.len()
                    + s.dab.edge.as_ref().map_or(0, |m| m.len())
                    + s.path.len() * size_of::<Pose>()
            })
            .sum()
    }
}

pub fn supported(c: &Clip) -> bool {
    c.kind == "patch"
        && crate::bend::attachment(c).is_none()
        && c.slot
            .as_ref()
            .is_none_or(|s| s.dock.is_none() && (!s.window() || s.role == "mark"))
}

pub fn stale(p: &Project, c: &Clip) -> Vec<[i64; 2]> {
    let Some(shield) = &c.shield else {
        return vec![];
    };
    let Some(parent) = p.clip(&c.parent).ok() else {
        return vec![];
    };
    let Some(asset) = p.asset(&parent.asset).ok() else {
        return vec![];
    };
    let mut ranges = vec![];
    for s in &shield.0 {
        let [l, r] = s.span(parent);
        for t in l.max(c.start)..r.min(c.end()) {
            if !supported(c) || s.pose(parent, fingerprint(asset), t).is_none() {
                ranges.push([t, t + 1]);
            }
        }
    }
    crate::ranges::union(ranges)
}

pub fn summary(p: &Project, c: &Clip) -> Value {
    let parent = p.clip(&c.parent).unwrap_or(c);
    let source = p
        .asset(&parent.asset)
        .ok()
        .filter(|_| supported(c))
        .map(fingerprint);
    let mut stale = 0;
    let mut total = 0;
    let strokes = c
        .shield
        .iter()
        .flat_map(|s| &s.0)
        .map(|s| {
            let [l, r] = s.span(parent);
            let mut live = 0;
            let mut worst = 0.;
            let mut worst_frame = None;
            for t in l.max(c.start)..r.min(c.end()) {
                total += 1;
                if let Some(pose) = source.and_then(|k| s.pose(parent, k, t)) {
                    live += 1;
                    if pose.error > worst {
                        worst = pose.error;
                        worst_frame = Some(t)
                    }
                } else {
                    stale += 1
                }
            }
            json!({"id":s.id,"keep":s.keep,"t":s.anchor+parent.start-parent.offset,"range":[l,r],
               "active":live,"worstFrame":worst_frame,"error":worst,"stops":s.stops})
        })
        .collect::<Vec<_>>();
    json!({"strokes":strokes,"stale":stale,"samples":total,"supported":supported(c)})
}

pub fn windows(parent: &Clip, a: &Clip, b: &Clip) -> Option<Vec<[i64; 2]>> {
    let mut result = Vec::new();
    for (c, other) in [(a, b), (b, a)] {
        for s in c.shield.iter().flat_map(|s| &s.0) {
            if !other
                .shield
                .iter()
                .flat_map(|o| &o.0)
                .any(|q| Arc::ptr_eq(s, q) || q == s)
            {
                let [l, r] = s.span(parent);
                if l < c.end() && r > c.start {
                    result.push([l.max(c.start), r.min(c.end())]);
                }
            }
        }
    }
    (!result.is_empty()).then(|| crate::ranges::union(result))
}

#[derive(Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
enum Action {
    #[default]
    Protect,
    Release,
    Remove,
    Clear,
}
#[derive(Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
enum Follow {
    #[default]
    Motion,
    Fixed,
}

#[derive(Deserialize)]
struct Request {
    id: String,
    #[serde(default)]
    t: i64,
    #[serde(default)]
    action: Action,
    #[serde(default)]
    points: Vec<Point>,
    radius: Option<f32>,
    edges: Option<bool>,
    softness: Option<f32>,
    start: Option<i64>,
    end: Option<i64>,
    stroke: Option<String>,
    #[serde(default)]
    follow: Follow,
}

pub fn execute(
    p: &mut Project,
    v: &Value,
    mut progress: impl FnMut(f64) -> Result<()>,
) -> Result<Effect> {
    let q: Request = serde_json::from_value(v.clone())?;
    let c = p.clip(&q.id)?;
    let mut next = c.clone();
    let mut strokes = c.shield.as_deref().cloned().unwrap_or_default();
    let mut effect = Effect::new("shield", q.id.clone());
    let mut observation = json!({});
    match q.action {
        Action::Remove | Action::Clear => {
            let before = strokes.0.len();
            if q.action == Action::Remove {
                let key = q.stroke.context("请选择要移除的笔画")?;
                strokes.0.retain(|s| s.id != key);
            } else {
                strokes.0.clear()
            }
            ensure!(before > strokes.0.len(), "找不到要移除的笔画");
        }
        Action::Protect | Action::Release => {
            let parent = p.clip(&c.parent)?;
            ensure!(
                supported(c) && parent.kind == "video",
                "请选择跟随原片的改字、图形或四角平面图层"
            );
            ensure!(
                c.applies(q.t) && parent.active(q.t),
                "请在当前图层出现的时段绘制"
            );
            let span = Span::new(q.start.unwrap_or(q.t), q.end.unwrap_or(q.t + 1))?;
            ensure!(
                span.inside(Span::clip(c))
                    && span.inside(Span::clip(parent))
                    && span.0 <= q.t
                    && q.t < span.1
                    && span.1 - span.0 <= 241,
                "请把起点放在所选范围内，每次最多跟随 241 帧"
            );
            let a = p.asset(&parent.asset)?;
            let (w, h) = crate::media::fit(p, a);
            let scale = (2048. / w.max(h) as f64).min(1.);
            let grid = [w, h].map(|x| (x as f64 * scale).round().max(1.) as u32);
            let mut media = Media::default();
            let mut get = |t| media.source_at_size(parent, a, t, p.rate(), grid[0], grid[1]);
            let origin = get(q.t)?;
            let dab = brush::draw(&origin, &q, grid[0] as f32 / a.w as f32)?;
            let mut stroke = Stroke {
                id: uid(),
                keep: q.action == Action::Protect,
                anchor: parent.raw(q.t),
                first: parent.raw(q.t),
                source: fingerprint(a).into(),
                path: vec![Pose {
                    time: parent.position(q.t),
                    pace: parent.edge(q.t + 1) - parent.edge(q.t),
                    flow: parent.blend_at(q.t).is_some(),
                    shift: [0.; 2],
                    error: 0.,
                }],
                dab,
                stops: [None, None],
            };
            if span.1 - span.0 > 1 {
                track::follow(
                    &mut stroke,
                    &strokes,
                    c,
                    parent,
                    span,
                    &q,
                    origin,
                    &mut get,
                    &mut progress,
                )?;
            }
            observation = json!({"stroke":stroke.id,"applied":stroke.span(parent),"requested":span,"stops":stroke.stops});
            strokes.0.push(Arc::new(stroke));
        }
    }
    next.shield = (!strokes.0.is_empty()).then(|| Arc::new(strokes));
    effect.ranges = windows(p.clip(&c.parent)?, c, &next).unwrap_or_default();
    if let (Some(l), Some(r)) = (effect.ranges.first(), effect.ranges.last()) {
        effect.affected = Some(Span(l[0], r[1]))
    }
    effect.before.push(Address::of(p, c));
    effect.after.push(Address::of(p, &next));
    effect.fields.push("shield".into());
    observation["result"] = summary(p, &next);
    effect.observation = Some(observation);
    progress(1.)?;
    *p.clips.iter_mut().find(|v| v.id == q.id).unwrap() = next;
    p.check()?;
    Ok(effect)
}
