//! Typed edits on a working copy. Adapters own authorization, reference
//! resolution and presentation. Only the engine decides timing and effects.
use crate::{
    model::*,
    properties::{self, Patch},
};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// Timeline frame interval, always half open. Not a pair of seconds or source PTS.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub struct Span(pub i64, pub i64);
impl Span {
    pub fn new(start: i64, end: i64) -> Result<Self> {
        ensure!(
            start >= 0 && start < end && end <= 20_000_000,
            "帧区间无效 · 结束帧不包含在内"
        );
        Ok(Self(start, end))
    }
    pub fn clip(c: &Clip) -> Self {
        Self(c.start, c.end())
    }
    pub fn inside(self, outer: Self) -> bool {
        outer.0 <= self.0 && self.1 <= outer.1
    }
    pub fn source(self, c: &Clip) -> Self {
        let (l, r) = c.source_window(self.0, self.1);
        Self(l, r)
    }
    pub fn intersect(self, other: Self) -> Option<Self> {
        Self::new(self.0.max(other.0), self.1.min(other.1)).ok()
    }
}

#[derive(Serialize)]
pub struct Address {
    pub id: String,
    pub track: i64,
    pub timeline: Span,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<(String, Span)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<(String, Span)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub visible: Option<Vec<[i64; 2]>>,
}
impl Address {
    pub fn of(p: &Project, c: &Clip) -> Self {
        let timeline = Span::clip(c);
        let source = if c.parent.is_empty() {
            Some(c)
        } else {
            p.clip(&c.parent).ok()
        }
        .filter(|v| !v.asset.is_empty())
        .map(|v| (v.asset.clone(), timeline.source(v)));
        Self {
            id: c.id.clone(),
            track: c.track,
            timeline,
            source,
            content: c.nested().then(|| (c.reel.clone(), timeline.source(c))),
            visible: (c.binding.is_some() && c.warp.as_ref().is_some_and(|w| w.turning()))
                .then(|| c.visible_ranges()),
        }
    }
}
#[derive(Serialize)]
pub struct Effect {
    pub op: String,
    pub id: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub before: Vec<Address>,
    pub after: Vec<Address>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub affected: Option<Span>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub variants: Vec<usize>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ranges: Vec<[i64; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observation: Option<Value>,
}
impl Effect {
    pub fn new(op: &str, id: String) -> Self {
        Self {
            op: op.to_owned(),
            id,
            fields: vec![],
            before: vec![],
            after: vec![],
            affected: None,
            variants: vec![],
            ranges: vec![],
            observation: None,
        }
    }
    pub fn writes(&self) -> impl Iterator<Item = &str> {
        let written = (self.after.len() > 16).then(|| {
            self.after
                .iter()
                .map(|x| x.id.as_str())
                .collect::<std::collections::HashSet<_>>()
        });
        self.after
            .iter()
            .chain(self.before.iter().filter(move |x| {
                !written.as_ref().map_or_else(
                    || self.after.iter().any(|y| y.id == x.id),
                    |s| s.contains(x.id.as_str()),
                )
            }))
            .map(|x| x.id.as_str())
    }
    pub fn created(p: &Project, op: &str, id: String) -> Self {
        let mut result = Self::new(op, id);
        if let Ok(c) = p.clip(&result.id) {
            result.after.push(Address::of(p, c));
            result.affected = Some(Span::clip(c))
        }
        result
    }
    /// Keep the last ID for $last. Consumers that inspect or invalidate frames
    /// need all new layers and the disjoint visits, including repeated shots.
    pub(crate) fn created_layers(p: &Project, op: &str, id: String, layers: &[Clip]) -> Self {
        let mut effect = Self::new(op, id);
        let mut spans = Vec::with_capacity(layers.len());
        for c in layers {
            let address = Address::of(p, c);
            if let Some(visible) = &address.visible {
                spans.extend_from_slice(visible);
            } else {
                spans.push([c.start, c.end()]);
            }
            effect.after.push(address);
        }
        effect.ranges = crate::ranges::union(spans);
        effect.finish();
        effect
    }
    pub(crate) fn reflowed(&mut self, p: &Project, lines: &[&Clip]) {
        for (i, row) in p.variants.iter().enumerate() {
            if lines
                .iter()
                .any(|c| !c.param.is_empty() && row.contains_key(&c.param))
            {
                self.variants.push(i + 1);
            }
        }
        if !self.variants.is_empty() {
            self.fields.push("variants".into());
            self.fields.push("param".into());
        }
    }
    pub(crate) fn finish(&mut self) {
        if self.affected.is_none() {
            self.affected = self
                .before
                .iter()
                .chain(&self.after)
                .map(|x| x.timeline)
                .reduce(|l, r| Span(l.0.min(r.0), l.1.max(r.1)));
        }
    }
}

#[derive(Serialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    Clip,
    Timeline,
    BoundText,
    BoundScreen,
    ClipFamily,
    Table,
    TextCells,
}

