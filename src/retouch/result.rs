//! Review the result in canvas space, including layers above the repair.
//! These are places to look, not pass/fail findings or a substitute for audits.
use super::*;
use crate::{
    coords::{Placement, SourceUv},
    homography::H,
    plane::corners,
    render::Renderer,
};
use serde::Serialize;
mod priority;

const WIDTH: usize = 320;
const BUDGET: i64 = 180;

struct Grid {
    map: H,
    rows: usize,
    tone: Color,
}
impl Grid {
    fn at(p: &Project, c: &Clip, t: i64) -> Result<Self> {
        let parent = p.clip(&c.parent)?;
        let place = Placement::displayed(p, parent, t)?;
        let q = c
            .plane
            .as_ref()
            .and_then(|plane| plane.sample(c, t))
            .map_or_else(|| corners(c.region(t)), |f| f.q);
        let map = H::new(q.map(|uv| {
            place
                .canvas(SourceUv(uv.map(f64::from)))
                .0
                .map(|x| x as f32)
        }));
        let ratio = (c.rect[3] * p.height as f64) / (c.rect[2] * p.width as f64);
        Ok(Self {
            map,
            rows: (WIDTH as f64 * ratio).round().clamp(24., 160.) as usize,
            tone: rgb(&c.ink_color).map(f32::from),
        })
    }

    // The same chart is sampled three times. A moving board does not move
    // the check window from the first letter to the middle of the word.
    fn read(&self, frame: &RgbaImage) -> Vec<u8> {
        let mut v = Vec::with_capacity(WIDTH * self.rows);
        for y in 0..self.rows {
            for x in 0..WIDTH {
                let [i, j] = self.map.at(
                    (2 * x + 1) as f32 / WIDTH as f32 - 1.,
                    (2 * y + 1) as f32 / self.rows as f32 - 1.,
                );
                let p = &frame[(
                    (i as u32).min(frame.width() - 1),
                    (j as u32).min(frame.height() - 1),
                )];
                v.push((norm(sub(color(p), self.tone)) / 3.).sqrt() as u8);
            }
        }
        v
    }

    fn region(&self, p: &Project, left: f32, right: f32) -> [f32; 4] {
        let q =
            [[left, -1.], [right, -1.], [right, 1.], [left, 1.]].map(|[a, b]| self.map.at(a, b));
        let (mut x, mut y, mut r, mut b) = (1f32, 1f32, 0f32, 0f32);
        for [i, j] in q {
            let i = (i / p.width as f32).clamp(0., 1.);
            let j = (j / p.height as f32).clamp(0., 1.);
            x = x.min(i);
            y = y.min(j);
            r = r.max(i);
            b = b.max(j);
        }
        [x, y, r - x, b - y]
    }
}

#[derive(Serialize)]
struct Reading {
    t: i64,
    source: Option<f32>,
    residual: Option<f32>,
    erased: f32,
    applied: f32,
    texture: [f32; 3],
    #[serde(skip_serializing_if = "Option::is_none", rename = "shapeJump")]
    shape_jump: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    samples: Option<priority::Support>,
    #[serde(skip)]
    rect: [f32; 4],
}

#[derive(Serialize)]
struct Stop {
    kind: &'static str,
    reason: &'static str,
    t: i64,
    start: i64,
    end: i64,
    rect: [f32; 4],
    score: f32,
}

// Consecutive frames of the same symptom form one review stop. Retain
// the peak frame as well as the complete observed half-open interval.
fn flag(
    list: &mut Vec<Stop>,
    t: i64,
    rect: [f32; 4],
    kind: &'static str,
    reason: &'static str,
    score: f32,
) {
    if let Some(s) = list.iter_mut().rev().find(|s| s.kind == kind && s.end == t) {
        s.end = t + 1;
        if s.score < score {
            s.t = t;
            s.score = score;
            s.rect = rect;
        }
    } else {
        list.push(Stop {
            kind,
            reason,
            t,
            start: t,
            end: t + 1,
            rect,
            score,
        });
    }
}

fn difference(a: &[u8], b: &[u8]) -> f32 {
    a.iter()
        .zip(b)
        .map(|(x, y)| x.abs_diff(*y) as u32)
        .sum::<u32>() as f32
        / a.len() as f32
}

