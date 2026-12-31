//! Editable artwork lives in material coordinates. The source observation,
//! its paint and the existing text remain independent of these layers.
use super::*;
use crate::properties::Patch;
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum Content {
    Video(screen::Screen),
    Stroke {
        color: String,
        diameter: f32,
        points: Arc<Vec<[f32; 2]>>,
    },
    Image {
        asset: String,
    },
    Text {
        text: String,
        color: String,
        #[serde(default)]
        font: String,
        #[serde(default)]
        bold: bool,
    },
}

fn opaque() -> f32 {
    1.
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Item {
    pub key: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    #[serde(default)]
    pub angle: f32,
    #[serde(default = "opaque")]
    pub opacity: f32,
    #[serde(default)]
    pub hidden: bool,
    pub content: Content,
}

impl Item {
    pub fn asset(&self) -> Option<&str> {
        match &self.content {
            Content::Image { asset } => Some(asset),
            Content::Video(v) => Some(&v.asset),
            _ => None,
        }
    }

    pub(crate) fn visible(&self) -> bool {
        !self.hidden && self.opacity > 0.
    }

    pub(crate) fn bytes(&self) -> usize {
        size_of::<Self>()
            + self.key.capacity()
            + match &self.content {
                Content::Image { asset } => asset.capacity(),
                Content::Video(v) => v.asset.capacity() + v.link.capacity(),
                Content::Stroke { color, points, .. } => {
                    color.capacity() + points.capacity() * size_of::<[f32; 2]>()
                }
                Content::Text {
                    text, color, font, ..
                } => text.capacity() + color.capacity() + font.capacity(),
            }
    }
}

pub(crate) fn check(p: &Project, items: &[Item]) -> Result<()> {
    ensure!(items.len() <= 16, "每个平面最多可叠加 16 层图文");
    let mut keys = BTreeSet::new();
    let valid_color = |color: &str| {
        color.len() == 7
            && color.starts_with('#')
            && color[1..].bytes().all(|c| c.is_ascii_hexdigit())
    };
    for i in items {
        ensure!(
            !i.key.trim().is_empty() && i.key.len() <= 80 && keys.insert(&i.key),
            "平面内的图文需要不同的标识"
        );
        ensure!(
            (0.0..=1.).contains(&i.x)
                && (0.0..=1.).contains(&i.y)
                && (0.005..=2.).contains(&i.width)
                && (-360.0..=360.).contains(&i.angle)
                && (0.0..=1.).contains(&i.opacity),
            "请检查图文的位置、宽度、角度和不透明度"
        );
        match &i.content {
            Content::Stroke {
                color,
                diameter,
                points,
            } => {
                ensure!(
                    valid_color(color)
                        && (0.1..=4096.).contains(diameter)
                        && (1..=1024).contains(&points.len())
                        && points.iter().flatten().all(|v| v.abs() <= 32768.),
                    "请检查笔画的颜色、线宽和路径"
                );
            }
            Content::Video(v) => v.check(p)?,
            Content::Image { asset } => {
                let image = p.asset(asset).context("请先把图片导入工程")?;
                ensure!(
                    image.kind == "image" && !image.preview,
                    "正视编辑只能使用工程中的原始静态图片"
                );
            }
            Content::Text {
                text, color, font, ..
            } => {
                ensure!(
                    !text.trim().is_empty()
                        && text.chars().count() <= 128
                        && !text.contains(['\n', '\r', '\0'])
                        && font.chars().count() <= 96
                        && valid_color(color),
                    "请使用 1–128 字的单行文字和 #RRGGBB 颜色"
                );
            }
        }
    }
    Ok(())
}

pub(crate) fn check_aspect(aspect: Option<f32>) -> Result<()> {
    ensure!(
        aspect.is_none_or(|r| (0.05..=20.).contains(&r)),
        "正视宽高比必须在 0.05 到 20 之间"
    );
    Ok(())
}

pub fn schema() -> Value {
    json!({
        "on":"existing four-corner patch. Use project_info at a tracked frame for its plane.artwork.",
        "aspect":"optional real width / height 0.05..20. Omit to keep, null to use the reference frame.",
        "artwork":"replace complete list, bottom to top, max 16. [] removes all extra layers. Omit to keep.",
        "screen":"Video is silent. Offset is the current plane-local frame on the project clock. Fit cover crops to the board, contain adds black margins. Focus 0..1 on each axis. End hold, loop or hide. Give uses the same link to share a project video. Replace as a group with {op:screenSource,link,asset}. Omit link to detach one.",
        "item":{"key":"stable unique string", "x":"center 0..1", "y":"center 0..1", "width":"fraction of plane width 0.005..2.0, keeps aspect", "angle":"clockwise degrees", "opacity":"0..1", "hidden":"bool", "content":[{"kind":"image","asset":"project image id"},{"kind":"video","asset":"project video id","link":"optional name","fit":"cover","focus":[0.5,0.5],"end":"hold"},{"kind":"text","text":"one line","color":"#RRGGBB","font":"optional","bold":false},{"kind":"stroke","color":"#RRGGBB","diameter":3,"points":[[0,0],[84,0]]}]},
        "values":"optional primary layer attributes text color font size bold align shadow outline x y angle scale as in set, weight (1..999), tracking in original plane pixels (-256..256). opacity (0..1) applies to the whole plane. t defaults to clip start."
    })
}

pub struct Change {
    artwork: Option<Vec<Item>>,
    aspect: Option<Option<f32>>,
    base: Option<Patch>,
}

impl Change {
    pub fn parse(p: &Project, c: &Clip, v: &Value) -> Result<Self> {
        ensure!(c.plane.is_some(), "请选择已跟踪的四角平面");
        let aspect = v
            .get("aspect")
            .map(|r| serde_json::from_value::<Option<f32>>(r.clone()))
            .transpose()?;
        check_aspect(aspect.flatten())?;
        let artwork = v
            .get("artwork")
            .map(|value| serde_json::from_value::<Vec<Item>>(value.clone()))
            .transpose()?;
        if let Some(items) = &artwork {
            check(p, items)?;
        }
        let base = if let Some(values) = v.get("values") {
            let fields = values.as_object().context("请指定主层属性")?;
            ensure!(
                fields.keys().all(|name| match name.as_str() {
                    "x" | "y" | "scale" | "angle" | "opacity" => true,
                    "text" | "color" | "font" | "size" | "bold" | "align" | "tracking"
                    | "weight" | "outline" | "shadow" => c.decal().is_none(),
                    _ => false,
                }),
                "不支持的平面主层属性"
            );
            if let Some(align) = fields.get("align") {
                ensure!(
                    matches!(align.as_str(), Some("left" | "center" | "right")),
                    "对齐方式无效"
                );
            }
            let mut props = fields.clone();
            if fields.contains_key("tracking") || fields.contains_key("weight") {
                let mut finish = c.finish.clone().unwrap_or_default();
                if let Some(value) = props.remove("tracking") {
                    let tracking = value.as_f64().context("请指定字距")?;
                    ensure!((-256.0..=256.0).contains(&tracking), "字距超出范围");
                    finish.tracking = tracking as f32;
                }
                if let Some(value) = props.remove("weight") {
                    let weight = value.as_i64().context("请指定整数字重")?;
                    ensure!((1..=999).contains(&weight), "字重超出范围");
                    finish.weight = Some(weight as i32);
                }
                props.insert("finish".into(), json!(finish));
            }
            Some(Patch::parse(
                p,
                c,
                num(v, "t", c.start),
                false,
                &Value::Object(props),
                false,
            )?)
        } else {
            None
        };
        ensure!(
            artwork.is_some() || base.is_some() || aspect.is_some(),
            "请指定图文列表、宽高比或主层的修改"
        );
        Ok(Self {
            artwork,
            aspect,
            base,
        })
    }

    pub fn apply(self, c: &mut Clip) -> Vec<String> {
        let mut fields = Vec::new();
        if let Some(aspect) = self.aspect {
            Arc::make_mut(c.plane.as_mut().unwrap()).aspect = aspect;
            fields.push("aspect".into());
        }
        if let Some(items) = self.artwork {
            Arc::make_mut(c.plane.as_mut().unwrap()).artwork = items;
            fields.push("artwork".into());
        }
        if let Some(patch) = self.base {
            fields.extend(patch.fields.iter().map(|f| f.name().to_owned()));
            patch.apply(c);
        }
        fields
    }
}

struct Texture {
    content: Content,
    identity: Option<crate::memo::Identity>,
    sample: Option<screen::Sample>,
    managed: bool,
    print: Arc<Print>,
}

#[derive(Default)]
pub(crate) struct Textures {
    pub(crate) decoders: screen::Decoders,
    prints: std::collections::VecDeque<Texture>,
    bytes: usize,
}

fn type_image(text: &str, font: &str, color: &str, bold: bool) -> Result<image::DynamicImage> {
    let mut c = Clip {
        kind: "text".into(),
        text: text.into(),
        size: 128.,
        width: 2048.,
        color: color.into(),
        bold,
        ..Default::default()
    };
    if !font.is_empty() {
        c.font = font.into();
    }
    let mut im = crate::letters::raster(&c)?.bitmap;
    let (w, h) = im.dimensions();
    let mut area = [w, h, 0, 0];
    for (x, y, p) in im.enumerate_pixels() {
        if p[3] != 0 {
            area[0] = area[0].min(x);
            area[1] = area[1].min(y);
            area[2] = area[2].max(x + 1);
            area[3] = area[3].max(y + 1);
        }
    }
    ensure!(area[2] > area[0], "没有可绘制的文字");
    let x = area[0].saturating_sub(2);
    let y = area[1].saturating_sub(2);
    let w = (area[2] + 2).min(w) - x;
    let h = (area[3] + 2).min(h) - y;
    Ok(image::DynamicImage::ImageRgba8(
        image::imageops::crop(&mut im, x, y, w, h).to_image(),
    ))
}

impl Textures {
    pub(super) fn prepare(
        &mut self,
        p: &Project,
        c: &Clip,
        local: i64,
        dims: [f32; 2],
        managed: bool,
    ) -> Result<Vec<(usize, Arc<Print>)>> {
        let a = c.plane.as_ref().unwrap();
        let mut ready = Vec::with_capacity(a.artwork.len());
        for (ix, i) in a.artwork.iter().enumerate().filter(|(_, i)| i.visible()) {
            let source = i.asset().map(|id| p.asset(id)).transpose()?;
            let sample = match &i.content {
                Content::Video(v) => {
                    let Some(s) = v.sample(p, source.unwrap(), local, dims) else {
                        continue;
                    };
                    Some(s)
                }
                _ => None,
            };
            // Transforms and the order on the board do not invalidate
            // high resolution paint. Only the input pixels do.
            let identity = source.map(|s| crate::memo::identity(&s.path)).transpose()?;
            if let Some(j) = self.prints.iter().position(|b| {
                b.managed == managed
                    && b.sample == sample
                    && b.content == i.content
                    && b.identity == identity
            }) {
                let texture = self.prints.remove(j).unwrap();
                let print = texture.print.clone();
                self.prints.push_back(texture);
                ready.push((ix, print));
                continue;
            }
            let mut extent = None;
            let mut sharp = match &i.content {
                Content::Video(_) => {
                    extent = Some(dims);
                    self.decoders.texture(
                        p,
                        source.unwrap(),
                        sample.unwrap(),
                        managed,
                        c.reversed(),
                    )?
                }
                Content::Image { .. } => {
                    PrintMap::new(image::open(&source.unwrap().path)?, managed)
                }
                Content::Text {
                    text,
                    color,
                    font,
                    bold,
                } => PrintMap::new(type_image(text, font, color, *bold)?, managed),
                Content::Stroke {
                    color,
                    diameter,
                    points,
                } => {
                    let (im, dims) = stroke::texture(color, *diameter, points);
                    extent = Some(dims);
                    PrintMap::new(im, managed)
                }
            };
            let (w, h) = sharp.size();
            let size = w.max(h);
            if size > 2048 {
                let k = 2048. / size as f32;
                sharp = sharp.resize(
                    (w as f32 * k).round().max(1.) as u32,
                    (h as f32 * k).round().max(1.) as u32,
                    image::imageops::FilterType::Triangle,
                );
            }
            let print = Arc::new(Print {
                display_bars: None,
                key: String::new(),
                owner: Default::default(),
                response: Default::default(),
                cells: Vec::new(),
                display: extent.unwrap_or([w as f32, h as f32]),
                advance: w as f32,
                prefilter: sharp.pyramid(sample.is_some()),
                sharp,
                ink_spans: OnceLock::new(),
                supersampled: false,
            });
            let bytes = |p: &Print| {
                p.sharp.bytes() + p.prefilter.iter().map(PrintMap::bytes).sum::<usize>()
            };
            self.bytes += bytes(&print);
            while self.bytes > 48 << 20
                && let Some(old) = self.prints.pop_front()
            {
                self.bytes -= bytes(&old.print);
            }
            self.prints.push_back(Texture {
                content: i.content.clone(),
                identity,
                sample,
                managed,
                print: print.clone(),
            });
            ready.push((ix, print));
        }
        Ok(ready)
    }
}

/// Inverse affine transforms are frame constants. Apply them in material
/// coordinates after undoing motion and bending, before occlusion and masks.
pub(super) struct Stamp<'a> {
    center: [f32; 2],
    du: [f32; 2],
    dv: [f32; 2],
    opacity: f32,
    filter: Option<optics::Filter<'a>>,
    texture: &'a PrintMap,
    edge: [f32; 2],
}