// Declare the public name, accepted keys and write scope here. Adapt once
// in Edit::from_wire, execute in Edit::apply and report an Effect.
macro_rules! commands {
    ($($verb:ident $op:literal $keys:literal $target:ident;)+) => {
        #[derive(Clone, Copy, PartialEq)]
        pub enum Verb { $($verb),+ }
        impl Verb {
            pub fn parse(op: &str) -> Option<Self> {
                match op { $($op => Some(Self::$verb),)+ _ => None }
            }
            pub fn name(self) -> &'static str {
                match self { $(Self::$verb => $op),+ }
            }
            pub fn args(self) -> &'static str {
                match self { $(Self::$verb => $keys),+ }
            }
            pub fn target(self) -> Target {
                match self { $(Self::$verb => Target::$target),+ }
            }
        }
        const EDITS: &[Verb] = &[$(Verb::$verb),+];
    }
}
commands! {
    Mix "mix" "id t change" Timeline;
    Grade "grade" "id t change" Clip;
    Adjustment "adjustment" "start end t change" Timeline;
    Master "master" "profile" Timeline;
    Solve "solve" "id t change" Timeline;
    Reuse "reuse" "id ids t change" Timeline;
    Compound "compound" "id ids t change" Timeline;
    Retime "retime" "id change" Timeline;
    Sequence "sequence" "id ids change" Timeline;
    Dialogue "dialogue" "id change" Clip;
    Autoframe "autoframe" "id t change" Timeline;
    Animate "animate" "id t change" Clip;
    Typeset "typeset" "id find occurrence start end text style clear adapt lines leading restore locale steps t transform" Clip;
    SurfaceArt "surfaceArt" "id artwork values t aspect" Clip;
    ScreenSource "screenSource" "link asset" BoundScreen;
    Set "set" "id values t key" Clip;
    Curves "keyframes" "id values" Clip;
    Key "key" "id t" Clip;
    Unkey "unkey" "id t" Clip;
    Text "text" "text len t track" Timeline;
    Caption "caption" "text len t track voiceOnly speaker" Timeline;
    Field "field" "id text" BoundText;
    Trim "trim" "id start end" ClipFamily;
    Move "move" "id start track" ClipFamily;
    Split "split" "id t" ClipFamily;
    Delete "delete" "id" ClipFamily;
    Variants "variants" "rows" Table;
    Versions "versions" "rows" TextCells;
}
pub fn describe(p: &Project, limited: bool) -> Value {
    let mut commands = EDITS
        .iter()
        .filter(|v| !limited || **v == Verb::Set)
        .map(|v| {let mut spec=json!({"op":v.name(),"args":v.args(),"target":v.target()});if *v==Verb::Animate{
 spec["change"]=json!({"mode":"trace | key | time | drop | pin | options | hold | copy | unlink | clear","trace":"patch or video + rect[source x,y,w,h 0..1], optional original, text, param, start,end; without original creates graphic","key":"x y relative px, delta [canvas x,y], scale angle alpha show; incoming outgoing relative tangents. ease auto linear in out smooth hold custom, timing [x1,y1,x2,y2]","pin":"correct source ink by delta, scale, angle or alpha at t, auto clears local occlusion","options":"pivot [x,y], reveal wipe reverse letters words lines, shutter 0..1, shape {kind:source|rect|ellipse|line,fill,stroke,border,width,height,radius}","time":"at=destination timeline frame","hold":"frames=number of stationary frames","copy":"from=source layer id, link=true for common transform"});
 }if *v==Verb::Curves{spec["values"]=json!("channel -> sorted [[timeline frame,value],...], replaces interior source keys on x y scale angle opacity volume");}if *v==Verb::Solve{spec["change"]=crate::solve::schema();}if *v==Verb::Reuse{spec["change"]=crate::reuse::schema();}if *v==Verb::Compound{spec["change"]=crate::compound::schema();}if *v==Verb::Autoframe{spec["change"]=crate::framing::schema();}if *v==Verb::Typeset{
        spec["range"]=json!("find + optional occurrence (1-based), or [start,end) UTF-16. omit for whole layer. text replaces range, optional style affects only it.");
        spec["style"]=json!("font size weight italic color #rrggbb outline stroke spacing rise opacity. adapt auto|one|balance|locked, restore auto|word|glyph|line. steps: ordered edits.");
        }if *v==Verb::SurfaceArt{spec["artwork"]=crate::surface::art::schema();}spec})
        .collect::<Vec<_>>();
    if !limited
        && p.clips
            .iter()
            .any(|c| matches!(c.kind.as_str(), "video" | "image") && !c.hidden)
    {
        commands.push(json!({
            "op":"patch", "args":crate::typography::PATCH_ARGS, "target":"visible video or image",
            "required":"id t start end rect original text fitStyle=true. t inside [start,end). Use pick_object and verify text_span.",
            "rect":"normalized source [x,y,width,height]. Set projected=true to fit and track a single line. Optional quad TL TR BR BL normalized source.",
            "original":"supply the visible source line (1–120 characters). No transcription request. Use reading for an indexed line.",
            "text":"replacement, empty to erase. Optional param binds a reusable field.",
            "keepOriginal":"optional true with text equal to original, to prepare an editable layer while retaining source pixels until the content or appearance changes.",
            "repair":"detail (default) for static edits. For projected edits optional method auto, light or dark."
        }));
        commands.push(json!({"op":"retouch","args":crate::touch::ARGS,"target":"visual source, cutout, or plane","action":"create | trace | move | shift | smooth | corner | insert | delete | dropKey | snap | track | remove | set | raise | lower | copy | extract","mode":"add | subtract | intersect | protect | replace | clone | heal","mark":"unique stroke id, required on changes","points":"[[x,y]] normalized source UV, or nodes [[anchor,incoming,outgoing], ...]. node and part 0-based. to=[x,y]","timing":"t, start and exclusive end on timeline. reach in source frames: -1 all, 0 current. follow: fixed, layer or flow","donor":"normalized source UV. donorFrame in timeline, optional donorLayer clip id, live=true resets. guard=cutout id.","diameter":"0.3..1024 px, feather 0..300 px, opacity and hardness 0..1"}));
        commands.push(json!({"op":"bend","args":crate::bend::ARGS,"target":"video, image, or existing plane","action":["track","enable","disable","pin","unpin","guard"],"quad":"source normalized TL TR BR BL, or rect, give text, decal asset id or artwork as in surfaceArt on creation. Optional aspect. End exclusive","method":"none = preserve, auto = replace, light dark ink all panel","pin":"mesh node 0 based row major, to=[u,v] normalized source, reach source frames each side, art true warps only print, guard cutout id, inside true = print on cutout before its independent transform, otherwise protect it"}));
    }
    if !limited && p.clips.iter().any(|c| c.kind == "video" && !c.hidden) {
        commands.push(json!({
            "op":"unmix","args":crate::template::unmix::ARGS,
            "target":"video or existing fixed mark",
            "rect":"normalized source [x,y,width,height] including the whole graphic",
            "timing":"on video give t to find entry and exit, or start and exclusive end",
            "pairs":"optional 2-8 timeline [visible,clean] frame pairs, locally aligned, with different backings",
            "trim":"optional ordered list of {mode:erase|restore,points:[[u,v]],radius,softness} or {mode:reset}. Normalized local layer space, radius in layer pixels. On an existing mark omit pairs to keep the original solve.",
            "result":"editable transparent mark, unchanged until transformed. Use $last to move or set opacity."
        }));
        commands.push(json!({"op":"graphic","args":"id t rect start end shape dx dy scale remove","target":"video","rect":"source normalized [x,y,width,height]","shape":["auto","ellipse","rect"],"limit":"15s"}));
        commands.push(json!({"op":"subject","args":crate::subject::ARGS,"target":"video","rect":"source normalized [x,y,width,height]","mode":["copy","lift","remove"],"points":"[x,y,label] source 0..1, 1 foreground, 0 background","range":"start,end or local shot"}))
    }
    if !limited && p.clips.iter().any(crate::shield::supported) {
        commands.push(json!({
            "op":"shield","args":crate::shield::ARGS,
            "target":"source-bound text, graphic or tracked plane (not attached inside a cutout). Protect its foreground on this visit only.",
            "action":["protect","release","remove","clear"],
            "points":"normalized source [[x,y],...], radius 0.5 to 320 source px, softness 0 to 1, edges uses colour and, for tracked protection, motion evidence",
            "scope":"t only by default. Optional start and exclusive end, at most 241 frames. Motion stops at a cut, lost match or another anchor.",
            "follow":["motion","fixed"],"stroke":"id to remove"
        }));
    }
    if !limited && p.clips.iter().any(|c| c.mask == "subject") {
        commands.push(json!({"op":"roto","args":crate::rotoscope::ARGS,"target":"cutout","scope":["all","between","adjacent","nearby","frame"],"strokes":"[{keep:bool, diameter:0.5..256 px, hardness:0..1, points:[[x,y]] source 0..1}]; use instead of points for precise corrections","points":"reselect with box [x,y,2] [r,b,3] then +/- points; omit points to re-track existing references"}))
    }
    if !limited && p.clips.iter().any(|c| c.slot.as_ref().is_some_and(|s| !s.group.is_empty())) {
        commands.push(json!({"op":"layout","args":"id dx dy scale flow remember motion","target":"all flat text and graphic slots of this source and group",
            "flow":"optional {direction:row|column, gap:px, anchor:start|center|end, align?:start|center|end, reverse?:bool, width?:px}. remember=true repeats on version changes",
            "motion":"keep (default), copy or link from id, unlink"}))
    }
    if !limited && p.clips.iter().any(|c| c.catalog.is_some()) {
        commands.push(json!({"op":"reading","args":"id param text","target":"indexed_text"}))
    }
    let mut values = properties::schema(false, p);
    if limited {
        // A range must not disclose that the rest of the film contains
        // a cutout. Advertise the conditional pivot consistently.
        values["pivot"] = json!({"type":"string","enum":["subject"],"description":"Tracked cutout only"});
        values.as_object_mut().unwrap().retain(|name, _| {
            properties::RANGE_FIELDS
                .split_ascii_whitespace()
                .any(|k| k == name)
        });
        return json!({"edits":[{"op":"set","args":"id values t key","target":"complete editable clip in range"}],
            "values":values,"time":"timeline frames [start,end)","distance":"x y absolute, dx dy relative, canvas pixels"});
    }
    json!({"edits":commands,"values":values,"time":"zero based timeline frames [start,end), t for keyed properties","distance":"x y absolute, dx dy relative, project pixels","mix":crate::mixer::HELP,"color":crate::grade::HELP,"knobs":crate::grade::schema(),"dialogue":crate::dialogue::HELP,"sequence":crate::sequence::HELP,"retime":crate::retime::HELP,"versions":"rows: [{name or number (1-based),cells:[{id,text}]}]","selectors":"id = clip id or $last; field = same bound text on all clips"})
}

