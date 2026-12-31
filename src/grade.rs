//! Authored signal interpretation, grading and delivery. A grade only carries
//! user decisions. Measurement, transform compilation and device caches live
//! outside the document. All key times are native source frame coordinates.
use crate::{
    action::{Address, Effect, Span},
    model::*,
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::Arc};

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Signal {
    pub depth: u8,
    pub format: String,
    pub range: String,
    pub matrix: String,
    pub primaries: String,
    pub transfer: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub chroma: String,
}
impl Signal {
    pub fn probe(v: &Value) -> Self {
        let s = |n: &str| v[n].as_str().unwrap_or("").to_owned();
        let format = s("pix_fmt");
        let depth = s("bits_per_raw_sample")
            .parse::<u8>()
            .ok()
            .filter(|v| *v > 0)
            .unwrap_or_else(|| {
                if format.contains("64") || format.contains("48") || format.contains("16") {
                    16
                } else if format.contains("12") {
                    12
                } else if format.contains("10") {
                    10
                } else {
                    8
                }
            });
        Self {
            format,
            depth,
            range: s("color_range"),
            matrix: s("color_space"),
            primaries: s("color_primaries"),
            transfer: s("color_transfer"),
            chroma: s("chroma_location"),
        }
    }
    pub fn hdr(&self) -> bool {
        matches!(self.transfer.as_str(), "smpte2084" | "arib-std-b67")
    }
    pub(crate) fn chroma_subsampled(&self) -> bool {
        self.format.contains("420")
            || self.format.contains("422")
            || self.format == "nv12"
            || self.format.starts_with("p01")
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Master {
    #[default]
    Legacy,
    Sdr,
    Sdr10,
    Pq,
    Hlg,
}
impl Master {
    pub fn legacy(&self) -> bool {
        *self == Self::Legacy
    }
    pub fn hdr(self) -> bool {
        matches!(self, Self::Pq | Self::Hlg)
    }
    pub fn ten(self) -> bool {
        matches!(self, Self::Sdr10 | Self::Pq | Self::Hlg)
    }
}
impl Project {
    /// A split retains the matte origin. A slipped video must never silently
    /// borrow a mask for a different source instant with the same clip name.
    pub fn grade_source(&self, c: &Clip, t: i64) -> Option<&Clip> {
        let id = &c.grade.as_ref()?.mask;
        if id.is_empty() {
            return None;
        }
        self.clips.iter().find(|m| {
            m.kind == "cutout"
                && m.matte_id() == id
                && m.applies(t)
                && (c.kind == "adjustment"
                    || m.asset == c.asset && (m.position(t) - c.position(t)).abs() < 0.001)
        })
    }
    pub fn managed(&self) -> bool {
        !self.master.legacy()
            || self
                .clips
                .iter()
                .chain(self.reels.values().flat_map(|r| &r.clips))
                .any(|c| c.grade.is_some() || c.kind == "adjustment")
    }
    pub fn delivery(&self) -> Master {
        if self.master.legacy() && self.managed() {
            Master::Sdr
        } else {
            self.master
        }
    }
}
macro_rules! modes{
 ($name:ident,$first:ident,$($v:ident),+)=>{
 #[derive(Clone,Copy,Debug,Default,PartialEq,Eq,Serialize,Deserialize)]
 #[serde(rename_all="lowercase")]
 #[repr(u8)]
 pub enum $name {#[default]$first,$($v),+}
 }}
modes!(Input, Auto, Bt709, Srgb, Bt2020, Pq, Hlg, P3);
modes!(Range, Auto, Full, Limited);
modes!(Matrix, Auto, Bt601, Bt709, Bt2020);
modes!(
    Blend, Normal, Multiply, Screen, Overlay, Add, Difference, Softlight
);
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Interpret {
    pub input: Input,
    pub matrix: Matrix,
    pub range: Range,
}
impl Interpret {
    pub fn convert(self, s: &Signal, image: bool) -> Input {
        if self.input != Input::Auto {
            return self.input;
        }
        match s.transfer.as_str() {
            "smpte2084" => Input::Pq,
            "arib-std-b67" => Input::Hlg,
            _ if s.primaries == "smpte432" => Input::P3,
            _ if s.primaries == "bt2020" || s.matrix.starts_with("bt2020") => Input::Bt2020,
            "iec61966-2-1" => Input::Srgb,
            _ if image && s.transfer.is_empty() => Input::Srgb,
            _ => Input::Bt709,
        }
    }
    pub(crate) fn coefficients(self, tag: i32, hd: bool) -> i32 {
        match self.matrix {
            Matrix::Bt601 => 5,
            Matrix::Bt709 => 1,
            Matrix::Bt2020 => 9,
            Matrix::Auto => match self.input {
                Input::Bt2020 | Input::Pq | Input::Hlg => 9,
                Input::Bt709 => 1,
                _ => match tag {
                    1 | 4 | 5 | 6 | 7 => tag,
                    9 | 10 => 9,
                    _ if hd => 1,
                    _ => 5,
                },
            },
        }
    }
}
macro_rules! knobs{
 ($($k:ident $n:literal $v:expr,$a:expr,$b:expr;)+)=>{
 #[derive(Clone,Copy,Debug,PartialEq,Eq,PartialOrd,Ord,Serialize,Deserialize)]
 pub enum Knob{$(#[serde(rename=$n)] $k,)+}
 impl Knob{
 pub fn name(self)->&'static str{match self{$(Self::$k=>concat!("grade.",$n),)+}}
 pub fn neutral(self)->f32{match self{$(Self::$k=>$v,)+}}
 pub fn valid(self,x:f32)->bool{match self{$(Self::$k=>($a..=$b).contains(&x),)+}}
 }
 pub const CONTROLS:&[Knob]=&[$(Knob::$k),+];
 pub fn schema()->Value{json!({$($n:[$a,$b,$v],)+})}
 }}
knobs! {
 Exposure "exposure" 0.,-6.,6.;
 Temperature "temperature" 0.,-1.,1.;
 Tint "tint" 0.,-1.,1.;
 Shadows "shadows" 0.,-2.,2.;
 Midtones "midtones" 0.,-2.,2.;
 Highlights "highlights" 0.,-3.,3.;
 Contrast "contrast" 1.,0.,2.5;
 Saturation "saturation" 1.,0.,3.;
 Hue "hue" 0.,-180.,180.;
 Skin "skin" 0.,0.,1.;
 Strength "strength" 1.,0.,1.;
 LutMix "lutMix" 1.,0.,1.;
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Grade {
    pub values: BTreeMap<Knob, f32>,
    pub source: Interpret,
    pub blend: Blend,
    pub mask: String,
    pub inverse: bool,
    pub ellipse: Option<[f32; 4]>,
    pub feather: f32,
    pub key: String,
    pub radius: f32,
    pub bypass: bool,
}
impl Grade {
    pub fn at(&self, c: &Clip, t: i64, k: Knob) -> f32 {
        if c.keys.get(k.name()).is_some_and(|ks| !ks.is_empty()) {
            c.val(k.name(), t) as f32
        } else {
            self.values.get(&k).copied().unwrap_or_else(|| k.neutral())
        }
    }
    pub fn animated(&self, c: &Clip, t: i64) -> BTreeMap<Knob, f32> {
        CONTROLS.iter().map(|k| (*k, self.at(c, t, *k))).collect()
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cube {
    pub name: String,
    pub n: usize,
    pub lo: [f32; 3],
    pub hi: [f32; 3],
    pub data: Vec<[f32; 3]>,
}
impl Cube {
    fn check(&self) -> Result<()> {
        ensure!(
            (2..=65).contains(&self.n)
                && self.data.len() == self.n.pow(3)
                && self.name.len() < 400
                && (0..3).all(|i| self.lo[i].abs() <= 100.
                    && self.hi[i].abs() <= 100.
                    && self.lo[i] + 0.00001 < self.hi[i]),
            "3D LUT 数据或输入域无效"
        );
        Ok(())
    }
    pub fn read(path: &std::path::Path) -> Result<Arc<Self>> {
        let path = canonical(path)?;
        ensure!(
            ext(&path) == "cube" && path.metadata()?.len() < 32 << 20,
            "请选择 32 MiB 以内的 .cube"
        );
        let mut lut = Self {
            name: path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string(),
            n: 0,
            lo: [0.; 3],
            hi: [1.; 3],
            data: vec![],
        };
        for line in std::fs::read_to_string(path)?
            .trim_start_matches('\u{feff}')
            .lines()
        {
            let mut parts = line
                .split('#')
                .next()
                .unwrap_or_default()
                .split_whitespace();
            let Some(tag) = parts.next() else { continue };
            let mut triple = |first: Option<&str>| -> Result<[f32; 3]> {
                let mut a = [0f32; 3];
                for (i, x) in a.iter_mut().enumerate() {
                    *x = (if i == 0 && first.is_some() {
                        first
                    } else {
                        parts.next()
                    })
                    .context("缺少 LUT 坐标")?
                    .parse()?;
                    ensure!(x.is_finite() && x.abs() <= 100., "LUT 超出范围");
                }
                Ok(a)
            };
            match tag {
                "TITLE" => {}
                "DOMAIN_MIN" => lut.lo = triple(None)?,
                "DOMAIN_MAX" => lut.hi = triple(None)?,
                "LUT_3D_SIZE" => lut.n = parts.next().context("缺少 3D 边长")?.parse()?,
                "LUT_3D_INPUT_RANGE" => {
                    lut.lo.fill(parts.next().context("下限")?.parse()?);
                    lut.hi.fill(parts.next().context("上限")?.parse()?)
                }
                "LUT_1D_SIZE" => bail!("仅支持 3D .cube，不能包含一维整形器"),
                _ => {
                    ensure!(lut.data.len() < 65usize.pow(3), "支持最大 65³ 的 3D LUT");
                    lut.data.push(triple(Some(tag))?);
                }
            }
        }
        lut.check()?;
        Ok(Arc::new(lut))
    }
}
impl Clip {
    pub fn interpretation(&self) -> Interpret {
        self.grade
            .as_ref()
            .map_or_else(Default::default, |g| g.source)
    }
    pub fn mask_link(&self, id: &str) -> bool {
        !id.is_empty() && self.grade.as_ref().is_some_and(|g| g.mask == id)
    }
    pub fn check_grade(&self) -> Result<()> {
        if let Some(g) = &self.grade {
            ensure!(
                self.visual() || self.nested() || self.kind == "adjustment",
                "调色需要画面或调整图层"
            );
            ensure!(
                g.mask.len() < 200
                    && (g.key.is_empty()
                        || g.key.len() == 7
                            && g.key.starts_with('#')
                            && g.key.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit))
                    && (0.0..=1.).contains(&g.feather)
                    && (0.0..=1.).contains(&g.radius)
                    && g.ellipse.is_none_or(|r| valid_rect(r.map(f64::from))),
                "颜色选择范围无效"
            );
            for k in CONTROLS {
                ensure!(
                    g.values.get(k).is_none_or(|v| k.valid(*v))
                        && self.keys.get(k.name()).is_none_or(|v| v
                            .windows(2)
                            .all(|w| w[0].0 < w[1].0)
                            && v.iter()
                                .all(|(t, a)| t.unsigned_abs() < 100000000 && k.valid(*a as f32))),
                    "{} 超出范围",
                    k.name()
                )
            }
        }
        if let Some(l) = &self.cube {
            ensure!(self.grade.is_some(), "LUT 需要调色图层");
            l.check()?
        }
        Ok(())
    }
    pub fn grade_info(&self, t: i64) -> Value {
        let g = self.grade.clone().unwrap_or_default();
        json!({"settings":g,"values":g.animated(self,t),"lut":self.cube.as_ref().map(|x|&x.name)})
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Change {
    pub values: BTreeMap<Knob, f32>,
    pub keyframe: bool,
    pub drop_keys: Vec<Knob>,
    pub clear_keys: bool,
    pub source: Option<Interpret>,
    pub blend: Option<Blend>,
    pub mask: Option<String>,
    pub inverse: Option<bool>,
    pub ellipse: Option<[f32; 4]>,
    pub clear_ellipse: bool,
    pub feather: Option<f32>,
    pub key: Option<String>,
    pub sample: Option<[f64; 2]>,
    pub radius: Option<f32>,
    pub bypass: Option<bool>,
    pub reset: bool,
    pub remove_lut: bool,
    pub balance: bool,
    pub reference: Option<i64>,
    #[serde(skip)]
    pub cube: Option<Arc<Cube>>,
}
pub const HELP: &str = "grade: id,t,change {values:{exposure:EV,...},keyframe?,dropKeys?:[knob],clearKeys?,balance?,reference?:timelineFrame,blend?:normal|multiply|screen|overlay|add|difference|softlight,mask?:cutoutId or empty,inverse?,ellipse?:[x,y,w,h] normalized,clearEllipse?,feather?:0..1,key?:#RRGGBB or empty,sample?:[u,v] local input position,radius?:0..1,bypass?,reset?,removeLut?,source?:{input:auto|bt709|srgb|bt2020|pq|hlg|p3,matrix:auto|bt601|bt709|bt2020,range:auto|full|limited}}. adjustment: start,end,t?,change. master: profile legacy|sdr|sdr10|pq|hlg. Ranges [min,max,default].";
impl Change {
    pub fn apply(mut self, p: &mut Project, id: String, t: i64) -> Result<Effect> {
        let idx = p
            .clips
            .iter()
            .position(|c| c.id == id)
            .context("找不到要调色的图层")?;
        let c = &p.clips[idx];
        ensure!(
            c.visual() || c.nested() || c.kind == "adjustment",
            "请选择画面或调整层"
        );
        if self.keyframe || !self.drop_keys.is_empty() || self.reference.is_some() || self.balance {
            ensure!(c.applies(t), "播放头不在所选画面内")
        }
        if let Some(mask) = self.mask.as_ref().filter(|x| !x.is_empty()) {
            let m = p.clip(mask)?;
            ensure!(
                m.kind == "cutout"
                    && m.id != c.id
                    && (c.kind == "adjustment" || c.asset == m.asset && c.kind != "cutout"),
                "请选择同一素材上另外的主体轮廓"
            );
            self.mask = Some(m.matte_id().to_owned())
        }
        if let Some(uv) = self.sample {
            ensure!(self.key.is_none(), "取色和指定颜色请选择一种");
            self.key = Some(crate::render::Renderer::default().pick_color(p, c, t, uv)?)
        }
        if self.reference.is_some() || self.balance {
            let values = crate::render::balance(p, c, t, self.reference)?;
            for (k, v) in values {
                self.values.entry(k).or_insert(v);
            }
        }
        let mut out = Effect::new("grade", id);
        out.before.push(Address::of(p, c));
        let c = &mut p.clips[idx];
        if self.reset {
            c.keys.retain(|k, _| !k.starts_with("grade."));
            c.cube = None;
            c.grade = None;
        } else {
            if self.remove_lut {
                c.cube = None
            }
            if self.cube.is_some() {
                c.cube = self.cube.take()
            }
            let mut g = c.grade.take().unwrap_or_else(|| Grade {
                feather: 0.23,
                radius: 0.22,
                ..Default::default()
            });
            macro_rules! take{($($k:ident),*)=>{$(if let Some(v)=self.$k{g.$k=v;})*}}
            take!(blend, source, mask, inverse, feather, key, radius, bypass);
            if self.clear_ellipse || self.ellipse.is_some() {
                g.ellipse = self.ellipse
            }
            if g.key.is_empty() && g.ellipse.is_none() && g.mask.is_empty() {
                g.inverse = false
            }
            if self.clear_keys {
                g.values = g.animated(c, t);
                c.keys.retain(|k, _| !k.starts_with("grade."))
            }
            for k in self.drop_keys {
                let v = g.at(c, t, k);
                c.mark(k.name(), t, 0., true);
                if c.keys[k.name()].is_empty() {
                    g.values.insert(k, v);
                    c.keys.remove(k.name());
                }
            }
            for (k, v) in self.values {
                ensure!(k.valid(v), "{} 超出范围", k.name());
                if self.keyframe || c.keys.get(k.name()).is_some_and(|v| !v.is_empty()) {
                    ensure!(c.active(t), "关键帧不在图层内");
                    c.mark(k.name(), t, v as f64, false)
                } else {
                    g.values.insert(k, v);
                }
            }
            c.grade = Some(g);
        }
        c.check_grade()?;
        out.fields.push("grade".into());
        out.after.push(Address::of(p, &p.clips[idx]));
        Ok(out)
    }
}
pub fn adjustment(p: &mut Project, span: Span, t: i64, change: Change) -> Result<Effect> {
    if change.sample.is_some() || change.keyframe || change.balance || change.reference.is_some() {
        ensure!(
            (span.0..span.1).contains(&t),
            "取色、匹配和关键帧需要指定调整层范围内的帧"
        );
    }
    ensure!(span.1 <= p.duration(), "调整层不能超出工程");
    let track = p
        .clips
        .iter()
        .filter(|v| span.intersect(Span::clip(v)).is_some() && v.kind != "audio")
        .map(|c| c.track + 1)
        .max()
        .unwrap_or(1);
    let id = p.push(Clip {
        kind: "adjustment".into(),
        track,
        start: span.0,
        len: span.1 - span.0,
        x: p.width as f64 / 2.,
        y: p.height as f64 / 2.,
        ..Default::default()
    });
    change.apply(p, id.clone(), t)?;
    Ok(Effect::created(p, "adjustment", id))
}
/// Display scopes use the buffer that actually reached the monitor transform.
/// A stratified grid limits the scan to ~300k pixels during playback.
/// [160x80 luma density, 3x128 RGB histogram]; bottom bin = digital black.
pub fn scopes(img: &image::RgbaImage) -> Vec<u8> {
    let (w, h) = img.dimensions();
    let mut bins = [0u32; 160 * 80 + 3 * 128];
    let step = ((w * h) as f32 / 300000.).sqrt().ceil().max(1.) as usize;
    for (j, row) in img
        .as_raw()
        .chunks_exact(w as usize * 4)
        .enumerate()
        .step_by(step)
    {
        for (i, px) in row
            .chunks_exact(4)
            .enumerate()
            .skip((j / step) % step)
            .step_by(step)
        {
            let y = (54 * px[0] as usize + 183 * px[1] as usize + 19 * px[2] as usize) >> 8;
            bins[(79 - y * 80 / 256) * 160 + i * 160 / w as usize] += 1;
            for k in 0..3 {
                bins[160 * 80 + 128 * k + px[k] as usize / 2] += 1
            }
        }
    }
    let ceiling = (*bins[160 * 80..].iter().max().unwrap()).max(1) as f32;
    bins.iter()
        .enumerate()
        .map(|(i, &v)| {
            if i < 160 * 80 {
                (v as f32).sqrt().mul_add(31., 0.) as u8
            } else {
                (255. * (v as f32 / ceiling).sqrt()) as u8
            }
        })
        .collect()
}
pub fn status(p: &Project, t: i64) -> Result<Value> {
    ensure!(t >= 0 && t < p.duration(), "播放头超出工程");
    let rows: Vec<_> = p
        .clips
        .iter()
        .filter(|c| c.active(t) && (c.visual() || c.nested() || c.kind == "adjustment"))
        .map(|c| {
            let sig = p.asset(&c.asset).ok().and_then(|a| a.signal.as_ref());
            let matte = p.grade_source(c, t);
            let active_mask = c
                .grade
                .as_ref()
                .is_none_or(|g| g.mask.is_empty() || matte.is_some());
            json!({
                "id":c.id,"track":c.track,"timing":[c.start,c.end()],
                "active":c.applies(t)&&!c.hidden,"maskAvailable":active_mask,
                "maskLayer":matte.map(|m|&m.id),"signal":sig,
                "interpretation":sig.map(|s|c.interpretation().convert(s,c.kind=="image")),
                "grade":c.grade_info(t)
            })
        })
        .collect();
    let img = crate::render::Renderer::default().frame(p, t, false)?;
    let mut bins = [0u64; 256];
    let mut clipped = [0u64; 2];
    for px in img.as_raw().chunks_exact(4) {
        let y = (54 * px[0] as usize + 183 * px[1] as usize + 19 * px[2] as usize) >> 8;
        bins[y] += 1;
        clipped[0] += px[..3].contains(&0) as u64;
        clipped[1] += px[..3].contains(&255) as u64;
    }
    let n = (img.width() * img.height()) as u64;
    let percentiles = [1, 10, 50, 90, 99].map(|q| {
        let mut count = 0;
        bins.iter()
            .position(|b| {
                count += b;
                count * 100 >= q * n
            })
            .unwrap_or(255)
    });
    Ok(
        json!({"frame":t,"output":p.delivery(),"layers":rows,"monitor":{"encoding":if p.managed(){"sRGB"}else{"legacy"},"lumaP01P10P50P90P99":percentiles,"touchBlackOrWhite":clipped.map(|v|v as f64/n as f64)}}),
    )
}
