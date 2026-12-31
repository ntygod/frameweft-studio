//! A static printed title can fade while the scene behind it keeps moving.
//! Borrow the locations of its strokes, never the pixels of the reference shot.
use super::*;
pub(super) mod rim;
use crate::template::{InkSpan, Stamp};

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct Fade {
    first: i64,
    pub levels: Vec<f32>,
    pub alpha: crate::cue::Matte,
    // Fractional coverage is used only for unmixing. It must never expand
    // the set of editable pixels, or change which neighbours can donate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) edge: Option<rim::Rim>,
    pub(super) width: usize,
}
impl Fade {
    pub(super) fn level(&self, local: i64) -> Option<f32> {
        self.levels.get((local - self.first) as usize).copied()
    }

    // In faint strokes the scene is still visible. Recover that signal when
    // the spatial estimate would otherwise flatten a line or moving detail.
    pub(super) fn restore(&self, c: &Clip, t: i64, g: Axes, hole: &Hole, fill: &mut [Color]) {
        let Some(level) = self.level(c.local(t)) else {
            return;
        };
        let trust = ((0.75 - level) / 0.28).clamp(0., 1.);
        if trust <= 0. || self.width == 0 {
            return;
        }
        let height = self.alpha.len() / self.width;
        let left = (g.x - g.a).round() as i64;
        let top = (g.y - g.b).round() as i64;
        for &i in &hole.pixels {
            let (x, y) = hole.xy(i);
            let u = ((x as i64 - left) as f64 * self.width as f64 / (2. * g.a)).round();
            let v = ((y as i64 - top) as f64 * height as f64 / (2. * g.b)).round();
            let a = if u >= 0. && v >= 0. && u < self.width as f64 && v < height as f64 {
                self.alpha[v as usize * self.width + u as usize] as f32 / 255. * level
            } else {
                0.
            };
            let observed = hole.data[i];
            let ground = scale(sub(observed, scale(hole.ink, a)), 1. / (1. - a));
            if ground.iter().any(|&v| !(-4.0..=259.).contains(&v)) {
                continue;
            }
            let diff = sub(ground, fill[i]);
            // A subpixel error in the reference can invert an edge, leaving a
            // dark outline where there was a bright stroke. Only recover
            // detail already present with the same contrast in this frame.
            let old = sub(observed, fill[i]);
            let agree =
                (old[0] * diff[0] + old[1] * diff[1] + old[2] * diff[2]) / norm(diff).max(1.);
            let detail = ((norm(diff).sqrt() - 18.) / 46.).clamp(0., 1.) * agree.clamp(0., 1.);
            fill[i] = add(fill[i], scale(diff, trust * detail));
        }
    }
}

pub(crate) fn supported(c: &Clip) -> bool {
    c.kind == "patch"
        && c.repair == "detail"
        && c.plane.is_none()
        && c.type_track.is_none()
        && c.tilt == 0.
        && c.motion.is_empty()
        && c.warp.is_none()
        && c.cue.is_none()
        && !c.original.is_empty()
        && c.slot
            .as_ref()
            .is_some_and(|s| s.role == "text" && s.dock.is_none())
}

/// Distance to the observed ink color in the original, ungraded source.
pub(super) fn distances(c: &Clip, im: &RgbaImage) -> (usize, Vec<u8>) {
    let [x, y, w, h] = crate::coords::pixel_rect(im.dimensions(), c.rect);
    let tone = rgb(&c.ink_color).map(f32::from);
    let mut values = Vec::with_capacity((w * h) as usize);
    for j in y..y + h {
        for i in x..x + w {
            values.push((norm(sub(color(&im[(i, j)]), tone)) / 3.).sqrt() as u8);
        }
    }
    (w as usize, values)
}

pub(super) struct Probe {
    pub reference: i64,
    width: usize,
    values: Vec<u8>,
    threshold: u8,
    pairs: Vec<(usize, usize, f32)>,
}

impl Probe {
    pub fn new(c: &Clip, im: &RgbaImage, reference: i64) -> Option<Self> {
        let (w, values) = distances(c, im);
        Self::from_grid(c, w, values, reference)
    }