impl<'a> Stamp<'a> {
    pub(super) fn build(
        i: &Item,
        print: &'a Print,
        frame: &RgbaImage,
        a: &Plane,
        f: i64,
        warp: H,
        dims: [f32; 2],
        lens: &OnceLock<[f32; 2]>,
    ) -> Self {
        let (si, co) = i.angle.to_radians().sin_cos();
        let [w, h] = dims;
        let width = i.width * w;
        let height = width * print.display[1] / print.display[0];
        let [rw, rh] = size(warp.quad());
        let edge = [
            width * (co * rw / w).hypot(si * rh / h),
            height * (si * rw / w).hypot(co * rh / h),
        ];
        let filter = optics::Filter::new(
            frame,
            a,
            f,
            print,
            warp,
            dims,
            width / print.display[0],
            [si, co],
            0.,
            lens,
        );
        // Legacy planes lack a lens profile. Select a mip level once per
        // insert per frame, independently of where it lands on the surface.
        let mut texture = &print.sharp;
        if filter.is_none() {
            let shrink = (texture.width() as f32 / edge[0]).max(texture.height() as f32 / edge[1]);
            let level = (shrink.log2().round() as usize).min(print.prefilter.len());
            if level > 0 {
                texture = &print.prefilter[level - 1];
            }
        }
        Self {
            center: [i.x, i.y],
            du: [co * w / width, si * h / width],
            dv: [-si * w / height, co * h / height],
            opacity: i.opacity,
            filter,
            texture,
            edge,
        }
    }

