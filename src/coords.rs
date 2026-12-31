//! Coordinate conversions at a fixed timeline frame. Geometry commands take
//! canvas pixels. Motion keys store local values in the editable layer.
use crate::{
    homography::{H, sized},
    media::fit,
    model::*,
};
use anyhow::{Context, Result, ensure};

#[derive(Clone, Copy)]
pub struct CanvasPx(pub [f64; 2]);
#[derive(Clone, Copy)]
pub struct SourceUv(pub [f64; 2]);

pub struct Placement {
    center: [f64; 2],
    extent: [f64; 2],
    angle: f64,
    scale: f64,
}
impl Placement {
    pub fn new(p: &Project, c: &Clip, t: i64) -> Result<Self> {
        Self::placed(p, c, t, true)
    }
    pub(crate) fn authored(p: &Project, c: &Clip, t: i64) -> Result<Self> {
        Self::placed(p, c, t, false)
    }
    fn placed(p: &Project, c: &Clip, t: i64, camera: bool) -> Result<Self> {
        let val = |key: &str| {
            if camera {
                c.val(key, t)
            } else {
                c.authored_val(key, t)
            }
        };
        let (w, h) = if c.nested() {
            let r = p.content(c)?;
            (r.width, r.height)
        } else {
            fit(p, p.asset(&c.asset)?)
        };
        ensure!(c.active(t), "播放头不在片段内");
        Ok(Self {
            center: [val("x"), val("y")],
            angle: val("angle"),
            scale: val("scale"),
            extent: [w as f64, h as f64],
        })
    }
    /// In a cutout, x/y is the placement of the reference mask centre.
    /// Undo that pivot before converting a point on the displayed subject
    /// back into a source pixel, including outside the current silhouette.
    pub fn displayed(p: &Project, c: &Clip, t: i64) -> Result<Self> {
        let mut s = Self::new(p, c, t)?;
        if c.kind == "cutout" {
            let [w, h] = s.extent;
            let [l, u, a, b] = pixel_rect((w as u32, h as u32), c.rect);
            let placed = s
                .canvas(SourceUv([
                    (l as f64 + 0.5 * a as f64) / w,
                    (u as f64 + 0.5 * b as f64) / h,
                ]))
                .0;
            s.center = [2. * s.center[0] - placed[0], 2. * s.center[1] - placed[1]];
        }
        Ok(s)
    }
    pub fn source(&self, point: CanvasPx) -> SourceUv {
        let [dx, dy] = inverse(
            [point.0[0] - self.center[0], point.0[1] - self.center[1]],
            self.angle,
            self.scale,
        );
        SourceUv([0.5 + dx / self.extent[0], 0.5 + dy / self.extent[1]])
    }
    pub fn canvas(&self, SourceUv([u, v]): SourceUv) -> CanvasPx {
        let (si, co) = self.angle.to_radians().sin_cos();
        let (x, y) = (
            (u - 0.5) * self.extent[0] * self.scale,
            (v - 0.5) * self.extent[1] * self.scale,
        );
        CanvasPx([
            self.center[0] + co * x - si * y,
            self.center[1] + si * x + co * y,
        ])
    }
}
pub(crate) use frameweft_core::geometry::pixel_rect;

fn subject_motion(size: (u32, u32), c: &Clip, t: i64, scale: f64, angle: f64) -> [f64; 2] {
    subject_offset(size, c.rect, c.region(t), scale, angle)
}
fn subject_offset(
    size: (u32, u32),
    reference: [f64; 4],
    r: [f64; 4],
    scale: f64,
    angle: f64,
) -> [f64; 2] {
    let [x, y, w, h] = pixel_rect(size, r);
    let [l, u, a, b] = pixel_rect(size, reference);
    let offset = |x, u, w, b| ((x as f64 - u as f64) + (w as f64 - b as f64) * 0.5) * scale;
    let (dx, dy) = (offset(x, l, w, a), offset(y, u, h, b));
    let (s, k) = angle.to_radians().sin_cos();
    [dx * k - dy * s, dx * s + dy * k]
}

