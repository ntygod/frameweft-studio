//! User corrections live in the layer's original pixel grid. The displayed
//! artwork and risk flags follow the mask. For the original position we
//! always estimate the same plate, then apply the brush at each pixel.
use super::*;
use std::sync::OnceLock;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum Tool {
    Erase,
    Restore,
    Reset,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Stroke {
    mode: Tool,
    #[serde(default)]
    points: Vec<[f32; 2]>,
    radius: Option<f32>,
    softness: Option<f32>,
}

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Trim {
    pub mask: Matte,
    #[serde(skip)]
    display: OnceLock<Layer>,
}

impl Layer {
    pub(in crate::template) fn display(&self) -> &Layer {
        match &self.trim {
            None => self,
            Some(cut) => cut.display.get_or_init(|| self.filtered(&cut.mask)),
        }
    }

    fn filtered(&self, mask: &[u8]) -> Self {
        let mut pixels = self.rgba.to_vec();
        let mut coefficients = self.inverse.to_vec();
        let mut flags = self.uncertain.to_vec();
        let (mut peak, mut visible, mut opaque) = (0u8, 0, 0);
        let zero = if self.curve().is_some() { 128. } else { 0. };
        for (i, (p, c)) in pixels
            .chunks_exact_mut(4)
            .zip(coefficients.chunks_exact_mut(4))
            .enumerate()
        {
            let keep = mask[i];
            if keep != 255 {
                let factor = keep as f32 / 255.;
                p[3] = (p[3] as f32 * factor).round() as u8;
                if p[3] == 0 {
                    p.fill(0);
                }
                for (v, bias) in c.iter_mut().zip([zero, 128., 128., 0.]) {
                    *v = (bias + (*v as f32 - bias) * factor).round() as u8;
                }
                if keep == 0 || p[3] == 0 && flags[i] == 128 {
                    flags[i] = 0;
                }
            }
            peak = peak.max(p[3]);
            visible += usize::from(p[3] > 0);
            opaque += usize::from(p[3].max(c[3]) >= 227);
        }
        Self {
            rgba: Arc::new(Matte::new(pixels)),
            inverse: Arc::new(Matte::new(coefficients)),
            unresolved: flags.iter().filter(|&&v| v == 255).count(),
            inferred: flags.iter().filter(|&&v| v == 128).count(),
            uncertain: Arc::new(Matte::new(flags)),
            peak: peak as f32 / 255.,
            visible,
            opaque,
            trim: None,
            ..self.clone()
        }
    }

    pub(super) fn reapply(&mut self, previous: &Layer) {
        if (self.w, self.h) == (previous.w, previous.h)
            && let Some(old) = &previous.trim
        {
            self.trim = Some(Arc::new(Trim {
                mask: old.mask.clone(),
                display: OnceLock::new(),
            }));
        }
    }

    pub(super) fn paint(&mut self, strokes: &[Stroke]) -> Result<()> {
        ensure!(!strokes.is_empty(), "请先画一笔");
        let mut mask = self
            .trim
            .as_ref()
            .map(|t| t.mask.to_vec())
            .unwrap_or_else(|| vec![255; (self.w * self.h) as usize]);
        for brush in strokes {
            if matches!(brush.mode, Tool::Reset) {
                mask.fill(255);
                continue;
            }
            let ([x, y, w, _], dab) = crate::shield::footprint(
                [self.w, self.h],
                &brush.points,
                brush.radius.context("请输入修边半径")?,
                brush.softness.unwrap_or(0.15),
            )?;
            for (j, line) in dab.chunks_exact(w as usize).enumerate() {
                let start = (y as usize + j) * self.w as usize + x as usize;
                for (p, &a) in mask[start..].iter_mut().zip(line) {
                    *p = match brush.mode {
                        Tool::Erase => (*p).min(255 - a),
                        Tool::Restore => (*p).max(a),
                        Tool::Reset => unreachable!(),
                    };
                }
            }
        }
        self.trim = mask.iter().any(|&a| a != 255).then(|| {
            Arc::new(Trim {
                mask: Matte::new(mask),
                display: OnceLock::new(),
            })
        });
        ensure!(
            self.display().visible > 0,
            "已擦除整个图形，请缩小画笔或使用恢复"
        );
        Ok(())
    }
}