/// Apply the same absolute property semantics to a title draft and its
/// eventual command. Plane text and captions have their own positioning.
pub fn title_transform(p: &Project, c: &Clip, t: i64, values: &Value) -> Result<Option<Patch>> {
    if values.is_null() {
        return Ok(None);
    }
    ensure!(c.kind == "text" && c.active(t), "请在普通标题的有效时段内变换");
    let fields = values.as_object().context("请指定标题的变换属性")?;
    ensure!(
        fields.keys().all(|k| matches!(k.as_str(), "x" | "y" | "scale" | "angle" | "align")),
        "标题变换只支持位置、缩放、角度和对齐"
    );
    if let Some(align) = fields.get("align") {
        ensure!(matches!(align.as_str(), Some("left" | "center" | "right")), "请选择标题对齐方式");
    }
    Patch::parse(p, c, t, false, values, false).map(Some)
}

pub enum Edit {
    Mix(String, i64, Box<crate::mixer::Change>),
    Grade(String, i64, Box<crate::grade::Change>),
    Adjustment(Span, i64, Box<crate::grade::Change>),
    Master(crate::grade::Master),
    Solve(String, i64, Box<crate::solve::Change>),
    Reuse(Vec<String>, i64, Box<crate::reuse::Change>),
    Compound(Vec<String>, i64, Box<crate::compound::Change>),
    Retime(String, crate::retime::Retime),
    Sequence(Vec<String>, crate::sequence::Change),
    Dialogue(String, Box<crate::dialogue::Change>),
    Autoframe(String, i64, Box<crate::framing::Change>),
    Animate(String, i64, Box<crate::cue::Change>),
    Typeset(String, Vec<crate::compose::Edit>, Option<Patch>),
    SurfaceArt(String, Box<crate::surface::art::Change>),
    ScreenSource(String, String),
    Set(String, Patch),
    Curves(String, properties::Curves),
    Keys(String, i64, bool),
    Title(Box<Clip>),
    Field(String, String),
    Trim(String, Span),
    Move(String, i64, i64),
    Split(String, i64),
    Delete(String),
    Table(Vec<Map>),
    Versions(Vec<Version>),
}
pub struct Version {
    pub number: Option<usize>,
    pub name: String,
    pub cells: Vec<(String, String)>,
}
impl Version {
    pub fn parse(v: &Value, mut resolve: impl FnMut(&str) -> Result<String>) -> Result<Self> {
        let number = v
            .get("number")
            .filter(|x| !x.is_null())
            .map(|x| x.as_u64().context("版本编号需为整数"))
            .transpose()?
            .map(|n| n as usize);
        let name = v["name"].as_str().unwrap_or("").to_owned();
        let cells = v["cells"]
            .as_array()
            .context("版本需要文字列表")?
            .iter()
            .map(|cell| Ok((resolve(&text(cell, "id")?)?, text(cell, "text")?)))
            .collect::<Result<_>>()?;
        Ok(Self {
            number,
            name,
            cells,
        })
    }
}
impl Edit {
    pub fn title(
        p: &Project,
        caption: bool,
        value: &str,
        span: Span,
        track: Option<i64>,
        style: impl FnOnce(&Clip) -> Result<Option<Patch>>,
    ) -> Result<Self> {
        let mut c = p.title(
            if caption { "caption" } else { "text" },
            value,
            span.0,
            span.1 - span.0,
        );
        c.track = track.unwrap_or_else(|| p.free_track(c.track, span.0, span.1));
        if let Some(patch) = style(&c)? {
            patch.apply(&mut c);
        }
        Ok(Self::Title(Box::new(c)))
    }
    /// Narration lives on the same clock as captions. Hiding glyphs must
    /// not remove its script from translation, reflow or the voice desk.
    pub(crate) fn spoken(mut self, only: bool, speaker: Option<&str>) -> Result<Self> {
        if only || speaker.is_some_and(|s| !s.trim().is_empty()) {
            let Self::Title(c) = &mut self else {
                anyhow::bail!("请选择字幕")
            };
            ensure!(c.kind == "caption", "只有字幕支持旁白模式");
            let role = speaker.unwrap_or_default().trim();
            ensure!(role.chars().count() <= 64, "说话人名称过长");
            c.hidden = only;
            let script = crate::captiming::script(c);
            script.transcript = only;
            script.speaker = role.into();
        }
        Ok(self)
    }
    pub fn from_wire(p: &Project, v: &Value) -> Result<Option<Self>> {
        let Some(op) = v["op"].as_str().and_then(Verb::parse) else {
            return Ok(None);
        };
        let id = v["id"].as_str().unwrap_or_default().to_owned();
        let t = num(v, "t", 0);
        Ok(Some(match op {
            Verb::Autoframe => Self::Autoframe(
                id,
                t,
                Box::new(serde_json::from_value(v["change"].clone())?),
            ),
            Verb::Animate => Self::Animate(
                id,
                t,
                Box::new(serde_json::from_value(v["change"].clone())?),
            ),
            Verb::ScreenSource => Self::ScreenSource(
                v["link"].as_str().context("请指定共享片源名称")?.to_owned(),
                v["asset"].as_str().context("请指定视频素材")?.to_owned(),
            ),
            Verb::SurfaceArt => {
                let change = crate::surface::art::Change::parse(p, p.clip(&id)?, v)?;
                Self::SurfaceArt(id, Box::new(change))
            }
            Verb::Typeset => {
                let clip = p.clip(&id)?;
                let transform = title_transform(p, clip, num(v, "t", clip.start), &v["transform"])?;
                Self::Typeset(id, crate::compose::steps(v)?, transform)
            }
            Verb::Mix => Self::Mix(id, t, serde_json::from_value(v["change"].clone())?),
            Verb::Grade => Self::Grade(id, t, serde_json::from_value(v["change"].clone())?),
            Verb::Adjustment => Self::Adjustment(
                Span::new(num(v, "start", 0), num(v, "end", p.duration()))?,
                num(v, "t", num(v, "start", 0)),
                serde_json::from_value(v.get("change").cloned().unwrap_or(json!({})))?,
            ),
            Verb::Master => Self::Master(serde_json::from_value(v["profile"].clone())?),
            Verb::Solve => Self::Solve(id, t, serde_json::from_value(v["change"].clone())?),
            Verb::Reuse => Self::Reuse(
                if v["ids"].is_array() {
                    serde_json::from_value(v["ids"].clone())?
                } else if id.is_empty() {
                    vec![]
                } else {
                    vec![id]
                },
                t,
                serde_json::from_value(v["change"].clone())?,
            ),
            Verb::Compound => Self::Compound(
                if v["ids"].is_array() {
                    serde_json::from_value(v["ids"].clone())?
                } else if id.is_empty() {
                    vec![]
                } else {
                    vec![id]
                },
                t,
                serde_json::from_value(v["change"].clone())?,
            ),
            Verb::Retime => Self::Retime(id, serde_json::from_value(v["change"].clone())?),
            Verb::Sequence => Self::Sequence(
                if v["ids"].is_array() {
                    serde_json::from_value(v["ids"].clone())?
                } else if id.is_empty() {
                    vec![]
                } else {
                    vec![id]
                },
                serde_json::from_value(v["change"].clone())?,
            ),
            Verb::Dialogue => Self::Dialogue(id, serde_json::from_value(v["change"].clone())?),
            Verb::Set => {
                let c = p.clip(&id)?;
                Self::Set(
                    id,
                    Patch::parse(
                        p,
                        c,
                        num(v, "t", c.start),
                        v["key"] == true,
                        &v["values"],
                        false,
                    )?,
                )
            }
            Verb::Text | Verb::Caption => Self::title(
                p,
                op == Verb::Caption,
                &text(v, "text")?,
                Span::new(t, t.saturating_add(num(v, "len", p.rate().frames(3))))?,
                v["track"].as_i64(),
                |_| Ok(None),
            )?
            .spoken(v["voiceOnly"] == true, v["speaker"].as_str())?,
            Verb::Field => Self::Field(id, text(v, "text")?),
            Verb::Move => {
                let c = p.clip(&id)?;
                Self::Move(id, num(v, "start", c.start), num(v, "track", c.track))
            }
            Verb::Trim => {
                let c = p.clip(&id)?;
                Self::Trim(
                    id,
                    Span::new(num(v, "start", c.start).max(0), num(v, "end", c.end()))?,
                )
            }
            Verb::Split => Self::Split(id, t),
            Verb::Delete => Self::Delete(id),
            Verb::Curves => Self::Curves(id, serde_json::from_value(v["values"].clone())?),
            Verb::Key | Verb::Unkey => Self::Keys(id, t, op == Verb::Unkey),
            Verb::Variants => Self::Table(serde_json::from_value(v["rows"].clone())?),
            Verb::Versions => Self::Versions(
                v["rows"]
                    .as_array()
                    .context("缺少 rows")?
                    .iter()
                    .map(|r| Version::parse(r, |s| Ok(s.into())))
                    .collect::<Result<_>>()?,
            ),
        }))
    }
    pub fn verb(&self) -> Verb {
        match self {
            Self::Dialogue(..) => Verb::Dialogue,
            Self::Autoframe(..) => Verb::Autoframe,
            Self::Animate(..) => Verb::Animate,
            Self::Typeset(..) => Verb::Typeset,
            Self::SurfaceArt(..) => Verb::SurfaceArt,
            Self::ScreenSource(..) => Verb::ScreenSource,
            Self::Set(..) => Verb::Set,
            Self::Curves(..) => Verb::Curves,
            Self::Keys(_, _, del) => {
                if *del {
                    Verb::Unkey
                } else {
                    Verb::Key
                }
            }
            Self::Title(c) => {
                if c.kind == "caption" {
                    Verb::Caption
                } else {
                    Verb::Text
                }
            }
            Self::Field(..) => Verb::Field,
            Self::Mix(..) => Verb::Mix,
            Self::Grade(..) => Verb::Grade,
            Self::Adjustment(..) => Verb::Adjustment,
            Self::Master(_) => Verb::Master,
            Self::Solve(..) => Verb::Solve,
            Self::Reuse(..) => Verb::Reuse,
            Self::Compound(..) => Verb::Compound,
            Self::Retime(..) => Verb::Retime,
            Self::Sequence(..) => Verb::Sequence,
            Self::Trim(..) => Verb::Trim,
            Self::Split(..) => Verb::Split,
            Self::Move(..) => Verb::Move,
            Self::Delete(..) => Verb::Delete,
            Self::Table(..) => Verb::Variants,
            Self::Versions(..) => Verb::Versions,
        }
    }
    pub fn apply(self, p: &mut Project) -> Result<Effect> {
        let verb = self.verb();
        let mut out = Effect::new(verb.name(), String::new());
        match self {
            Self::Title(c) => {
                let id = p.push(*c);
                return Ok(Effect::created(p, verb.name(), id));
            }
            Self::Mix(id, t, change) => out = change.apply(p, &id, t)?,
            Self::Grade(id, t, change) => out = change.apply(p, id, t)?,
            Self::Adjustment(span, t, change) => {
                out = crate::grade::adjustment(p, span, t, *change)?
            }
            Self::Master(profile) => {
                p.master = profile;
                out.fields.push("master".into());
                out.affected = Some(Span(0, p.duration()));
            }
            Self::Solve(id, t, change) => return change.apply(p, &id, t, |_, _| Ok(())),
            Self::Reuse(ids, t, change) => {
                return change.apply(p, &ids, t, &mut crate::media::Media::default(), |_| Ok(()));
            }
            Self::Compound(ids, t, change) => return change.apply(p, ids, t),
            Self::Retime(id, change) => {
                out.id = id.clone();
                crate::sequence::record(p, &mut out, |p| change.apply(p, &id))?;
                if !p.clips.iter().any(|v| v.id == id)
                    && let Some(wrapper) = p.clips.iter().find(|v| {
                        v.nested()
                            && out.after.iter().any(|a| a.id == v.id)
                            && p.content(v)
                                .is_ok_and(|r| r.clips.iter().any(|x| x.id == id))
                    })
                {
                    out.id.clone_from(&wrapper.id);
                }
            }
            Self::Sequence(ids, change) => {
                out.id = ids.first().cloned().unwrap_or_default();
                crate::sequence::record(p, &mut out, |p| change.apply(p, &ids))?;
                if !p.reels.is_empty() && out.before.len() > out.after.len() {
                    p.keep_reels()
                }
            }
            Self::Autoframe(id, t, change) => out = change.apply(p, &id, t, &mut |_, _| Ok(()))?,
            Self::Animate(id, t, change) => out = change.apply(p, &id, t)?,
            Self::Dialogue(id, change) => out = change.apply(p, id)?,
            Self::Table(rows) => {
                out.variants = (1..=rows.len()).collect();
                p.variants = rows;
                out.fields.push("variants".into())
            }
            Self::Versions(rows) => write_versions(p, rows, &mut out)?,
            Self::ScreenSource(link, asset) => {
                crate::surface::screen::replace(p, &link, &asset, &mut out)?;
            }
            Self::Field(id, value) => {
                let c = p.clip(&id)?;
                ensure!(
                    c.lettering() && c.decal().is_none() && !c.param.is_empty(),
                    "无文本绑定"
                );
                let field = c.param.clone();
                for c in p
                    .clips
                    .iter()
                    .filter(|c| c.param == field && c.lettering() && c.decal().is_none())
                {
                    out.before.push(Address::of(p, c))
                }
                for c in p
                    .clips
                    .iter_mut()
                    .filter(|c| c.param == field && c.lettering() && c.decal().is_none())
                {
                    if c.kind == "caption" && c.script.is_none() {
                        crate::captiming::script(c);
                    }
                    crate::compose::replace(c, value.clone())
                }
                out.id = id;
                out.fields.push("text".into());
                for c in p
                    .clips
                    .iter()
                    .filter(|c| c.param == field && c.lettering() && c.decal().is_none())
                {
                    out.after.push(Address::of(p, c))
                }
            }
            edit => {
                let id = match &edit {
                    Self::Typeset(s, ..)
                    | Self::SurfaceArt(s, ..)
                    | Self::Set(s, ..)
                    | Self::Curves(s, ..)
                    | Self::Keys(s, ..)
                    | Self::Move(s, ..)
                    | Self::Trim(s, ..)
                    | Self::Split(s, ..)
                    | Self::Delete(s) => s.clone(),
                    _ => unreachable!(),
                };
                let i = p
                    .clips
                    .iter()
                    .position(|c| c.id == id)
                    .context("目标图层不存在")?;
                let c = &p.clips[i];
                let family = verb.target() == Target::ClipFamily;
                if family {
                    out.before = family_at(p, &id, None)
                } else {
                    out.before.push(Address::of(p, c))
                }
                out.id = id.clone();
                match edit {
                    Self::SurfaceArt(_, change) => {
                        out.fields = change.apply(&mut p.clips[i]);
                    }
                    Self::Typeset(_, steps, transform) => {
                        let mut target = c.clone();
                        for op in steps {
                            op.apply(&mut target)?;
                        }
                        if let Some(patch) = transform {
                            out.fields.extend(patch.fields.iter().map(|f| f.name().to_owned()));
                            if target.text == c.text && target.typeset == c.typeset {
                                let [l, r] = patch.affected(c);
                                out.affected = Some(Span(l, r));
                            }
                            patch.apply(&mut target);
                            target.typeset.get_or_insert_with(Default::default);
                        }
                        crate::compose::validate_edit(&target)?;
                        if c.text != target.text {
                            out.fields.push("text".into());
                        }
                        out.fields.push("typeset".into());
                        p.clips[i] = target;
                    }
                    Self::Set(_, patch) => {
                        out.fields = patch.fields.iter().map(|f| f.name().to_owned()).collect();
                        let [l, r] = patch.affected(c);
                        out.affected = Some(Span(l, r));
                        patch.apply(&mut p.clips[i]);
                    }
                    Self::Curves(_, curves) => {
                        out.fields.extend(curves.keys().cloned());
                        out.fields.push("keys".into());
                        properties::curves(&mut p.clips[i], curves)?;
                    }
                    Self::Keys(_, t, del) => {
                        if del {
                            // Clearing keys bakes their evaluated values into the clip.
                            out.fields.extend(c.keys.keys().cloned());
                        }
                        properties::toggle(&mut p.clips[i], t, del)?;
                        out.fields.push("keys".into())
                    }
                    Self::Split(_, t) if c.kind == "caption" && c.script.is_some() => {
                        let w = crate::captiming::aligned(c, p.rate());
                        let ms = p.rate().ticks(t, 1000);
                        let n = w.partition_point(|q| (q.start + q.end) / 2 <= ms);
                        out.reflowed(p, &[c]);
                        out.id = crate::dialogue::split(p, &id, n, Some(t))?;
                        out.fields.extend(["script".into(), "text".into()]);
                    }
                    Self::Split(_, t) => out.id = p.split(&id, t)?,
                    Self::Trim(_, span) => p.trim(i, span.0, span.1)?,
                    Self::Delete(_) => {
                        let base = c.clone();
                        p.clips.retain(|x| x.id != id && !x.linked(&base));
                        if base.nested() {
                            p.keep_reels()
                        }
                        out.id.clear()
                    }
                    Self::Move(_, mut start, track) => {
                        start = start.max(0);
                        if !c.parent.is_empty() {
                            let parent = p.clip(&c.parent)?;
                            start = start.clamp(parent.start, parent.end() - c.len)
                        }
                        let dt = start - c.start;
                        let track = track.clamp(0, 63);
                        let base = c.clone();
                        if dt != 0 {
                            p.clips[i].binding = None
                        }
                        if base.type_track.is_some()
                            || base.plane.is_some()
                            || base.kind == "patch" && base.warp.is_some()
                        {
                            p.clips[i].offset += dt
                        }
                        p.clips[i].track = track;
                        p.tracks = p.tracks.max(track + 1);
                        for a in &mut p.clips {
                            if a.id == id || a.linked(&base) {
                                a.start += dt
                            }
                        }
                    }
                    _ => unreachable!(),
                }
                if family {
                    out.after = family_at(p, &id, (verb == Verb::Split).then_some(&out.id))
                } else {
                    out.after.push(Address::of(p, &p.clips[i]))
                }
            }
        }
        out.finish();
        Ok(out)
    }
}
fn family_at(p: &Project, id: &str, other: Option<&str>) -> Vec<Address> {
    let base = p.clip(id).ok();
    let right = other.and_then(|k| p.clip(k).ok());
    p.clips
        .iter()
        .filter(|c| {
            c.id == id
                || other == Some(c.id.as_str())
                || base.is_some_and(|b| c.linked(b))
                || right.is_some_and(|b| c.linked(b))
        })
        .map(|c| Address::of(p, c))
        .collect()
}

