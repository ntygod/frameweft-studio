//! Versioned project document. Half-open frame intervals. Clip-local key positions
//! are in untrimmed time. Media paths become absolute only in memory.
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

pub type Map = BTreeMap<String, String>;
pub fn uid() -> String {
    // Concurrent CLI workers can reach the same clock tick and counter.
    static N: AtomicU64 = AtomicU64::new(0);
    format!(
        "{:x}{:08x}{:x}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_micros(),
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    )
}
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Asset {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub digest: String,
    #[serde(skip)]
    pub preview: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signal: Option<crate::grade::Signal>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "audioOffset"
    )]
    pub audio_offset: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "audioDuration"
    )]
    pub audio_duration: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "displayRotation"
    )]
    pub display_rotation: Option<i64>,
    pub id: String,
    pub path: PathBuf,
    pub name: String,
    pub kind: String,
    pub seconds: f64,
    pub w: u32,
    pub h: u32,
    pub audio: bool,
    pub rate: f64,
}
impl Asset {
    /// The track can start late or end before the last picture. Silence
    /// *inside* this interval belongs to the recording and stays silent.
    pub(crate) fn audio_span(&self) -> (i64, i64) {
        let offset = self.audio_offset.unwrap_or_default();
        let end = self
            .audio_duration
            .map_or(self.seconds, |n| offset + n)
            .min(self.seconds);
        (
            (offset.max(0.) * 48000.).round() as i64,
            (end.max(0.) * 48000.).round() as i64,
        )
    }
}
/// Binary scan lines, [y, left, right). Kept inside the project so reopening,
/// rendering or using the CLI on another computer never needs the original model.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Matte {
    pub w: u32,
    pub h: u32,
    pub runs: Vec<[u32; 3]>,
}
impl Matte {
    pub(crate) fn valid(&self) -> bool {
        (1..=1024).contains(&self.w)
            && (1..=1024).contains(&self.h)
            && (1..=65000).contains(&self.runs.len())
            && self
                .runs
                .iter()
                .all(|&[y, l, r]| y < self.h && l < r && r <= self.w)
            && self
                .runs
                .windows(2)
                .all(|r| r[0][0] < r[1][0] || (r[0][0] == r[1][0] && r[0][2] <= r[1][1]))
    }
    pub fn raster(&self, w: u32, h: u32) -> image::GrayImage {
        let mut data = image::GrayImage::new(self.w, self.h);
        for &[y, l, r] in &self.runs {
            let row = y * self.w;
            data.as_mut()[(row + l) as usize..(row + r) as usize].fill(255)
        }
        image::imageops::resize(&data, w, h, image::imageops::FilterType::Triangle)
    }
}
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Clip {
    /// A frame projection for a nested sampler only. Never stored on authored clips.
    #[serde(skip)]
    pub subframe: Option<(i64, f64, f64, bool, crate::retime::Sampling)>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reel: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub placed: Option<Arc<crate::reuse::Placement>>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub swaps: BTreeMap<String, crate::compound::Override>,
    pub id: String,
    /// An explicit identity shared across confirmed appearances. An unlinked
    /// appearance uses its clip ID and needs no extra document field.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub object_id: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub exclusions: Vec<crate::objects::Exclusion>,
    pub kind: String,
    pub asset: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub manual_only: bool,
    pub track: i64,
    pub start: i64,
    pub len: i64,
    pub offset: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warp: Option<std::sync::Arc<crate::retime::Curve>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub binding: Option<crate::retime::Binding>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub group: String,
    pub hidden: bool,
    pub muted: bool,
    pub x: f64,
    pub y: f64,
    pub scale: f64,
    pub opacity: f64,
    pub angle: f64,
    pub volume: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strip: Option<std::sync::Arc<crate::mixer::Strip>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alignment: Option<std::sync::Arc<crate::mixer::Alignment>>,
    pub fade_in: i64,
    pub fade_out: i64,
    /// Phase inside the authored fades after splitting an editable title.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fade_trim: Option<[i64; 2]>,
    #[serde(skip_serializing_if = "zero_mix")]
    pub mix_out: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cue: Option<Arc<crate::cue::Cue>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub camera: Option<Arc<crate::framing::Camera>>,
    pub keys: BTreeMap<String, Vec<(i64, f64)>>,
    pub text: String,
    pub font: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finish: Option<crate::letters::Finish>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub typeset: Option<std::sync::Arc<crate::compose::Typeset>>,
    /// Source-space displacement and penumbra, independent of the new style.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ink_tail: Option<[f32; 3]>,
    /// Original stroke coverage in the local, rectified title box. No RGB.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ink_support: Option<Arc<Matte>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shield: Option<Arc<crate::shield::Shield>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub catalog: Option<std::sync::Arc<crate::text_index::Catalog>>,
    pub size: f64,
    pub width: f64,
    pub color: String,
    pub bold: bool,
    pub outline: i64,
    pub shadow: bool,
    pub align: String,
    pub backdrop: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slot: Option<Box<crate::template::Slot>>,
    pub param: String,
    pub parent: String,
    pub original: String,
    pub rect: [f64; 4],
    pub repair: String,
    pub fill: String,
    pub motion: Vec<(i64, [f64; 4])>,
    pub pins: Vec<(i64, [f64; 4])>,
    pub coverage: Vec<[i64; 2]>,
    pub mask: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matte: Option<Matte>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rig: Option<std::sync::Arc<crate::motion::Rig>>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub raw_motion: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lift: Option<crate::lift::Lift>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub origin: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub matte_origin: String,
    #[serde(skip_serializing_if = "default_spill")]
    pub spill: f64,
    #[serde(skip_serializing_if = "default_bias")]
    pub alpha_bias: f64,
    pub tilt: f64,
    pub halo: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clean_frame: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clean_other: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clean_switch: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub type_track: Option<std::sync::Arc<Vec<crate::inscription::WordPose>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plane: Option<std::sync::Arc<crate::plane::Plane>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub touch: Option<std::sync::Arc<crate::touch::Stack>>,
    pub ink_color: String,
    pub key_color: String,
    pub tolerance: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grade: Option<crate::grade::Grade>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cube: Option<std::sync::Arc<crate::grade::Cube>>,
    pub brightness: f64,
    pub contrast: f64,
    pub saturation: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script: Option<std::sync::Arc<crate::captiming::Script>>,
}
fn zero_mix(v: &i64) -> bool {
    *v == 0
}
fn no_language(v: &std::sync::Arc<crate::multilingual::Preferences>) -> bool {
    v.empty()
}
fn default_spill(v: &f64) -> bool {
    *v == 1.
}
fn default_bias(v: &f64) -> bool {
    *v == 0.
}
impl Default for Clip {
    fn default() -> Self {
        Self {
            id: uid(),
            object_id: String::new(),
            exclusions: vec![],
            kind: "text".into(),
            asset: String::new(),
            track: 2,
            start: 0,
            len: 90,
            offset: 0,
            reel: String::new(),
            placed: None,
            swaps: Default::default(),
            subframe: None,
            manual_only: false,
            warp: None,
            binding: None,
            group: String::new(),
            hidden: false,
            muted: false,
            x: 0.,
            y: 0.,
            scale: 1.,
            opacity: 1.,
            angle: 0.,
            volume: 1.,
            fade_in: 0,
            fade_out: 0,
            fade_trim: None,
            mix_out: 0,
            strip: None,
            alignment: None,
            keys: BTreeMap::new(),
            text: String::new(),
            font: "Microsoft YaHei UI".into(),
            finish: None,
            typeset: None,
            cue: None,
            camera: None,
            ink_tail: None,
            ink_support: None,
            shield: None,
            catalog: None,
            size: 64.,
            width: 800.,
            color: "#ffffff".into(),
            bold: true,
            outline: 0,
            shadow: false,
            align: "center".into(),
            backdrop: false,
            slot: None,
            param: String::new(),
            parent: String::new(),
            original: String::new(),
            rect: [0., 0., 1., 1.],
            repair: "surface".into(),
            fill: "#202020".into(),
            motion: vec![],
            pins: vec![],
            coverage: vec![],
            mask: "rect".into(),
            matte: None,
            rig: None,
            raw_motion: false,
            lift: None,
            origin: String::new(),
            matte_origin: String::new(),
            spill: 1.,
            alpha_bias: 0.,
            tilt: 0.,
            halo: 3.,
            clean_frame: None,
            clean_other: None,
            clean_switch: None,
            type_track: None,
            plane: None,
            touch: None,
            ink_color: "#ffffff".into(),
            key_color: "#00ff00".into(),
            tolerance: 75.,
            grade: None,
            cube: None,
            brightness: 0.,
            contrast: 1.,
            script: None,
            saturation: 1.,
        }
    }
}
pub const PROPS: [&str; 6] = ["x", "y", "scale", "angle", "opacity", "volume"];
pub use frameweft_core::geometry::{bracket, mix, valid_rect};
impl Clip {
    pub fn end(&self) -> i64 {
        self.start + self.len
    }
    pub fn active(&self, t: i64) -> bool {
        t >= self.start
            && t < self.end()
            && self.binding.as_ref().is_none_or(|b| {
                if self.warp.is_none() {
                    return true;
                }
                let f = self.position(t) - b.bias;
                f >= b.first - 1e-7 && f < b.last - 1e-7
            })
    }
    pub fn visual(&self) -> bool {
        matches!(self.kind.as_str(), "image" | "video" | "cutout")
    }
    pub fn decal(&self) -> Option<&str> {
        self.plane
            .as_deref()
            .map(|p| p.decal.as_str())
            .filter(|v| !v.is_empty())
    }
    pub fn matte_id(&self) -> &str {
        if self.matte_origin.is_empty() {
            &self.id
        } else {
            &self.matte_origin
        }
    }
    pub(crate) fn media_inputs(&self) -> impl Iterator<Item = &str> {
        self.picture_inputs()
            .chain(self.plane.iter().flat_map(|a| {
                a.artwork.iter().filter(|i| !i.visible()).filter_map(|i| i.asset())
            }))
            .chain(self.alignment.iter().map(|s| s.asset.as_str()))
    }
    pub(crate) fn picture_inputs(&self) -> impl Iterator<Item = &str> {
        [
            Some(self.asset.as_str()),
            self.slot.as_ref().map(|s| s.replacement.as_str()),
            self.decal(),
            self.lift.as_ref().map(|s| s.replace.as_str()),
        ]
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
        .chain(self.plane.iter().flat_map(|a| {
            a.artwork.iter().filter(|i| i.visible()).filter_map(|i| i.asset())
        }))
        .chain(self.swaps.values().filter_map(|v| v.asset.as_deref()))
        .chain(self.touch.iter().flat_map(|s| s.donors()))
    }
    pub fn uses_asset(&self, id: &str) -> bool {
        self.media_inputs().any(|s| s == id)
    }
    pub fn lettering(&self) -> bool {
        matches!(self.kind.as_str(), "text" | "patch" | "caption")
    }
    pub fn fade(&self, t: i64) -> f64 {
        let [head, tail] = self.fade_trim.unwrap_or_default();
        let mut alpha = 1.0f64;
        if self.fade_in > 0 {
            alpha = alpha.min((t - self.start + head) as f64 / self.fade_in as f64)
        }
        if self.fade_out > 0 {
            alpha = alpha.min((self.end() - t + tail) as f64 / self.fade_out as f64)
        }
        alpha
    }
    pub fn interpolate_keys<'a, U>(
        &self,
        keys: &'a [(i64, U)],
        t: i64,
    ) -> Option<(&'a U, &'a U, f64)> {
        if keys.is_empty() {
            return None;
        }
        if self.warp.is_none() && self.subframe.is_none() {
            return bracket(keys, self.raw(t));
        }
        let f = self.position(t);
        let i = keys.partition_point(|q| (q.0 as f64) < f);
        let a = &keys[i.saturating_sub(1)];
        let b = &keys[i.min(keys.len() - 1)];
        Some((
            &a.1,
            &b.1,
            ((f - a.0 as f64) / (b.0 - a.0).max(1) as f64).clamp(0., 1.),
        ))
    }
    pub fn val(&self, name: &str, t: i64) -> f64 {
        let v = self.authored_val(name, t);
        if let Some(camera) = &self.camera
            && matches!(name, "x" | "y" | "scale")
        {
            return camera.apply(name, self.position(t), v);
        }
        v
    }
    pub(crate) fn authored_val(&self, name: &str, t: i64) -> f64 {
        let v = self.base_val(name, t);
        if self.cue.is_none() || name == "volume" {
            return v;
        }
        let a = self.cue_at(t);
        match name {
            "x" => v + a.x,
            "y" => v + a.y,
            "scale" => v * a.scale,
            "angle" => v + a.angle,
            "opacity" => v * a.alpha,
            _ => v,
        }
    }
    pub fn base_val(&self, name: &str, t: i64) -> f64 {
        if let Some((a, b, k)) = self
            .keys
            .get(name)
            .and_then(|p| self.interpolate_keys(p, t))
        {
            return mix(*a, *b, k);
        }
        match name {
            "x" => self.x,
            "y" => self.y,
            "scale" => self.scale,
            "angle" => self.angle,
            "volume" => self.volume,
            _ => self.opacity,
        }
    }
    pub fn applies(&self, t: i64) -> bool {
        let f = self.local(t);
        if let Some(a) = &self.plane {
            return self.active(t) && a.at(f).is_some();
        }
        if self.type_track.is_some() {
            return self.active(t) && self.word_hit(t).is_some();
        }
        if let Some(r) = &self.rig {
            return self.active(t) && r.at(f).is_some();
        }
        self.active(t)
            && (!matches!(self.kind.as_str(), "patch" | "cutout")
                || self.coverage.is_empty()
                || self.coverage.iter().any(|[a, b]| *a <= f && f < *b))
    }
    pub fn region(&self, t: i64) -> [f64; 4] {
        let r = self.base_region(t);
        if self.kind == "cutout" && self.touch.is_some() {
            crate::touch::expand(self, t, r)
        } else {
            r
        }
    }
    pub(crate) fn base_region(&self, t: i64) -> [f64; 4] {
        if let Some(h) = self.plane.as_ref().and_then(|a| a.sample(self, t)) {
            return crate::plane::rect(h.q);
        }
        if self.type_track.is_some() {
            return self.word_pose(t).rect;
        }
        if let Some(r) = &self.rig {
            return r.sample(self, t).map_or(self.rect, |h| h.rect);
        }
        if let Some((a, b, k)) = self.interpolate_keys(&self.motion, t) {
            std::array::from_fn(|i| mix(a[i], b[i], k))
        } else {
            self.rect
        }
    }
    pub fn mark(&mut self, name: &str, t: i64, v: f64, remove: bool) {
        let f = self.local(t);
        let k = self.keys.entry(name.into()).or_default();
        match k.binary_search_by_key(&f, |p| p.0) {
            Ok(i) if remove => {
                k.remove(i);
            }
            Ok(i) => k[i].1 = v,
            Err(i) if !remove => k.insert(i, (f, v)),
            _ => {}
        }
    }
}
#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Project {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub reels: crate::compound::Book,
    #[serde(skip)]
    pub trail: Vec<crate::compound::Level>,
    /// Scoped commands cannot count references held outside the local view.
    #[serde(skip)]
    pub(crate) embedded_edit: bool,
    #[serde(skip)]
    pub(crate) duration_floor: i64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub overscan: bool,
    pub schema: u32,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub console: crate::mixer::Console,
    #[serde(default, skip_serializing_if = "crate::grade::Master::legacy")]
    pub master: crate::grade::Master,
    /// Authored project notes, never a conversation log or provider setting.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub guidance: String,
    #[serde(default, skip_serializing_if = "no_language")]
    pub language: std::sync::Arc<crate::multilingual::Preferences>,
    #[serde(
        default,
        rename = "dubLocale",
        skip_serializing_if = "String::is_empty"
    )]
    pub dub_locale: String,
    #[serde(
        default,
        rename = "speechTask",
        skip_serializing_if = "Option::is_none"
    )]
    pub speech_task: Option<std::sync::Arc<crate::listen::Remainder>>,
    pub name: String,
    pub revision: String,
    pub width: u32,
    pub height: u32,
    pub fps: i64,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "frameRate")]
    pub frame_rate: Option<crate::clock::Rate>,
    #[serde(
        default,
        rename = "manualTracks",
        skip_serializing_if = "crate::protect::Tracks::is_empty"
    )]
    pub manual_tracks: crate::protect::Tracks,
    pub tracks: i64,
    pub assets: Vec<Asset>,
    pub clips: Vec<Clip>,
    #[serde(default)]
    pub variants: Vec<Map>,
}
pub fn rgb(hex: &str) -> [u8; 3] {
    let n = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0xffffff);
    [(n >> 16) as u8, (n >> 8) as u8, n as u8]
}
pub fn canonical(path: &Path) -> Result<PathBuf> {
    let input = path.to_string_lossy();
    ensure!(
        !input.starts_with(r"\\") && !input.starts_with("//") && !input.contains("://"),
        "仅支持本机磁盘路径"
    );
    let abs = std::path::absolute(path)?;
    let s = abs.to_string_lossy();
    ensure!(
        !s.starts_with(r"\\") && !s.starts_with("//") && !s.contains("://"),
        "仅支持本机磁盘路径"
    );
    Ok(abs)
}
pub fn atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_file_name(format!(".fw-{}.partial", uid()));
    let mut f = fs::File::create_new(&tmp)?;
    let r = (|| -> Result<()> {
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path).context("替换文件失败，请检查占用或写入权限")?;
        Ok(())
    })();
    if r.is_err() {
        let _ = fs::remove_file(tmp);
    }
    r
}
pub fn text(v: &Value, k: &str) -> Result<String> {
    Ok(v[k]
        .as_str()
        .with_context(|| format!("缺少 {k}"))?
        .to_owned())
}
pub fn num(v: &Value, k: &str, d: i64) -> i64 {
    v[k].as_i64().unwrap_or(d).clamp(-20_000_000, 20_000_000)
}

