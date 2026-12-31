//! Geometry uses the same local print coordinates as render::overlay and
//! surface::apply. Every public point is a timeline canvas pixel, even when
//! attached to a retimed shot or a moving cutout.
use super::*;
use crate::{
    coords::{Placement, SourceUv},
    homography::H,
    media::fit,
    model::Project,
};
type Point = [f64; 2];

// Visual traversal is defined in the paragraph before projection. There
// can be two carets for the same logical boundary in mixed RTL/LTR text.
fn navigation(cells: &[Cluster]) -> Vec<[u32; 3]> {
    let mut stops = Vec::<(usize, f32, [u32; 3])>::new();
    for (i, k) in cells.iter().enumerate() {
        for tail in [false, true] {
            let x = if tail != k.rtl { k.right } else { k.left };
            stops.push((
                k.line,
                x,
                [if tail { k.end } else { k.start }, i as u32, tail as u32],
            ));
        }
    }
    stops.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
    stops.dedup_by(|a, b| a.0 == b.0 && (a.1 - b.1).abs() < 0.01 && a.2[0] == b.2[0]);
    stops.into_iter().map(|s| s.2).collect()
}

pub fn inspect(p: &Project, c: &Clip, t: i64) -> Result<Value> {
    project(p, c, t, true, true)
}
pub fn summary(p: &Project, c: &Clip, t: i64) -> Result<Value> {
    project(p, c, t, false, false)
}
pub fn hit_box(p: &Project, c: &Clip, t: i64) -> Result<Value> {
    project(p, c, t, false, c.kind == "text" && enabled(c))
}
fn project(
    p: &Project,
    c: &Clip,
    t: i64,
    include_cells: bool,
    include_fonts: bool,
) -> Result<Value> {
    ensure!(
        c.lettering() && c.decal().is_none() && c.applies(t),
        "请将播放头移到可见的文字帧"
    );
    let parent = if c.kind == "patch" {
        Some(crate::bend::receiver(p, c, t).unwrap_or(p.clip(&c.parent)?))
    } else {
        None
    };
    let dock = c.slot.as_ref().and_then(|s| s.dock);
    let mut resized;
    let c = if let Some(d) = dock {
        resized = c.clone();
        resize(&mut resized, d.zoom);
        &resized
    } else {
        c
    };
    let page = canvas(c, room(c, (p.width, p.height)))?;
    let (bw, bh) = page.bitmap.dimensions();
    let pos = [c.val("x", t), c.val("y", t)];
    let (si, co) = c.val("angle", t).to_radians().sin_cos();
    let scale = c.val("scale", t);
    let rect = parent
        .map(|v| -> Result<_> { Ok((fit(p, p.asset(&v.asset)?), Placement::displayed(p, v, t)?)) })
        .transpose()?;
    let surface = if let (Some(a), Some(((w, h), _))) = (&c.plane, &rect) {
        let dims = a.design_size(*w, *h)?;
        let pose = a
            .mesh
            .as_ref()
            .filter(|m| m.enabled)
            .map(|m| crate::bend::Pose::sample(m, a, c, t));
        Some((
            dims,
            H::new(a.sample(c, t).context("平面跟踪已中断")?.q),
            pose,
        ))
    } else {
        None
    };
    let aperture = surface.as_ref().map_or(
        Aperture {
            factor: 1.,
            clipped: false,
        },
        |a| page.aperture(c, a.0),
    );
    let k = aperture.factor as f64;
    let shift = shift(c, page.advance * k);
    let map = |x: f32, y: f32| -> Point {
        let u = (x as f64 - bw as f64 * 0.5) * k + shift;
        let v = (y as f64 - bh as f64 * 0.5) * k;
        let dx = pos[0] + scale * (co * u - si * v);
        let dy = pos[1] + scale * (si * u + co * v);
        let Some(((w, h), parent)) = &rect else {
            return [dx, dy];
        };
        if let Some((dims, warp, pose)) = &surface {
            let mut at = [0.5 + dx as f32 / dims[0], 0.5 + dy as f32 / dims[1]];
            if let Some(m) = pose {
                if let Some(art) = &m.art {
                    at = art.at(at)
                }
                at = m.skin.at(at)
            }
            return parent
                .canvas(SourceUv(crate::bend::project(*warp, at).map(f64::from)))
                .0;
        }
        let hit = c.word_pose(t);
        let [iw, ih] = dock.map_or([*w, *h], |d| d.size);
        let [cx, cy] =
            if c.finish.is_some() || c.type_track.is_some() || hit.tilt != 0. || dock.is_some() {
                hit.center(iw, ih)
            } else {
                let [l, u, w, h] = crate::coords::pixel_rect((iw, ih), c.region(t));
                [l as f64 + w as f64 * 0.5, u as f64 + h as f64 * 0.5]
            };
        let (s, b) = hit.tilt.to_radians().sin_cos();
        let z = if c.type_track.is_some() || hit.tilt != 0. || dock.is_some() {
            hit.zoom
        } else {
            1.
        };
        if let Some(d) = dock {
            let dx = dx + (d.zoom - 1.) * pos[0];
            let dy = dy + (d.zoom - 1.) * pos[1];
            return [
                d.x + d.zoom * cx + z * (b * dx - s * dy),
                d.y + d.zoom * cy + z * (b * dy + s * dx),
            ];
        }
        let x = cx + z * (b * dx - s * dy);
        let y = cy + z * (b * dy + s * dx);
        parent.canvas(SourceUv([x / *w as f64, y / *h as f64])).0
    };
    let quad = |x: f32, y: f32, r: f32, b: f32| [map(x, y), map(r, y), map(r, b), map(x, b)];
    let mut note = page.notes.clone();
    if aperture.clipped {
        note.push("字号或原位宽度已锁定，文字超出平面边缘".into())
    }
    if k < 0.94 {
        note.push(format!(
            "按平面高度和宽度缩至 {:.0}%，可精简或扩大平面",
            100. * k
        ))
    }

    let [l, u, r, b] = page.ink;
    let ink = quad(
        l + bw as f32 * 0.5,
        u + bh as f32 * 0.5,
        r + bw as f32 * 0.5,
        b + bh as f32 * 0.5,
    );
    let mut bounds = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    for [x, y] in ink {
        bounds[0] = bounds[0].min(x);
        bounds[1] = bounds[1].min(y);
        bounds[2] = bounds[2].max(x);
        bounds[3] = bounds[3].max(y)
    }
    let mut cells = vec![];
    let drawn = !crate::template::original_word(c);
    let fonts: Vec<_> = if include_fonts && drawn {
        page.fonts()
    } else {
        vec![]
    };
    if include_cells {
        let mut off = 0;
        let words = c
            .text
            .split_word_bounds()
            .map(|s| {
                let start = off;
                off += s.encode_utf16().count() as u32;
                [start, off]
            })
            .collect::<Vec<_>>();
        for cell in &page.clusters {
            let q = quad(cell.left, cell.top, cell.right, cell.bottom);
            let word = words.get(words.partition_point(|w| w[1] <= cell.start));
            let base = [
                map(cell.left, cell.baseline),
                map(cell.right, cell.baseline),
            ];
            cells.push(
                json!({"start":cell.start,"end":cell.end,"line":cell.line,"rtl":cell.rtl,"q":q,
                              "word":word,"base":base,"redrawn":drawn && (page.bands.is_empty() || page.redrawn(cell))}),
            );
        }
    }
    let margin = if c.kind == "caption" { 0.035 } else { 0. };
    if bounds[0] < margin * p.width as f64
        || bounds[2] > (1. - margin) * p.width as f64
        || bounds[1] < margin * p.height as f64
        || bounds[3] > (1. - margin) * p.height as f64
    {
        note.push(
            if c.kind == "caption" {
                "超出字幕安全区"
            } else {
                "文字超出画布"
            }
            .into(),
        )
    }
    let full = quad(0., 0., bw as f32, bh as f32);
    // One fitted em in screen pixels. Perspective can give the same line
    // two different sizes at opposite ends. These are not ink heights.
    let em_px = [l, (l + r) * 0.5, r].map(|dx| {
        let x = bw as f32 * 0.5 + dx;
        let top = map(x, (bh as f32 - page.fitted as f32) * 0.5);
        let bottom = map(x, (bh as f32 + page.fitted as f32) * 0.5);
        (top[0] - bottom[0]).hypot(top[1] - bottom[1])
    });
    let fallback = [
        map(bw as f32 * 0.5, bh as f32 * 0.5 - c.size as f32 * 0.5),
        map(bw as f32 * 0.5, bh as f32 * 0.5 + c.size as f32 * 0.5),
    ];
    Ok(
        json!({"t":t,"bounds":bounds,"quad":full,"cells":cells,"order":if include_cells{navigation(&page.clusters)}else{vec![]},"fallback":fallback,"lines":page.rows,
 "width":page.advance*k,"maxWidth":c.width,"size":page.fitted*k,"emPx":em_px,"notes":note,"local":!page.bands.is_empty(),
 "repairIntervals":page.bands,"compression":page.compression,"fonts":fonts,"numerals":page.numerals(),"units":"UTF-16 / canvas px"}),
    )
}