fn write_versions(p: &mut Project, rows: Vec<Version>, out: &mut Effect) -> Result<()> {
    ensure!(!rows.is_empty(), "缺少版本");
    let mut touched = BTreeSet::new();
    let mut reserved: BTreeSet<String> = crate::template::fields(p)
        .keys()
        .cloned()
        .chain(p.variants.iter().flat_map(|r| r.keys().cloned()))
        .collect();
    let mut next = 1;
    for row in rows {
        let number = if let Some(n) = row.number {
            ensure!(n > 0 && n <= p.variants.len(), "版本不存在");
            n
        } else {
            let name = row.name;
            ensure!(
                !name.trim().is_empty()
                    && name.len() < 100
                    && !name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|'])
                    && !name.contains(char::is_control)
                    && !name.starts_with('.'),
                "请使用短版本名"
            );
            ensure!(
                !p.variants.iter().any(|m| m.get("name") == Some(&name)),
                "版本名重复"
            );
            p.variants.push(Map::from([("name".into(), name)]));
            p.variants.len()
        };
        ensure!(!row.cells.is_empty(), "版本缺少文字值");
        let mut seen = Map::new();
        for (id, value) in row.cells {
            ensure!(value.len() <= 4096, "文字太长");
            let c = p
                .clips
                .iter_mut()
                .find(|c| c.id == id)
                .context("文字图层不存在")?;
            ensure!(
                crate::template::input(c) == "text",
                "仅支持标题、字幕与可编辑画面文字"
            );
            if c.param.is_empty() {
                loop {
                    let key = format!("copy_{next:02}");
                    next += 1;
                    if reserved.insert(key.clone()) {
                        c.param = key;
                        break;
                    }
                }
            }
            let field = c.param.clone();
            ensure!(
                field != "name"
                    && p.clips.iter().all(|k| (k.param != field
                        || crate::template::input(k) == "text")
                        && k.slot
                            .as_ref()
                            .is_none_or(|s| s.tint != field && s.visible != field)),
                "字段还绑定了非文字素材，请先解除绑定"
            );
            ensure!(
                seen.get(&field).is_none_or(|x| x == &value),
                "同一绑定字段不能有两个不同值"
            );
            if let Some(lang) = p.variants[number - 1].get("name")
                && p.variants[number - 1]
                    .get(&field)
                    .is_some_and(|s| s != &value)
            {
                for layer in p
                    .clips
                    .iter()
                    .chain(p.reels.values().flat_map(|r| r.clips.iter()))
                    .filter(|c| c.param == field)
                {
                    let state = crate::multilingual::state(p, layer, lang);
                    ensure!(
                        !state.locked && !state.approved,
                        "版本 {number} 的 {field} 已手调、锁定或确认。请在版本表中解除保护或另建版本"
                    )
                }
            }
            touched.insert(field.clone());
            seen.insert(field, value);
        }
        p.variants[number - 1].extend(seen);
        out.variants.push(number);
    }
    out.fields = vec!["variants".into(), "param".into()];
    out.after = p
        .clips
        .iter()
        .filter(|c| touched.contains(&c.param))
        .map(|c| Address::of(p, c))
        .collect();
    Ok(())
}
