//! Scalar and style editing. Keep the wire names in one place, including
//! which subset can be used by a proposal or an assistant.
use crate::model::*;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

#[derive(Clone, Copy, PartialEq)]
enum Target {
    Any,
    Image,
    Motion,
    Audio,
    Letters,
    Review,
    Local,
}
impl Target {
    fn assistant(self) -> bool {
        !matches!(self, Self::Review | Self::Local)
    }
    fn supports(self, c: &Clip) -> bool {
        match self {
            Self::Any => true,
            Self::Image => c.visual() || c.nested(),
            Self::Motion => c.kind != "audio",
            Self::Audio => matches!(c.kind.as_str(), "video" | "audio" | "compound"),
            Self::Letters => c.lettering() && c.decal().is_none(),
            _ => false,
        }
    }
}
macro_rules! fields {
 ($($variant:ident $name:literal $key:ident : $ty:ty, $schema:literal, $target:ident;)+) => {
   pub enum Change {$($variant($ty)),+, Replacement(String)}
   impl Change {
    pub fn name(&self)-> &'static str {match self{$(Self::$variant(_)=>$name),+,Self::Replacement(_)=>"replacement"}}
    fn assign(self,c:&mut Clip) {match self{$(Self::$variant(x)=>c.$key=x),+,Self::Replacement(id)=>{
        if let Some(s)=&mut c.slot {s.replacement=id;}
    }}}
    fn parse(k:&str,v:&Value)->Result<Self>{
      Ok(match k{
        $($name=>Self::$variant(serde_json::from_value(v.clone()).with_context(||format!("属性 {k} 的值无效"))?),)+
        "replacement"=>Self::Replacement(v.as_str().context("请提供图片素材 ID")?.into()),
        _=>anyhow::bail!("未知属性或需要专用命令 · {k}")
      })
    }
   }
   fn target(k:&str)->Option<Target>{match k{$($name=>Some(Target::$target),)+ _=>None}}
   pub fn read(c:&Clip,k:&str)->Option<Value>{match k{$($name=>Some(json!(c.$key)),)+
       "replacement"=>c.slot.as_ref().filter(|s|s.role=="mark").map(|s|json!(s.replacement)),
       _=>None}}
   const FIELDS:&[(&str,&str,Target)]=&[$(($name,$schema,Target::$target)),+];
 };
}
fields! {
 Hidden "hidden" hidden:bool, "boolean", Any;
 Muted "muted" muted:bool,"boolean",Audio;
 X "x" x:f64,"number",Motion;
 Y "y" y:f64,"number",Motion;
 Scale "scale" scale:f64,"number",Motion;
 Angle "angle" angle:f64,"number",Motion;
 Opacity "opacity" opacity:f64,"number",Motion;
 Volume "volume" volume:f64,"number",Audio;
 FadeIn "fadeIn" fade_in:i64,"integer",Any;
 FadeOut "fadeOut" fade_out:i64,"integer",Any;
 Text "text" text:String,"string",Letters;
 Font "font" font:String,"string",Review;
 Finish "finish" finish:Option<crate::letters::Finish>,"object",Review;
 Tail "inkTail" ink_tail:Option<[f32;3]>,"array",Review;
 Size "size" size:f64,"number",Letters;
 Width "width" width:f64,"number",Letters;
 Color "color" color:String,"string",Letters;
 Bold "bold" bold:bool,"boolean",Letters;
 Outline "outline" outline:i64,"integer",Letters;
 Shadow "shadow" shadow:bool,"boolean",Letters;
 Align "align" align:String,"string",Letters;
 Backdrop "backdrop" backdrop:bool,"boolean",Letters;
 Param "param" param:String,"string",Review;
 Original "original" original:String,"string",Review;
 Rect "rect" rect:[f64;4],"array",Local;
 Repair "repair" repair:String,"string",Review;
 Fill "fill" fill:String,"string",Review;
 Pins "pins" pins:Vec<(i64,[f64;4])>,"array",Local;
 Coverage "coverage" coverage:Vec<[i64;2]>,"array",Local;
 Mask "mask" mask:String,"string",Review;
 Matte "matte" matte:Option<Matte>,"object",Local;
 Raw "rawMotion" raw_motion:bool,"boolean",Review;
 Spill "spill" spill:f64,"number",Local;
 AlphaBias "alphaBias" alpha_bias:f64,"number",Local;
 Tilt "tilt" tilt:f64,"number",Review;
 Halo "halo" halo:f64,"number",Review;
 Switch "cleanSwitch" clean_switch:Option<i64>,"integer",Local;
 Ink "inkColor" ink_color:String,"string",Review;
 KeyColor "keyColor" key_color:String,"string",Review;
 Tolerance "tolerance" tolerance:f64,"number",Review;
 Brightness "brightness" brightness:f64,"number",Image;
 Contrast "contrast" contrast:f64,"number",Image;
 Saturation "saturation" saturation:f64,"number",Image;
}
pub fn reviewable(k: &str) -> bool {
    matches!(k, "dx" | "dy" | "pivot" | "replacement")
        || target(k).is_some_and(|x| x != Target::Local)
}