    #[inline]
    pub(super) fn sample(&self, at: [f32; 2], motion: Option<[f32; 2]>) -> Option<[f32; 4]> {
        let x = at[0] - self.center[0];
        let y = at[1] - self.center[1];
        let u = x * self.du[0] + y * self.du[1] + 0.5;
        let v = x * self.dv[0] + y * self.dv[1] + 0.5;
        if !(0.0..1.).contains(&u) || !(0.0..1.).contains(&v) {
            return None;
        }
        let p = self.texture;
        let (w, h) = (p.width() as f32, p.height() as f32);
        let texel = if let Some(filter) = &self.filter {
            let shift = motion.map(|[x, y]| {
                [
                    (x * self.du[0] + y * self.du[1]) * w,
                    (x * self.dv[0] + y * self.dv[1]) * h,
                ]
            });
            filter.sample(u, v, shift)
        } else {
            p.sample(u * w - 0.5, v * h - 0.5)
        };
        if texel[3] <= 0. {
            return None;
        }
        let edge = (u.min(1. - u) * self.edge[0]).min(v.min(1. - v) * self.edge[1]);
        let k = self.opacity * (edge + 0.5).min(1.);
        Some(texel.map(|v| v * k))
    }
}

/// A front view is a fresh sample of the current source. No pixel from a
/// preview, no rectified plate and no screen-space transform enters the edit.
pub struct View {
    pub info: Value,
    pub image: RgbaImage,
}
impl View {
    pub fn png(&self) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        image::codecs::png::PngEncoder::new(&mut bytes).write_image(
            self.image.as_raw(),
            self.image.width(),
            self.image.height(),
            image::ExtendedColorType::Rgba8,
        )?;
        Ok(bytes)
    }
}