pub fn resize(c: &mut Clip, zoom: f64) {
    c.width *= zoom;
    c.size *= zoom;
    c.outline = (c.outline as f64 * zoom).round() as i64;
    if let Some(f) = c.finish.as_mut() {
        f.scale(zoom)
    }
    scale_runs(c, zoom)
}
pub fn scale_runs(c: &mut Clip, zoom: f64) {
    if let Some(s) = &mut c.typeset {
        for r in &mut Arc::make_mut(s).runs {
            let st = &mut r.style;
            for (x, l, h) in [
                (&mut st.size, 1., 4096.),
                (&mut st.spacing, -128., 512.),
                (&mut st.rise, -2048., 2048.),
                (&mut st.outline, 0., 32.),
            ] {
                if let Some(v) = x {
                    *v = (*v * zoom as f32).clamp(l, h)
                }
            }
        }
    }
}

pub fn validate_edit(c: &Clip) -> Result<()> {
    validate(c)?;
    ensure!(
        !c.text.is_empty()
            || !c
                .typeset
                .as_ref()
                .is_some_and(|s| s.restore == Restoration::Glyph),
        "按原字位替换需保留文字。整行清除请选择整行重排"
    );
    if !c.text.is_empty() {
        compose(c)?;
    }
    Ok(())
}
