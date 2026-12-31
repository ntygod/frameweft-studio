//! Use the earlier project's geometry, never the result or its difference
//! box, to locate a predeclared region on a moving board.
use super::*;
use crate::{
    coords::{Placement, SourceUv},
    homography::H,
    media::fit,
};
use anyhow::ensure;
type Area = [f64; 4];
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Scope {
    allowed: Area,
    windows: Vec<Area>,
}

fn contains([x, y, w, h]: Area, [u, v]: [f64; 2]) -> bool {
    x <= u && u < x + w && y <= v && v < y + h
}

fn board(p: &Project, c: &Clip, t: i64) -> Result<Option<H>> {
    let parent = p.clip(&c.parent)?;
    if !crate::api::objects::present(p, c, Some(t)) || !parent.active(t) {
        return Ok(None);
    }
    let q = if let Some(a) = &c.plane {
        let Some(sample) = a.sample(c, t) else {
            return Ok(None);
        };
        sample.q
    } else {
        let (w, h) = fit(p, p.asset(&parent.asset)?);
        crate::typography::image_quad(c, t, w, h)?
    };
    let place = Placement::displayed(p, parent, t)?;
    Ok(Some(H::new(q.map(|pt| {
        place
            .canvas(SourceUv(pt.map(f64::from)))
            .0
            .map(|v| v as f32)
    }))))
}

pub fn compare_follow(
    before: &Project,
    after: &Project,
    [start, end]: [i64; 2],
    id: &str,
    request: Value,
) -> Result<Value> {
    let scope: Scope = serde_json::from_value(request)?;
    let c = before.clip(id)?;
    ensure!(
        c.kind == "patch"
            && c.plane
                .as_ref()
                .is_none_or(|a| a.mesh.as_ref().is_none_or(|m| !m.enabled)),
        "请使用上稿中的字层或四角平面，曲面请选择画布核对"
    );
    ensure!(
        (before.width, before.height, before.rate()) == (after.width, after.height, after.rate())
            && start >= 0
            && start < end
            && end <= before.duration().min(after.duration()),
        "请核对工程画幅、帧率和起止帧"
    );
    ensure!(
        valid_rect(scope.allowed)
            && (1..=64).contains(&scope.windows.len())
            && scope.windows.iter().copied().all(valid_rect),
        "请用正视坐标指定允许改动的矩形与 1–64 个检查窗"
    );
    let mut draw = Renderer::default();
    let (mut total, mut outside) = (RangeChanges::default(), RangeChanges::default());
    let mut windows: Vec<_> = scope
        .windows
        .iter()
        .map(|_| RangeChanges::default())
        .collect();
    let mut unmapped = Vec::new();
    let mut partial = Vec::new();
    for t in start..end {
        let map = board(before, c, t)?;
        if let Some(h) = map {
            // A cropped control cannot certify the hidden portion.
            let visible = |&[u, v, w, r]: &Area| {
                [[u, v], [u + w, v], [u + w, v + r], [u, v + r]]
                    .iter()
                    .all(|[a, b]| {
                        let [x, y] = h.at((2. * a - 1.) as f32, (2. * b - 1.) as f32);
                        (0.0..=before.width as f32).contains(&x)
                            && (0.0..=before.height as f32).contains(&y)
                    })
            };
            if !scope.windows.iter().all(visible) {
                crate::ranges::push(&mut partial, [t, t + 1]);
            }
        } else {
            crate::ranges::push(&mut unmapped, [t, t + 1]);
        }
        let a = draw.frame(&before.frame_view(t), t, false)?;
        let b = draw.frame(&after.frame_view(t), t, false)?;
        let inverse = map.map(H::inverse);
        let mut all = Tally::default();
        // Without a mapping nothing can be shown to be allowed.
        let mut beyond = Tally::default();
        let mut inner: Vec<_> = scope.windows.iter().map(|_| Tally::default()).collect();
        changed_pixels(&a, &b, |x, y, diff| {
            all.add(x, y, diff);
            let Some(h) = inverse else {
                beyond.add(x, y, diff);
                return;
            };
            let point = h
                .at(x as f32 + 0.5, y as f32 + 0.5)
                .map(|v| (v as f64 + 1.) * 0.5);
            if !contains(scope.allowed, point) {
                beyond.add(x, y, diff);
            }
            for (tally, &area) in inner.iter_mut().zip(&scope.windows) {
                if contains(area, point) {
                    tally.add(x, y, diff);
                }
            }
        });
        total.add(t, &all);
        outside.add(t, &beyond);
        for (window, tally) in windows.iter_mut().zip(&inner) {
            window.add(t, tally);
        }
    }
    // Frames inside the range that kept the earlier picture, by number.
    let unchanged = crate::ranges::subtract(&[[start, end]], &total.spans);
    Ok(
        json!({"before":before.revision,"after":after.revision,"layer":id,
        "range":[start,end],"frames":end-start,"same":total.changed_frames==0,"total":total,
        "unchanged":unchanged,"allowed":scope.allowed,"outside":outside,"areas":scope.windows,
        "windows":windows,"unmapped":unmapped,"partial":partial}),
    )
}