// Cache first and last non-transparent ink per row, only on demand in
// the editor. Rectangular padding or the transparent corners of a rotated
// logo must not make a clipping warning. The four edge extrema of every
// raster row are sufficient for an affine placement.
impl Print {
    fn spans(&self, stamp: &RgbaImage) -> &[[f32; 3]] {
        self.ink_spans.get_or_init(|| {
            stamp
                .as_raw()
                .chunks_exact(4 * stamp.width() as usize)
                .enumerate()
                .filter_map(|(y, bytes)| {
                    let row = bytes.chunks_exact(4);
                    let l = row.clone().position(|p| p[3] >= 16)?;
                    let r = stamp.width() as usize - row.rev().position(|p| p[3] >= 16)?;
                    Some([l as f32, r as f32, y as f32])
                })
                .collect()
        })
    }

    /// Painted rows and columns as fractions of the display box, using the
    /// same 16/255 threshold as the clipping check. Linear prints keep the box.
    fn ink(&self) -> Option<[f32; 4]> {
        let PrintMap::Byte(stamp) = &self.sharp else {
            return Some([0., 0., 1., 1.]);
        };
        let spans = self.spans(stamp);
        let (w, h) = (stamp.width() as f32, stamp.height() as f32);
        let mut out = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for &[l, r, y] in spans {
            out = [
                out[0].min(l),
                out[1].min(y),
                out[2].max(r),
                out[3].max(y + 1.),
            ];
        }
        (!spans.is_empty()).then(|| [out[0] / w, out[1] / h, out[2] / w, out[3] / h])
    }

    fn trimmed(
        &self,
        dims: [f32; 2],
        center: [f32; 2],
        size: [f32; 2],
        degrees: f32,
    ) -> Option<[f32; 4]> {
        let [w, h] = dims;
        let [x, y] = center;
        let [bw, bh] = size;
        let (s, c) = degrees.to_radians().sin_cos();
        let half = [
            (bw * c.abs() + bh * s.abs()) * 0.5,
            (bw * s.abs() + bh * c.abs()) * 0.5,
        ];
        if x >= half[0] && x + half[0] <= w && y >= half[1] && y + half[1] <= h {
            return None;
        }
        let PrintMap::Byte(stamp) = &self.sharp else {
            return None;
        };
        let sx = bw / stamp.width() as f32;
        let sy = bh / stamp.height() as f32;
        let spans = self.spans(stamp);
        let mut over = [0f32; 4];
        for &[l, r, j] in spans {
            let u = (l + r) * 0.5 * sx - bw * 0.5;
            let v = (j + 0.5) * sy - bh * 0.5;
            let px = x + c * u - s * v;
            let py = y + s * u + c * v;
            let dx = (c.abs() * (r - l) * sx + s.abs() * sy) * 0.5;
            let dy = (s.abs() * (r - l) * sx + c.abs() * sy) * 0.5;
            for (dst, value) in over
                .iter_mut()
                .zip([dx - px, dy - py, px + dx - w, py + dy - h])
            {
                *dst = dst.max(value);
            }
        }
        over.iter().any(|&v| v > 0.5).then_some(over)
    }
}

// Draw the same prepared textures in plane coordinates, before the
// camera, lighting or occluders. The working buffer is premultiplied.
fn paste(
    image: &mut RgbaImage,
    print: &Print,
    [rw, rh]: [f32; 2],
    center: [f32; 2],
    [width, height]: [f32; 2],
    angle: f32,
    opacity: f32,
) {
    let (w, h) = image.dimensions();
    let (si, co) = angle.to_radians().sin_cos();
    let stamp = Stamp {
        center: [center[0] / rw, center[1] / rh],
        du: [co * rw / width, si * rh / width],
        dv: [-si * rw / height, co * rh / height],
        opacity,
        filter: None,
        texture: &print.sharp,
        edge: [width * w as f32 / rw, height * h as f32 / rh],
    };
    let (dx, dy) = (
        (co.abs() * width + si.abs() * height) * 0.5,
        (si.abs() * width + co.abs() * height) * 0.5,
    );
    let left = ((center[0] - dx) / rw * w as f32) as u32;
    let right = (((center[0] + dx) / rw * w as f32).ceil() as u32).min(w);
    image
        .as_mut()
        .par_chunks_mut(4 * w as usize)
        .enumerate()
        .for_each(|(y, row)| {
            let v = (y as f32 + 0.5) / h as f32;
            if (v * rh - center[1]).abs() > dy {
                return;
            }
            for x in left..right {
                let uv = [(x as f32 + 0.5) / w as f32, v];
                if let Some(rgba) = stamp.sample(uv, None) {
                    let dest = &mut row[4 * x as usize..][..4];
                    for (channel, fg) in dest.iter_mut().zip(rgba) {
                        *channel = (fg + *channel as f32 * (1. - rgba[3] / 255.)).round() as u8;
                    }
                }
            }
        });
}