    pub fn from_grid(c: &Clip, w: usize, values: Vec<u8>, reference: i64) -> Option<Self> {
        let h = values.len() / w;
        let threshold = (c.tolerance as f32 * 0.57).clamp(12., 72.) as u8;
        // A nearby point off the stroke gives a local contrast estimate.
        // Sample across both axes to handle horizontal and vertical strokes.
        let radius = (h / 12).clamp(3, 20);
        let mut pairs = Vec::new();
        for (i, &v) in values.iter().enumerate() {
            if v > threshold / 2 {
                continue;
            }
            let (x, y) = (i % w, i / w);
            let around = [
                y * w + x.saturating_sub(radius),
                y * w + (x + radius).min(w - 1),
                y.saturating_sub(radius) * w + x,
                (y + radius).min(h - 1) * w + x,
            ];
            let j = around.into_iter().max_by_key(|&k| values[k]).unwrap();
            let contrast = values[j] as f32 - v as f32;
            if contrast > 48. {
                pairs.push((i, j, contrast));
            }
        }
        // Reject a tiny highlight or a flat field with the same color.
        (pairs.len() >= 24 && pairs.len() * 2 < values.len()).then_some(Self {
            reference,
            width: w,
            values,
            threshold,
            pairs,
        })
    }

    pub fn support(&self) -> usize {
        self.pairs.len()
    }

    /// Nearby paint can fall in the loose colour tolerance for much of a
    /// shot. A well-resolved static letter also has a persistent interior.
    /// Keep its antialiased perimeter, without seeding disconnected patches.
    fn retain_strokes(&mut self, votes: &[[u32; 2]], strong: u32) {
        if strong < 4 {
            return;
        }
        let mut interior = vec![false; self.values.len()];
        let (mut cores, mut candidates) = (0, 0);
        for (i, (&[near, solid], d)) in votes.iter().zip(&mut self.values).enumerate() {
            if near * 2 < strong {
                *d = 255;
            }
            if *d <= self.threshold {
                candidates += 1;
                if solid * 4 >= strong * 3 {
                    interior[i] = true;
                    cores += 1;
                }
            }
        }
        // A fine, translucent or colour-shifted title may have no opaque
        // centre at all. Retain the contrast-based mask in that case.
        if cores < 24 || cores * 2 < candidates {
            return;
        }
        let w = self.width;
        let h = self.values.len() / w;
        let r = (h / 48 + 1).clamp(2, 5);
        for (i, d) in self.values.iter_mut().enumerate() {
            if *d > self.threshold || interior[i] {
                continue;
            }
            let (x, y) = (i % w, i / w);
            let (left, right) = (x.saturating_sub(r), (x + r + 1).min(w));
            if !(y.saturating_sub(r)..(y + r + 1).min(h))
                .any(|j| interior[j * w + left..j * w + right].contains(&true))
            {
                *d = 255;
            }
        }
    }

    /// Relative stroke contrast, not a calibrated alpha measurement.
    pub fn strength(&self, v: &[u8]) -> f32 {
        let mut estimates: Vec<_> = self
            .pairs
            .iter()
            .map(|&(i, j, scale)| (v[j] as f32 - v[i] as f32) / scale)
            .collect();
        let mid = estimates.len() / 2;
        estimates
            .select_nth_unstable_by(mid, f32::total_cmp)
            .1
            .clamp(0., 1.)
    }

    fn mask(
        &self,
        dim: &[u8],
        weakest: f32,
        first: i64,
        levels: Vec<f32>,
        clear: rim::Clear,
    ) -> Result<Arc<Stamp>> {
        // Stationary highlights (road markings, window trim) can have exactly
        // the ink color. They must also change with the fading lettering.
        let mask: Vec<_> = self
            .values
            .iter()
            .zip(dim)
            .map(|(&bright, &faint)| {
                if faint.saturating_sub(bright) < 9 {
                    return 0;
                }
                // d_ref = (1-alpha) * d_bg, d_dim = (1-weakest*alpha) * d_bg.
                let (a, b) = (bright as f32, faint as f32);
                let weight = ((b - a) / (b - weakest * a) * 255.).round() as u8;
                if bright <= self.threshold {
                    weight
                } else {
                    weight.min(127)
                }
            })
            .collect();
        let pixels = mask.iter().filter(|v| **v >= 128).count();
        ensure!(
            pixels >= 24 && pixels * 2 < mask.len(),
            "参考帧与所选帧段缺少可区分的渐变笔画"
        );
        Ok(Stamp::strokes(
            self.width,
            Fade {
                first,
                edge: clear.fit(&mask, self.width),
                levels,
                alpha: crate::cue::Matte::new(mask),
                width: self.width,
            },
        ))
    }
}