/// Scoped sessions can touch only visual properties on wholly contained clips.
pub const RANGE_FIELDS: &str = "text font color size shadow width bold outline backdrop align x y dx dy pivot angle opacity scale brightness contrast saturation";

pub fn schema(assistant: bool, p: &Project) -> Value {
    let mut props = json!({});
    for &(k, kind, scope) in FIELDS {
        if scope == Target::Local
            || (assistant
                && (!scope.assistant()
                    || matches!(k, "x" | "y")
                    || matches!(scope, Target::Audio | Target::Image)
                        && !p.clips.iter().any(|c| scope.supports(c))))
        {
            continue;
        }
        props[k] = json!({"type":kind});
    }
    if !assistant
        && p.clips
            .iter()
            .any(|c| c.slot.as_ref().is_some_and(|s| s.role == "mark"))
    {
        props["replacement"] = json!({"type":"string","description":
            "An imported still image asset ID for a graphic mark. An empty string restores original artwork. Whole layer, no keyframes."});
    }
    if !assistant && p.clips.iter().any(|c| c.kind == "cutout") {
        props["pivot"] = json!({"type":"string","enum":["subject"],"description":"Keep tracked subject centre fixed during rotation or scaling at t, then apply dx dy."});
    }
    for delta in ["dx", "dy"] {
        props[delta] = json!({"type":"number"})
    }
    props
}

impl Change {
    pub fn scalar(k: &str, v: f64) -> Result<Self> {
        ensure!(v.is_finite(), "需要有限数值");
        Ok(match k {
            "x" => Self::X(v),
            "y" => Self::Y(v),
            "angle" => Self::Angle(v),
            "scale" => Self::Scale(v),
            "opacity" => Self::Opacity(v),
            "volume" => Self::Volume(v),
            _ => anyhow::bail!("不能设为关键帧 · {k}"),
        })
    }
    fn number(&self) -> Option<f64> {
        match self {
            Self::X(v)
            | Self::Y(v)
            | Self::Scale(v)
            | Self::Angle(v)
            | Self::Volume(v)
            | Self::Opacity(v) => Some(*v),
            _ => None,
        }
    }
    fn validate(&self, c: &Clip) -> Result<()> {
        let k = self.name();
        ensure!(
            !((c.type_track.is_some() || c.plane.is_some())
                && matches!(k, "rect" | "tilt" | "pins" | "coverage")
                || c.rig.is_some() && matches!(k, "mask" | "rect" | "matte" | "coverage" | "pins")),
            "请通过参考帧修改运动蒙版"
        );
        Ok(())
    }
}