/// Evidence in the reference chart before lighting, occlusion and compositing.
/// A donor takes precedence over estimates at each sampled site.
pub(crate) fn estimates(c: &Clip, t: i64, bound: u32) -> Result<View> {
    let plane = c.plane.as_ref().context("请选择四角平面")?;
    let hit = plane.sample(c, t).context("当前帧没有平面跟踪结果")?;
    let atlas = &plane.atlas;
    let map = atlas
        .estimates
        .as_ref()
        .context("此底图没有推算位置记录，适用于用漆面修复的独立笔画")?;
    let paint = &atlas.layers()?.paint;
    let (w, h) = paint.dimensions();
    ensure!(
        map.len() == (w as usize * h as usize).div_ceil(4),
        "漆面位置记录与底图大小不符"
    );
    let colors = [
        [69, 202, 153, 255],
        [245, 156, 58, 255],
        [91, 163, 242, 255],
        [225, 112, 176, 255],
    ];
    let mut counts = [0u32; 4];
    let mut image = RgbaImage::from_fn(w, h, |x, y| {
        if paint[(x, y)][3] == 0 {
            return Rgba([0; 4]);
        }
        let i = (y * w + x) as usize;
        let label = ((map[i / 4] >> (2 * (i % 4))) & 3) as usize;
        counts[label] += 1;
        Rgba(colors[label])
    });
    ensure!(
        counts[0] == atlas.used && counts.iter().sum::<u32>() == atlas.pixels,
        "漆面位置记录与修复范围不符"
    );
    let edge = w.max(h);
    if edge != bound {
        let size = |v: u32| ((v * bound + edge / 2) / edge).max(1);
        image = image::imageops::resize(
            &image,
            size(w),
            size(h),
            image::imageops::FilterType::Nearest,
        );
    }
    let info = json!({
        "id":c.id, "frame":t, "mode":"estimates", "size":image.dimensions(),
        "space":"atlas", "reference":[w,h], "base":c.timeline(plane.base),
        "quad":hit.q, "score":hit.score, "fromVideo":atlas.used,
        "observed":{"rgba":colors[0],"pixels":counts[0]},
        "donors":atlas.clean.iter().map(|&f| c.timeline(f)).collect::<Vec<_>>(),
        "spatial":{"rgba":colors[1],"pixels":counts[1]},
        "directional":{"rgba":colors[2],"pixels":counts[2]},
        "transmitted":{"rgba":colors[3],"pixels":counts[3]}
    });
    Ok(View { info, image })
}

pub(crate) fn view(
    cache: &mut Cache,
    p: &Project,
    c: &Clip,
    t: i64,
    mode: &str,
    bound: u32,
    image: Option<&RgbaImage>,
) -> Result<View> {
    let a = c.plane.as_ref().context("请选择四角平面")?;
    let hit = a.sample(c, t).context("当前帧没有平面跟踪结果")?;
    let (w, h) = if let Some(image) = image {
        image.dimensions()
    } else {
        crate::media::fit(p, p.asset(&p.clip(&c.parent)?.asset)?)
    };
    let q = sized(hit.q, w as f32, h as f32);
    let dims = a.design_size(w, h)?;
    let [rw, rh] = dims;
    let k = bound as f32 / rw.max(rh);
    let ow = (rw * k).round().max(1.) as u32;
    let oh = (rh * k).round().max(1.) as u32;
    let projection = mapping::Projection::new(q, a, c, t);
    let mut im = RgbaImage::new(ow, oh);
    if let Some(image) = image {
        im.as_mut()
            .par_chunks_mut(4 * ow as usize)
            .enumerate()
            .for_each(|(y, row)| {
                for (x, pixel) in row.chunks_exact_mut(4).enumerate() {
                    let uv = [(x as f32 + 0.5) / ow as f32, (y as f32 + 0.5) / oh as f32];
                    if let Some([x, y]) = projection.project(uv)
                        && x >= 0.
                        && x < w as f32
                        && y >= 0.
                        && y < h as f32
                    {
                        pixel.copy_from_slice(
                            &read(image, x - 0.5, y - 0.5).map(|p| (p + 0.5) as u8),
                        );
                    }
                }
            });
    }
    let scale = c.val("scale", t) as f32;
    let angle = c.val("angle", t) as f32;
    let (si, co) = angle.to_radians().sin_cos();
    let offset = [c.val("x", t) as f32, c.val("y", t) as f32];
    let mut metrics = None;
    let mut clipped = Vec::new();
    let mut borrowed = Vec::new();
    let mut segmented = false;
    let mut lit_sign = false;
    let kept = crate::template::original_word(c);
    let primary = cache.content(p, c, a, dims, false)?.map(|print| {
        let anchor = match c.align.as_str() {
            "left" => -0.5,
            "right" => 0.5,
            _ => 0.,
        };
        let gap = anchor * (c.width as f32 - print.advance);
        metrics = Some((print.display, gap));
        let shift = scale * gap;
        let center = [
            0.5 * rw + offset[0] + shift * co,
            0.5 * rh + offset[1] + shift * si,
        ];
        if !kept {
            borrowed.extend(
                print
                    .cells
                    .iter()
                    .filter(|cell| cell.print.response.sampled)
                    .map(|cell| cell.first),
            );
        }
        if let Some(display) = &print.display_bars {
            segmented = true;
            if mode == "layers"
                && let Ok(layers) = a.atlas.layers()
            {
                display.draw(&mut im, &layers.old);
            }
            return json!({"x":0.5,"y":0.5,"width":1.,"height":1.});
        }
        // The isolated art keeps the reference footprint of a lit sign.
        // Exposure, glare and motion belong to the camera composite only.
        let mut extent = print.display.map(|v| v * scale);
        let mut center = center;
        if !kept && let Some(([x, y], grow)) = amber::Amber::layout(c, a, print, dims, scale) {
            center = [rw * 0.5 + x + shift * co, rh * 0.5 + y + shift * si];
            extent = [extent[0] * grow[0], extent[1] * grow[1]];
            lit_sign = true;
        }
        if mode == "layers" && !borrowed.is_empty() {
            numerals::draw(
                &mut im,
                print,
                dims,
                center,
                scale,
                angle,
                &a.atlas.ink_ramp,
            );
        } else if mode == "layers" && !kept {
            paste(
                &mut im,
                print,
                dims,
                center,
                extent,
                angle,
                1.,
            );
        }
        if !kept && let Some(edges) = print.trimmed(dims, center, extent, angle) {
            clipped.push(json!({"key":null,"edges":edges}));
        }
        json!({
            "x":center[0]/rw,"y":center[1]/rh,
            "width":extent[0]/rw,"height":extent[1]/rh
        })
    });
    let mut boxes = serde_json::Map::new();
    let mut screens = serde_json::Map::new();
    for item in &a.artwork {
        if let Content::Video(v) = &item.content {
            let frames = p.frames(p.asset(&v.asset)?);
            let frame = v.frame(hit.f, frames);
            screens.insert(item.key.clone(), json!({
                "frame": frame, "frames": frames, "local": hit.f, "active": item.visible() && frame.is_some()
            }));
        }
    }
    let textures = cache.artwork.prepare(p, c, hit.f, dims, false)?;
    let fit = metrics.and_then(|m| arrangement(c, t, dims, m, &textures));
    for (index, tex) in textures {
        let item = &a.artwork[index];
        let height = item.width * rw / rh * tex.display[1] / tex.display[0];
        if mode == "layers" {
            paste(
                &mut im,
                &tex,
                dims,
                [item.x * rw, item.y * rh],
                [item.width * rw, height * rh],
                item.angle,
                item.opacity,
            );
        }
        if let Some(edges) = tex.trimmed(
            dims,
            [item.x * rw, item.y * rh],
            [item.width * rw, height * rh],
            item.angle,
        ) {
            clipped.push(json!({"key":item.key,"edges":edges}));
        }
        boxes.insert(
            item.key.clone(),
            json!({"height":height,"width":item.width}),
        );
    }
    if mode == "layers" {
        let opacity = (c.val("opacity", t) * c.fade(t)) as f32;
        for pixel in im.pixels_mut() {
            let alpha = pixel[3];
            if alpha != 0 {
                for channel in &mut pixel.0[..3] {
                    *channel = (*channel as f32 * 255. / alpha as f32).round() as u8;
                }
                pixel[3] = (alpha as f32 * opacity).round() as u8;
            }
        }
    }
    let fonts = if !kept && c.decal().is_none() && !c.text.is_empty() && crate::compose::enabled(c)
    {
        crate::compose::compose(c)?.fonts()
    } else {
        vec![]
    };
    let mut info = json!({
        "id":c.id,"frame":t,"mode":mode,"score":hit.score,
        "size":[ow,oh],"reference":dims,"aspect":a.aspect,"quad":hit.q,"mesh":projection.pose.is_some(),
        "paintArea":a.atlas.paint_area,"hasEstimates":a.atlas.estimates.is_some(),
        "paintRelief":a.atlas.relief,
        "review":hit.score < crate::plane::MIN_SCORE || projection.pose.as_ref().is_some_and(|m|m.limited),
        "primary":{"text":c.text,"original":c.original,"image":c.decal(),"scale":scale,"angle":angle,
                   "x":offset[0],"y":offset[1],"color":c.color,"bounds":primary,
                   "font":c.font,"size":c.size,"bold":c.bold,"fonts":fonts,"kept":kept,
                   "align":c.align,"tracking":c.finish.as_ref().map_or(0.,|f|f.tracking),
                   "weight":c.finish.as_ref().and_then(|f|f.weight).unwrap_or(400),
                   "shadow":c.shadow,"outline":c.outline,"opacity":c.val("opacity",t)},
        "artwork":a.artwork,"bounds":boxes,"fit":fit,"clipped":clipped,"screens":screens
    });
    if segmented {
        info["primary"]["sevenSegment"] = json!(true);
    }
    if lit_sign {
        info["primary"]["litSignFit"] = json!(true);
    }
    if let Some(digits) = &a.digits {
        let mut samples = digits.report(c);
        samples["sampledCells"] = json!(borrowed);
        info["digitSamples"] = samples;
    }
    Ok(View { info, image: im })
}