/// Use the measured silhouette, not the larger tracking search window.
pub(crate) fn silhouette(c: &Clip, t: i64) -> [f64; 4] {
    if let Some(hit) = c.rig.as_ref().and_then(|r| r.sample(c, t)) {
        crate::touch::expand(c, t, hit.selection(c.raw_motion))
    } else {
        c.region(t)
    }
}
/// Envelope of the *placed*, moving matte in pre-camera working coordinates.
/// The source and the cutout can have different authored poses. Never read
/// the previous camera when using a matte to constrain its replacement.
pub(crate) fn subject_bounds(p: &Project, base: &Clip, c: &Clip, t: i64) -> [f64; 4] {
    let b = silhouette(c, t);
    let Ok(a) = p.asset(&c.asset) else { return b };
    let size = fit(p, a);
    let scale = c.authored_val("scale", t);
    let angle = c.authored_val("angle", t);
    let d = subject_offset(size, c.rect, b, scale, angle);
    let (si, co) = angle.to_radians().sin_cos();
    let [_, _, w, h] = pixel_rect(size, b);
    let (w, h) = (w as f64, h as f64);
    let sw = (size.0 as f64 * base.scale).max(1.);
    let sh = (size.1 as f64 * base.scale).max(1.);
    let dw = (w * co.abs() + h * si.abs()) * scale / sw;
    let dh = (w * si.abs() + h * co.abs()) * scale / sh;
    [
        (c.authored_val("x", t) + d[0] - p.width as f64 * 0.5) / sw + 0.5 - 0.5 * dw,
        (c.authored_val("y", t) + d[1] - p.height as f64 * 0.5) / sh + 0.5 - 0.5 * dh,
        dw,
        dh,
    ]
}

pub fn subject_center(size: (u32, u32), c: &Clip, t: i64) -> (f64, f64) {
    let [dx, dy] = subject_motion(size, c, t, c.val("scale", t), c.val("angle", t));
    (c.val("x", t) + dx, c.val("y", t) + dy)
}

pub fn hold_subject(p: &Project, c: &Clip, t: i64, scale: f64, angle: f64) -> Result<CanvasPx> {
    ensure!(
        c.kind == "cutout" && c.applies(t),
        "当前帧没有主体，请定位到有效轮廓"
    );
    let size = fit(p, p.asset(&c.asset)?);
    let a = subject_motion(size, c, t, c.val("scale", t), c.val("angle", t));
    let b = subject_motion(size, c, t, scale, angle);
    Ok(CanvasPx([a[0] - b[0], a[1] - b[1]]))
}
fn inverse([x, y]: [f64; 2], angle: f64, scale: f64) -> [f64; 2] {
    let (si, co) = angle.to_radians().sin_cos();
    [(co * x + si * y) / scale, (co * y - si * x) / scale]
}
pub fn translated(p: &Project, c: &Clip, t: i64, CanvasPx(delta): CanvasPx) -> Result<[f64; 2]> {
    ensure!(c.active(t) && c.kind != "audio", "位移需要当前画面内的图层");
    let (x, y) = (c.val("x", t), c.val("y", t));
    if c.parent.is_empty() {
        return Ok([x + delta[0], y + delta[1]]);
    }
    let parent = p.clip(&c.parent)?;
    if let Some(a) = &c.plane {
        let q = a.sample(c, t).context("此帧缺少四角定位，请校正后移动")?.q;
        let (w, h) = fit(p, p.asset(&parent.asset)?);
        let wh = [w as f32, h as f32];
        let dims = a.design_size(w, h)?;
        let chart = H::new(sized(q, wh[0], wh[1]));
        let host = crate::bend::receiver(p, c, t).unwrap_or(parent);
        let [dx, dy] = inverse(delta, host.val("angle", t), host.val("scale", t));
        if let Some(m) = a.mesh.as_ref().filter(|m| m.enabled) {
            let pose = crate::bend::Pose::sample(m, a, c, t);
            let p = [0.5 + x as f32 / dims[0], 0.5 + y as f32 / dims[1]];
            let uv = pose.art.as_ref().map_or(p, |b| b.at(p));
            let [u, v] = crate::bend::project(chart, pose.skin.at(uv));
            let to = crate::bend::uv(chart.inverse(), [u + dx as f32, v + dy as f32]);
            if let Some(q) = pose.skin.inverse(to, &mut 0)
                && let Some(z) = pose.art.as_ref().map_or(Some(q), |a| a.inverse(q, &mut 0))
            {
                return Ok([
                    ((z[0] - 0.5) * dims[0]) as f64,
                    ((z[1] - 0.5) * dims[1]) as f64,
                ]);
            }
        }
        let [u, v] = chart.at(2. * x as f32 / dims[0], 2. * y as f32 / dims[1]);
        let [l, r] = chart.inverse().at(u + dx as f32, v + dy as f32);
        ensure!(
            l.is_finite() && r.is_finite() && l.abs() < 64. && r.abs() < 64.,
            "位移超过透视平面有效范围"
        );
        return Ok([(l * dims[0] * 0.5) as f64, (r * dims[1] * 0.5) as f64]);
    }
    let pose = c.word_pose(t);
    let (angle, scale) = c
        .slot
        .as_ref()
        .and_then(|s| s.dock)
        .map_or((parent.val("angle", t), parent.val("scale", t)), |d| {
            (0., d.zoom)
        });
    let [dx, dy] = inverse(delta, angle + pose.tilt, scale * pose.zoom);
    Ok([x + dx, y + dy])
}