pub(crate) fn correct(
    p: &mut Project,
    id: &str,
    [start, end]: [i64; 2],
    reference: i64,
    match_fade: bool,
    mut progress: impl FnMut(f64) -> Result<()>,
) -> Result<Value> {
    let index = p
        .clips
        .iter()
        .position(|x| x.id == id)
        .ok_or_else(|| anyhow::anyhow!("请选择字层"))?;
    let c = &p.clips[index];
    ensure!(
        supported(c) && c.text != c.original,
        "请先选择已换字、位置固定的原片文字层"
    );
    ensure!(
        c.start <= start
            && start < end
            && end <= c.end()
            && c.active(reference)
            && c.applies(reference),
        "修复范围和清晰参考帧都需在同一字层内"
    );
    ensure!(
        !match_fade || !c.keys.contains_key("opacity") && c.fade_in == 0 && c.fade_out == 0,
        "已有不透明度动画，请保留现有显字节奏，只修复底图"
    );
    let parent = p.clip(&c.parent)?;
    let mut media = Media::default();
    let original = media.take_source(p, parent, reference)?;
    let mut probe = Probe::new(c, &original, reference)
        .ok_or_else(|| anyhow::anyhow!("参考帧没有清晰笔画，请换一帧"))?;
    let mut weakest = 1.;
    let mut dim = Vec::new();
    let mut curve = Vec::new();
    let mut levels = Vec::new();
    let mut strong = 0u32;
    let mut votes = vec![[0u32; 2]; probe.values.len()];
    let mut clear = rim::Clear::new(p.asset(&parent.asset)?);
    for t in start..end {
        progress((t - start) as f64 / (end - start) as f64)?;
        ensure!(c.applies(t), "第 {t} 帧没有对应的原字，请缩短范围");
        let image = media.take_source(p, parent, t)?;
        let (_, v) = distances(c, &image);
        let amount = probe.strength(&v);
        levels.push(amount);
        clear.add(c, &image, amount, &v);
        // A white roof passing behind white text may merge with a glyph
        // in the reference. Count support only while the title is legible.
        if amount >= 0.85 {
            strong += 1;
            let limit = probe.threshold + ((1. - amount) * 255.) as u8;
            let core = (probe.threshold / 3).clamp(6, 18) + ((1. - amount) * 64.) as u8;
            for ([near, solid], &distance) in votes.iter_mut().zip(&v) {
                *near += u32::from(distance <= limit);
                *solid += u32::from(distance <= core);
            }
        }
        if amount < weakest {
            weakest = amount;
            dim = v;
        }
        if match_fade {
            curve.push((c.local(t), c.opacity * amount as f64));
        }
    }
    ensure!(weakest < 0.9, "没有明显的渐变，请改选清晰参考帧或保留现状");
    probe.retain_strokes(&votes, strong);
    let mask = probe.mask(&dim, weakest, c.local(start), levels, clear)?;
    let c = &mut p.clips[index];
    let (a, b, r) = (c.local(start), c.local(end), c.local(reference));
    if match_fade {
        if start > c.start {
            curve.insert(0, (a - 1, c.opacity));
        }
        if end < c.end() {
            curve.push((b, c.opacity));
        }
        c.keys.insert("opacity".into(), curve);
    }
    // Keep both sides of a previous correction when replacing its middle.
    let spans = &mut c.slot.as_mut().unwrap().ink;
    let mut next = Vec::new();
    for s in spans.drain(..) {
        if s.start < a {
            next.push(InkSpan {
                end: s.end.min(a),
                ..s.clone()
            });
        }
        if s.end > b {
            next.push(InkSpan {
                start: s.start.max(b),
                ..s
            });
        }
    }
    next.push(InkSpan {
        start: a,
        end: b,
        reference: r,
        mask,
    });
    next.sort_by_key(|s| s.start);
    *spans = next;
    Ok(
        json!({"method":"ink","reference":reference,"matchFade":match_fade,
        "weakest":weakest,"strongFrames":strong,"visits":[[start,end]],"review":end-start}),
    )
}