/// Fit actual painted bounds. A suggestion is a normal edit that clients
/// can change or reject. Never flatten a keyframed transform to make it fit.
fn arrangement(
    c: &Clip,
    t: i64,
    dims: [f32; 2],
    primary: ([f32; 2], f32),
    textures: &[(usize, Arc<Print>)],
) -> Option<Value> {
    if ["x", "y", "scale", "angle"]
        .iter()
        .any(|k| c.keys.get(*k).is_some_and(|v| !v.is_empty()))
    {
        return None;
    }
    let mut items = c.plane.as_ref()?.artwork.clone();
    let (mut picture, mut text) = (None, None);
    for (ix, tex) in textures {
        let item = &items[*ix];
        let slot = match item.content {
            Content::Text { .. } => &mut text,
            Content::Stroke { .. } | Content::Video(_) => continue,
            Content::Image { .. } => &mut picture,
        };
        if slot
            .replace((*ix, tex.display[0] / tex.display[1]))
            .is_some()
        {
            return None;
        }
    }
    let [w, h] = dims;
    let ([mut pw, mut ph], anchor) = primary;
    let (mut x, mut top, mut width, mut height) = (0.5 * w, 0.08 * h, 0.91 * w, 0.84 * h);
    if let Some([l, t, r, b]) = c.plane.as_ref()?.atlas.paint_area {
        x = (l + r) * w * 0.5;
        width = (r - l) * w * 0.94;
        height = (b - t) * h * 0.90;
        top = (t + b) * h * 0.5 - height * 0.5;
    }
    if let Some((ix, aspect)) = picture {
        let item = &mut items[ix];
        item.angle = 0.;
        if w > 1.45 * h {
            let block = (0.70 * h * aspect).min(0.34 * w);
            item.x = 0.045 + 0.5 * block / w;
            item.y = 0.5;
            item.width = block / w;
            let left = block + 0.026 * w;
            width -= left;
            x += left * 0.5;
        } else {
            let block = (0.28 * h * aspect).min(0.70 * w);
            item.x = 0.5;
            item.y = 0.08 + 0.5 * block / (aspect * h);
            item.width = block / w;
            let row = block / aspect + 0.04 * h;
            top += row;
            height -= row;
        }
    }
    let mut gap = 0.;
    let mut sub = 0.;
    if let Some((_, aspect)) = text {
        sub = (0.22 * height).min(0.82 * width / aspect);
        gap = 0.079 * height;
    }
    let y = top + 0.5 * (height - sub - gap);
    let mut target = c.clone();
    target.angle = 0.;
    target.x = (x - w * 0.5) as f64;
    target.y = (y - h * 0.5) as f64;
    // Moving a title changes the automatic fitting aperture. Work from
    // unscaled ink so repeated fits never magnify a previous correction.
    let page = if c.decal().is_none() && crate::compose::enabled(c) {
        let page = crate::compose::compose(&target).ok()?;
        let [l, t, r, b] = page.ink;
        pw = r - l;
        ph = b - t;
        if pw <= 0. || ph <= 0. {
            return None;
        }
        Some(page)
    } else {
        None
    };
    let size = (width / pw).min((height - sub - gap) / ph).min(30.);
    if size < 0.01 {
        return None;
    }
    if let Some(page) = page {
        let [l, t, r, b] = page.ink;
        let align = match c.align.as_str() {
            "left" => -0.5,
            "right" => 0.5,
            _ => 0.,
        };
        target.y -= (0.5 * (t + b) * size) as f64;
        let mid = target.x - (0.5 * (l + r) * size) as f64;
        // Centered text needs one evaluation. Left/right alignment moves
        // the baseline as the available horizontal extent changes.
        for _ in 0..8 {
            let scale = size / page.aperture(&target, dims).factor;
            let old = target.x;
            target.x = mid - align * (c.width * scale as f64 - page.advance * size as f64);
            target.scale = scale as f64;
            if (old - target.x).abs() < 0.01 {
                break;
            }
        }
        if target.scale > 30.
            || (target.scale as f32 * page.aperture(&target, dims).factor - size).abs() * pw > 0.5
        {
            return None;
        }
    } else {
        target.x -= (anchor * size) as f64;
        target.scale = size as f64;
    }
    if let Some((ix, aspect)) = text {
        let line = &mut items[ix];
        line.angle = 0.;
        line.width = sub * aspect / w;
        line.x = x / w;
        line.y = (y + ph * size * 0.5 + gap + sub * 0.5) / h;
    }
    if items.iter().any(|v| v.width < 0.005) {
        return None;
    }
    Some(json!({"op":"surfaceArt","id":c.id,"t":t,"artwork":items,
        "values":{"x":target.x,"y":target.y,"scale":target.scale,"angle":0.0}}))
}

