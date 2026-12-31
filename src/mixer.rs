//! Local stereo mix graph shared by playback, proposal audition, stems and export.
//! A channel id >= 0 denotes its timeline track. -1 is the post-dub programme.
pub use crate::sync_audio::Alignment;
use crate::{
    action::{Address, Effect, Span},
    clock::Rate,
    dub,
    model::*,
    soundstage as dsp, tempo,
};
use anyhow::{Context, Result, ensure};
use dsp::{Samples, gain, hash};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    borrow::Cow,
    collections::BTreeMap,
    sync::{
        Arc, LazyLock,
        atomic::{AtomicBool, Ordering},
    },
};

pub fn schema() -> Value {
    let mut x = json!({});
    for (name, min, max) in [
        ("db", -60., 18.),
        ("pan", -1., 1.),
        ("width", 0., 2.),
        ("hp", 0., 500.),
        ("low", -15., 15.),
        ("mid", -15., 15.),
        ("high", -15., 15.),
        ("frequency", 100., 12000.),
        ("q", 0.25, 8.),
        ("threshold", -60., 0.),
        ("ratio", 1., 20.),
        ("attack", 1., 100.),
        ("release", 20., 400.),
        ("voice", -1., 1.),
        ("duckDb", 0., 30.),
        ("ceiling", -12., -0.1),
        ("delay", -96000., 96000.),
        ("duckTrack", -1., 63.),
    ] {
        x[name] = json!({"type":if matches!(name,"delay"|"duckTrack"){"integer"}else{"number"},"minimum":min,"maximum":max})
    }
    for k in ["solo", "mute"] {
        x[k] = json!({"type":"boolean"})
    }
    x
}
pub const HELP: &str = "mix: id + t + change {scope:clip|track|master, track?:zero-based, set?:{db:-60..18,pan:-1..1,width:0..2,mute,solo,hp:0 or 20..500 Hz,low,mid,high:-15..15 dB,frequency:100..12000,q:0.25..8,threshold:-60..0,ratio:1..20,attack:1..100 ms,release:20..400 ms,voice:-1..1 (- remove + isolate),delay:clip +/-96000 samples late positive,duckTrack:track or -1 off,duckDb:0..30,ceiling:master -12..-0.1 dBTP or null}, point?:gain dB at t, fromKey?:existing envelope point to move (source frame for clip, timeline frame otherwise), unkey?,reset?, pin?:{asset:recorder asset id,sample:target recorder sample at frame t,restart?:start a new map},sync?:{asset:recorder asset id,anchors:[[cameraSample,recorderSample],...],fallback?:fill gaps from camera},unlink?,bypass?:use camera sound,camera?:[start,end] insert linked video as muted angle (separate command)}. 48000 Hz samples in absolute asset clocks. Use audio inspection before sync. Scope defaults to clip. Master applies after dubs.";
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Strip {
    pub db: f32,
    pub pan: f32,
    pub width: f32,
    pub mute: bool,
    pub solo: bool,
    pub delay: i64,
    pub hp: f32,
    pub low: f32,
    pub mid: f32,
    pub frequency: f32,
    pub q: f32,
    pub high: f32,
    pub threshold: f32,
    pub ratio: f32,
    pub attack: f32,
    pub release: f32,
    pub voice: f32,
    pub duck_track: i64,
    pub duck_db: f32,
    pub ceiling: Option<f32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<(i64, f32)>,
}
impl Default for Strip {
    fn default() -> Self {
        Self {
            db: 0.,
            pan: 0.,
            width: 1.,
            mute: false,
            solo: false,
            delay: 0,
            hp: 0.,
            low: 0.,
            mid: 0.,
            frequency: 2400.,
            q: 1.,
            high: 0.,
            threshold: -20.,
            ratio: 1.,
            attack: 12.,
            release: 150.,
            voice: 0.,
            duck_track: -1,
            duck_db: 10.,
            ceiling: None,
            keys: vec![],
        }
    }
}
pub type Console = BTreeMap<i64, Arc<Strip>>;
static UNITY: LazyLock<Strip> = LazyLock::new(Strip::default);
fn channel(p: &Project, n: i64) -> &Strip {
    p.console.get(&n).map(AsRef::as_ref).unwrap_or(&UNITY)
}
fn insert(p: &mut Project, n: i64, s: Strip) {
    if s == *UNITY {
        p.console.remove(&n);
    } else {
        p.console.insert(n, Arc::new(s));
    }
}
fn strip(c: &Clip) -> &Strip {
    c.strip.as_deref().unwrap_or(&UNITY)
}
/// External takes replace, bypass or supplement source audio. Playback,
/// transcription and export must agree on exactly which files are required.
pub(crate) fn recordings(c: &Clip) -> impl Iterator<Item = &str> {
    let sync = c.alignment.as_deref().filter(|s| !s.bypass);
    [
        sync.map(|s| s.asset.as_str()),
        sync.is_none_or(|s| s.fallback).then_some(c.asset.as_str()),
    ]
    .into_iter()
    .flatten()
    .filter(|s| !s.is_empty())
}
pub(crate) fn is_sound(p: &Project, c: &Clip) -> bool {
    if c.nested() {
        return p.reels.get(&c.reel).is_some_and(|r| {
            r.clips.iter().any(|x| {
                !x.muted && (is_sound(p, x) || crate::dub::take(x, crate::dub::active(p)).is_some())
            })
        });
    }
    matches!(c.kind.as_str(), "audio" | "video")
        && (c.alignment.is_some() || p.asset(&c.asset).is_ok_and(|a| a.audio))
}
fn valid_gain(v: f32) -> bool {
    (-60.0..=18.).contains(&v)
}
impl Strip {
    fn check(&self, scope: Scope, track: i64) -> Result<()> {
        ensure!(
            valid_gain(self.db)
                && self.pan.abs() <= 1.
                && (0.0..=2.).contains(&self.width)
                && self.delay.abs_diff(0) <= 96000,
            "声道增益、声像、宽度或延时超出范围"
        );
        ensure!(
            (self.hp == 0. || (20.0..=500.).contains(&self.hp))
                && self.low.abs().max(self.mid.abs()).max(self.high.abs()) <= 15.
                && (100.0..=12000.).contains(&self.frequency)
                && (0.25..=8.).contains(&self.q),
            "均衡器频率或增益无效"
        );
        ensure!(
            (-60.0..=0.).contains(&self.threshold)
                && (1.0..=20.).contains(&self.ratio)
                && (1.0..=100.).contains(&self.attack)
                && (20.0..=400.).contains(&self.release)
                && self.voice.abs() <= 1.,
            "动态参数超出范围"
        );
        ensure!(
            (0.0..=30.).contains(&self.duck_db)
                && (-1..64).contains(&self.duck_track)
                && (self.duck_track < 0 || self.duck_track != track && scope != Scope::Master),
            "请用另一条轨道触发闪避"
        );
        ensure!(
            self.ceiling
                .is_none_or(|v| scope == Scope::Master && (-12.0..=-0.1).contains(&v))
                && (!self.solo || scope != Scope::Master)
                && (scope == Scope::Clip || self.delay == 0),
            "仅总线能限幅，仅片段能微调延时，总线不能独听"
        );
        ensure!(
            self.keys.len() <= 20000
                && self
                    .keys
                    .iter()
                    .all(|&(t, v)| t >= 0 && t < 100_000_000 && valid_gain(v))
                && self.keys.windows(2).all(|w| w[1].0 > w[0].0),
            "包络点需要按时间递增"
        );
        Ok(())
    }
    fn effects(&self) -> bool {
        self.hp != 0.
            || self.low != 0.
            || self.mid != 0.
            || self.high != 0.
            || self.ratio > 1.
            || self.voice != 0.
            || self.duck_track >= 0
            || self.ceiling.is_some()
    }
    pub(crate) fn trim(&self, t: f64) -> f32 {
        let n = self.keys.partition_point(|(f, _)| *f as f64 <= t);
        if n == 0 {
            return self.keys.first().map_or(0., |k| k.1);
        }
        let (f, v) = self.keys[n - 1];
        self.keys.get(n).map_or(v, |&(b, w)| {
            v + (w - v) * ((t - f as f64) / (b - f) as f64) as f32
        })
    }
}
pub fn validate(p: &Project) -> Result<()> {
    for (&n, s) in &p.console {
        ensure!((-1..p.tracks).contains(&n), "混音轨道不存在");
        s.check(if n < 0 { Scope::Master } else { Scope::Track }, n)?
    }
    Ok(())
}
pub fn validate_clip(p: &Project, c: &Clip) -> Result<()> {
    if c.strip.is_some() || c.alignment.is_some() {
        ensure!(
            matches!(c.kind.as_str(), "audio" | "video" | "compound"),
            "请在视频或音频片段上调整"
        );
        strip(c).check(Scope::Clip, c.track)?;
        if let Some(s) = &c.alignment {
            ensure!(s.asset != c.asset, "同步源须为另一个素材");
            s.check(p)?
        }
    }
    Ok(())
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub enum Scope {
    #[default]
    Clip,
    Track,
    Master,
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pin {
    asset: String,
    sample: i64,
    #[serde(default)]
    restart: bool,
}
fn source_sample(p: &Project, c: &Clip, t: i64) -> i64 {
    let r = p.rate();
    crate::wave::source(
        c,
        r.samples(c.start - c.offset),
        r.samples(t),
        48000. / r.hz(),
    )
}
#[derive(Default, Deserialize, Debug)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Change {
    scope: Scope,
    track: Option<i64>,
    set: Option<serde_json::Map<String, Value>>,
    point: Option<f32>,
    from_key: Option<i64>,
    unkey: bool,
    reset: bool,
    sync: Option<Alignment>,
    pin: Option<Pin>,
    unlink: bool,
    bypass: Option<bool>,
    camera: Option<[i64; 2]>,
}
impl Change {
    pub fn gesture(&self) -> bool {
        self.camera.is_none()
    }
    pub fn apply(self, p: &mut Project, id: &str, t: i64) -> Result<Effect> {
        if let Some([a, b]) = self.camera {
            ensure!(
                self.scope == Scope::Clip
                    && self.set.is_none()
                    && self.sync.is_none()
                    && self.pin.is_none()
                    && !self.reset
                    && !self.unlink
                    && self.bypass.is_none()
                    && self.point.is_none()
                    && self.from_key.is_none()
                    && !self.unkey,
                "切换机位需单独操作"
            );
            return camera(p, id, a, b);
        }
        let c = if id.is_empty() {
            None
        } else {
            Some(p.clip(id)?)
        };
        let (mut s, n) = match self.scope {
            Scope::Clip => {
                let c = c.context("请选择有声音的片段")?;
                ensure!(
                    is_sound(p, c)
                        || c.kind == "video" && (self.pin.is_some() || self.sync.is_some()),
                    "视频没有原声，请先手动关联外录"
                );
                (strip(c).clone(), c.track)
            }
            Scope::Track => {
                let n = self
                    .track
                    .or_else(|| c.map(|c| c.track))
                    .context("请选择轨道")?;
                ensure!((0..p.tracks).contains(&n), "轨道不存在");
                (channel(p, n).clone(), n)
            }
            Scope::Master => (channel(p, -1).clone(), -1),
        };
        if self.reset {
            s = Strip::default()
        }
        let mut clip_mute = None;
        if let Some(mut fields) = self.set {
            if self.scope == Scope::Clip
                && let Some(m) = fields.remove("mute")
            {
                clip_mute = Some(m.as_bool().context("静音须为布尔值")?)
            }
            let mut obj = json!(s);
            obj.as_object_mut().unwrap().extend(fields);
            s = serde_json::from_value(obj)?;
        }
        if self.from_key.is_some() || self.unkey || self.point.is_some() {
            let mut pos = if self.scope == Scope::Clip {
                let c = c.unwrap();
                ensure!(t >= c.start && t < c.end(), "播放头不在片段内");
                c.local(t)
            } else {
                t
            };
            if let Some(key) = self.from_key {
                ensure!(self.unkey || self.point.is_some(), "请设置或删除包络点");
                let old = s
                    .keys
                    .binary_search_by_key(&key, |k| k.0)
                    .map_err(|_| anyhow::anyhow!("该包络点已变化，请重新选择"))?;
                if self.unkey || self.scope == Scope::Clip && c.unwrap().timeline(key) == t {
                    pos = key
                }
                s.keys.remove(old);
                ensure!(!s.keys.iter().any(|k| k.0 == pos), "目标时间已有包络点");
            }
            s.keys.retain(|k| k.0 != pos);
            if let Some(v) = self.point {
                s.keys.push((pos, v));
                s.keys.sort_by_key(|k| k.0)
            }
        }
        s.check(self.scope, n)?;
        let mut out = Effect::new("mix", id.into());
        if self.scope == Scope::Clip {
            let c = c.unwrap();
            out.before.push(Address::of(p, c));
            if strip(c).solo != s.solo || strip(c).solo && clip_mute.is_some_and(|m| m != c.muted) {
                out.affected = Some(Span(0, p.duration()))
            }
            let mut replacement = c.alignment.clone();
            if self.unlink {
                ensure!(
                    c.kind != "audio" || p.asset(&c.asset)?.audio,
                    "分离的外录没有原声，移除时请删除此音频片段"
                );
                replacement = None
            }
            if let Some(pin) = self.pin {
                ensure!(
                    t >= c.start
                        && t < c.end()
                        && pin.asset != c.asset
                        && self.sync.is_none()
                        && !self.unlink,
                    "请在片段内给另一条录音设同步点"
                );
                let mut a = replacement
                    .as_deref()
                    .filter(|s| s.asset == pin.asset)
                    .cloned()
                    .unwrap_or_else(|| Alignment {
                        asset: pin.asset,
                        fallback: true,
                        ..Default::default()
                    });
                let x = source_sample(p, c, t);
                // The playhead snaps to picture frames. Replacing a detected
                // anchor must not introduce a second point one sample away.
                let tolerance = if a.support > 0 {
                    12000
                } else {
                    p.rate().samples(1) / 2
                };
                a.anchors
                    .retain(|v| !pin.restart && (v[0] - x).abs() > tolerance);
                a.anchors.push([x, pin.sample]);
                a.anchors.sort_unstable();
                a.support = 0;
                a.confidence = 0.;
                a.residual = 0.;
                if !p.asset(&c.asset)?.audio {
                    a.fallback = false;
                }
                a.bypass = false;
                a.check(p)?;
                replacement = Some(Arc::new(a));
            }
            if let Some(sync) = self.sync {
                ensure!(sync.asset != c.asset, "请使用不同的录音源");
                sync.check(p)?;
                replacement = Some(Arc::new(sync))
            }
            if let Some(b) = self.bypass {
                Arc::make_mut(replacement.as_mut().context("片段尚未关联外录")?).bypass = b
            }
            let c = p.clips.iter_mut().find(|c| c.id == id).unwrap();
            if c.alignment != replacement {
                c.alignment = replacement;
                out.fields.push("alignment".into())
            }
            if let Some(m) = clip_mute {
                c.muted = m;
                out.fields.push("muted".into())
            }
            c.strip = (s != *UNITY).then(|| Arc::new(s));
            out.fields.push("strip".into());
            out.after.push(Address::of(p, p.clip(id)?))
        } else {
            ensure!(
                !self.unlink && self.bypass.is_none() && self.sync.is_none() && self.pin.is_none(),
                "录音同步要指定基准片段"
            );
            if n < 0 || channel(p, n).solo != s.solo {
                out.affected = Some(Span(0, p.duration()))
            }
            insert(p, n, s);
            out.fields.push("console".into());
            for c in p
                .clips
                .iter()
                .filter(|c| (n < 0 || c.track == n) && is_sound(p, c))
            {
                out.after.push(Address::of(p, c))
            }
        }
        Ok(out)
    }
}

/// Place the synced camera as a muted, editable video layer. Build only
/// knots where either clock bends. Keep time-map tangents for speed ramps.
fn camera(p: &mut Project, id: &str, start: i64, end: i64) -> Result<Effect> {
    let c = p.clip(id)?;
    let sync = c.alignment.as_deref().context("请先完成录音对齐")?;
    let rec = p.asset(&sync.asset)?;
    ensure!(
        rec.kind == "video" && start >= c.start && end <= c.end() && end > start,
        "请选择已同步的另一个视频机位和有效时段"
    );
    let per = 48000. / p.rate().hz();
    let base = c.curve();
    let source = |t: i64| sync.at((base.sample((t - c.start) as f64).0 * per).round() as i64) / per;
    let mut a = start;
    let mut b = end;
    let available = |t: i64| (0.0..=p.frames(rec) as f64).contains(&source(t));
    let lower = |mut l: i64, mut r: i64, f: &dyn Fn(i64) -> bool| {
        while l < r {
            let m = (l + r) / 2;
            if f(m) { r = m } else { l = m + 1 }
        }
        l
    };
    let reverse = base.backwards();
    let limit = p.frames(rec) as f64;
    if !available(a) {
        a = lower(a, b, &|i| {
            if reverse {
                source(i) <= limit
            } else {
                source(i) >= 0.
            }
        })
    }
    if !available(b) {
        b = lower(a, b, &|i| {
            if reverse {
                source(i) < 0.
            } else {
                source(i) > limit
            }
        }) - 1
    }
    ensure!(
        b > a && available(a) && available(b),
        "这个范围没有重合的机位画面"
    );
    let mut pts = vec![a, b];
    for k in &base.knots {
        pts.push(c.start + k.0)
    }
    for &[x, _] in &sync.anchors {
        pts.push(c.start + base.inverse(x as f64 / per).round() as i64)
    }
    pts.retain(|&k| k >= a && k <= b);
    pts.sort_unstable();
    pts.dedup();
    let mut knots = vec![];
    for (i, &t) in pts.iter().enumerate() {
        let slope = |sign: f64| {
            let (v, g) = base.sample((t - c.start) as f64 + sign * 1e-6);
            let x = (v * per).round() as i64;
            let k = if g * sign < 0. { x - 1 } else { x };
            (sync.at(k + 1) - sync.at(k)) * g
        };
        let bound = |j: usize, z: f64| {
            let m = (source(t) - source(pts[j])) / (t - pts[j]) as f64;
            z.clamp((3. * m).min(0.), (3. * m).max(0.))
        };
        knots.push((
            t - a,
            source(t),
            if i > 0 { bound(i - 1, slope(-1.)) } else { 0. },
            if i + 1 < pts.len() {
                bound(i + 1, slope(1.))
            } else {
                0.
            },
        ))
    }
    let curve = crate::retime::Curve {
        knots,
        smooth: base.smooth,
        sampling: crate::retime::Sampling::Nearest,
    };
    curve.check()?;
    let t = p.free_track(c.track + 1, a, b);
    ensure!(t > c.track && t < 64, "机位上方没有空闲轨道");
    let aid = rec.id.clone();
    let v = p.place(&aid, a, t)?;
    let clip = p.clips.last_mut().unwrap();
    clip.len = b - a;
    clip.muted = true;
    clip.warp = Some(Arc::new(curve));
    let mut out = Effect::new("mix", v);
    out.fields.push("camera".into());
    out.after.push(Address::of(p, p.clip(&out.id)?));
    Ok(out)
}

// This is the same source clock used by envelope() below. Keep the work
// bounded by viewport width even on a long programme with dense automation.
pub fn envelope_view(p: &Project, id: &str, t: i64, v: &Value) -> Result<Value> {
    let c = p.clip(id)?;
    let scope: Scope = serde_json::from_value(v["scope"].clone())?;
    let (s, l, r) = match scope {
        Scope::Clip => (strip(c), c.start, c.end()),
        Scope::Track => (channel(p, c.track), 0, p.duration()),
        Scope::Master => (channel(p, -1), 0, p.duration()),
    };
    ensure!(r > l, "没有可编辑的声音范围");
    let size = num(v, "frames", r - l).clamp(1, r - l);
    let a = (t.clamp(l, r - 1) - size / 2).clamp(l, r - size);
    let b = a + size;
    let local = |x| if scope == Scope::Clip { c.local(x) } else { x };
    let show = |x| {
        if scope == Scope::Clip {
            c.timeline(x)
        } else {
            x
        }
    };
    let pos = local(t.clamp(l, r - 1));
    let left = local(a);
    let right = local(b - 1);
    let lo = s.keys.partition_point(|k| k.0 < left.min(right));
    let hi = s.keys.partition_point(|k| k.0 <= left.max(right));
    let mut dots = vec![];
    let mut last = None;
    let n = num(v, "width", 400).clamp(128, 1200);
    for &(x, g) in &s.keys[lo..hi] {
        let f = show(x).clamp(a, b - 1);
        let bin = (f - a) * n / size;
        if last != Some(bin) || x == pos {
            dots.push((f, g, x));
            last = Some(bin)
        }
    }
    let curve = (0..n)
        .map(|i| {
            let f = a + (i * (size - 1) + (n - 1) / 2) / (n - 1);
            s.trim(local(f) as f64)
        })
        .collect::<Vec<_>>();
    Ok(
        json!({"start":a,"end":b,"max":r-l,"dots":dots,"curve":curve,"value":s.trim(pos as f64),
        "marked":s.keys.binary_search_by_key(&pos,|k|k.0).is_ok()}),
    )
}
pub fn inspect(p: &Project, id: &str, t: i64) -> Result<Value> {
    let points = p
        .console
        .iter()
        .map(|(&k, s)| (k, s.trim(t as f64)))
        .collect::<BTreeMap<_, _>>();
    let mut v = json!({"rate":48000,"master":channel(p,-1),"console":p.console,"tracks":p.tracks,"busPoints":points,"op":HELP});
    if !id.is_empty() {
        let c = p.clip(id)?;
        ensure!(
            matches!(c.kind.as_str(), "audio" | "video" | "compound"),
            "请选择视频或录音"
        );
        v["hasReference"] = json!(!c.nested() && p.asset(&c.asset)?.audio);
        let t = t.clamp(c.start, c.end() - 1);
        let s = source_sample(p, c, t);
        v["clip"] = json!({"id":id,"track":c.track,"frame":t,"sample":s,"asset":c.asset,"sync":c.alignment,"recordingSample":c.alignment.as_ref().map(|a|a.at(s).round()as i64),"strip":strip(c),"muted":c.muted,"dbPoint":strip(c).trim(c.local(t)as f64)});
        v["track"] = json!(channel(p, c.track))
    }
    Ok(v)
}
pub fn align(
    p: &Project,
    id: &str,
    asset: &str,
    stop: &AtomicBool,
    progress: impl FnMut(f64, &str),
) -> Result<Alignment> {
    crate::sync_audio::analyze(p, p.clip(id)?, asset, stop, progress)
}

use crate::dynamics as fx;
fn key<T: Serialize>(s: T) -> u64 {
    hash(serde_json::to_vec(&s).unwrap())
}
fn file(p: &Project, c: &Clip) -> Result<u64> {
    if c.nested() {
        return Ok(hash((
            "group",
            sub_key(&p.materialize(c, None)?)?,
            strip(c).delay,
        )));
    }
    let a = p.asset(&c.asset)?;
    Ok(hash((
        tempo::signature(a),
        c.alignment.as_deref().map(|s| {
            (
                &s.anchors,
                s.bypass,
                s.fallback,
                s.keep_duplicate,
                s.polarity,
                p.asset(&s.asset).ok().map(tempo::signature),
            )
        }),
        strip(c).delay,
    )))
}
pub(crate) fn sub_key(q: &Project) -> Result<u64> {
    let takes = if dub::has(q) {
        key(q
            .clips
            .iter()
            .filter(|m| m.script.is_some())
            .map(|m| (&m.text, &m.script, m.start, m.len))
            .collect::<Vec<_>>())
    } else {
        0
    };
    Ok(hash((
        "inside",
        identity(q, 0, q.duration())?,
        key(q.console.get(&-1)),
        &q.dub_locale,
        takes,
        if takes > 0 {
            q.assets.iter().map(tempo::signature).collect()
        } else {
            vec![]
        },
    )))
}
pub(crate) fn identity(p: &Project, l: i64, r: i64) -> Result<u64> {
    let mut keys = vec![];
    for c in p
        .clips
        .iter()
        .filter(|c| c.start < r && c.end() > l && is_sound(p, c) && !c.muted)
    {
        keys.push(hash((
            file(p, c)?,
            c.time_key(),
            c.start,
            c.offset,
            c.len,
            c.fade_in,
            c.fade_out,
            c.mix_out,
            c.track,
            c.volume.to_bits(),
            key((&c.strip, c.keys.get("volume"))),
        )))
    }
    Ok(hash((
        "bed6",
        p.rate(),
        l,
        r,
        keys,
        key(p.console.range(0..).collect::<Vec<_>>()),
        solo(p),
    )))
}
fn solo(p: &Project) -> bool {
    p.console.iter().any(|(n, s)| *n >= 0 && s.solo)
        || p.clips
            .iter()
            .any(|c| !c.muted && c.strip.as_ref().is_some_and(|s| s.solo) && is_sound(p, c))
}
pub(crate) fn program_solo(p: &Project) -> bool {
    solo(p)
}
pub(crate) fn included(p: &Project, c: &Clip, single: bool) -> bool {
    let s = channel(p, c.track);
    !c.muted && !strip(c).mute && !s.mute && (!single || s.solo || strip(c).solo)
}
pub(crate) fn any(p: &Project) -> bool {
    dub::has(p) || p.clips.iter().any(|c| !c.muted && is_sound(p, c))
}
const STRIDE: i64 = 48000;
const JOIN: i64 = 1920;
const EDGE: i64 = 96;
fn splice(c: &Clip, b: &Clip) -> bool {
    c.end() == b.start
        && c.asset == b.asset
        && c.reel == b.reel
        && (c.swaps.is_empty() && b.swaps.is_empty() || key(&c.swaps) == key(&b.swaps))
        && c.track == b.track
        && c.raw(c.end()) == b.offset
        && c.warp == b.warp
        && c.alignment == b.alignment
        && strip(c).delay == strip(b).delay
        && c.fade_out.max(c.mix_out) == 0
        && b.fade_in == 0
}
// A razor cut in a continuous take must not be a new analysis window.
// Coalesce *audio* spans only. Picture state and the edit list stay untouched.
fn continuous<'a>(mut list: Vec<&'a Clip>) -> Vec<Cow<'a, Clip>> {
    list.sort_by_key(|c| (c.track, c.start));
    let mut out: Vec<Cow<'a, Clip>> = Vec::with_capacity(list.len());
    for b in list {
        if let Some(a) = out.last_mut()
            && splice(a, b)
            && a.strip == b.strip
            && a.volume == b.volume
            && a.keys.get("volume") == b.keys.get("volume")
        {
            let a = a.to_mut();
            a.len = b.end() - a.start;
            a.fade_out = b.fade_out;
            a.mix_out = b.mix_out;
        } else {
            out.push(Cow::Borrowed(b))
        }
    }
    out
}
// Interpolate between equal-gain and equal-power fades. At a dissolve between
// two copies of one take a fixed-power law produces a +3 dB bump. For two
// unrelated takes a linear fade loses 3 dB. Measure linked L/R coherence
// over overlapping windows and ramp the correction, bounded by sqrt(2).
fn crossfades(parts: &mut [Part], r: Rate, l: i64) {
    const H: usize = 960;
    for i in 1..parts.len() {
        let (left, right) = parts.split_at_mut(i);
        let (a, b) = (&mut left[i - 1], &mut right[0]);
        let len = a.c.mix_out;
        if len == 0 || a.c.track != b.c.track || len != b.c.fade_in || b.c.start + len != a.c.end()
        {
            continue;
        }
        let lo = a.pos.max(b.pos);
        let hi = (a.pos + a.data.len() / 2).min(b.pos + b.data.len() / 2);
        if hi <= lo {
            continue;
        }
        let u = r.samples(b.c.start);
        let d = (r.samples(a.c.end()) - u - 1).max(1) as f32;
        let left = &mut Arc::make_mut(&mut a.data)[(lo - a.pos) * 2..(hi - a.pos) * 2];
        let right = &mut Arc::make_mut(&mut b.data)[(lo - b.pos) * 2..(hi - b.pos) * 2];
        let rho = |k: usize| {
            let mut sum = [0f64; 3];
            let range = k.saturating_sub(H) * 2..(k + H).min(hi - lo) * 2;
            for (&x, &y) in left[range.clone()].iter().zip(&right[range]) {
                let (x, y) = (x as f64, y as f64);
                sum[0] += x * x;
                sum[1] += y * y;
                sum[2] += x * y;
            }
            (sum[2] / (sum[0] * sum[1]).sqrt().max(1e-15)).clamp(0., 1.) as f32
        };
        let cov = (0..=(hi - lo).div_ceil(H))
            .map(|j| rho((j * H).min(hi - lo)))
            .collect::<Vec<_>>();
        for (j, (x, y)) in left
            .chunks_exact_mut(2)
            .zip(right.chunks_exact_mut(2))
            .enumerate()
        {
            let k = j / H;
            let v = (j % H) as f32 / H.min(hi - lo - k * H) as f32;
            let corr = cov[k] + v * (cov[k + 1] - cov[k]);
            let t = ((l + (lo + j) as i64 - u) as f32 / d).clamp(0., 1.);
            let g = (1. - 2. * t * (1. - t) * (1. - corr)).sqrt().recip();
            for z in x.iter_mut().chain(y) {
                *z *= g
            }
        }
    }
}
fn envelope(c: &Clip, r: Rate, first: i64, x: &mut [f32], head: bool, tail: bool) {
    let l = r.samples(c.start);
    let u = r.samples(c.end());
    let a = r.samples(c.fade_in).max(if head { EDGE } else { 0 });
    let b = r
        .samples(c.fade_out.max(c.mix_out))
        .max(if tail { EDGE } else { 0 });
    let cfg = strip(c);
    let automated = c.keys.contains_key("volume") || !cfg.keys.is_empty();
    let vol = |t: i64| c.val("volume", t) as f32 * gain(cfg.trim(c.local(t) as f64));
    let mut v = c.volume as f32;
    let mut step = 0.;
    let mut next = first;
    for (j, lr) in x.chunks_exact_mut(2).enumerate() {
        let t = first + j as i64;
        if automated && t == next {
            let mut f = (t as f64 * r.hz() / 48000.).floor() as i64;
            while r.samples(f + 1) <= t {
                f += 1
            }
            let begin = r.samples(f);
            next = r.samples(f + 1);
            v = vol(f);
            step = (vol((f + 1).min(c.end() - 1)) - v) / (next - begin) as f32;
            v += step * (t - begin) as f32;
        }
        let mut g = v;
        if t - l < a {
            let s = (t - l) as f32 / a as f32;
            g *= if c.fade_in > 0 {
                s
            } else {
                s * s * (3. - 2. * s)
            }
        }
        if u - t <= b {
            let s = (u - t - 1) as f32 / b as f32;
            g *= if c.fade_out.max(c.mix_out) > 0 {
                s
            } else {
                s * s * (3. - 2. * s)
            }
        }
        lr[0] *= g;
        lr[1] *= g;
        v += step
    }
}
fn pre(s: &Strip, x: &mut [f32], key: u64) -> Result<()> {
    if s.voice != 0. {
        let removed = dsp::cached(hash(("dialog6", key)), || {
            Ok(dsp::dialogue(x, &[(0, x.len() / 2)]))
        })?;
        for (pair, &v) in x.chunks_exact_mut(2).zip(removed.iter()) {
            for a in pair {
                *a += s.voice * v - s.voice.max(0.) * *a
            }
        }
    }
    fx::dynamics(s, x);
    Ok(())
}
fn fader(s: &Strip, x: &mut [f32], first: i64, rate: Rate, bus: bool) {
    if s.mute {
        x.fill(0.);
        return;
    }
    if s.pan == 0. && s.width == 1. && (!bus || s.keys.is_empty()) {
        if s.db != 0. {
            let g = gain(s.db);
            for a in x {
                *a *= g
            }
        }
        return;
    }
    let volume = gain(s.db);
    // Fold the far channel into the near channel at a hard pan: never discard
    // one side of an interview recorded as hard L/R.
    let p = s.pan.abs();
    let side = (1. - p).sqrt();
    let own = (1. + p).sqrt();
    let w = s.width;
    let mut factor = volume;
    let mut slope = 0.;
    for (i, pair) in x.chunks_exact_mut(2).enumerate() {
        if bus && !s.keys.is_empty() && i % 48 == 0 {
            let a = (first + i as i64) as f64 * rate.hz() / 48000.;
            factor = volume * gain(s.trim(a));
            slope = (volume * gain(s.trim(a + rate.hz() / 1000.)) - factor) / 48.;
        }
        let mid = (pair[0] + pair[1]) * 0.5;
        let diff = (pair[0] - pair[1]) * 0.5 * w;
        let (left, right) = if s.pan < 0. {
            (mid * own + diff * side, (mid - diff) * side)
        } else {
            ((mid + diff) * side, mid * own - diff * side)
        };
        pair[0] = left * factor;
        pair[1] = right * factor;
        factor += slope
    }
}
pub(crate) fn master(p: &Project, x: &mut [f32], start: i64) -> Result<()> {
    let Some(s) = p.console.get(&-1) else {
        return Ok(());
    };
    if s.mute {
        x.fill(0.);
        return Ok(());
    }
    let stamp = if s.voice != 0. { pcm_key(x) } else { 0 };
    pre(s, x, stamp)?;
    fader(s, x, start, p.rate(), true);
    if let Some(db) = s.ceiling {
        fx::protect(x, db)
    }
    Ok(())
}
fn pcm_key(x: &[f32]) -> u64 {
    use std::hash::{DefaultHasher, Hasher};
    let mut h = DefaultHasher::new();
    for s in x {
        h.write_u32(s.to_bits())
    }
    h.finish()
}
struct Part<'a> {
    c: &'a Clip,
    pos: usize,
    data: Samples,
}
fn render_part<'a>(p: &Project, c: &'a Clip, l: i64, u: i64) -> Result<Part<'a>> {
    let r = p.rate();
    let a = r.samples(c.start).max(l);
    let b = r.samples(c.end()).min(u);
    let head = a < r.samples(c.start) + EDGE && !p.clips.iter().any(|v| !v.muted && splice(v, c));
    let tail = b > r.samples(c.end()) - EDGE && !p.clips.iter().any(|v| !v.muted && splice(c, v));
    let s = strip(c);
    let raw = hash((
        "extract6",
        file(p, c)?,
        r,
        c.time_key(),
        a - r.samples(c.start - c.offset),
        b - a,
    ));
    let data = dsp::cached(
        hash((
            "strip6",
            raw,
            head,
            tail,
            r.samples(c.start) - a,
            c.len,
            c.fade_in,
            c.fade_out,
            c.mix_out,
            c.volume.to_bits(),
            key((&c.strip, c.keys.get("volume"))),
        )),
        || {
            let read = || tempo::extract(p, c, a, b);
            // Keep the expensive upstream resampling and analysis on the
            // other side of gain/pan automation, including while scrubbing.
            let mut x = if c.alignment.is_some() || c.warp.is_some() || s.effects() {
                let processed = hash((
                    "prepared6",
                    raw,
                    key((
                        s.hp,
                        s.low,
                        s.mid,
                        s.frequency,
                        s.q,
                        s.high,
                        s.threshold,
                        s.ratio,
                        s.attack,
                        s.release,
                        s.voice,
                    )),
                ));
                dsp::cached(processed, || {
                    let mut x = if c.alignment.is_some() && s.effects() {
                        dsp::cached(raw, read)?.to_vec()
                    } else {
                        read()?
                    };
                    if s.effects() {
                        pre(s, &mut x, raw)?
                    }
                    Ok(x)
                })?
                .to_vec()
            } else {
                read()?
            };
            envelope(c, r, a, &mut x, head, tail);
            if c.strip.is_some() {
                fader(s, &mut x, a, r, false)
            }
            Ok(x)
        },
    )?;
    Ok(Part {
        c,
        pos: (a - l) as usize,
        data,
    })
}
fn sum(x: &mut [f32], src: &[f32], at: usize, duck: Option<&[f32]>) {
    let dst = &mut x[2 * at..];
    if let Some(env) = duck {
        for (i, (d, y)) in dst.chunks_exact_mut(2).zip(src.chunks_exact(2)).enumerate() {
            let g = env[(at + i + 480).min(env.len() - 1)];
            d[0] += y[0] * g;
            d[1] += y[1] * g
        }
    } else {
        for (a, b) in dst.iter_mut().zip(src) {
            *a += *b
        }
    }
}
/// The stage before voiceover. A track-restricted pass still sees upstream
/// sidechains, so dialogue subtraction uses exactly the signal heard in the sum.
fn tile(p: &Project, at: i64, track: i64, post: bool) -> Result<Samples> {
    let r = p.rate();
    let active =
        |c: &&Clip| r.samples(c.start) < at + 2 * STRIDE && r.samples(c.end()) > at - STRIDE;
    let one = solo(p);
    let process =
        |c: &&Clip| !c.muted && !strip(c).mute && !channel(p, c.track).mute && is_sound(p, c);
    let heavy = p
        .console
        .iter()
        .any(|(id, s)| (post || *id >= 0) && s.effects())
        || p.clips
            .iter()
            .filter(active)
            .any(|c| strip(c).effects() || c.mix_out > 0);
    let guard = if heavy { STRIDE * 3 / 4 } else { 0 };
    let (l, u) = (at - guard, at + STRIDE + JOIN + guard);
    let spans = identity(
        p,
        (l as f64 * r.hz() / 48000.).floor() as i64 - 1,
        (u as f64 * r.hz() / 48000.).ceil() as i64 + 1,
    )?;
    let bus = post.then(|| key(p.console.get(&-1)));
    dsp::cached(hash(("tile6", spans, at, guard, track, bus)), || {
        let n = ((u - l) * 2) as usize;
        let mut y = vec![0f32; n];
        let list = continuous(
            p.clips
                .iter()
                .filter(|c| r.samples(c.start) < u && r.samples(c.end()) > l)
                .filter(process)
                .collect(),
        );
        let mut parts = vec![];
        for c in &list {
            if c.nested() || recordings(c).all(|id| p.asset(id).is_ok_and(Asset::online)) {
                parts.push(render_part(p, c, l, u)?)
            }
        }
        // Suppress only the overlapping duplicate of a linked recorder.
        // The independent take remains audible before/after, or when soloed.
        if list.iter().any(|c| c.alignment.is_some()) {
            for part in &mut parts {
                if part.c.alignment.is_some() || strip(part.c).solo {
                    continue;
                }
                let t0 = l + part.pos as i64;
                for c in &list {
                    if !included(p, c, one)
                        || !c
                            .alignment
                            .as_ref()
                            .is_some_and(|s| s.asset == part.c.asset && !s.keep_duplicate)
                    {
                        continue;
                    }
                    let a = r.samples(c.start) - t0;
                    let b = r.samples(c.end()) - t0;
                    let stop = (part.data.len() / 2) as i64;
                    if b <= 0 || a >= stop {
                        continue;
                    }
                    let data = Arc::make_mut(&mut part.data);
                    for j in a.max(0)..b.min(stop) {
                        let v = (1. - ((j - a).min(b - 1 - j)) as f32 / EDGE as f32).max(0.);
                        data[2 * j as usize] *= v;
                        data[2 * j as usize + 1] *= v;
                    }
                }
            }
        }
        if parts.iter().any(|part| part.c.mix_out > 0) {
            crossfades(&mut parts, r, l)
        }
        let mut trigger = BTreeMap::<(i64, u32), Vec<f32>>::new();
        for s in p
            .console
            .values()
            .map(AsRef::as_ref)
            .chain(list.iter().map(|c| strip(c)))
        {
            if s.duck_track < 0 || s.duck_db == 0. {
                continue;
            }
            trigger
                .entry((s.duck_track, s.duck_db.to_bits()))
                .or_insert_with(|| {
                    let mut mono = vec![0.; n];
                    for part in parts.iter().filter(|b| b.c.track == s.duck_track) {
                        sum(&mut mono, &part.data, part.pos, None)
                    }
                    fx::duck(&mono, s.duck_db)
                });
        }
        let side = |s: &Strip| {
            trigger
                .get(&(s.duck_track, s.duck_db.to_bits()))
                .map(Vec::as_slice)
        };
        let mut tracks = BTreeMap::<i64, Vec<f32>>::new();
        for part in &parts {
            let c = part.c;
            if !included(p, c, one) || track >= 0 && c.track != track {
                continue;
            }
            let x = if p.console.contains_key(&c.track) {
                tracks.entry(c.track).or_insert_with(|| vec![0.; n])
            } else {
                &mut y
            };
            sum(x, &part.data, part.pos, side(strip(c)))
        }
        for (t, mut x) in tracks {
            let s = channel(p, t);
            let stamp = if s.voice != 0. { pcm_key(&x) } else { 0 };
            pre(s, &mut x, stamp)?;
            fader(s, &mut x, l, r, true);
            sum(&mut y, &x, 0, side(s))
        }
        if post {
            master(p, &mut y, l)?
        }
        let lo = (guard * 2) as usize;
        Ok(y[lo..lo + 2 * (STRIDE + JOIN) as usize].to_vec())
    })
}
pub(crate) fn bed(p: &Project, from: i64, to: i64, track: i64, post: bool) -> Result<Vec<f32>> {
    let r = p.rate();
    let first = r.samples(from);
    let last = r.samples(to);
    ensure!(from >= 0 && to >= from, "试听时段无效");
    let mut y = Vec::with_capacity((last - first) as usize * 2);
    let mut t = first;
    let mut prev = None;
    while t < last {
        let a = t / STRIDE * STRIDE;
        let z = tile(p, a, track, post)?;
        let end = last.min(a + STRIDE);
        let k = y.len();
        y.extend_from_slice(&z[2 * (t - a) as usize..2 * (end - a) as usize]);
        if a > 0 && t - a < JOIN {
            let tail = match prev.take() {
                Some(x) => x,
                None => tile(p, a - STRIDE, track, post)?,
            };
            for j in t - a..JOIN.min(end - a) {
                let v = j as f32 / JOIN as f32;
                let f = v * v * (3. - 2. * v);
                for ch in 0..2 {
                    let b = &mut y[k + ((a + j - t) * 2) as usize + ch];
                    let x = tail[(STRIDE + j) as usize * 2 + ch];
                    *b = x + (*b - x) * f
                }
            }
        }
        prev = Some(z);
        t = end
    }
    Ok(y)
}