impl Project {
    pub fn rate(&self) -> crate::clock::Rate {
        self.frame_rate.unwrap_or_else(|| self.fps.into())
    }
    pub fn with_rate(mut self, r: crate::clock::Rate) -> Self {
        self.fps = r.nominal();
        self.frame_rate = (r.den != 1).then_some(r);
        self
    }
    pub fn new(name: &str, w: u32, h: u32, fps: i64) -> Self {
        Self {
            schema: 1,
            reels: Default::default(),
            trail: vec![],
            embedded_edit: false,
            duration_floor: 0,
            overscan: false,
            console: Default::default(),
            master: Default::default(),
            name: name.into(),
            language: Default::default(),
            dub_locale: String::new(),
            speech_task: None,
            guidance: String::new(),
            manual_tracks: Default::default(),
            revision: uid(),
            width: w,
            height: h,
            fps,
            frame_rate: None,
            tracks: 4,
            assets: vec![],
            clips: vec![],
            variants: vec![],
        }
    }
    /// Take the active slices while holding the editor lock. The renderer
    /// never needs to clone inactive text, other tracks' keys or version tables.
    pub fn frame_view(&self, t: i64) -> Self {
        let clips = self
            .clips
            .iter()
            .filter(|c| {
                c.active(t)
                    && c.kind != "audio"
                    && (!c.hidden
                        || (c.kind == "cutout"
                            && self.clips.iter().any(|v| {
                                v.mask_link(c.matte_id())
                                    || v.touch.as_ref().is_some_and(|s| s.guards(c.matte_id()))
                                    || v.plane
                                        .as_ref()
                                        .and_then(|s| s.mesh.as_ref())
                                        .is_some_and(|q| q.guard == c.matte_id())
                                    || v.lift.as_ref().is_some_and(|l| l.guard == c.matte_id())
                            })))
            })
            .cloned()
            .collect::<Vec<_>>();
        self.view(clips)
    }
    // Project only the audible source material. Recorded takes and version
    // tables must not re-enter transcription or the background estimator.
    pub(crate) fn audio_view(&self, track: i64) -> Project {
        let p = self;
        let mut q = Project::new("", p.width, p.height, p.fps);
        q.frame_rate = p.frame_rate;
        q.tracks = p.tracks;
        q.console = p.console.clone();
        q.reels = p.reels.clone();
        q.duration_floor = p.duration_floor;
        q.dub_locale = p.dub_locale.clone();
        q.language = p.language.clone();
        let assets: std::collections::HashMap<_, _> =
            p.assets.iter().map(|a| (a.id.as_str(), a)).collect();
        let mut needed = std::collections::HashSet::new();
        for c in &p.clips {
            if c.nested() && !c.muted && (track < 0 || c.track == track) {
                q.clips.push(c.clone());
                for a in &p.assets {
                    if needed.insert(a.id.as_str()) {
                        q.assets.push(a.clone())
                    }
                }
                continue;
            }
            if c.muted || c.kind == "cutout" || c.asset.is_empty() || track >= 0 && c.track != track
            {
                continue;
            }
            if let Some(&src) = assets.get(c.asset.as_str())
                && (src.audio || c.alignment.is_some())
            {
                if let Some(sync) = &c.alignment
                    && let Some(&rec) = assets.get(sync.asset.as_str())
                    && needed.insert(rec.id.as_str())
                {
                    q.assets.push(rec.clone())
                }
                if needed.insert(src.id.as_str()) {
                    q.assets.push(src.clone());
                }
                q.clips.push(c.clone());
            }
        }
        q
    }

