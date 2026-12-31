//! Operate on the very same layer list, poses, source repairs and alpha masks
//! as the compatibility renderer. Byte proxies guide analysis. Local writes
//! and foreground filtering use the original source and linear-light edits.
use super::*;
use crate::{grade::*, linear::*};
use anyhow::Context;
use std::collections::BTreeMap;
use std::sync::Arc;
#[derive(Clone, Copy, PartialEq)]
enum Focus {
    Matte,
    Input,
}
// The source alpha may have more precision than the tracking proxy.
// A manual path already has continuous coverage. Do not quantise it or
// multiply by a second, rounded copy of the same edge.
#[inline]
fn alpha16(src: u16, matte: u8, path: Option<&f32>) -> u16 {
    if let Some(&a) = path {
        ((65535. * a).round() as u16).min(src)
    } else if (src as u32 + 128) / 257 == matte as u32 {
        src
    } else {
        (matte as u16 * 257).min(src)
    }
}
fn coverage(c: &Clip, t: i64, src: &Native, matte: &Clip) -> Option<Arc<Coverage>> {
    let size = src.dimensions();
    let mut path = Vec::new();
    let [x, y, w, h] = crate::coords::pixel_rect(size, matte.region(t));
    // A tracked alpha field already contains the edge solution. A native
    // YUV source has no alpha of its own; skip all colour reconstruction.
    let patch = if matte.touch.is_none()
        && matches!(src, Native::Yuv(_))
        && let Some(hit) = matte.rig.as_ref().and_then(|r| r.sample(matte, t))
        && let Some(soft) = &hit.soft
    {
        let white = RgbaImage::from_pixel(w, h, Rgba([255; 4]));
        soft.render(
            &white,
            [0., 0., 1., 1.],
            matte.raw_motion,
            0.,
            matte.alpha_bias as f32,
        )?
    } else {
        crate::touch::cut_alpha(&proxy(src.rgb()), matte, t, Some(&mut path))
    };
    let dims = patch.dimensions();
    if dims.0 == 0 || dims.1 == 0 || x + dims.0 > size.0 || y + dims.1 > size.1 {
        return None;
    }
    let alpha = (!matches!(src, Native::Yuv(_))).then(|| src.rgb());
    let samples = patch
        .pixels()
        .enumerate()
        .map(|(i, p)| {
            let src = alpha.map_or(65535, |im| {
                im[(x + i as u32 % dims.0, y + i as u32 / dims.0)][3]
            });
            alpha16(src, p[3], path.get(i))
        })
        .collect();
    let (pose, opacity) = if c.kind == "adjustment" {
        let (cx, cy) = crate::coords::subject_center(size, matte, t);
        (
            inverse_pose(matte, t, (cx, cy)),
            (matte.val("opacity", t) * matte.fade(t)) as f32,
        )
    } else {
        let [ox, oy, ..] = if c.kind == "cutout" {
            crate::coords::pixel_rect(size, c.region(t))
        } else {
            [0; 4]
        };
        (
            [
                x as f32 - ox as f32 + dims.0 as f32 * 0.5,
                y as f32 - oy as f32 + dims.1 as f32 * 0.5,
                1.,
                0.,
            ],
            1.,
        )
    };
    Some(Arc::new(Coverage {
        dims,
        samples,
        pose,
        opacity,
    }))
}
#[derive(PartialEq, Eq)]
enum Gesture {
    Type,
    Place,
    Grade,
}
// Only for a single in-progress gesture. All opaque payloads are
// shared with the decoder or the existing GPU uploads; final edits and
// normal playback go back through the authored graph.
pub(super) struct Drag {
    gesture: Gesture,
    rev: String,
    t: i64,
    size: (u32, u32),
    sig: Vec<Option<(u64, std::time::SystemTime)>>,
    stack: Vec<Layer>,
    node: usize,
    hdr: bool,
}
impl Renderer {
    // A gesture only changes the print. Keep the underlying texture stack
    // live, keyed by revision, active clock tick and source signatures.
    pub fn type_drag(&mut self, p: &Project, t: i64, id: &str) -> Result<RgbaImage> {
        let c = p.clip(id)?;
        // A linked gesture may move the lower layers in the same frame.
        if c.kind != "patch" && c.cue.as_ref().is_some_and(|q| !q.group.is_empty()) {
            return self.frame(p, t, false);
        }
        if c.kind == "patch" || !p.managed() {
            let sig = p
                .assets
                .iter()
                .map(crate::media::signature)
                .collect::<Vec<_>>();
            let size = (p.width, p.height);
            let rev = format!("text:{}", p.revision);
            self.layer_drag = None;
            let key = (rev, t, size, id.to_owned(), sig);
            let hit = self.typing.as_ref().is_some_and(|a| a.0 == key);
            if !hit {
                self.typing = None
            }
            // Captions and other text above the dragged label still draw in
            // their original order. Never peel off a patch or a video layer.
            if !p.managed() && c.kind != "patch" {
                let list = layers(p, t, false);
                if let Some(first) = list.iter().position(|s| s.id == id)
                    && list[first..]
                        .iter()
                        .all(|a| matches!(a.kind.as_str(), "audio" | "text" | "caption"))
                {
                    if !hit {
                        let mut input = prepare(&mut self.media, p, t, false)?;
                        input.layers.truncate(first);
                        let base = self.composite(p, input)?;
                        self.typing = Some((key.clone(), Some(base), None));
                    }
                    if let Some((_, Some(base), _)) = &self.typing {
                        let mut out = base.clone();
                        for a in &list[first..] {
                            if a.lettering() {
                                self.print(&mut out, a, t, a.val("x", t), a.val("y", t))?;
                            }
                        }
                        return Ok(out);
                    }
                }
            }
            if c.kind == "patch" {
                if !hit {
                    self.typing = Some((key, None, Some(Work::default())))
                }
                self.work = self.typing.as_mut().and_then(|s| s.2.take());
                let result = if p.managed() {
                    self.monitor(p, t, false)
                } else {
                    prepare(&mut self.media, p, t, false).and_then(|v| self.composite(p, v))
                };
                if let Some(v) = &mut self.typing {
                    v.2 = self.work.take()
                }
                return result;
            }
            return self.frame(p, t, false);
        }
        self.typing = None;
        if c.text.is_empty() {
            return self.frame(p, t, false);
        }
        self.update_drag(p, t, c, Gesture::Type)
    }
    /// Transforming an independent layer changes sample coordinates, not
    /// its repaired source plate. Shadows and linked coverage, on the other
    /// hand, also change other nodes; leave those on the normal path.
    pub fn place_drag(&mut self, p: &Project, t: i64, id: &str) -> Result<RgbaImage> {
        let c = p.clip(id)?;
        if c.lettering() {
            return self.type_drag(p, t, id);
        }
        if !p.managed()
            || !(c.visual() || c.nested())
            || c.lift.is_some()
            || c.cue.is_some()
            || c.camera.is_some()
            || c.slot.is_some()
            || c.kind == "cutout" && p.clips.iter().any(|a| a.mask_link(c.matte_id()))
            || c.nested() && c.direct_reel(p, t, false)
        {
            return self.frame(p, t, false);
        }
        self.update_drag(p, t, c, Gesture::Place)
    }
    pub fn grade_drag(&mut self, p: &Project, t: i64, id: &str) -> Result<RgbaImage> {
        self.update_drag(p, t, p.clip(id)?, Gesture::Grade)
    }
    fn update_drag(
        &mut self,
        p: &Project,
        t: i64,
        c: &Clip,
        gesture: Gesture,
    ) -> Result<RgbaImage> {
        self.typing = None;
        let size = (p.width, p.height);
        let sig = p
            .assets
            .iter()
            .map(crate::media::signature)
            .collect::<Vec<_>>();
        let state = if let Some(mut g) = self.layer_drag.take().filter(|g| {
            g.gesture == gesture
                && g.rev == p.revision
                && g.t == t
                && g.size == size
                && g.sig == sig
                && g.stack[g.node].id == c.id
        }) {
            let old = &mut g.stack[g.node];
            match gesture {
                Gesture::Type => {
                    let (label, origin) = self
                        .label(c, c, t, c.val("x", t), c.val("y", t), size, true)?
                        .context("文字已不可见")?;
                    let im = label
                        .linear
                        .get_or_insert_with(|| Arc::new(Native::Rgb(widen(&label.text.bitmap))))
                        .clone();
                    *old = Layer::new(p, c, t, false, Some(im), Input::Srgb, origin);
                }
                Gesture::Place => {
                    let at = if c.kind == "cutout" {
                        crate::coords::subject_center(
                            crate::media::fit(p, p.asset(&c.asset)?),
                            c,
                            t,
                        )
                    } else {
                        (c.val("x", t), c.val("y", t))
                    };
                    old.params.geo = inverse_pose(c, t, at);
                }
                Gesture::Grade => {
                    let mut l = Layer::new(p, c, t, false, old.im.clone(), old.input, (0., 0.));
                    l.params.geo = old.params.geo;
                    if let Some(guard) = old.guard.take() {
                        l.guard(guard)
                    }
                    if c.grade.as_ref().is_some_and(|v| !v.mask.is_empty()) {
                        l.mask(old.mask.take())
                    }
                    *old = l;
                }
            }
            g
        } else {
            let (stack, hdr) = self.linear_stack(p, t, false, None)?;
            let Some(node) = stack.iter().position(|s| s.id == c.id) else {
                return Ok(self.engine.monitor(p.width, p.height, &stack, hdr));
            };
            Drag {
                gesture,
                rev: p.revision.clone(),
                t,
                size,
                sig,
                stack,
                node,
                hdr,
            }
        };
        let frame = self
            .engine
            .monitor(p.width, p.height, &state.stack, state.hdr);
        // If a neutral control elided preparation of a linked mask, we must
        // resolve it on the next non-zero gesture instead of reusing "none".
        if !c
            .grade
            .as_ref()
            .is_some_and(|v| !v.mask.is_empty() && state.stack[state.node].mask.is_none())
            && state
                .stack
                .iter()
                .filter_map(|l| l.im.as_ref())
                .map(|i| i.bytes())
                .sum::<usize>()
                <= 192 << 20
        {
            self.layer_drag = Some(state)
        }
        Ok(frame)
    }
    // Preview, transparent PNG and final output share the same foreground.
    fn subject(
        &mut self,
        p: &Project,
        c: &Clip,
        t: i64,
        plate: &Native,
        input: Input,
        src: &RgbaImage,
        original: bool,
    ) -> Result<Arc<Native>> {
        let [x, y, _, _] = pixels(src, c.region(t));
        let mut path = Vec::new();
        let mut patch = crate::touch::cut_alpha(src, c, t, Some(&mut path));
        let (w, h) = patch.dimensions();
        if w == 0 || h == 0 || x + w > src.width() || y + h > src.height() {
            return Ok(Arc::new(Native::Rgb(widen(&patch))));
        }
        let field = Space::new(input).frame(plate);
        let mut crop = imageops::crop_imm(field.im, x, y, w, h).to_image();
        let soft = !c.raw_motion
            && c.rig
                .as_ref()
                .and_then(|r| r.sample(c, t))
                .is_some_and(|hit| hit.soft.is_some());
        let changed = c.lift.as_ref().is_some_and(|v| v.mode == "replace");
        let mut rows: Vec<_> = (0..h).map(|_| local::Line::default()).collect();
        crop.as_mut()
            .par_chunks_exact_mut(w as usize * 4)
            .zip(rows.par_iter_mut())
            .enumerate()
            .for_each(|(j, (line, colors))| {
                for (i, pixel) in line.chunks_exact_mut(4).enumerate() {
                    let (u, v) = (i as u32, j as u32);
                    let matte = patch[(u, v)][3];
                    pixel[3] = alpha16(pixel[3], matte, path.get(j * w as usize + i));
                    if soft
                        && !changed
                        && let Some(color) =
                            local::edge_foreground(field, &patch, [x, y], u, v, c.spill as f32)
                    {
                        colors.set(u, local::rgba(color, pixel[3] as f32 / 65535.))
                    }
                }
            });
        let mut f = Film::new(Arc::new(plate.painted(crop, [x, y])), input);
        f.rows = rows;
        if changed {
            crate::lift::replace_native(
                p,
                c,
                t,
                &mut patch,
                &mut self.plates,
                &mut f,
                &mut self.clean.source,
            )?;
        }
        if !original {
            self.charts
                .mounted(p, c, t, src, &mut patch, Some(&mut f), Some(plate))?
        }
        Ok(f.finish())
    }
    pub(super) fn alpha16(&mut self, p: &Project, c: &Clip, t: i64, placed: bool) -> Result<Wide> {
        if !c.applies(t) {
            return Ok(Wide::new(p.width, p.height));
        }
        let (plate, input) = self.engine.sources.get(p, c, t, self.sequential)?;
        let at = crate::coords::subject_center(plate.dimensions(), c, t);
        let src = proxy(plate.rgb());
        let im = self.subject(p, c, t, &plate, input, &src, false)?;
        let (mut w, mut h) = im.dimensions();
        let mut layer = Layer::new(p, c, t, false, Some(im), input, at);
        if placed {
            (w, h) = (p.width, p.height);
            if let Some(g) = crate::lift::Shield::holdout(p, c, t, &src) {
                layer.guard(g)
            }
        } else {
            layer.params.geo = [w as f32 / 2., h as f32 / 2., 1., 0.];
            layer.params.flags[0] = 1.;
        }
        Ok(transparent(
            w,
            h,
            layer,
            p.master.hdr() || matches!(input, Input::Pq | Input::Hlg),
        ))
    }
    fn linked_grade(
        &mut self,
        p: &Project,
        c: &Clip,
        t: i64,
        raw: bool,
        src: Option<&Native>,
        layer: &mut Layer,
    ) -> Result<()> {
        if raw || layer.params.hue[3] == 0. {
            return Ok(());
        }
        let Some(g) = &c.grade else { return Ok(()) };
        if !g.mask.is_empty() {
            let mask = if let Some(m) = p.grade_source(c, t) {
                if let Some(im) = src {
                    coverage(c, t, im, m)
                } else {
                    let (im, _) = self.engine.sources.get(p, m, t, self.sequential)?;
                    coverage(c, t, &im, m)
                }
            } else {
                None
            };
            layer.mask(mask);
        }
        Ok(())
    }
    // Only sequential, colour-managed delivery can look ahead. Keep one
    // outstanding copy, never prefetch across a scrub or an interactive edit.
    pub(crate) fn deliver(
        &mut self,
        p: &Project,
        t: i64,
        n: i64,
        ahead: &mut Option<Exposure>,
    ) -> Result<Vec<u16>> {
        let timing = self
            .work
            .as_ref()
            .map(|w| (std::time::Instant::now(), w.decoding));
        let dest = Destination::video(p.delivery());
        let mut send = |f| -> Result<Exposure> {
            let (stack, hdr) = self.linear_stack(p, f, false, None)?;
            Ok(self
                .engine
                .queue(p.width, p.height, stack, dest, hdr && !dest.hdr()))
        };
        let current = if let Some(x) = ahead.take() {
            x
        } else {
            send(t)?
        };
        if t + 1 < n {
            *ahead = Some(send(t + 1)?);
        }
        let output = self.engine.resolve(current);
        if let (Some(w), Some((start, was))) = (&mut self.work, timing) {
            w.composing += start.elapsed().as_micros().saturating_sub(w.decoding - was);
            w.frames += 1;
        }
        Ok(output)
    }
    pub(crate) fn wide_frame(
        &mut self,
        p: &Project,
        t: i64,
        original: bool,
        dest: Destination,
    ) -> Result<Wide> {
        let (stack, hdr) = self.linear_stack(p, t, original, None)?;
        Ok(self
            .engine
            .draw(p.width, p.height, &stack, dest, hdr && !dest.hdr()))
    }
    pub(super) fn monitor(&mut self, p: &Project, t: i64, original: bool) -> Result<RgbaImage> {
        let (stack, hdr) = self.linear_stack(p, t, original, None)?;
        Ok(self.engine.monitor(p.width, p.height, &stack, hdr))
    }
    /// Always compose on the project grid. An SDR canvas may request
    /// a smaller readback; pixel probes and delivery never take this branch.
    pub fn display_frame(
        &mut self,
        p: &Project,
        t: i64,
        original: bool,
        w: u32,
        h: u32,
    ) -> Result<RgbaImage> {
        if self.media.ticket.canvas() {
            self.gpu.prepare(p, t);
        }
        let full = (w, h) == (p.width, p.height);
        // The display shader assigns a whole filter footprint to one
        // invocation. Use the separable CPU path for tiny thumbnails.
        if w == 0
            || h == 0
            || w > p.width
            || h > p.height
            || p.width.div_ceil(w).saturating_mul(p.height.div_ceil(h)) > 1024
        {
            return Ok(crate::preview::resize(&self.frame(p, t, original)?, w, h));
        }
        self.layer_drag = None;
        self.typing = None;
        if p.managed() {
            if full {
                return self.monitor(p, t, original);
            }
            let (stack, hdr) = self.linear_stack(p, t, original, None)?;
            return Ok(self.engine.screen((p.width, p.height), &stack, hdr, (w, h)));
        }
        if self.media.ticket.canvas()
            && p.clips.len() > 1
            && self.gpu.ready()
            && let Some(frame) = self.stack_display(p, t, original, (w, h))?
        {
            return Ok(frame);
        }
        // With a lone ungraded video there are no source-space edits to
        // consume RGBA. Keep the decoded planes until the display pass,
        // including the full-size frame requested when a drag ends.
        if self.media.ticket.canvas()
            && self.gpu.ready()
            && let [c] = p.clips.as_slice()
            && c.kind == "video"
            && !c.hidden
            && c.applies(t)
            && c.slot.is_none()
            && c.touch.is_none()
            && c.lift.is_none()
            && c.brightness == 0.
            && c.contrast == 1.
            && c.saturation == 1.
            && (c.val("scale", t) != 1. || c.val("angle", t) != 0.)
            && let Some(planes) = self.media.canvas_420(p, c, t)
        {
            anyhow::ensure!(!self.media.ticket.expired(), "画布已跳到新位置");
            let mut screen = RgbaImage::default();
            let at = (c.val("x", t), c.val("y", t));
            if self.gpu.draw(
                &mut screen,
                None,
                (p.width, p.height),
                Some((w, h)),
                c,
                t,
                at,
                Some(&planes),
            ) {
                self.plates.release_inactive(p, t);
                return Ok(screen);
            }
        }
        let input = prepare(&mut self.media, p, t, original)?;
        if full {
            return self.composite(p, input);
        }
        let canvas = self.composite_onto(p, input, None, false, Some((w, h)))?;
        if canvas.dimensions() == (w, h) {
            return Ok(canvas);
        }
        Ok(crate::preview::resize(&canvas, w, h))
    }
    // Read the input to this node, excluding later layers, the selected
    // correction and the monitor roll-off. Only the selection is persisted.
    pub fn pick_color(&mut self, p: &Project, c: &Clip, t: i64, uv: [f64; 2]) -> Result<String> {
        anyhow::ensure!(
            c.applies(t)
                && !c.hidden
                && (c.visual() || c.nested() || c.kind == "adjustment")
                && uv.iter().all(|x| (0.0..=1.0).contains(x)),
            "请在当前可见图层内取色"
        );
        let mut q = p.frame_view(t);
        let (mut w, mut h) = (p.width, p.height);
        if c.visual() || c.nested() {
            q.clips.retain(|v| v.id == c.id || v.parent == c.id);
        } else {
            q.clips.retain(|v| v.track < c.track)
        }
        let (mut stack, _) = self.linear_stack(
            &q,
            t,
            false,
            if c.visual() || c.nested() {
                Some((&c.id, Focus::Input))
            } else {
                None
            },
        )?;
        if c.visual() || c.nested() {
            let l = &mut stack[0];
            let im = l.im.as_ref().unwrap();
            (w, h) = im.dimensions();
            let x = ((uv[0] * w as f64) as u32).min(w - 1);
            let y = ((uv[1] * h as f64) as u32).min(h - 1);
            if let Some(f) = im.local() {
                anyhow::ensure!(f.at(x, y)[3] > 0., "这里是透明区域，请点在主体内");
            } else if let Native::Rgb(pic) | Native::Highlights(pic, _) = im.as_ref() {
                anyhow::ensure!(pic[(x, y)][3] > 0, "这里是透明区域，请点在主体内")
            }
            l.params.geo = [w as f32 / 2., h as f32 / 2., 1., 0.];
            l.params.flags[0] = 1.;
            l.params.sizes[2] = w as f32;
            l.params.sizes[3] = h as f32;
            l.params.hue[3] = 0.;
            l.guard = None;
            l.params.select[3] = 0.;
        }
        let pic = self.engine.draw(w, h, &stack, Destination::Key, false);
        let x = ((uv[0] * w as f64) as u32).min(w - 1);
        let y = ((uv[1] * h as f64) as u32).min(h - 1);
        let center = pic[(x, y)];
        let mut v = [0u32; 3];
        let mut n = 0;
        // Avoid picking up an adjacent edge in a small compression-noisy area.
        for j in y.saturating_sub(1)..=(y + 1).min(h - 1) {
            for i in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                let a = pic[(i, j)];
                if (0..3).all(|k| a[k].abs_diff(center[k]) < 6000) {
                    for k in 0..3 {
                        v[k] += a[k] as u32
                    }
                    n += 1;
                }
            }
        }
        let [r, g, b] = v.map(|s| (s / n + 128) / 257);
        Ok(format!("#{r:02x}{g:02x}{b:02x}"))
    }
    pub fn grade_matte(&mut self, p: &Project, t: i64, id: &str) -> Result<RgbaImage> {
        let mut q = p.frame_view(t);
        let Some(c) = q
            .clips
            .iter_mut()
            .find(|s| s.id == id && !s.hidden && s.applies(t))
        else {
            return Ok(RgbaImage::from_pixel(
                p.width,
                p.height,
                Rgba([0, 0, 0, 255]),
            ));
        };
        c.grade.get_or_insert_default().bypass = false;
        let (stack, _) = self.linear_stack(&q, t, false, Some((id, Focus::Matte)))?;
        Ok(self.engine.monitor(p.width, p.height, &stack, false))
    }
    fn linear_stack(
        &mut self,
        p: &Project,
        t: i64,
        original: bool,
        focus: Option<(&str, Focus)>,
    ) -> Result<(Vec<Layer>, bool)> {
        let list = layers(p, t, original);
        let mut video = list.iter().copied().filter(|c| c.visual() && !c.nested());
        let mut prepared = match (video.next(), video.next()) {
            (Some(a), Some(b)) => {
                let start = self.work.as_ref().map(|_| std::time::Instant::now());
                let pair = self.engine.sources.pair(p, a, b, t, self.sequential)?;
                if let (Some(w), Some(start)) = (&mut self.work, start) {
                    w.decoding += start.elapsed().as_micros();
                    w.sources += 2;
                }
                Some(pair.into_iter())
            }
            _ => None,
        };
        self.plates.release_inactive(p, t);
        let mut stack = Vec::with_capacity(list.len());
        let mut shades = HashMap::new();
        let mut hdr = p.master.hdr();
        let (w, h) = (p.width, p.height);
        for &c in &list {
            anyhow::ensure!(!self.engine.sources.ticket.expired(), "画布已跳到新位置");
            if c.kind == "audio" || c.kind == "patch" {
                continue;
            }
            let viewing = focus.filter(|(id, _)| *id == c.id).map(|(_, view)| view);
            let mut at = (c.val("x", t), c.val("y", t));
            if c.kind == "adjustment" {
                if original || c.grade.as_ref().is_none_or(|g| g.bypass) {
                    continue;
                }
                let mut l = Layer::new(p, c, t, false, None, Input::Bt709, at);
                if viewing == Some(Focus::Matte) {
                    l.show_matte();
                    l.params.flags[0] = 1.
                }
                self.linked_grade(p, c, t, false, None, &mut l)?;
                if viewing.is_some() {
                    stack.push(l);
                    return Ok((stack, false));
                }
                stack.push(l);
            } else if c.nested() {
                // Unmodified bottom groups are a stack splice. This saves a
                // full GPU round trip and retains every signed FP32 channel.
                if stack.is_empty() && viewing.is_none() && c.direct_reel(p, t, original) {
                    let (q, f) = p.local_frame(c, t)?;
                    let (children, child_hdr) = self.linear_stack(&q, f, original, None)?;
                    hdr |= child_hdr;
                    stack.extend(children);
                    continue;
                }
                let (Surface::Wide(surface), is_hdr) =
                    self.submix_image(p, c, t, original, true)?
                else {
                    unreachable!()
                };
                hdr |= is_hdr;
                let mut layer = Layer::new(p, c, t, original, Some(surface), Input::Bt709, at);
                if viewing == Some(Focus::Matte) {
                    layer.show_matte()
                }
                if viewing.is_some() {
                    return Ok((vec![layer], hdr));
                }
                stack.push(layer)
            } else if c.visual() {
                let (plate, signal) = match prepared.as_mut().and_then(|pair| pair.next()) {
                    Some(frame) => frame,
                    None => {
                        let start = self.work.as_ref().map(|_| std::time::Instant::now());
                        let frame = self.engine.sources.get(p, c, t, self.sequential)?;
                        if let (Some(w), Some(start)) = (&mut self.work, start) {
                            w.decoding += start.elapsed().as_micros();
                            w.sources += 1;
                        }
                        frame
                    }
                };
                hdr |= matches!(signal, Input::Pq | Input::Hlg);
                let mut docked = Vec::new();
                let mut guard = None;
                let im = if c.kind == "cutout" {
                    at = crate::coords::subject_center(plate.dimensions(), c, t);
                    let src = proxy(plate.rgb());
                    guard = crate::lift::Shield::holdout(p, c, t, &src);
                    if let Some(shade) = shades.get(c.id.as_str()) {
                        let mut shadow = RgbaImage::from_pixel(w, h, Rgba([255; 4]));
                        crate::lift::Shade::cast(shade, &mut shadow, c, t);
                        let mut l = Layer::flat(p, widen(&shadow), Input::Srgb, Blend::Multiply);
                        if let Some(g) = &guard {
                            l.guard(g.clone())
                        }
                        stack.push(l)
                    }
                    self.subject(p, c, t, &plate, signal, &src, original)?
                } else if !original
                    && (c.slot.is_some()
                        || c.touch.as_ref().is_some_and(|s| s.repairs() || s.clips())
                        || list
                            .iter()
                            .any(|s| s.parent == c.id && crate::bend::attachment(s).is_none())
                        || p.clips.iter().any(|o| {
                            o.lift.is_some() && !o.hidden && crate::lift::belongs(c, o, t)
                        }))
                {
                    let mut raw = proxy(plate.rgb());
                    let mut edits = Film::new(plate.clone(), signal);
                    self.finish_source(
                        p,
                        c,
                        &list,
                        t,
                        &mut raw,
                        &mut shades,
                        &mut docked,
                        Some(&mut edits),
                        Some(&plate),
                    )?;
                    edits.finish()
                } else {
                    plate.clone()
                };
                if stack.is_empty()
                    && !original
                    && c.camera.as_ref().map_or_else(
                        || c.slot.as_ref().is_some_and(|s| s.adapt),
                        |a| a.padding(c.position(t)),
                    )
                    && im.dimensions() != (w, h)
                {
                    stack.push(Layer::flat(
                        p,
                        widen(&crate::template::backdrop(&proxy(im.rgb()), w, h)),
                        signal,
                        Blend::Normal,
                    ));
                }
                let mut l = Layer::new(p, c, t, original, Some(im.clone()), signal, at);
                if let Some(g) = guard {
                    l.guard(g)
                }
                if viewing == Some(Focus::Input) {
                    return Ok((vec![l], false));
                }
                if viewing == Some(Focus::Matte) {
                    l.show_matte()
                }
                self.linked_grade(p, c, t, original, Some(&plate), &mut l)?;
                if viewing.is_some() {
                    return Ok((vec![l], false));
                }
                stack.push(l);
                if !docked.is_empty() {
                    let mut art = RgbaImage::new(w, h);
                    if self
                        .canvas
                        .as_ref()
                        .is_none_or(|v| v.dimensions() != (w, h))
                    {
                        self.canvas = Some(Arc::new(Native::Rgb(Wide::new(w, h))))
                    }
                    let mut layer = Film::new(self.canvas.as_ref().unwrap().clone(), signal);
                    for (a, tile) in docked {
                        self.overlay(p, a, t, &mut art, tile, Some(&mut layer))?
                    }
                    stack.push(Layer::new(
                        p,
                        &Clip::default(),
                        0,
                        false,
                        Some(layer.finish()),
                        signal,
                        (w as f64 / 2., h as f64 / 2.),
                    ))
                }
            } else if !original && c.lettering() {
                // Upload only the label bounds. Text opacity, rotation and subpixel
                // placement are applied by the same premultiplied sampler as video.
                if let Some((label, origin)) =
                    self.label(c, c, t, at.0, at.1, (p.width, p.height), true)?
                {
                    stack.push(Layer::new(
                        p,
                        c,
                        t,
                        false,
                        Some(
                            label
                                .linear
                                .get_or_insert_with(|| {
                                    Arc::new(Native::Rgb(widen(&label.text.bitmap)))
                                })
                                .clone(),
                        ),
                        Input::Srgb,
                        origin,
                    ))
                }
            }
        }
        anyhow::ensure!(focus.is_none(), "此图层没有可显示的调色选区");
        Ok((stack, hdr))
    }
}
// Estimate a stable set of authored controls. Quantiles ignore letterboxes,
// near-clipped lamps and a few saturated foreground colours. Neutral votes
// have more weight than chromatic ones; a single hue cannot force a cast.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Reference {
    log: [f32; 5],
    wb: [f32; 2],
    chroma: f32,
}