/// Painted extent of one layer on the front-view design canvas, in reference
/// pixels from the top left. `ink` is the inked part of the unrotated box.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Placed {
    pub center: [f32; 2],
    pub size: [f32; 2],
    pub angle: f32,
    pub ink: [f32; 4],
}

impl Placed {
    fn point(&self, u: f32, v: f32) -> [f32; 2] {
        let (s, c) = self.angle.to_radians().sin_cos();
        let (x, y) = ((u - 0.5) * self.size[0], (v - 0.5) * self.size[1]);
        [
            self.center[0] + c * x - s * y,
            self.center[1] + s * x + c * y,
        ]
    }

    pub fn ink_center(&self) -> [f32; 2] {
        let [l, t, r, b] = self.ink;
        self.point((l + r) * 0.5, (t + b) * 0.5)
    }

    /// Width and height of the inked area before rotation.
    pub fn ink_size(&self) -> [f32; 2] {
        let [l, t, r, b] = self.ink;
        [(r - l) * self.size[0], (b - t) * self.size[1]]
    }

    fn corners(&self) -> [[f32; 2]; 4] {
        let [l, t, r, b] = self.ink;
        [[l, t], [r, t], [r, b], [l, b]].map(|[u, v]| self.point(u, v))
    }

    /// Gap between the two inked rectangles along their best separating axis.
    /// A negative value is the depth of the overlap. A clipping report cannot
    /// show this: two lines can both stay inside the plane and still collide.
    pub fn clearance(&self, other: &Self) -> f32 {
        let (a, b) = (self.corners(), other.corners());
        let mut best = f32::MIN;
        for quad in [&a, &b] {
            for i in 0..2 {
                let (dx, dy) = (quad[i + 1][0] - quad[i][0], quad[i + 1][1] - quad[i][1]);
                let len = dx.hypot(dy);
                if len < 1e-6 {
                    continue;
                }
                let axis = [dx / len, dy / len];
                let extent = |q: &[[f32; 2]; 4]| {
                    q.iter()
                        .map(|p| p[0] * axis[0] + p[1] * axis[1])
                        .fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)))
                };
                let ((a0, a1), (b0, b1)) = (extent(&a), extent(&b));
                best = best.max((b0 - a1).max(a0 - b1));
            }
        }
        best
    }
}

/// The design measured on the reference canvas without reading the source
/// frame. Placement, clipping and the fit suggestion follow `view`.
pub(crate) struct Board {
    pub dims: [f32; 2],
    pub primary: Option<Placed>,
    /// The primary still shows the original lettering of this film.
    pub kept: bool,
    /// Visible artwork with ink, by index into `plane.artwork`.
    pub items: Vec<(usize, Placed)>,
    pub clipped: Vec<Value>,
    pub fit: Option<Value>,
}