    pub fn layer_view(&self, id: &str) -> Self {
        self.view(
            self.clips
                .iter()
                .filter(|c| c.id == id || c.parent == id)
                .cloned()
                .collect(),
        )
    }
    fn view(&self, clips: Vec<Clip>) -> Self {
        let assets = self
            .assets
            .iter()
            .filter(|a| clips.iter().any(|c| c.nested() || c.uses_asset(&a.id)))
            .cloned()
            .collect();
        Self {
            schema: self.schema,
            reels: if clips.iter().any(Clip::nested) {
                self.reels.clone()
            } else {
                Default::default()
            },
            trail: vec![],
            embedded_edit: false,
            duration_floor: self.duration_floor,
            overscan: self.overscan,
            console: self.console.clone(),
            master: self.delivery(),
            speech_task: None,
            name: String::new(),
            language: Default::default(),
            dub_locale: String::new(),
            guidance: String::new(),
            manual_tracks: Default::default(),
            revision: self.revision.clone(),
            width: self.width,
            height: self.height,
            fps: self.fps,
            frame_rate: self.frame_rate,
            tracks: self.tracks,
            assets,
            clips,
            variants: vec![],
        }
    }
    pub fn duration(&self) -> i64 {
        self.clips
            .iter()
            .map(Clip::end)
            .max()
            .unwrap_or(0)
            .max(self.duration_floor)
    }
    pub fn clip(&self, id: &str) -> Result<&Clip> {
        self.clips
            .iter()
            .find(|c| c.id == id)
            .context("请先选中片段")
    }
    pub fn asset(&self, id: &str) -> Result<&Asset> {
        self.assets
            .iter()
            .find(|a| a.id == id)
            .context("未找到关联素材")
    }
    pub fn frames(&self, a: &Asset) -> i64 {
        if a.kind == "image" {
            self.rate().frames(5)
        } else {
            ((a.seconds * self.rate().hz() - 0.00012).ceil() as i64).max(1)
        }
    }
    pub fn place(&mut self, aid: &str, t: i64, track: i64) -> Result<String> {
        let a = self.asset(aid)?;
        let c = Clip {
            asset: aid.into(),
            kind: a.kind.clone(),
            len: self.frames(a),
            start: t,
            track,
            x: self.width as f64 / 2.,
            y: self.height as f64 / 2.,
            ..Default::default()
        };
        Ok(self.push(c))
    }
    /// When deriving a layer, keep its timeline bar directly selectable.
    /// Explicit track placement and user drag operations still allow overlap.
    pub fn free_track(&self, first: i64, start: i64, end: i64) -> i64 {
        (first..64)
            .find(|n| {
                !self
                    .clips
                    .iter()
                    .any(|c| c.track == *n && c.start < end && c.end() > start)
            })
            .unwrap_or(first)
    }
    pub fn push(&mut self, mut c: Clip) -> String {
        if c.kind == "patch"
            && c.warp.is_none()
            && let Ok(parent) = self.clip(&c.parent)
        {
            c.inherit_clock(parent);
        }
        self.tracks = self.tracks.max(c.track.saturating_add(1));
        let id = c.id.clone();
        self.clips.push(c);
        id
    }
    pub fn title(&self, kind: &str, value: &str, t: i64, len: i64) -> Clip {
        let cap = kind == "caption";
        let h = self.height as f64;
        Clip {
            kind: kind.into(),
            text: value.into(),
            typeset: Some(Default::default()),
            start: t,
            len,
            track: if cap { 3 } else { 2 },
            size: (h * if cap { 0.05 } else { 0.09 }).max(4.).round(),
            width: self.width as f64 * 0.86,
            backdrop: cap,
            x: self.width as f64 / 2.,
            y: h * if cap { 0.89 } else { 0.5 },
            shadow: !cap,
            ..Default::default()
        }
    }
    pub fn check(&self) -> Result<()> {
        if !self.trail.is_empty() {
            return self.clone().home()?.check();
        }
        self.check_reels()?;
        self.check_scope()
    }
    pub(crate) fn check_scope(&self) -> Result<()> {
        crate::mixer::validate(self)?;
        ensure!(
            self.guidance.chars().count() <= 2000,
            "工程要求最多 2000 个字"
        );
        ensure!(self.schema == 1, "工程版本不兼容");
        ensure!(
            (1..=120).contains(&self.fps)
                && self.rate().check().is_ok()
                && self.fps == self.rate().nominal()
                && (1..=64).contains(&self.tracks)
                && [self.width, self.height]
                    .iter()
                    .all(|x| (16..=8192).contains(x) && x % 2 == 0),
            "画布需为 16–8192 偶数宽高，1–120 整数或标准分数帧率，最多 64 轨"
        );
        let mut ids = HashSet::new();
        for a in &self.assets {
            ensure!(
                ids.insert(&a.id)
                    && a.path.is_absolute()
                    && a.seconds >= 0.
                    && a.seconds < 1.0e8
                    && matches!(a.kind.as_str(), "video" | "audio" | "image"),
                "素材无效"
            );
            canonical(&a.path)?;
            ensure!(
                a.kind == "audio" || (a.w > 0 && a.h > 0 && a.w <= 32768 && a.h <= 32768),
                "无效画面尺寸"
            );
        }
        for c in &self.clips {
            ensure!(ids.insert(&c.id) && !c.id.is_empty(), "ID 重复或为空");
            self.check_clip(c)?;
        }
        crate::surface::screen::check_links(self)?;
        crate::objects::validate(self)?;
        Ok(())
    }
    pub fn check_clip(&self, c: &Clip) -> Result<()> {
        self.check_instance(c)?;
        crate::dub::validate(c)?;
        crate::mixer::validate_clip(self, c)?;
        if let Some(b) = &c.binding {
            ensure!(
                matches!(c.kind.as_str(), "patch" | "cutout")
                    && !b.video.is_empty()
                    && b.first < b.last
                    && b.first.abs() < 60e6
                    && b.last.abs() < 60e6
                    && b.bias.abs() < 60e6,
                "源片关联范围无效"
            );
        }
        if let Some(w) = &c.warp {
            w.check()?;
            ensure!(
                c.offset >= 0 && c.offset.saturating_add(c.len) <= w.end(),
                "超出变速曲线范围"
            );
        }
        ensure!(
            (0..=20_000_000).contains(&c.start)
                && ((1..=20_000_000).contains(&c.len) || c.len == 0 && c.binding.is_some())
                && c.offset.unsigned_abs() <= 20_000_000
                && (0..self.tracks).contains(&c.track),
            "片段时间或轨道无效"
        );
        c.check_grade()?;
        ensure!(
            c.lettering()
                || c.visual()
                || c.nested()
                || c.kind == "audio"
                || c.kind == "adjustment" && c.asset.is_empty(),
            "未知图层"
        );
        if !c.lettering() && c.kind != "adjustment" && !c.nested() {
            let a = self.asset(&c.asset)?;
            ensure!(
                c.kind == a.kind
                    || (c.kind == "audio"
                        && a.kind == "video"
                        && (a.audio || c.alignment.is_some()))
                    || (c.kind == "cutout" && a.kind != "audio"),
                "图层类型与素材不符"
            );
            if a.kind != "image" && c.len > 0 {
                ensure!(
                    c.bounds().0 >= 0 && c.bounds().1 <= self.frames(a) + 1,
                    "片段超出素材时长"
                )
            }
        }
        // A set, template row or linked field may also change the text of a
        // fixed-cell edit. Check the final layout once all fields are applied.
        if c.typeset.as_ref().is_some_and(|v| v.restore == crate::compose::Restoration::Glyph) {
            crate::compose::validate_edit(c)?;
        } else {
            crate::compose::validate(c)?;
        }
        if let Some(camera) = &c.camera {
            camera.check()?
        }
        if let Some(anim) = &c.cue {
            anim.check(c)?
        }
        ensure!(
            c.text.len() < 100000
                && c.font.len() < 256
                && c.finish.as_ref().is_none_or(|f| f.valid())
                && (1.0..=4096.).contains(&c.size)
                && (1.0..=32768.).contains(&c.width)
                && (0.0..=1.0).contains(&c.spill)
                && (-0.5..=0.5).contains(&c.alpha_bias)
                && (0..=32).contains(&c.outline),
            "文字内容或尺寸无效"
        );
        ensure!(
            valid_rect(c.rect)
                && c.motion
                    .iter()
                    .all(|(k, r)| k.unsigned_abs() < 100_000_000 && valid_rect(*r))
                && c.motion.windows(2).all(|w| w[0].0 < w[1].0),
            "修复区域或运动轨迹无效"
        );
        ensure!(
            c.keys.keys().all(|k| PROPS.contains(&k.as_str())
                || c.grade.is_some() && crate::grade::CONTROLS.iter().any(|n| n.name() == k)),
            "未知关键帧属性"
        );
        ensure!(
            (0..=20_000_000).contains(&c.fade_in)
                && (0..=20_000_000).contains(&c.fade_out)
                && c.fade_trim.is_none_or(
                    |s| c.lettering() && s.into_iter().all(|k| (0..=20_000_000).contains(&k))
                )
                && (0..=20_000_000).contains(&c.mix_out),
            "淡变时间无效"
        );
        ensure!(
            (-1.0..=1.).contains(&c.brightness)
                && (0.0..=3.).contains(&c.saturation)
                && (0.0..=3.).contains(&c.contrast)
                && (0.0..=442.).contains(&c.tolerance),
            "色彩参数无效"
        );
        ensure!(
            matches!(
                c.repair.as_str(),
                "surface" | "vertical" | "horizontal" | "flat" | "blur" | "ink" | "detail"
            ) && matches!(c.mask.as_str(), "ellipse" | "chroma" | "rect" | "subject")
                && c.matte.as_ref().is_none_or(Matte::valid)
                && c.shield.as_deref().is_none_or(|s| c.kind == "patch" && s.valid())
                && c.ink_support
                    .as_ref()
                    .is_none_or(|m| c.kind == "patch" && m.w <= 256 && m.h <= 48 && m.valid())
                && c.rig
                    .as_ref()
                    .is_none_or(|r| c.mask == "subject" && r.valid())
                && (c.mask != "subject" || (c.kind == "cutout" && c.matte.is_some())),
            "修复或蒙版方法无效"
        );
        ensure!(
            c.pins
                .iter()
                .all(|(k, r)| k.unsigned_abs() < 100_000_000 && valid_rect(*r))
                && c.coverage.iter().all(|[l, r]| *l < *r
                    && l.unsigned_abs() < 100_000_000
                    && r.unsigned_abs() < 100_000_000),
            "手工校正或跟踪区间无效"
        );
        if let Some(s) = &c.slot {
            s.validate(self, c)?;
        }
        if let Some(a) = &c.plane {
            a.check(self, c)?
        }
        if let Some(s) = &c.touch {
            s.check(self, c)?;
        }
        if let Some(lift) = &c.lift {
            lift.check(self, c)?;
        }
        ensure!(c.valid_type(), "文字修复区域、背景帧或跟踪数据无效");
        if c.kind == "patch" {
            let parent = self.clip(&c.parent)?;
            ensure!(
                matches!(parent.kind.as_str(), "video" | "image")
                    && parent.start <= c.start
                    && parent.end() >= c.end(),
                "改字范围需在原片段内"
            )
        } else {
            ensure!(c.parent.is_empty(), "无效的关联片段")
        }
        for (prop, v) in PROPS
            .iter()
            .zip([c.x, c.y, c.scale, c.angle, c.opacity, c.volume])
        {
            let (lo, hi) = match *prop {
                "scale" => (0.01, 30.),
                "opacity" => (0., 1.),
                "volume" => (0., 8.),
                _ => (-100000., 100000.),
            };
            ensure!(v >= lo && v <= hi, "参数 {prop} 超出范围");
            if let Some(ks) = c.keys.get(*prop) {
                ensure!(
                    ks.windows(2).all(|w| w[0].0 < w[1].0)
                        && ks
                            .iter()
                            .all(|(t, v)| t.unsigned_abs() <= 100_000_000 && *v >= lo && *v <= hi),
                    "关键帧无效"
                )
            }
        }
        Ok(())
    }
    pub fn load(path: &Path) -> Result<Self> {
        let path = canonical(path)?;
        // Avoid constructing a second JSON tree for every mask, knot and word.
        let bytes = fs::read(&path)?;
        let src = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
        let mut p: Self = serde_json::from_slice(src).context("无法解析 Frameweft 工程")?;
        if p.clips
            .iter()
            .any(|c| c.kind == "patch" && c.ink_color == "#ffffff" && c.color != "#ffffff")
        {
            #[derive(Deserialize)]
            struct Legacy {
                clips: Vec<Ink>,
            }
            #[derive(Deserialize)]
            struct Ink {
                #[serde(rename = "inkColor")]
                color: Option<serde::de::IgnoredAny>,
            }
            let old: Legacy = serde_json::from_slice(src)?;
            for (c, field) in p.clips.iter_mut().zip(old.clips) {
                if c.kind == "patch" && field.color.is_none() {
                    c.ink_color.clone_from(&c.color)
                }
            }
        }
        drop(bytes);
        for a in &mut p.assets {
            a.path = canonical(&path.parent().context("路径错误")?.join(&a.path))?;
        }
        p.check()?;
        Ok(p)
    }
    pub fn protect(&self, path: &Path) -> Result<()> {
        let path = canonical(path)?;
        if path.exists() {
            let dst = path.canonicalize()?;
            ensure!(
                !self
                    .assets
                    .iter()
                    .any(|a| a.path.canonicalize().as_ref().ok() == Some(&dst)),
                "不能覆盖原素材"
            );
        }
        Ok(())
    }
    pub fn save(&self, path: &Path) -> Result<()> {
        let (path, bytes) = self.clone().into_file_bytes(path)?;
        atomic(&path, &bytes)
    }
    /// Prepare the same on-disk document for replacement and create-only
    /// writers. Assets under the destination folder travel with the project.
    pub(crate) fn into_file_bytes(self, path: &Path) -> Result<(PathBuf, Vec<u8>)> {
        let mut p = self.home()?;
        p.check()?;
        p.protect(path)?;
        ensure!(
            !p.assets.iter().any(|a| a.preview),
            "代理只用于预览，不能保存为工程原片"
        );
        ensure!(
            matches!(ext(path).as_str(), "fw" | "autosave" | "json"),
            "请使用 .fw 后缀"
        );
        let path = canonical(path)?;
        let folder = path.parent().context("路径错误")?;
        for a in &mut p.assets {
            if let Ok(rel) = a.path.strip_prefix(folder) {
                a.path = rel.to_path_buf()
            }
        }
        let bytes = if p.clips.iter().any(|c| {
            c.rig.is_some()
                || c.type_track.is_some()
                || c.plane.is_some()
                || c.catalog.is_some()
                || c.cue.is_some()
        }) {
            serde_json::to_vec(&p)?
        } else {
            serde_json::to_vec_pretty(&p)?
        };
        Ok((path, bytes))
    }
    pub(crate) fn split(&mut self, id: &str, t: i64) -> Result<String> {
        self.split_on(id, t, &[])
    }
    pub(crate) fn split_on(&mut self, id: &str, t: i64, excluded: &[i64]) -> Result<String> {
        let i = self
            .clips
            .iter()
            .position(|c| c.id == id)
            .context("未找到片段")?;
        let base = &self.clips[i];
        let children = self
            .clips
            .iter()
            .filter(|x| {
                x.linked(base) && x.end() > t && (x.parent == id || !excluded.contains(&x.track))
            })
            .map(|x| (x.id.clone(), x.start < t))
            .collect::<Vec<_>>();
        let c = &mut self.clips[i];
        ensure!(t > c.start && t < c.end(), "请把播放头放在片段内部");
        if matches!(c.kind.as_str(), "video" | "image") && c.origin.is_empty() {
            c.origin = c.id.clone();
        }
        if c.kind == "cutout" && c.matte_origin.is_empty() {
            c.matte_origin = c.id.clone();
        }
        let mut r = c.clone();
        r.id = uid();
        r.start = t;
        r.offset = c.raw(t);
        r.len = c.end() - t;
        if c.lettering() {
            // A cut through an active fade must not restart, truncate or
            // duplicate it. Only store offsets on pieces inside a ramp.
            let [head, tail] = c.fade_trim.unwrap_or_default();
            let keep = |clip: &mut Clip, mut phase: [i64; 2]| {
                if phase[0] >= clip.fade_in {
                    clip.fade_in = 0;
                    phase[0] = 0;
                }
                if phase[1] >= clip.fade_out {
                    clip.fade_out = 0;
                    phase[1] = 0;
                }
                clip.fade_trim = (phase != [0, 0]).then_some(phase);
            };
            keep(&mut r, [head + t - c.start, tail]);
            keep(c, [head, tail + r.len]);
        } else {
            r.fade_in = 0;
            c.fade_out = 0;
        }
        // A user may divide a title or matte before editing the parent.
        // Do not let both halves claim the whole authored interval later.
        let cut = c.edge(t);
        let backwards = c.edge(t) < c.edge(t - 1);
        if let Some(w) = c.warp.as_ref().filter(|w| w.turning())
            && let (Some(a), Some(b)) = (&mut c.binding, &mut r.binding)
        {
            a.divide(b, w, r.offset);
        } else if let (Some(a), Some(b)) = (&mut c.binding, &mut r.binding) {
            let f = cut - a.bias;
            if f > a.first + 1e-8 && f < a.last - 1e-8 {
                if backwards {
                    a.first = f;
                    b.last = f;
                } else {
                    a.last = f;
                    b.first = f;
                }
            } else {
                c.binding = None;
                r.binding = None;
            }
        }
        c.len = t - c.start;
        c.mix_out = 0;
        let rid = r.id.clone();
        self.clips.insert(i + 1, r);
        for (child, crosses) in children {
            let cid = if crosses {
                self.split(&child, t)?
            } else {
                child
            };
            let child = self.clips.iter_mut().find(|x| x.id == cid).unwrap();
            if child.parent == id {
                child.parent.clone_from(&rid)
            }
            if let Some(b) = &mut child.binding {
                b.video.clone_from(&rid)
            }
        }
        Ok(rid)
    }
    pub(crate) fn trim(&mut self, i: usize, left: i64, right: i64) -> Result<()> {
        let c = &self.clips[i];
        let mut lo = 0;
        let mut hi = 20_000_000;
        if !c.parent.is_empty() {
            let pc = self.clip(&c.parent)?;
            lo = pc.start;
            hi = pc.end()
        } else if c.nested() {
            lo = (c.start - c.offset).max(0);
            hi = (c.start - c.offset + self.source_len(c)?).max(c.end());
        } else if !c.asset.is_empty() {
            let a = self.asset(&c.asset)?;
            if a.kind != "image" {
                lo = (c.start - c.offset).max(0);
                hi = c.start - c.offset + self.frames(a)
            }
        }
        if let Some(w) = &c.warp {
            lo = lo.max(c.start - c.offset);
            hi = if c.parent.is_empty() {
                c.start - c.offset + w.end()
            } else {
                hi.min(c.start - c.offset + w.end())
            };
        }
        let (l, r) = (left.max(lo), right.min(hi));
        ensure!(l < r, "片段范围无效");
        let old = c.clone();
        let mut next = old.clone();
        next.offset = old.raw(l);
        next.start = l;
        next.len = r - l;
        if (l, r) != (old.start, old.end()) {
            next.binding = None;
        }
        for x in &mut self.clips {
            if x.linked(&old) {
                x.project_source(&old, &next)
            }
        }
        self.clips[i] = next;
        Ok(())
    }
    /// Reframe the edit while keeping patches in the parent's source coordinates.
    /// Existing key values follow the same transformation as the static pose.
    pub fn reframe(&mut self, w: u32, h: u32, cover: bool) -> Result<()> {
        self.resize_work(w, h, cover, false)
    }
    pub(crate) fn resize_work(&mut self, w: u32, h: u32, cover: bool, smart: bool) -> Result<()> {
        ensure!(
            [w, h].iter().all(|v| (16..=8192).contains(v) && v % 2 == 0),
            "宽高必须为 16–8192 范围内的偶数"
        );
        let old = self.clone();
        let sx = w as f64 / old.width as f64;
        let sy = h as f64 / old.height as f64;
        let uniform = sx.min(sy);
        for c in &mut self.clips {
            if c.kind == "audio" {
                continue;
            }
            if !smart {
                c.camera = None
            }
            let patch = c.kind == "patch";
            let mut centered = None;
            let mut factor = uniform;
            let mut zoom = 1.0;
            if c.nested() {
                // A sequence canvas is fixed at its own resolution.
                // Preserve its aspect when the containing canvas changes.
                zoom = uniform;
            }
            if c.visual() || patch {
                let source = if patch { old.clip(&c.parent)? } else { &*c };
                let a = old.asset(&source.asset)?;
                let (aw, ah) = (a.w as f64, a.h as f64);
                let fx = w as f64 / aw;
                let fy = h as f64 / ah;
                let prev = (old.width as f64 / aw).min(old.height as f64 / ah);
                if patch {
                    factor = crate::media::working_ratio(w, h, a, smart)
                        / crate::media::working_ratio(old.width, old.height, a, old.overscan);
                    c.halo = (c.halo * factor).min(16.);
                    if let Some(ref mut tail) = c.ink_tail {
                        for x in tail {
                            *x = (*x * factor as f32).clamp(-96., 96.)
                        }
                    }
                } else if cover && source.kind != "cutout" {
                    let previous_cover = (old.width as f64 / aw).max(old.height as f64 / ah) / prev;
                    zoom = fx.max(fy) / fx.min(fy);
                    if (c.scale - previous_cover).abs() < 1e-4 {
                        zoom /= previous_cover
                    }
                }
                if !patch && (old.overscan || smart) {
                    let prior = crate::media::working_ratio(old.width, old.height, a, old.overscan);
                    let next = crate::media::working_ratio(w, h, a, smart);
                    zoom *= fx.min(fy) * prior / (prev * next);
                    if c.kind == "cutout"
                        && old.clips.iter().any(|b| c.linked(b) && b.kind == "video")
                    {
                        centered = Some(fx.min(fy) / prev)
                    }
                }
            }
            let offset = if patch { factor } else { sx };
            let vertical = if patch { factor } else { sy };
            if let Some(cue) = &mut c.cue {
                Arc::make_mut(cue).resize(offset, vertical)
            }
            c.x *= offset;
            c.y *= vertical;
            if let Some(k) = centered {
                c.x = w as f64 * 0.5 + (c.x / sx - old.width as f64 * 0.5) * k;
                c.y = h as f64 * 0.5 + (c.y / sy - old.height as f64 * 0.5) * k;
            }
            c.scale *= zoom;
            for (key, s) in [("x", offset), ("y", vertical), ("scale", zoom)] {
                if let Some(points) = c.keys.get_mut(key) {
                    for (_, v) in points {
                        let pivot = if key == "x" { old.width } else { old.height } as f64 * 0.5;
                        *v = if let Some(k) = centered
                            && key != "scale"
                        {
                            (*v - pivot) * k + pivot * s
                        } else {
                            *v * s
                        }
                    }
                }
            }
            if c.lettering() {
                crate::compose::scale_runs(c, factor);
                if let Some(f) = &mut c.finish {
                    f.scale(factor)
                }
                c.size = (c.size * factor).clamp(1., 4096.);
                c.outline = ((c.outline as f64 * factor).round() as i64).clamp(0, 32);
                c.width = (c.width * if patch { factor } else { sx }).clamp(1., 32768.);
            }
        }
        self.width = w;
        self.height = h;
        self.overscan = smart;
        crate::template::arrange(self, false)
    }
    /// Apply to a working copy, then validate and commit once for the whole transaction.
    pub fn edit(&mut self, v: &Value) -> Result<String> {
        if let Some(action) = crate::action::Edit::from_wire(self, v)? {
            return Ok(action.apply(self)?.id);
        }
        self.specialized(v)
    }
    pub(crate) fn specialized(&mut self, v: &Value) -> Result<String> {
        let op = text(v, "op")?;
        let t = num(v, "t", 0);
        let id = v["id"].as_str().unwrap_or("").to_owned();
        match op.as_str() {
            "linkObject" | "unlinkObject" | "setObjectText" | "setTextSpan"
            | "setObjectExclusion" => {
                return crate::objects::apply(self, v);
            }
            "place" => return self.place(&text(v, "asset")?, t, num(v, "track", 1)),
            "add" => return Ok(self.push(serde_json::from_value(v["clip"].clone())?)),
            "track" => {
                self.tracks += 1;
                return Ok(id);
            }
            "reframe" => {
                self.reframe(
                    num(v, "w", 0) as u32,
                    num(v, "h", 0) as u32,
                    v["cover"] == true,
                )?;
                if v["adapt"] == true {
                    crate::template::arrange(self, true)?
                }
                return Ok(id);
            }
            "guidance" => {
                self.guidance = text(v, "text")?;
                return Ok(String::new());
            }
            "name" => {
                self.name = text(v, "name")?;
                return Ok(id);
            }
            "forget" => {
                ensure!(
                    !self
                        .clips
                        .iter()
                        .chain(self.reels.values().flat_map(|r| &r.clips))
                        .chain(self.trail.iter().flat_map(|r| &r.parent.clips))
                        .any(|c| c.uses_asset(&id)
                            || c.script.as_ref().is_some_and(|s| s
                                .takes
                                .values()
                                .any(|t| t.parts.iter().any(|a| a.asset == id)))),
                    "素材仍在时间线或配音轨上"
                );
                self.assets.retain(|a| a.id != id);
                return Ok(String::new());
            }
            _ => {}
        }
        let i = self
            .clips
            .iter()
            .position(|c| c.id == id)
            .context("请先选择片段")?;
        let c = self.clips[i].clone();
        match op.as_str() {
            "copy" => {
                let mut d = c.clone();
                if d.lift.is_some() {
                    d.slot = None;
                    d.param.clear();
                }
                d.lift = None;
                d.origin.clear();
                if d.kind == "cutout" {
                    d.binding = None;
                }
                d.matte_origin.clear();
                d.id = uid();
                d.object_id.clear();
                d.exclusions.clear();
                let dt = if c.parent.is_empty() { c.len } else { 0 };
                d.start += dt;
                let rid = self.push(d);
                for mut a in self.clips.clone().into_iter().filter(|a| a.parent == id) {
                    a.id = uid();
                    a.object_id.clear();
                    a.exclusions.clear();
                    a.start += dt;
                    a.parent.clone_from(&rid);
                    if let Some(b) = &mut a.binding {
                        b.video.clone_from(&rid);
                    }
                    self.push(a);
                }
                return Ok(rid);
            }
            "typeKey" | "dropTypeKey" | "plate" => return crate::inscription::edit(self, v),
            "region" => {
                ensure!(c.plane.is_none(), "请用 planeKey 校正四角");
                if c.type_track.is_some() {
                    return crate::inscription::edit(self, v);
                }
                if let Some(tilt) = v["tilt"].as_f64() {
                    self.clips[i].tilt = tilt;
                }
                ensure!(c.rig.is_none(), "请重选或精修当前参考帧");
                ensure!(c.active(t), "播放头需在片段内");
                let r = serde_json::from_value(v["rect"].clone())?;
                let a = &mut self.clips[i];
                if v["pin"] == true || !a.motion.is_empty() {
                    a.motion.retain(|x| x.0 != c.local(t));
                    a.motion.push((c.local(t), r));
                    a.motion.sort_by_key(|x| x.0);
                    let f = c.local(t);
                    a.pins.retain(|x| x.0 != f);
                    a.pins.push((f, r));
                    a.pins.sort_by_key(|x| x.0);
                    if !c.applies(t) {
                        a.coverage.push([f, f + 1]);
                        a.coverage.sort_by_key(|x| x[0]);
                    }
                } else {
                    a.rect = r
                }
            }
            "unpin" => {
                ensure!(
                    c.rig.is_none() && c.type_track.is_none(),
                    "请移除运动参考帧"
                );
                self.clips[i].pins.retain(|x| x.0 != c.local(t));
            }
            "untrack" => {
                ensure!(c.plane.is_none(), "请用四角工具修改平面");
                if c.type_track.is_some() {
                    let pose = c.word_pose(t);
                    self.clips[i].type_track = None;
                    self.clips[i].tilt = pose.tilt;
                    self.clips[i].scale = (c.scale * pose.zoom).clamp(0.01, 30.);
                }
                self.clips[i].rig = None;
                self.clips[i].raw_motion = false;
                self.clips[i].motion.clear();
                self.clips[i].pins.clear();
                self.clips[i].coverage.clear();
                if c.kind != "cutout" {
                    self.clips[i].rect = c.region(t)
                }
            }
            _ => bail!("未知操作 {op}"),
        }
        Ok(id)
    }
}
pub fn ext(p: &Path) -> String {
    p.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}