// The cache holds completed transparent surfaces, not another renderer or
// decoded timeline. Weak references make content edits invalidate every
// dependent parent, even while undo still owns the previous generation.
#[derive(Clone)]
pub(super) enum Surface {
    Wide(Arc<Native>),
    Byte(Arc<RgbaImage>),
}
impl Surface {
    fn bytes(&self) -> usize {
        match self {
            Self::Wide(p) => p.bytes(),
            Self::Byte(p) => p.as_raw().len(),
        }
    }
}
struct ReelInputs {
    content: u64,
    defs: Vec<(String, std::sync::Weak<crate::compound::Reel>)>,
    media: Vec<String>,
}
impl ReelInputs {
    fn matches(&self, p: &Project, content: u64) -> bool {
        self.content == content
            && self.defs.iter().all(|(id, weak)| {
                p.reels
                    .get(id)
                    .is_some_and(|r| std::ptr::eq(Arc::as_ptr(r), weak.as_ptr()))
            })
    }
    fn gather(p: &Project, c: &Clip, content: u64) -> Self {
        let mut pending = vec![&c.reel];
        let mut defs = vec![];
        let mut seen = std::collections::HashSet::new();
        let mut layers = vec![c];
        while let Some(id) = pending.pop() {
            if seen.insert(id)
                && let Some(v) = p.reels.get(id)
            {
                defs.push((id.clone(), Arc::downgrade(v)));
                pending.extend(v.clips.iter().filter(|m| m.nested()).map(|m| &m.reel));
                layers.extend(&v.clips);
            }
        }
        let media = p
            .assets
            .iter()
            .filter(|a| layers.iter().any(|l| l.uses_asset(&a.id)))
            .map(|a| a.id.clone())
            .collect();
        Self {
            content,
            defs,
            media,
        }
    }
}
pub(super) struct Tile {
    key: u64,
    deps: Arc<ReelInputs>,
    image: Surface,
    hdr: bool,
}
impl Renderer {
    pub(super) fn submix_image(
        &mut self,
        p: &Project,
        c: &Clip,
        t: i64,
        raw: bool,
        wide: bool,
    ) -> Result<(Surface, bool)> {
        use crate::soundstage::hash;
        let pos = c.position(t);
        let read = c.read_at(t);
        let f = c.local(t);
        let fraction = if read.is_some_and(|k| k.sampling == crate::retime::Sampling::Flow) {
            pos - f as f64
        } else {
            0.
        };
        let reverse = read.is_some_and(|k| k.reverse);
        // Resolve media once per linked definition, including inner image
        // overrides. Scrubbing a title shouldn't stat every file in the bin.
        let content = hash((&c.reel, serde_json::to_vec(&c.swaps)?));
        let deps = self
            .nested
            .iter()
            .find(|e| e.deps.matches(p, content))
            .map(|e| e.deps.clone())
            .unwrap_or_else(|| Arc::new(ReelInputs::gather(p, c, content)));
        let files = deps
            .media
            .iter()
            .filter_map(|id| p.asset(id).ok())
            .map(|a| {
                (
                    &a.id,
                    &a.path,
                    crate::media::signature(a),
                    a.display_rotation,
                    serde_json::to_vec(&a.signal).ok(),
                )
            })
            .collect::<Vec<_>>();
        let key = hash((
            content,
            f,
            fraction.to_bits(),
            (raw, wide, reverse),
            p.master as u8,
            p.overscan,
            p.rate(),
            files,
        ));
        if let Some(i) = self
            .nested
            .iter()
            .position(|e| e.key == key && Arc::ptr_eq(&e.deps, &deps))
        {
            let entry = self.nested.remove(i).unwrap();
            let result = (entry.image.clone(), entry.hdr);
            self.nested.push_front(entry);
            return Ok(result);
        }
        let (q, f) = p.local_frame(c, t)?;
        let (image, hdr) = if wide {
            let (stack, hdr) = self.linear_stack(&q, f, raw, None)?;
            let pixel = if stack.is_empty() {
                Wide::new(q.width, q.height)
            } else {
                self.engine
                    .draw(q.width, q.height, &stack, Destination::Reel, false)
            };
            (Surface::Wide(Arc::new(Native::Rgb(pixel))), hdr)
        } else {
            let inputs = prepare(&mut self.media, &q, f, raw)?;
            let tile = self.composite_onto(&q, inputs, None, true, None)?;
            (Surface::Byte(Arc::new(tile)), false)
        };
        let mut bytes = image.bytes();
        if bytes <= 192 << 20 {
            self.nested.retain(|e| {
                bytes += e.image.bytes();
                bytes <= 192 << 20
            });
            self.nested.truncate(11);
            self.nested.push_front(Tile {
                key,
                deps,
                image: image.clone(),
                hdr,
            });
        }
        Ok((image, hdr))
    }
}

