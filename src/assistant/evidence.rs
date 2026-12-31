//! A contact sheet costs a single attachment. Reading a higher resolution
//! tile or a labelled crop uses the same explicit budget as a visual recheck.
use super::*;
use crate::scenes::{Shot, board, send_image};

impl Scope {
    pub fn sheet(&self) -> bool {
        !self.shots.is_empty()
    }
    pub(super) fn at(&self, v: &Value) -> Result<Option<Shot>> {
        if !self.sheet() {
            return Ok(None);
        }
        let i = num(v, "shot", -1);
        self.shots
            .iter()
            .find(|s| s.n as i64 == i || (i < 0 && self.shots.len() == 1))
            .cloned()
            .context("需要已分享的镜头编号")
            .map(Some)
    }
    pub(super) fn shared_ranges(&self) -> Vec<crate::ranges::Span> {
        if self.sheet() {
            crate::ranges::union(self.shots.iter().map(|s| [s.start, s.end]).collect())
        } else {
            crate::ranges::union(self.frames.iter().map(|t| [*t, *t + 1]).collect())
        }
    }
    pub(super) fn permits(&self, t: i64) -> bool {
        if !self.sheet() {
            self.frames.contains(&t)
        } else {
            self.shots.iter().any(|s| s.start <= t && t < s.end)
        }
    }
}
pub(super) struct Checkpoint {
    pub p: Arc<Project>,
    pub refs: References,
    pub changes: usize,
    pub diagnostics: usize,
    pub samples: usize,
    pub versions: Vec<usize>,
    pub attention: i64,
    pub warnings: usize,
    pub choices: Vec<Value>,
}
impl Desk {
    pub(super) fn slate(&self) -> Vec<Value> {
        self.scope
            .shots
            .iter()
            .map(|s| {
                let mut layers = self
                    .p
                    .clips
                    .iter()
                    .filter(|c| c.active(s.t) && !c.hidden)
                    .collect::<Vec<_>>();
                layers.sort_by_key(|c| std::cmp::Reverse(c.track));
                let footage = layers
                    .iter()
                    .filter(|c| matches!(c.kind.as_str(), "image" | "video"))
                    .take(6)
                    .map(|c| self.refs.label(&c.id))
                    .collect::<Vec<_>>();
                let words = self
                    .p
                    .clips
                    .iter()
                    .filter(|c| {
                        !c.hidden
                            && c.lettering()
                            && self.scope.disclose(c)
                            && c.start < s.end
                            && c.end() > s.start
                    })
                    .take(6)
                    .map(|c| json!([self.refs.label(&c.id), c.start, c.end(), brief(&c.text, 75)]))
                    .collect::<Vec<_>>();
                let note = self.scope.notes.get(&s.n);
                json!({
                    "shot":s.n,"frame":s.t,"range":[s.start,s.end],"source_ids":footage,
                    "lines":words,"note":note,"matched_xyxy":self.scope.matches.get(&s.n)
                })
            })
            .collect()
    }
    pub fn overview(&mut self) -> Result<()> {
        let preview = self.visual();
        let img = board(&preview, &self.scope.shots)?;
        for shot in &self.scope.shots {
            self.presented.insert(
                shot.t,
                SharedView {
                    t: shot.t,
                    crop: self.scope.crop,
                    snapshot: Arc::downgrade(&preview),
                },
            );
        }
        self.pics.push((
            format!(
                "按时间从左至右、从上至下。每幅上方是镜头编号。共 {} 张，尚可取证及复核 {} 张。",
                self.scope.shots.len(),
                self.scope.budget
            ),
            send_image(&img)?,
        ));
        Ok(())
    }
    pub fn can_see(&self, t: i64) -> bool {
        !self.changes.iter().any(|r| r["timeline"] == true)
            && self.scope.permits(t)
            && self.seen.len() < self.scope.budget
    }
    pub(super) fn locate(&mut self, v: &Value) -> Result<Value> {
        let items = v["hits"].as_array().context("需要镜头候选")?;
        let mut hits = vec![];
        for row in items.iter().take(12) {
            let s = self.scope.at(row)?.context("缺少镜头")?;
            let t = num(row, "frame", s.t);
            ensure!(s.start <= t && t < s.end, "帧不属于所选镜头");
            let why = brief(row["why"].as_str().unwrap_or(""), 80);
            let mut hit =
                json!({"shot":s.n,"t":t,"kind":"镜头","start":s.start,"end":s.end,"text":why});
            if row["box"].is_array() {
                hit["region"] = json!(self.relative_rect(&row["box"])?)
            }
            hits.push(hit)
        }
        self.choices = hits;
        Ok(json!({"shown":self.choices.len()}))
    }
    fn relative_rect(&self, bbox: &Value) -> Result<Rect> {
        let [l, u, r, b]: Rect = serde_json::from_value(bbox.clone())?;
        let [x, y, w, h] = self.scope.crop;
        let a = [
            x + w * l / 1000.,
            y + h * u / 1000.,
            w * (r - l) / 1000.,
            h * (b - u) / 1000.,
        ];
        ensure!(
            l >= 0.
                && u >= 0.
                && r <= 1000.
                && b <= 1000.
                && valid_rect(a)
                && a[2] * self.p.width as f64 > 3.
                && a[3] * self.p.height as f64 > 3.,
            "检查千分比框"
        );
        Ok(a)
    }
    pub(super) fn zoom(&mut self, v: &Value) -> Result<Value> {
        let shot = self.scope.at(v)?;
        let t = num(v, "frame", shot.as_ref().map_or(self.scope.t, |s| s.t));
        ensure!(
            shot.is_none_or(|s| s.start <= t && t < s.end),
            "请选择镜头内帧"
        );
        let r = if v["box"].is_array() {
            self.relative_rect(&v["box"])?
        } else {
            self.scope.crop
        };
        let i = self.views.len() + 1;
        let before = v["before"] == true;
        let detail = self.picture_at(
            t,
            before,
            &format!("放大图 {i} · {}", if before { "原工程" } else { "草稿" }),
            r,
        )?;
        self.views.push(detail);
        self.attention = t;
        Ok(
            json!({"view_id":i,"frame":t,"images_left":self.scope.budget-self.seen.len(),"coordinates":"使用该图像的相对框需传 view_id"}),
        )
    }
    pub(super) fn shared_view(&self, v: &Value) -> Result<(Arc<Project>, i64, Rect)> {
        let view = if let Some(i) = v.get("view_id") {
            let id = i.as_u64().context("请核对已分享的放大图编号")? as usize;
            self.views
                .get(id.wrapping_sub(1))
                .context("请核对已分享的放大图编号")?
        } else {
            let shot = self.scope.at(v)?;
            let t = num(v, "frame", shot.as_ref().map_or(self.scope.t, |s| s.t));
            self.presented
                .get(&t)
                .context("请先查看这一帧，局部放大图请传 view_id")?
        };
        let (t, crop) = (view.t, view.crop);
        ensure!(
            self.scope.permits(t)
                && num(v, "frame", t) == t
                && (v.get("shot").is_none()
                    || self.scope.at(v)?.is_some_and(|s| s.start <= t && t < s.end)),
            "请核对所选画面、帧号和镜头"
        );
        let p = view.snapshot.upgrade().context("该图已失效，请重新查看")?;
        Ok((p, t, crop))
    }
    pub(super) fn pick(&mut self, v: &Value) -> Result<Value> {
        let [x, y]: [f64; 2] = serde_json::from_value(v["point"].clone())?;
        ensure!(
            (0.0..=1000.).contains(&x) && (0.0..=1000.).contains(&y),
            "请在图内点选"
        );
        let (p, t, crop) = self.shared_view(v)?;
        let im = self.draw.frame(&p.frame_view(t), t, false)?;
        let tile = ground::shared(&im, crop);
        let uv = [x / 1000., y / 1000.];
        let point = [
            (crop[0] + uv[0] * crop[2]) * p.width as f64,
            (crop[1] + uv[1] * crop[3]) * p.height as f64,
        ];
        let candidates = crate::pick::shared(tile, uv);
        let layers = crate::pick::visible(&p, t, point)
            .into_iter()
            .take(12)
            .map(
                |c| json!({"id":self.refs.label(&c.id),"kind":c.kind,"manual_only":p.protected(c)}),
            )
            .collect::<Vec<_>>();
        Ok(
            json!({"frame":t,"view_id":v["view_id"],"layers":layers,"candidates":candidates,"edited":false}),
        )
    }
    pub(super) fn checked(
        &mut self,
        checkpoint: &Checkpoint,
        v: &Value,
        check: &impl Fn() -> Result<()>,
    ) -> Result<Value> {
        let mut results = vec![];
        let mut tested = vec![];
        let mut adjacent = vec![];
        let mut weak = vec![];
        let mut risks = vec![];
        let mut inspected = std::collections::HashSet::new();
        let shared = self.scope.shared_ranges();
        for row in self.changes[checkpoint.changes..].iter_mut() {
            let id = &row["id"].as_str().unwrap_or_default().to_string();
            let Some(c) = self.p.clip(id).or_else(|_| checkpoint.p.clip(id)).ok() else {
                continue;
            };
            let mut t = c.handle(self.attention);
            if let (Some(l), Some(r)) = (row["affected"][0].as_i64(), row["affected"][1].as_i64())
                && l < r
            {
                t = c.handle(t.clamp(l, r - 1))
            }
            row["t"] = t.into();
            if c.len == 0 || c.kind == "audio" {
                continue;
            }
            if !shared.is_empty()
                && inspected.insert(id.clone())
                && let Ok(layer) = self.p.clip(id)
            {
                for f in crate::quality::tracking(&self.p, layer) {
                    let spans = crate::ranges::intersect(&f.ranges, &shared);
                    if spans.is_empty() {
                        continue;
                    }
                    if let Some(&[l, r]) = spans.iter().max_by_key(|[l, r]| r - l) {
                        weak.push((
                            f.level == "info",
                            l + (r - l - 1) / 2,
                            row["ref"].clone(),
                            f.code,
                        ));
                    }
                    if risks.len() < 18 {
                        risks.push(json!({"ref":row["ref"],"code":f.code,"level":f.level,
                            "ranges":spans.iter().take(12).collect::<Vec<_>>(),"total":spans.len()}));
                    }
                }
            }
            if tested.len() >= 3 {
                continue;
            }
            let mut layout = Value::Null;
            if c.lettering() && !c.text.is_empty() && self.p.clip(id).is_ok() && c.decal().is_none()
            {
                layout = crate::audit::layout(&self.p, c, t)?;
            }
            let mut sample = json!({"ref":row["ref"],"layout":layout});
            if !tested.contains(&t) {
                check()?;
                // A small tolerance covers antialiasing and the estimated drop shadow,
                // while still flagging changes to other unselected parts of the frame.
                let allowed = if c.kind == "patch" && v["box"].is_array() && v["moving"] != true {
                    let view = self
                        .views
                        .get(num(v, "view_id", 0).wrapping_sub(1) as usize)
                        .map_or(self.scope.crop, |e| e.crop);
                    let [l, u, r, b]: Rect = serde_json::from_value(v["box"].clone())?;
                    Some([
                        view[0] + view[2] * l / 1000. - 0.02,
                        view[1] + view[3] * u / 1000. - 0.03,
                        view[2] * (r - l) / 1000. + 0.04,
                        view[3] * (b - u) / 1000. + 0.06,
                    ])
                } else {
                    None
                };
                let (delta, image) =
                    crate::audit::observed(&checkpoint.p, &self.p, t, &mut self.draw, allowed)?;
                sample["delta"] = delta;
                if (tested.is_empty() || t == self.attention)
                    && self.versions.is_empty()
                    && image.as_raw().len() <= 36 << 20
                {
                    self.observed = Some((Arc::downgrade(&self.p), t, image));
                }
                tested.push(t);
                if c.kind == "patch" && v["box"].is_array() {
                    for f in [c.start - 1, c.end()] {
                        if f >= 0
                            && f < self.p.duration().min(checkpoint.p.duration())
                            && !adjacent.iter().any(|d: &Value| d[0] == f)
                        {
                            check()?;
                            let d = crate::audit::compare(
                                &checkpoint.p,
                                &self.p,
                                f,
                                &mut self.draw,
                                None,
                            )?;
                            adjacent.push(json!([f, d["pixels"]]));
                        }
                    }
                }
            }
            self.samples.push(sample.clone());
            // The user's local audit is complete. A model only gets pixel
            // measurements from full frames the user actually shared.
            if self.scope.permits(t) && self.scope.crop == [0.,0.,1.,1.] {
                results.push(sample)
            }
        }
        // Spend unused sample slots on the middle of a questionable run.
        // A single long hold should not crowd out other changed objects.
        weak.sort_by_key(|(info, _, _, _)| *info);
        for (_, t, reference, code) in weak {
            if tested.len() >= 3 {
                break;
            }
            if tested.contains(&t) || t >= checkpoint.p.duration().min(self.p.duration()) {
                continue;
            }
            check()?;
            let delta = crate::audit::compare(&checkpoint.p, &self.p, t, &mut self.draw, None)?;
            let sample = json!({"ref":reference,"reason":code,"delta":delta});
            tested.push(t);
            self.samples.push(sample.clone());
            // The user's local audit is complete. A model only gets pixel
            // measurements from full frames the user actually shared.
            if self.scope.permits(t) && self.scope.crop == [0.,0.,1.,1.] {
                results.push(sample)
            }
        }
        if !adjacent.is_empty() {
            self.samples.push(json!({"neighbors":adjacent}));
            adjacent.retain(|row| self.scope.crop==[0.,0.,1.,1.] &&
                row[0].as_i64().is_some_and(|t|self.scope.permits(t)))
        }
        Ok(
            json!({"samples":results,"boundary_pixels":adjacent,"findings":risks,"check":"仅抽帧。track_gap 为跟踪缺口，track_weak 或 plate_weak 需复核，plate_estimated 为补绘提示。offscreen_ink 或 outside>0 需复查，确有误改可 rollback 后重试。"}),
        )
    }
    pub(super) fn revert(&mut self) -> Result<Value> {
        let prev = self.undo.take().context("没有可退回的操作")?;
        self.p = prev.p;
        self.refs = prev.refs;
        self.changes.truncate(prev.changes);
        self.samples.truncate(prev.samples);
        self.diagnostics.truncate(prev.diagnostics);
        self.versions = prev.versions;
        self.attention = prev.attention;
        self.warnings.truncate(prev.warnings);
        self.choices = prev.choices;
        Ok(json!({"reverted":true,"context":self.context()}))
    }
}
/// Keep the whole frame for negative constraints. For a small change include
/// a zoom strip from that very image. This never acquires another frame.
pub(super) fn detail(
    tile: &image::RgbaImage,
    im: &image::RgbaImage,
    samples: &[Value],
    t: i64,
) -> Option<image::RgbaImage> {
    let mut snippets = vec![];
    for item in samples.iter().rev().filter(|s| s["delta"]["frame"] == t) {
        let Ok([l, u, r, b]) = serde_json::from_value::<[u32; 4]>(item["delta"]["rect"].clone())
        else {
            continue;
        };
        let (w, h) = im.dimensions();
        if b - u > h / 4 || r - l > w / 2 {
            continue;
        }
        let (mut left, top) = (
            l.saturating_sub((r - l) / 3 + 8),
            u.saturating_sub((b - u) / 2 + 9),
        );
        let (right, bot) = ((r + (r - l) / 3 + 8).min(w), (b + (b - u) / 2 + 9).min(h));
        left = left.min(right.saturating_sub(32));
        if snippets.iter().any(|(x, _, _)| *x == [l, u, r, b]) {
            continue;
        }
        let patch = image::imageops::crop_imm(im, left, top, right - left, bot - top).to_image();
        let z = ((tile.width() as f32 * 0.48 / patch.width() as f32)
            .min(136. / patch.height() as f32))
        .min(3.);
        let (a, b) = (
            (patch.width() as f32 * z).round() as u32,
            (patch.height() as f32 * z).round() as u32,
        );
        if a < 6 || b < 6 {
            continue;
        }
        let chip = image::imageops::resize(&patch, a, b, image::imageops::FilterType::CatmullRom);
        snippets.push(([l, u, r, b], left, chip));
        if snippets.len() >= 2 {
            break;
        }
    }
    if snippets.is_empty() {
        return None;
    }
    let height = snippets.iter().map(|i| i.2.height()).max().unwrap();
    let mut out = image::RgbaImage::from_pixel(
        tile.width(),
        tile.height() + height + 16,
        image::Rgba([38, 42, 46, 255]),
    );
    image::imageops::replace(&mut out, tile, 0, 0);
    snippets.sort_by_key(|v| v.1);
    let step = tile.width() / snippets.len() as u32;
    for (i, (_, _, p)) in snippets.iter().enumerate() {
        image::imageops::replace(
            &mut out,
            p,
            (i as u32 * step + (step - p.width()) / 2) as i64,
            (tile.height() + 8 + (height - p.height()) / 2) as i64,
        )
    }
    Some(out)
}