// Estimate memory kept solely for the next undo. Count the allocations
// behind strings, arrays and compressed masks. Shared paths in consecutive
// snapshots are charged at their last reference, not on each keystroke.
fn cost(p: &Project, next: &Project) -> usize {
    use std::{mem::size_of, sync::Arc};
    fn capacity<T>(v: &Vec<T>) -> usize {
        v.capacity() * size_of::<T>()
    }
    let mut cubes = next
        .clips
        .iter()
        .filter_map(|c| c.cube.as_ref().map(Arc::as_ptr))
        .collect::<HashSet<_>>();
    let mut touched = next
        .clips
        .iter()
        .filter_map(|c| c.touch.as_ref().map(Arc::as_ptr))
        .collect::<std::collections::HashSet<_>>();
    let mut rigs = next
        .clips
        .iter()
        .filter_map(|c| c.rig.as_ref().map(Arc::as_ptr))
        .collect::<HashSet<_>>();
    let mut soft = next
        .clips
        .iter()
        .filter_map(|c| c.rig.as_ref())
        .flat_map(|r| r.frames.iter())
        .filter_map(|f| f.soft.as_ref().map(Arc::as_ptr))
        .collect::<HashSet<_>>();
    let mut books = next
        .clips
        .iter()
        .filter_map(|c| c.lift.as_ref().map(|a| Arc::as_ptr(&a.book)))
        .collect::<HashSet<_>>();
    let mut catalogs = next
        .clips
        .iter()
        .filter_map(|c| c.catalog.as_ref().map(Arc::as_ptr))
        .collect::<HashSet<_>>();
    let mut planes = next
        .clips
        .iter()
        .filter_map(|c| c.plane.as_ref().map(Arc::as_ptr))
        .collect::<HashSet<_>>();
    let mut cue_sources = next
        .clips
        .iter()
        .filter_map(|c| c.cue.as_ref()?.source.as_ref().map(Arc::as_ptr))
        .collect();
    let mut cue_images = next
        .clips
        .iter()
        .filter_map(|c| Some(Arc::as_ptr(&c.cue.as_ref()?.source.as_ref()?.image)))
        .collect();
    let mut cameras = next
        .clips
        .iter()
        .filter_map(|c| c.camera.as_ref().map(Arc::as_ptr))
        .collect::<std::collections::HashSet<_>>();
    let mut cues = next
        .clips
        .iter()
        .filter_map(|c| c.cue.as_ref().map(Arc::as_ptr))
        .collect::<std::collections::HashSet<_>>();
    let mut typesets = next
        .clips
        .iter()
        .filter_map(|c| c.typeset.as_ref().map(Arc::as_ptr))
        .collect::<HashSet<_>>();
    let mut scripts = next
        .clips
        .iter()
        .filter_map(|c| c.script.as_ref().map(Arc::as_ptr))
        .collect::<HashSet<_>>();
    let mut words = next
        .clips
        .iter()
        .filter_map(|c| c.type_track.as_ref().map(Arc::as_ptr))
        .collect::<HashSet<_>>();
    let mut total = size_of::<Project>()
        + capacity(&p.clips)
        + p.reels
            .iter()
            .filter(|(key, r)| next.reels.get(*key).is_none_or(|v| !Arc::ptr_eq(v, r)))
            .map(|(_, r)| {
                capacity(&r.clips)
                    + r.clips
                        .iter()
                        .map(|v| v.text.len() + v.keys.values().map(|k| capacity(k)).sum::<usize>())
                        .sum::<usize>()
            })
            .sum::<usize>()
        + capacity(&p.assets)
        + capacity(&p.variants)
        + p.guidance.capacity()
        + p.name.capacity()
        + p.revision.capacity();
    for a in &p.assets {
        total += a.id.capacity() + a.path.capacity() + a.name.capacity() + a.kind.capacity();
    }
    for c in &p.clips {
        if let Some(camera) = &c.camera
            && cameras.insert(Arc::as_ptr(camera))
        {
            total += camera.memory()
        }
        if let Some(t) = &c.cue
            && cues.insert(Arc::as_ptr(t))
        {
            total += t.memory(&mut cue_sources, &mut cue_images)
        }
        if let Some(t) = &c.typeset
            && typesets.insert(Arc::as_ptr(t))
        {
            total += size_of::<crate::compose::Typeset>() + capacity(&t.runs) + t.locale.capacity();
            for r in &t.runs {
                let s = &r.style;
                total += [&s.font, &s.stroke, &s.color]
                    .into_iter()
                    .flatten()
                    .map(String::capacity)
                    .sum::<usize>();
            }
        }
        for s in [
            &c.id,
            &c.kind,
            &c.asset,
            &c.text,
            &c.font,
            &c.color,
            &c.align,
            &c.param,
            &c.parent,
            &c.original,
            &c.repair,
            &c.fill,
            &c.mask,
            &c.ink_color,
            &c.key_color,
        ] {
            total += s.capacity();
        }
        if let Some(s) = &c.script
            && scripts.insert(Arc::as_ptr(s))
        {
            total += s
                .takes
                .iter()
                .map(|(k, t)| {
                    k.capacity()
                        + t.voice.capacity()
                        + t.text.capacity()
                        + t.stamp.capacity()
                        + t.kind.capacity()
                        + capacity(&t.parts)
                        + t.parts
                            .iter()
                            .map(|a| a.asset.capacity() + capacity(&a.rests))
                            .sum::<usize>()
                })
                .sum::<usize>();
            total += s.original.capacity()
                + s.speaker.capacity()
                + s.link.capacity()
                + s.reason.capacity()
                + capacity(&s.words)
                + s.words
                    .iter()
                    .map(|w| w.text.capacity() + w.speaker.capacity())
                    .sum::<usize>();
            total += s
                .cells
                .iter()
                .map(|(k, v)| {
                    k.capacity()
                        + v.profile.capacity()
                        + v.source.capacity()
                        + v.rendered.capacity()
                        + v.issues.iter().map(String::capacity).sum::<usize>()
                        + 192
                })
                .sum::<usize>();
        }
        if let Some(s) = &c.touch
            && touched.insert(Arc::as_ptr(s))
        {
            total += s.bytes();
        }
        total += capacity(&c.motion) + capacity(&c.pins) + capacity(&c.coverage);
        for (k, v) in &c.keys {
            total += 80 + k.capacity() + capacity(v);
        }
        if let Some(m) = &c.matte {
            total += capacity(&m.runs);
        }
        total += capacity(&c.exclusions);
        if let Some(m) = &c.ink_support {
            total += capacity(&m.runs);
        }
        if let Some(s) = &c.shield {
            total += s.bytes();
        }
        if let Some(l) = &c.cube
            && cubes.insert(Arc::as_ptr(l))
        {
            total += capacity(&l.data)
        }
        if let Some(r) = &c.rig
            && rigs.insert(Arc::as_ptr(r))
        {
            total += capacity(&r.frames) + capacity(&r.keys) + capacity(&r.shapes);
            for shape in &r.shapes {
                total += capacity(&shape.matte.runs) + capacity(&shape.paint);
            }
            for f in &r.frames {
                total += capacity(&f.grid)
                    + f.soft
                        .as_ref()
                        .filter(|m| soft.insert(Arc::as_ptr(m)))
                        .map_or(0, |m| m.bytes())
                    + f.outline.as_ref().map_or(0, |o| o.bytes());
            }
        }
        if let Some(s) = &c.slot {
            total += std::mem::size_of_val(&**s)
                + s.stamp.as_ref().map_or(0, |q| q.bytes())
                + s.ink.iter().map(|r| r.mask.bytes()).sum::<usize>()
                + s.reveals.iter().map(|r| r.bytes()).sum::<usize>()
                + s.digits.as_ref().map_or(0, |sheet| sheet.bytes())
                + s.transfer.as_ref().map_or(0, |q| q.bytes());
            if let Some(b) = &s.bottom
                && books.insert(Arc::as_ptr(&b.book))
            {
                total += b.book.bytes();
            }
        }
        if let Some(a) = &c.lift
            && books.insert(Arc::as_ptr(&a.book))
        {
            total += a.book.bytes()
        }
        if let Some(a) = &c.plane
            && planes.insert(Arc::as_ptr(a))
        {
            total += a.bytes()
        }
        if let Some(a) = &c.catalog
            && catalogs.insert(Arc::as_ptr(a))
        {
            total += serde_json::to_vec(a).map_or(0, |v| v.len() * 3);
        }
        if let Some(path) = &c.type_track
            && words.insert(Arc::as_ptr(path))
        {
            total += capacity(path);
        }
    }
    for row in &p.variants {
        for (k, v) in row {
            total += 80 + k.capacity() + v.capacity();
        }
    }
    total
}