/// Compare surviving texture outside the bright/dark stroke itself. This
/// can find a stable smear, which has very little temporal residual.
fn loss(raw: &[u8], plate: &[u8], ink: f32) -> [f32; 3] {
    let mut lost = [0f32; 3];
    for i in WIDTH..raw.len() {
        if (raw[i] as f32) < ink || raw[i].abs_diff(plate[i]) < 4 {
            continue;
        }
        let side = (i % WIDTH) * 3 / WIDTH;
        for (j, along) in [(i - WIDTH, 1), (i - usize::from(i % WIDTH != 0), WIDTH)] {
            let drop = raw[i]
                .abs_diff(raw[j])
                .saturating_sub(plate[i].abs_diff(plate[j]));
            if drop < 12 || (raw[j] as f32) < ink {
                continue;
            }
            // Removing an antialiased letter on a flat color is expected to
            // remove its edge. Look for a continuation on the repaired plate.
            let nearby = [2, 4, 8].into_iter().any(|k| {
                let d = k * along;
                (j >= d
                    && (along != 1 || j % WIDTH >= k)
                    && plate[i - d].abs_diff(plate[j - d]) > 10)
                    || (i + d < plate.len()
                        && (along != 1 || i % WIDTH + k < WIDTH)
                        && plate[i + d].abs_diff(plate[j + d]) > 10)
            });
            if nearby {
                lost[side] += drop as f32;
            }
        }
    }
    lost.map(|x| x * 1.5 / raw.len() as f32)
}

