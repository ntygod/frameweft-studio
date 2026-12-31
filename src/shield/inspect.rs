//! Evidence is measured on this source and patch alone. A temporal change
//! is a place to look, not proof that the edit (or its subject) is wrong.
use super::*;
use crate::render::Renderer;

pub fn view(
    p: &Project,
    id: &str,
    t: i64,
    mode: &str,
    renderer: &mut Renderer,
) -> Result<RgbaImage> {
    let c = p.clip(id)?;
    ensure!(
        supported(c) && c.active(t),
        "请在改字、图形或四角平面的时段内查看"
    );
    let source = renderer.patch_plate(p, c, t)?;
    match mode {
        "source" => Ok(Arc::unwrap_or_clone(source)),
        "matte" => {
            let mut frame = Arc::unwrap_or_clone(source);
            brush::tint(p, c, p.clip(&c.parent)?, t, &mut frame);
            Ok(frame)
        }
        "before" => {
            let mut first = c.clone();
            first.shield = None;
            renderer.patch_view(p, &first, t, &source)
        }
        "after" => renderer.patch_view(p, c, t, &source),
        _ => anyhow::bail!("未知前景预览方式"),
    }
}

fn error(a: &RgbaImage, b: &RgbaImage, core: &[(u32, u32)]) -> u64 {
    core.iter()
        .map(|&at| {
            (0..3)
                .map(|i| a[at][i].abs_diff(b[at][i]) as u64)
                .sum::<u64>()
        })
        .sum()
}
fn mean(n: u64, pixels: u64) -> Option<f64> {
    (pixels > 0).then(|| (1000. * n as f64 / (3. * pixels as f64)).round() / 1000.)
}
struct History {
    original: Arc<RgbaImage>,
    result: RgbaImage,
}

// Compare the actual contribution of an edit between neighbouring frames.
// Cut boundaries are reported separately. A large camera move or an intended
// animation can also produce a peak, so never use this as a pass/fail gate.
fn peak(last: &History, raw: &RgbaImage, now: &RgbaImage) -> (f32, [f32; 4]) {
    let (w, h) = now.dimensions();
    let step = (w.max(h) / 900).max(1);
    let size = step * 16;
    let cols = w.div_ceil(size);
    let mut cells = vec![[0u32; 2]; (cols * h.div_ceil(size)) as usize];
    for y in (0..h).step_by(step as usize) {
        for x in (0..w).step_by(step as usize) {
            let at = (x, y);
            let v = &mut cells[(y / size * cols + x / size) as usize];
            v[1] += 3;
            if now[at] == raw[at] && last.result[at] == last.original[at] {
                continue;
            }
            for k in 0..3 {
                let a = now[at][k] as i32 - raw[at][k] as i32;
                let b = last.result[at][k] as i32 - last.original[at][k] as i32;
                v[0] += (a - b).unsigned_abs();
            }
        }
    }
    let mut top = 0.;
    let mut rect = [0.; 4];
    for (i, [sum, n]) in cells.into_iter().enumerate() {
        let value = sum as f32 / n.max(60) as f32;
        if value > top {
            top = value;
            let x = i as u32 % cols * size;
            let y = i as u32 / cols * size;
            rect = [
                x as f32 / w as f32,
                y as f32 / h as f32,
                size.min(w - x) as f32 / w as f32,
                size.min(h - y) as f32 / h as f32,
            ];
        }
    }
    (top, rect)
}

pub fn scan(
    p: &Project,
    id: &str,
    span: Span,
    mut progress: impl FnMut(f64) -> Result<()>,
) -> Result<Value> {
    let c = p.clip(id)?;
    let parent = p.clip(&c.parent)?;
    ensure!(
        supported(c)
            && parent.kind == "video"
            && span.inside(Span::clip(c))
            && span.inside(Span::clip(parent))
            && span.1 - span.0 <= 241,
        "请在当前图层内选择至多 241 帧"
    );
    let mut base = c.clone();
    base.shield = None;
    let mut draw = Renderer::default();
    let mut previous: Option<History> = None;
    let mut peaks = vec![];
    let mut cuts = vec![];
    let mut gaps = vec![];
    let mut count = 0;
    let mut before = 0;
    let mut after = 0;
    let mut covered = 0;
    let mut worst = 0.;
    let mut worst_frame = None;
    for t in span.0..span.1 {
        progress((t - span.0) as f64 / (span.1 - span.0) as f64)?;
        if !c.applies(t) {
            previous = None;
            gaps.push(t);
            continue;
        }
        let raw = draw.patch_plate(p, c, t)?;
        let result = draw.patch_view(p, c, t, &raw)?;
        let core = brush::core(p, c, parent, t, &raw);
        if !core.is_empty() {
            let no_guard = draw.patch_view(p, &base, t, &raw)?;
            let a = error(&no_guard, &raw, &core);
            let b = error(&result, &raw, &core);
            covered += 1;
            count += core.len() as u64;
            before += a;
            after += b;
            let average = b as f64 / core.len() as f64;
            if average > worst {
                worst = average;
                worst_frame = Some(t);
            }
        }
        if let Some(last) = previous.take() {
            if crate::reacquire::change(&last.original, &raw) > 38. {
                cuts.push(t);
            } else {
                let (value, rect) = peak(&last, &raw, &result);
                if value > 0. {
                    peaks.push((value, t, rect));
                }
            }
        }
        previous = Some(History {
            original: raw,
            result,
        });
    }
    progress(1.)?;
    peaks.sort_by(|a, b| b.0.total_cmp(&a.0));
    let peaks=peaks.into_iter().take(8).map(|(score,frame,rect)|
        json!({"frame":frame,"rect":rect,"change":(score as f64*100.).round()/100.})).collect::<Vec<_>>();
    Ok(
        json!({"id":id,"range":span,"basis":"isolated-patch","cuts":cuts,"unmatched":gaps,
        "temporalPeaks":peaks,"protected":{"frames":covered,"pixels":count,
        "meanBefore":mean(before,count),"meanAfter":mean(after,count),"worstFrame":worst_frame},
        "shield":summary(p,c)}),
    )
}