fn stats(im: &Wide, mask: Option<&RgbaImage>) -> Result<Reference> {
    let mut points = Vec::new();
    let mut chroma = Vec::new();
    let mut sums = [0.; 2];
    let mut mass = 0.;
    let step = (im.as_raw().len() / 4 / 44000).max(1);
    for (i, p) in im.as_raw().chunks_exact(4).enumerate().step_by(step) {
        if mask.is_some_and(|m| m.as_raw()[i * 4] < 150) {
            continue;
        }
        if p[3] < 32768 {
            continue;
        }
        let c = [0, 1, 2].map(|i| s_decode(p[i] as f32 / 65535.));
        let y = luma(c);
        if !(0.001..0.988).contains(&y) {
            continue;
        }
        points.push(y.log2());
        let lo = c[0].min(c[1]).min(c[2]);
        let hi = c[0].max(c[1]).max(c[2]);
        let d = (hi - lo) / (hi + 0.01);
        chroma.push(d);
        if lo < 0.006 || hi > 0.94 || d > 0.64 {
            continue;
        }
        let k = (1. - d / 0.64).powi(3) * y.sqrt();
        sums[0] += (c[0] / c[2]).log2() * k;
        sums[1] += ((c[0] * c[2]).sqrt() / c[1]).log2() * k;
        mass += k;
    }
    anyhow::ensure!(
        points.len() > 30,
        "选区内可比较的中间亮度像素太少，请扩大选区或换一帧"
    );
    points.sort_unstable_by(f32::total_cmp);
    chroma.sort_unstable_by(f32::total_cmp);
    Ok(Reference {
        log: [10, 26, 50, 74, 90].map(|i| points[i * points.len() / 100]),
        wb: sums.map(|x| x / mass.max(points.len() as f32 * 0.012)),
        chroma: chroma[7 * chroma.len() / 10],
    })
}
// Fit the same basis used by the shader, in stops. Exposure moves the
// pivot, so the shadow and highlight weights change after every step.
// A damped 3x3 solve avoids unstable shadow corrections on flat shots.
fn fit_stops(a: &Reference, b: &Reference, weight: f32) -> [f32; 3] {
    let mut x = [0f32; 3];
    let regularizer = [0.055, 0.16, 0.16];
    for _ in 0..5 {
        let mut m = [[0f32; 4]; 3];
        for j in 0..3 {
            m[j][j] = regularizer[j];
            m[j][3] = -regularizer[j] * x[j]
        }
        for i in 0..5 {
            let y = (a.log[i] + x[0]).exp2();
            let mid = y / (y + 0.18);
            let low = (1. - mid).powi(2);
            let high = mid * mid;
            let r = weight * (b.log[i] - a.log[i]) - x[0] - x[1] * low - x[2] * high;
            let slope = 1.
                + 2. * std::f32::consts::LN_2 * mid * (1. - mid) * (mid * x[2] - (1. - mid) * x[1]);
            let j = [slope, low, high];
            let w = [0.72, 1., 1.3, 1., 0.72][i] / r.abs().max(1.);
            for k in 0..3 {
                for col in 0..3 {
                    m[k][col] += w * j[k] * j[col]
                }
                m[k][3] += w * j[k] * r;
            }
        }
        // Positive definite normal matrix (ridge penalty).
        for i in 0..3 {
            let d = m[i][i];
            for k in i..4 {
                m[i][k] /= d
            }
            for j in 0..3 {
                if j == i {
                    continue;
                }
                let s = m[j][i];
                for k in i..4 {
                    m[j][k] -= m[i][k] * s
                }
            }
        }
        for i in 0..3 {
            x[i] = (x[i] + m[i][3]).clamp([-1.9, -1.1, -1.2][i], [1.9, 1.1, 0.85][i])
        }
    }
    x
}
pub fn balance(
    p: &Project,
    c: &Clip,
    t: i64,
    reference: Option<i64>,
) -> Result<BTreeMap<Knob, f32>> {
    let mut render = Renderer::default();
    let target = reference
        .map(|f| render.color_reference(p, f))
        .transpose()?;
    render.match_color(p, c, t, target)
}
impl Renderer {
    pub fn color_reference(&mut self, p: &Project, t: i64) -> Result<Reference> {
        anyhow::ensure!((0..p.duration()).contains(&t), "参考帧超出工程");
        stats(
            &self.wide_frame(&p.frame_view(t), t, false, Destination::Screen)?,
            None,
        )
    }
    pub fn match_color(
        &mut self,
        p: &Project,
        c: &Clip,
        t: i64,
        reference: Option<Reference>,
    ) -> Result<BTreeMap<Knob, f32>> {
        use Knob::*;
        anyhow::ensure!(
            c.applies(t) && !c.hidden,
            "请把播放头移到可见的待调色片段内"
        );
        let mask = if c
            .grade
            .as_ref()
            .is_some_and(|g| !g.mask.is_empty() || !g.key.is_empty() || g.ellipse.is_some())
        {
            Some(self.grade_matte(p, t, &c.id)?)
        } else {
            None
        };
        let mut q = p.frame_view(t);
        if c.visual() || c.nested() {
            q.clips.retain(|s| s.id == c.id);
            let v = q
                .clips
                .first_mut()
                .ok_or_else(|| anyhow::anyhow!("当前帧中没有可测量的素材"))?;
            // Retain the user's other controls. The resulting correction replaces
            // these six knobs; measuring them again would make repeat clicks drift.
            for k in [Exposure, Shadows, Highlights, Temperature, Tint, Saturation] {
                if let Some(g) = &mut v.grade {
                    g.values.remove(&k);
                }
                v.keys.remove(k.name());
            }
            if let Some(g) = &mut v.grade {
                g.bypass = false;
            }
        } else {
            q.clips.retain(|s| s.track < c.track)
        }
        let a = stats(
            &self.wide_frame(&q, t, false, Destination::Screen)?,
            mask.as_ref(),
        )?;
        let weight = if reference.is_some() { 0.91 } else { 0.51 };
        let b = reference.unwrap_or(Reference {
            log: [-5.6, -4., -2.55, -1.45, -0.55],
            wb: [0., 0.],
            chroma: a.chroma,
        });
        let [gain, low, hi] = fit_stops(&a, &b, weight);
        // Invert the white-balance control matrix in log chromaticity.
        let u = (b.wb[0] - a.wb[0]) * weight;
        let v = (b.wb[1] - a.wb[1]) * weight;
        let temp = (0.7 * u - 0.04 * v) / 1.018;
        let tint = (0.075 * u + 1.45 * v) / 1.018;
        let mut values = BTreeMap::from([
            (Exposure, gain),
            (Shadows, low),
            (Highlights, hi),
            (Temperature, temp.clamp(-0.5, 0.5)),
            (Tint, tint.clamp(-0.42, 0.42)),
            (
                Saturation,
                ((b.chroma + 0.13) / (a.chroma + 0.13)).clamp(0.72, 1.28),
            ),
        ]);
        if !c
            .grade
            .as_ref()
            .is_some_and(|g| g.values.contains_key(&Skin))
            && !c.keys.contains_key(Skin.name())
        {
            values.insert(Skin, 0.38);
        }
        Ok(values)
    }
}