pub type Curves = std::collections::BTreeMap<String, Vec<(i64, f64)>>;
/// Commit a family of numeric controls in one edit. Each channel replaces
/// only the keys between its first and last projected source controls.
pub(crate) fn curves(c: &mut Clip, edits: Curves) -> Result<()> {
    use std::collections::BTreeMap;
    let mut change = vec![];
    ensure!(!edits.is_empty(), "请选择关键帧属性");
    for (k, points) in edits {
        ensure!(
            target(&k).is_some_and(|v| v.supports(c)),
            "此图层不支持关键帧 {k}"
        );
        ensure!(
            !points.is_empty() && points.windows(2).all(|a| a[0].0 < a[1].0),
            "关键帧须按时间排序且不重复"
        );
        let mut local = BTreeMap::<i64, f64>::new();
        for (t, v) in points {
            Change::scalar(&k, v)?;
            ensure!(c.applies(t), "关键帧不在图层有效时段");
            if let Some(previous) = local.insert(c.local(t), v) {
                ensure!(
                    (previous - v).abs() < 1e-6,
                    "不同关键帧映射到相同源时间。请仅编辑本次经过，或避开定格区间"
                );
            }
        }
        change.push((k, local));
    }
    for (k, local) in change {
        let dst = c.keys.entry(k).or_default();
        let a = dst.partition_point(|p| p.0 < *local.first_key_value().unwrap().0);
        let b = dst.partition_point(|p| p.0 <= *local.last_key_value().unwrap().0);
        dst.splice(a..b, local);
    }
    Ok(())
}