/// The editor, save queue, preview and long-running jobs share immutable
/// snapshots. Only a writer forks a new owned Project.
#[derive(Serialize)]
#[serde(transparent)]
pub struct Current(std::sync::Arc<Project>);
impl std::ops::Deref for Current {
    type Target = Project;
    fn deref(&self) -> &Project {
        &self.0
    }
}
pub struct History {
    costs: Vec<usize>,
    pub p: Current,
    pub past: Vec<Current>,
    pub future: Vec<Current>,
    pub saved: String,
    pub group: String,
}
impl History {
    pub fn new(p: Project) -> Self {
        Self {
            saved: p.revision.clone(),
            p: Current(p.into()),
            costs: vec![],
            past: vec![],
            future: vec![],
            group: String::new(),
        }
    }

    pub fn previous(&self) -> Option<std::sync::Arc<Project>> {
        self.past.last().map(|p| p.0.clone())
    }
    pub fn snapshot(&self) -> std::sync::Arc<Project> {
        self.p.0.clone()
    }
    /// Fast path for editor gestures. Only the edited clip is revalidated.
    /// Structural operations use the transaction runner and its full check.
    pub fn gesture(
        &mut self,
        action: crate::action::Edit,
        g: &str,
    ) -> Result<crate::action::Effect> {
        ensure!(
            matches!(
                action,
                crate::action::Edit::Typeset(..)
                    | crate::action::Edit::Set(..)
                    | crate::action::Edit::Keys(..)
                    | crate::action::Edit::Mix(..)
                    | crate::action::Edit::Grade(..)
            ),
            "该操作需要完整事务"
        );
        if let crate::action::Edit::Mix(_, _, s) = &action {
            ensure!(s.gesture(), "切换机位需完整事务")
        }
        if !g.is_empty()
            && g == self.group
            && self.p.revision != self.saved
            && std::sync::Arc::strong_count(&self.p.0) == 1
        {
            let p = std::sync::Arc::make_mut(&mut self.p.0);
            let id = match &action {
                crate::action::Edit::Typeset(id, ..)
                | crate::action::Edit::Set(id, ..)
                | crate::action::Edit::Keys(id, ..)
                | crate::action::Edit::Mix(id, ..)
                | crate::action::Edit::Grade(id, ..) => id,
                _ => unreachable!(),
            };
            let i = p
                .clips
                .iter()
                .position(|c| c.id == *id)
                .context("对象不存在")?;
            let old = p.clips[i].clone();
            let channels =
                matches!(action, crate::action::Edit::Mix(..)).then(|| p.console.clone());
            let effect = match action.apply(p) {
                Ok(x) => x,
                Err(e) => {
                    p.clips[i] = old;
                    return Err(e);
                }
            };
            if let Err(e) = p.check_clip(&p.clips[i]) {
                if let Some(ch) = channels {
                    p.console = ch
                }
                p.clips[i] = old;
                return Err(e);
            }
            p.revision = uid();
            return Ok(effect);
        }
        let mut p = self.p.clone();
        let effect = action.apply(&mut p)?;
        p.check_clip(p.clip(&effect.id)?)?;
        self.publish(p, g);
        Ok(effect)
    }
    pub fn commit(&mut self, p: Project, g: &str) -> Result<()> {
        p.check()?;
        self.publish(p, g);
        Ok(())
    }
    fn publish(&mut self, mut p: Project, g: &str) {
        p.revision = uid();
        let prev = std::mem::replace(&mut self.p, Current(p.into()));
        if g.is_empty() || self.group != g || prev.revision == self.saved {
            self.past.push(prev);
            self.costs.push(0);
        }
        if let (Some(last), Some(bytes)) = (self.past.last(), self.costs.last_mut()) {
            *bytes = cost(last, &self.p);
        }
        // Preserve the most recent undo even for one unusually large edit.
        while self.past.len() > 1
            && (self.past.len() > 100 || self.costs.iter().sum::<usize>() > 128 * 1024 * 1024)
        {
            self.past.remove(0);
            self.costs.remove(0);
        }
        self.group = g.into();
        self.future.clear();
    }
    pub fn navigate(&mut self, id: &str, t: i64, private: bool) -> Result<(String, i64)> {
        let mut p = (*self.p).clone();
        let mut changed = false;
        let (id, t) = if id.is_empty() {
            p.leave(t)?
        } else {
            if private {
                let c = p.clip(id)?;
                changed = p.users(&c.reel) > 1
                    || !c.swaps.is_empty()
                    || p.trail.iter().any(|v| v.users > 1);
                if changed {
                    p.isolate(id)?
                }
            }
            (String::new(), p.enter(id, t)?)
        };
        if changed {
            self.commit(p, "")?
        } else {
            // Scope switches also invalidate late async replies, without
            // becoming undoable content edits or marking a clean file dirty.
            let clean = self.saved == self.p.revision;
            p.revision = uid();
            if clean {
                self.saved = p.revision.clone()
            }
            self.p = Current(p.into());
            self.group.clear()
        }
        Ok((id, t))
    }
    pub fn travel(&mut self, redo: bool) -> Result<()> {
        let (a, b) = if redo {
            (&mut self.future, &mut self.past)
        } else {
            (&mut self.past, &mut self.future)
        };
        let mut p = a.pop().context("没有更多历史记录")?;
        // History is document-wide. Stepping back after leaving a nested
        // timeline must not reopen it. Keep a common path by instance id.
        if p.trail
            .iter()
            .map(|v| &v.instance)
            .ne(self.p.trail.iter().map(|v| &v.instance))
        {
            let mut q = (*p).clone().home()?;
            for level in &self.p.trail {
                if !q.clip(&level.instance).is_ok_and(Clip::nested) {
                    break;
                }
                q.enter(&level.instance, level.cursor)?;
            }
            p = Current(q.into());
        }
        if redo {
            self.costs.push(cost(&self.p, &p));
        } else {
            self.costs.pop();
        }
        b.push(std::mem::replace(&mut self.p, p));
        self.group.clear();
        Ok(())
    }
}