pub fn measure(
    p: &Project,
    id: &str,
    v: &Value,
    stop: &AtomicBool,
    mut progress: impl FnMut(f64, &str),
) -> Result<Value> {
    let scope: Scope = serde_json::from_value(v.get("scope").cloned().unwrap_or(json!("master")))?;
    let mut view;
    let (input, l, h, base) = match scope {
        Scope::Master => (p, 0, p.duration(), channel(p, -1).db),
        Scope::Track => {
            let n = num(v, "track", p.clip(id).map_or(-1, |c| c.track));
            ensure!((0..p.tracks).contains(&n), "请指定要测量的轨道");
            view = p.audio_view(-1);
            let mut first = p.duration();
            let mut last = 0;
            for c in &mut view.clips {
                let mut s = strip(c).clone();
                s.solo = false;
                c.strip = Some(Arc::new(s));
                if c.track == n {
                    first = first.min(c.start);
                    last = last.max(c.end())
                }
            }
            view.console.retain(|k, _| *k >= 0);
            for s in view.console.values_mut() {
                Arc::make_mut(s).solo = false
            }
            let s = view.console.entry(n).or_default();
            Arc::make_mut(s).solo = true;
            (&view, first, last, channel(p, n).db)
        }
        Scope::Clip => {
            let c = p.clip(id)?;
            view = p.audio_view(-1);
            view.console.clear();
            for other in &mut view.clips {
                let mut s = strip(other).clone();
                s.solo = other.id == id;
                other.strip = Some(Arc::new(s))
            }
            ensure!(!c.muted && is_sound(p, c), "请先解除片段静音");
            (&view, c.start, c.end(), strip(c).db)
        }
    };
    let mut at = num(v, "start", l).max(l);
    let start = at;
    let end = num(v, "end", h).min(h);
    ensure!(end > start, "请选中有声音的时段");
    let mut meter = fx::Meter::default();
    let mut dub = dub::has(input).then(|| dub::Mixdown::new(input, dub::active(input), "mix"));
    while at < end {
        ensure!(!stop.load(Ordering::Relaxed), "已停止测量");
        progress(
            (at - start) as f64 / (end - start) as f64,
            "测量响度和真峰值",
        );
        let next = (at + p.rate().frames(3)).min(end);
        let data = if let Some(pass) = &mut dub {
            pass.block(at, next)?
        } else {
            bed(input, at, next, -1, true)?
        };
        meter.push(&data);
        at = next;
    }
    let level = meter.finish();
    let target = v["target"].as_f64().unwrap_or(-16.).clamp(-50., -6.) as f32;
    let desired = level.map(|l| (base + target - l).clamp(-60., 18.));
    Ok(
        json!({"scope":scope,"start":start,"end":end,"lufs":level,"dbtp":fx::db(meter.peak),"peakDb":meter.sample.map(fx::db),"target":target,"gainDb":desired,"base":base}),
    )
}