pub(crate) fn board(cache: &mut Cache, p: &Project, c: &Clip, t: i64) -> Result<Board> {
    let a = c.plane.as_ref().context("请选择四角平面")?;
    let hit = a.sample(c, t).context("当前帧没有平面跟踪结果")?;
    let (w, h) = crate::media::fit(p, p.asset(&p.clip(&c.parent)?.asset)?);
    let dims = a.design_size(w, h)?;
    let [rw, rh] = dims;
    let scale = c.val("scale", t) as f32;
    let angle = c.val("angle", t) as f32;
    let (si, co) = angle.to_radians().sin_cos();
    let offset = [c.val("x", t) as f32, c.val("y", t) as f32];
    let kept = crate::template::original_word(c);
    let mut metrics = None;
    let mut clipped = Vec::new();
    let primary = match cache.content(p, c, a, dims, false)? {
        Some(print) => {
            let anchor = match c.align.as_str() {
                "left" => -0.5,
                "right" => 0.5,
                _ => 0.,
            };
            let gap = anchor * (c.width as f32 - print.advance);
            metrics = Some((print.display, gap));
            let shift = scale * gap;
            let center = [
                0.5 * rw + offset[0] + shift * co,
                0.5 * rh + offset[1] + shift * si,
            ];
            let size = print.display.map(|v| v * scale);
            if !kept && let Some(edges) = print.trimmed(dims, center, size, angle) {
                clipped.push(json!({"key":null,"edges":edges}));
            }
            print.ink().map(|ink| Placed {
                center,
                size,
                angle,
                ink,
            })
        }
        None => None,
    };
    let textures = cache.artwork.prepare(p, c, hit.f, dims, false)?;
    let fit = metrics.and_then(|m| arrangement(c, t, dims, m, &textures));
    let mut items = Vec::with_capacity(textures.len());
    for (index, tex) in &textures {
        let item = &a.artwork[*index];
        let size = [
            item.width * rw,
            item.width * rw * tex.display[1] / tex.display[0],
        ];
        let center = [item.x * rw, item.y * rh];
        if let Some(edges) = tex.trimmed(dims, center, size, item.angle) {
            clipped.push(json!({"key":item.key,"edges":edges}));
        }
        if let Some(ink) = tex.ink() {
            let angle = item.angle;
            items.push((
                *index,
                Placed {
                    center,
                    size,
                    angle,
                    ink,
                },
            ));
        }
    }
    Ok(Board {
        dims,
        primary,
        kept,
        items,
        clipped,
        fit,
    })
}

/// Primary values that put this layer's ink at the plane-relative center and
/// width that `from` had on a plane of `from_dims`, keeping its rotation, the
/// way an artwork item keeps normalized coordinates. Measured through the same
/// prints as the renderer. None if this plane's aperture cannot reach the box.
pub(crate) fn hold(
    cache: &mut Cache,
    p: &Project,
    c: &Clip,
    t: i64,
    from: &Placed,
    from_dims: [f32; 2],
) -> Result<Option<[f64; 4]>> {
    ensure!(
        ["x", "y", "scale", "angle"]
            .iter()
            .all(|k| c.keys.get(*k).is_none_or(|v| v.is_empty())),
        "主层有位置、缩放或旋转关键帧"
    );
    let a = c.plane.as_ref().context("请选择四角平面")?;
    let (w, h) = crate::media::fit(p, p.asset(&p.clip(&c.parent)?.asset)?);
    let [rw, rh] = a.design_size(w, h)?;
    let [fx, fy] = from.ink_center();
    let goal = [fx / from_dims[0] * rw, fy / from_dims[1] * rh];
    let width = from.ink_size()[0] / from_dims[0] * rw;
    let mut probe = c.clone();
    probe.angle = from.angle as f64;
    let measure = |cache: &mut Cache, probe: &Clip| -> Result<Option<Placed>> {
        Ok(board(cache, p, probe, t)?.primary)
    };
    for _ in 0..12 {
        let Some(now) = measure(cache, &probe)? else {
            return Ok(None);
        };
        let ratio = width / now.ink_size()[0].max(1e-3);
        probe.scale *= ratio as f64;
        let Some(now) = measure(cache, &probe)? else {
            return Ok(None);
        };
        let [x, y] = now.ink_center();
        probe.x += (goal[0] - x) as f64;
        probe.y += (goal[1] - y) as f64;
        if (ratio - 1.).abs() * width < 0.05 && (goal[0] - x).hypot(goal[1] - y) < 0.05 {
            break;
        }
    }
    let Some(now) = measure(cache, &probe)? else {
        return Ok(None);
    };
    let [x, y] = now.ink_center();
    let reached = (now.ink_size()[0] - width).abs() <= 0.5
        && (goal[0] - x).hypot(goal[1] - y) <= 0.5
        && (0.01..=30.).contains(&probe.scale);
    Ok(reached.then_some([probe.x, probe.y, probe.scale, probe.angle]))
}

#[cfg(test)]
mod tests {
    use super::Placed;

    fn line(center: [f32; 2], size: [f32; 2], angle: f32) -> Placed {
        Placed {
            center,
            size,
            angle,
            ink: [0., 0., 1., 1.],
        }
    }

    #[test]
    fn clearance_separates_stacked_lines_and_reports_overlap() {
        let title = line([100., 30.], [160., 40.], 0.);
        let below = line([100., 64.], [80., 12.], 0.);
        assert!((title.clearance(&below) - 8.).abs() < 1e-4);
        let pressed = line([100., 46.], [80., 12.], 0.);
        assert!((title.clearance(&pressed) + 10.).abs() < 1e-4);
        // Inked rows only: transparent padding below the title does not count.
        let padded = Placed {
            ink: [0., 0., 1., 0.5],
            ..line([100., 40.], [160., 80.], 0.)
        };
        assert!((padded.clearance(&below) - 18.).abs() < 1e-4);
    }

    #[test]
    fn clearance_uses_rotated_boxes() {
        let tilted = line([0., 0.], [100., 10.], 45.);
        // Its axis-aligned bounds cover this point, the rotated ink does not.
        let corner = line([30., -30.], [6., 6.], 0.);
        assert!(tilted.clearance(&corner) > 10.);
        assert!(tilted.clearance(&line([20., 20.], [6., 6.], 0.)) < 0.);
    }
}