pub struct Patch {
    pub at: i64,
    pub key: bool,
    pub fields: Vec<Change>,
}
impl Patch {
    pub fn parse(
        p: &Project,
        c: &Clip,
        at: i64,
        key: bool,
        values: &Value,
        assistant: bool,
    ) -> Result<Self> {
        let mut fields = vec![];
        for (k, v) in values.as_object().context("需要属性列表")? {
            if assistant
                && (v.is_null()
                    || matches!(k.as_str(), "op" | "id" | "frame" | "shot" | "start" | "end"))
            {
                continue;
            }
            if matches!(k.as_str(), "dx" | "dy" | "pivot") {
                continue;
            }
            let field = Change::parse(k, v)?;
            if let Change::Replacement(id) = &field {
                ensure!(
                    !key && !assistant
                        && c.slot
                            .as_ref()
                            .is_some_and(|s| s.role == "mark" && !s.suppressed),
                    "请指定未移除的图形层，换图作用于整层"
                );
                if !id.is_empty() {
                    let a = p.asset(id).context("请先把替换图片导入工程")?;
                    ensure!(
                        a.kind == "image" && !a.preview,
                        "请选择工程中的原始静态图片"
                    );
                }
            }
            if assistant {
                ensure!(
                    target(field.name()).is_some_and(|x| x.supports(c)),
                    "当前图层不支持属性 {k}"
                )
            }
            field.validate(c)?;
            fields.push(field);
        }
        let delta = |k: &str| {
            values
                .get(k)
                .filter(|v| !v.is_null())
                .map(|x| x.as_f64().context("位移需为数字"))
                .transpose()
        };
        let (dx, dy) = (delta("dx")?, delta("dy")?);
        let transform = fields
            .iter()
            .any(|f| matches!(f, Change::Scale(_) | Change::Angle(_)));
        let pivot = values.get("pivot").filter(|v| !v.is_null());
        ensure!(
            pivot.is_none_or(|v| v == "subject" && transform && c.kind == "cutout"),
            "主体中心仅适用于分离图层的缩放或旋转"
        );
        let center = pivot.is_some() || (assistant && c.kind == "cutout" && transform);
        if dx.is_some() || dy.is_some() || center {
            ensure!(
                !fields
                    .iter()
                    .any(|f| matches!(f, Change::X(_) | Change::Y(_))),
                "不能同时指定绝对坐标和画布位移"
            );
            let mut delta = crate::coords::CanvasPx([dx.unwrap_or(0.), dy.unwrap_or(0.)]);
            if center {
                let value = |k: &str| {
                    fields
                        .iter()
                        .find(|f| f.name() == k)
                        .and_then(Change::number)
                        .unwrap_or_else(|| c.val(k, at))
                };
                let scale = if let Some(a) = &c.camera
                    && fields.iter().any(|f| f.name() == "scale")
                {
                    a.apply("scale", c.position(at), value("scale"))
                } else {
                    value("scale")
                };
                let shift = crate::coords::hold_subject(p, c, at, scale, value("angle"))?;
                delta.0[0] += shift.0[0];
                delta.0[1] += shift.0[1];
            }
            let next = crate::coords::translated(p, c, at, delta)?;
            for (i, k) in ["x", "y"].iter().enumerate() {
                // A canvas axis may map entirely to the other local axis.
                // Do not key the stationary component or expand the write span.
                if (next[i] - c.val(k, at)).abs() > 1e-7 {
                    fields.push(Change::scalar(
                        k,
                        c.base_val(k, at)
                            + (next[i] - c.val(k, at))
                                / c.camera
                                    .as_ref()
                                    .map_or(1., |q| q.apply("scale", c.position(at), 1.)),
                    )?)
                }
            }
        }
        ensure!(!fields.is_empty(), "未指定要修改的属性");
        let patch = Self { at, key, fields };
        if assistant || patch.fields.iter().any(|f| patch.animated(c, f)) {
            ensure!(c.active(at), "关键帧需在片段内");
        }
        Ok(patch)
    }
    fn animated(&self, c: &Clip, f: &Change) -> bool {
        f.number().is_some() && (self.key || c.keys.get(f.name()).is_some_and(|ks| !ks.is_empty()))
    }
    pub fn affected(&self, c: &Clip) -> [i64; 2] {
        if c.warp.as_ref().is_some_and(|w| w.turning()) {
            return [c.start, c.end()];
        }
        let mut span = [c.end(), c.start];
        for f in &self.fields {
            let Some(keys) = c.keys.get(f.name()).filter(|_| self.animated(c, f)) else {
                return [c.start, c.end()];
            };
            let t = c.local(self.at);
            let lo = keys
                .iter()
                .rev()
                .find(|x| x.0 < t)
                .map_or(c.start, |x| c.timeline(x.0) + 1);
            let hi = keys
                .iter()
                .find(|x| x.0 > t)
                .map_or(c.end(), |x| c.timeline(x.0));
            let (lo, hi) = if c.reversed() {
                (
                    keys.iter()
                        .find(|k| k.0 > t)
                        .map_or(c.start, |k| c.timeline(k.0)),
                    keys.iter()
                        .rev()
                        .find(|k| k.0 < t)
                        .map_or(c.end(), |k| c.timeline(k.0) + 1),
                )
            } else {
                (lo, hi)
            };
            span = [span[0].min(lo.max(c.start)), span[1].max(hi.min(c.end()))];
        }
        span
    }
    pub fn apply(mut self, c: &mut Clip) {
        for f in std::mem::take(&mut self.fields) {
            if self.animated(c, &f) {
                c.mark(f.name(), self.at, f.number().unwrap(), false)
            } else {
                if c.kind == "caption" && f.name() == "text" && c.script.is_none() {
                    crate::captiming::script(c);
                }
                if let Change::Text(v) = f {
                    crate::compose::replace(c, v)
                } else {
                    f.assign(c)
                }
            }
        }
    }
}
pub fn toggle(c: &mut Clip, t: i64, clear: bool) -> Result<()> {
    if clear {
        for k in PROPS {
            Change::scalar(k, c.base_val(k, t))?.assign(c)
        }
        c.keys.retain(|name, _| name.starts_with("grade."));
    } else {
        ensure!(c.active(t), "播放头需在片段内");
        let names = if c.kind == "audio" {
            &PROPS[5..]
        } else {
            &PROPS[..5]
        };
        let del = names.iter().any(|n| {
            c.keys
                .get(*n)
                .is_some_and(|k| k.iter().any(|a| a.0 == c.local(t)))
        });
        for n in names {
            c.mark(n, t, c.base_val(n, t), del)
        }
    }
    Ok(())
}
/// A proposal stores final values, including base values under keyframes.
/// Restore those directly, without key insertion or flattening heavy data.
pub(crate) fn restore(
    c: &mut Clip,
    fields: &std::collections::BTreeMap<String, Value>,
) -> Result<bool> {
    if !fields.keys().all(|k| k == "keys" || target(k).is_some()) {
        return Ok(false);
    }
    for (k, v) in fields {
        if k == "keys" {
            c.keys = serde_json::from_value(v.clone())?
        } else {
            Change::parse(k, v)?.assign(c)
        }
    }
    Ok(true)
}
