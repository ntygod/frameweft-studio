//! Multi-layer SDR playback. Source-space restoration stays in the same
//! renderer as export. Queue only complete layer rasters on the GPU.
use super::*;
use crate::gpu::{Accelerator, Source};

impl Renderer {
    pub(super) fn stack_display(
        &mut self,
        p: &Project,
        t: i64,
        original: bool,
        display: (u32, u32),
    ) -> Result<Option<RgbaImage>> {
        let all = layers(p, t, original);
        let mut draws = all.iter().copied().filter(|c| {
            c.visual() || !original && c.lettering() && c.kind != "patch" && !c.text.is_empty()
        });
        let Some(first) = draws.next() else {
            return Ok(None);
        };
        let grid = (p.width, p.height);
        // Reels, foreground shadows and canvas docks consume intermediate
        // pixels. Smaller first plates can require a generated backdrop.
        if first.kind != "video"
            || draws.next().is_none()
            || fit(p, p.asset(&first.asset)?) != grid
            || all.iter().any(|c| {
                c.nested()
                    || c.kind == "cutout"
                    || c.slot.as_ref().is_some_and(|s| s.dock.is_some())
            })
            || p.clips
                .iter()
                .any(|c| c.lift.is_some() && !c.hidden && c.active(t))
        {
            return Ok(None);
        }

        let mut gpu = std::mem::take(&mut self.gpu);
        let result = self.draw_stack(&mut gpu, p, t, original, display, &all, first);
        self.gpu = gpu;
        result
    }

    fn draw_stack<'a>(
        &mut self,
        gpu: &mut Accelerator,
        p: &'a Project,
        t: i64,
        original: bool,
        display: (u32, u32),
        all: &[&'a Clip],
        first: &Clip,
    ) -> Result<Option<RgbaImage>> {
        let grid = (p.width, p.height);
        let Some(mut frame) = gpu.stack(grid, display) else {
            return Ok(None);
        };
        self.media.release_inactive(p, t);
        self.plates.release_inactive(p, t);
        let plain = original
            || (first.slot.is_none()
                && first.touch.is_none()
                && first.brightness == 0.
                && first.contrast == 1.
                && first.saturation == 1.
                && !all.iter().any(|a| a.parent == first.id));
        let mut native = plain.then(|| self.media.canvas_420(p, first, t)).flatten();
        // Issuing the native base draw immediately overlaps its transform
        // with decoding the inset. Otherwise retain the ordinary parallel
        // decode for two independent GOPs.
        let mut pair = if native.is_none()
            && let Some(b) = all.iter().copied().filter(|c| c.visual()).nth(1)
        {
            Some(self.media.pair(p, first, b, t)?.into_iter())
        } else {
            None
        };
        let mut shades = HashMap::new();
        let mut docked = Vec::new();
        for &c in all {
            anyhow::ensure!(!self.media.ticket.expired(), "画布已跳到新位置");
            let (x, y) = (c.val("x", t), c.val("y", t));
            let submitted = if c.visual() {
                if let Some(planes) = native.take() {
                    frame.push(Source::Native(&planes), c, t, (x, y))
                } else {
                    let mut im = match pair.as_mut().and_then(Iterator::next) {
                        Some(im) => im,
                        None => self.media.take_source(p, c, t)?,
                    };
                    if !original {
                        self.finish_source(
                            p,
                            c,
                            all,
                            t,
                            &mut im,
                            &mut shades,
                            &mut docked,
                            None,
                            None,
                        )?;
                        adjust(&mut im, c);
                    }
                    frame.push(Source::Rgba(&im), c, t, (x, y))
                }
            } else if !original
                && c.lettering()
                && c.kind != "patch"
                && let Some((label, at)) = self.label(c, c, t, x, y, grid, false)?
            {
                frame.push(Source::Rgba(&label.text.bitmap), c, t, at)
            } else {
                continue;
            };
            if !submitted {
                return Ok(None);
            }
        }
        anyhow::ensure!(!self.media.ticket.expired(), "画布已跳到新位置");
        Ok(frame.finish())
    }
}