pub fn inspect_result(
    p: &Project,
    id: &str,
    range: Option<[i64; 2]>,
    mut progress: impl FnMut(f64) -> Result<()>,
) -> Result<Value> {
    let c = p.clip(id)?;
    ensure!(c.kind == "patch" && !c.hidden, "请选择可见的原片修复层");
    let parent = p.clip(&c.parent)?;
    let [first, end] = range.unwrap_or([c.start, c.end()]);
    ensure!(
        c.start <= first && first < end && end <= c.end(),
        "检查范围需在此层时段内"
    );
    let total = end - first;
    let mut before = p.clone();
    before.clips.retain(|x| x.id != id);
    let mut baseline = Renderer::sdr_reference();
    let mut probe = None;
    if ink::supported(c) && c.text != c.original {
        // A short selected interval may contain only faint frames. Use a
        // clear observation on the same appearance to measure their signal.
        for k in [1, 3, 5, 7] {
            let t = c.start + (c.len - 1) * k / 8;
            if !c.applies(t) {
                continue;
            }
            let raw = Grid::at(p, c, t)?.read(&baseline.frame(&before, t, false)?);
            if let Some(item) = ink::Probe::from_grid(c, WIDTH, raw, t)
                && probe
                    .as_ref()
                    .is_none_or(|q: &ink::Probe| item.support() > q.support())
            {
                probe = Some(item);
            }
        }
    }
    let mut outside = vec![];
    let mut candidates = vec![];
    let mut readings: Vec<Reading> = Vec::new();
    let mut trace = priority::Trace::default();
    let mut unseen = Vec::new();
    let mut cursor = first;
    let mut fades = Vec::new();
    let pad = (p.rate().hz() * 0.25).ceil() as i64;
    let start_probe = if first == c.start {
        (first - pad).max(parent.start)
    } else {
        first
    };
    let end_probe = if end == c.end() {
        (end + pad).min(parent.end())
    } else {
        end
    };
    let mut prev: Option<(i64, Vec<u8>)> = None;
    // Keep complete neighbours for the flash test, including the two
    // boundaries. A regular stride > 1 would disable that test entirely.
    let count = total.min(BUDGET);
    let samples = (0..count).map(|i| {
        if count == total {
            first + i
        } else {
            first + (i / 3) * (total - 3) / (BUDGET / 3 - 1) + i % 3
        }
    });
    for t in (start_probe..first).chain(samples).chain(end..end_probe) {
        let inside = (first..end).contains(&t);
        if inside && !c.applies(t) {
            continue;
        }
        if !inside && probe.is_none() && t != first - 1 && t != end {
            continue;
        }
        progress((t - start_probe) as f64 / (end_probe - start_probe) as f64)?;
        let at = t.clamp(first, end - 1);
        let g = Grid::at(p, c, at)?;
        let rect = g.region(p, -1., 1.);
        if rect[2] <= 0. || rect[3] <= 0. {
            continue;
        }
        let [raw, clean, result] = if inside {
            baseline.inspect_patch(p, &before, t, id, |im| g.read(im))?
        } else {
            [g.read(&baseline.frame(&before, t, false)?), vec![], vec![]]
        };
        let source = probe.as_ref().map(|q| q.strength(&raw));
        if (t == first || t == end)
            && let Some((at_prev, last)) = &prev
            && at_prev + 1 == t
        {
            let jump = difference(last, &raw);
            if jump > 34. {
                flag(
                    &mut candidates,
                    at,
                    rect,
                    "cut",
                    "相邻画面变化大，核对切镜边界与补底来源",
                    2. + jump / 64.,
                );
            }
        }
        if !inside {
            if let Some(amount) = source
                && amount > 0.055
            {
                flag(
                    &mut outside,
                    t,
                    rect,
                    "outside",
                    "范围外仍有相似笔画，仅供核对，未扩大修改范围",
                    amount,
                );
            }
            prev = Some((t, raw));
            continue;
        }
        if cursor < t {
            unseen.push([cursor, t]);
        }
        cursor = t + 1;
        let residual = probe.as_ref().map(|q| q.strength(&clean));
        let erased = difference(&raw, &clean);
        let applied = difference(&clean, &result);
        let texture = loss(&raw, &clean, (c.tolerance as f32 * 0.58).clamp(20., 82.));
        if let (Some(a), Some(b)) = (source, residual)
            && a > 0.04
            && a < 0.88
            && b > 0.04
            && b > a * 0.25
        {
            flag(
                &mut fades,
                t,
                rect,
                "fade",
                "去字底图仍有原字的对比度，检查渐变重影",
                3. + b,
            );
        }
        let samples = priority::Support::measure(c, t, texture);
        if let Some(jump) = trace.push(t, &clean, &result) {
            readings.last_mut().unwrap().shape_jump = Some(jump);
        }
        for (i, &amount) in texture.iter().enumerate() {
            if samples.is_none() && amount > priority::LOSS {
                let (kind, reason) = [
                    ("left", "左侧去字后纹理减弱，检查轮廓或遮挡"),
                    ("middle", "中间去字后纹理减弱，检查移动背景"),
                    ("right", "右侧去字后纹理减弱，检查轮廓或遮挡"),
                ][i];
                let x = -1. + i as f32 * 2. / 3.;
                flag(
                    &mut candidates,
                    t,
                    g.region(p, x, x + 2. / 3.),
                    kind,
                    reason,
                    2. * amount / (1. + amount),
                );
            }
        }
        readings.push(Reading {
            t,
            source,
            residual,
            erased,
            applied,
            texture,
            shape_jump: None,
            samples,
            rect,
        });
        prev = Some((t, raw));
    }
    if cursor < end {
        unseen.push([cursor, end]);
    }
    for x in readings.windows(3) {
        let [a, b, c] = x else { unreachable!() };
        if b.t != a.t + 1 || c.t != b.t + 1 {
            continue;
        }
        let spike = |l: f32, m: f32, r: f32| (m - l.max(r)).max(l.min(r) - m);
        let jump = spike(a.erased, b.erased, c.erased).max(spike(a.applied, b.applied, c.applied));
        // Moving colour under a large title changes the mean even with
        // perfectly steady type. Keep true dropouts ahead of texture alerts.
        let scale = if b.samples.is_some() {
            0.1 * a.applied.min(c.applied).min(a.erased.min(c.erased))
        } else {
            0.
        };
        if let Some(change) = b.shape_jump.filter(|v| *v > 0.15) {
            flag(
                &mut candidates,
                b.t,
                b.rect,
                "flash",
                "显字位置或笔画与前后帧突变，核对错位和遮挡",
                3. + change,
            );
        } else if jump > 1.5_f32.max(scale) {
            flag(
                &mut candidates,
                b.t,
                b.rect,
                "flash",
                "去字或显字的变化量与前后帧突变",
                2. + jump / 8.,
            );
        }
    }
    let suggestion = fades
        .iter()
        .max_by(|a, b| a.score.total_cmp(&b.score))
        .zip(probe.as_ref())
        .map(|(s, q)| {
            // A legible clean plate can precede the end of the original
            // animation. Show that longer choice separately, never auto-apply.
            let (mut a, mut b) = (s.start, s.end);
            let dim = |x: &Reading| x.source.is_some_and(|v| (0.03..0.96).contains(&v));
            for x in readings.iter().rev() {
                if x.t + 1 == a && dim(x) {
                    a = x.t;
                }
            }
            for x in &readings {
                if x.t == b && dim(x) {
                    b += 1;
                }
            }
            json!({
                "range":[s.start,s.end],"fadeRange":[a,b],"reference":q.reference,"reason":s.reason,
                "canMatchFade": !c.keys.contains_key("opacity") && c.fade_in==0 && c.fade_out==0
            })
        });
    // Texture loss needs a persistent observation. A single-frame change
    // is considered independently by the temporal test above.
    candidates.retain(|s| !matches!(s.kind, "left" | "middle" | "right") || s.end - s.start >= 3);
    candidates.extend(priority::peaks(p, c, &readings)?);
    candidates.extend(fades);
    candidates.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut stops = Vec::new();
    for s in candidates {
        if stops.iter().all(|v: &Stop| {
            v.t != s.t && (v.kind != s.kind || v.end + 1 < s.start || s.end + 1 < v.start)
        }) {
            stops.push(s);
            if stops.len() == 3 {
                break;
            }
        }
    }
    progress(1.)?;
    Ok(
        json!({"id":id,"range":[first,end],"total":total,"checked":readings.len(),
        "unseen":unseen,"stops":stops,"outside":outside,"repair":suggestion,
        "measurements":readings,"comparison":"withoutLayer/erase/composite"}),
    )
}
