//! One coordinate chain for the unwrapped editor and headless clients.
//! Geometry does not imply visibility through a mask or a higher layer.
use super::*;
use crate::coords::{CanvasPx, Placement, SourceUv};
use serde_json::{Value, json};

pub(super) struct Projection {
    warp: H,
    inverse: H,
    pub pose: Option<crate::bend::Pose>,
}

impl Projection {
    pub fn new(q: Quad, a: &Plane, c: &Clip, t: i64) -> Self {
        let warp = H::new(q);
        let pose = a
            .mesh
            .as_ref()
            .filter(|m| m.enabled)
            .map(|m| crate::bend::Pose::sample(m, a, c, t));
        Self {
            warp,
            inverse: warp.inverse(),
            pose,
        }
    }
    #[inline]
    pub fn project(&self, uv: [f32; 2]) -> Option<[f32; 2]> {
        let st = if let Some(m) = &self.pose {
            let pinned = m.art.as_ref().map_or(uv, |art| art.at(uv));
            // The art lattice can move a design outside the physical
            // material. The compositor clips there too. Never extrapolate
            // a texture from the adjoining object.
            if !pinned.iter().all(|v| (-1e-6..=1.000001).contains(v)) {
                return None;
            }
            m.skin.at(pinned)
        } else {
            uv
        };
        Some(crate::bend::project(self.warp, st))
    }
    pub fn local(&self, point: [f32; 2]) -> Option<[f32; 2]> {
        let mut p = crate::bend::uv(self.inverse, point);
        if let Some(m) = &self.pose {
            p = m.skin.probe(p)?;
            if let Some(art) = &m.art {
                p = art.probe(p)?;
            }
        }
        // Include corners despite floating-point roundoff. Do not snap
        // genuinely out-of-plane queries onto the nearest usable texel.
        p.iter()
            .all(|n| (-1e-5..=1.00001).contains(n))
            .then(|| p.map(|n| n.clamp(0., 1.)))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub frame: i64,
    #[serde(default)]
    pub end: Option<i64>,
    pub space: Space,
    pub points: Vec<[f64; 2]>,
}

#[derive(Deserialize, Serialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum Space {
    Surface,
    Source,
    Canvas,
}

pub fn map(p: &Project, c: &Clip, req: Request) -> Result<Value> {
    let a = c.plane.as_ref().context("请选择四角平面")?;
    let parent = p.clip(&c.parent)?;
    let (sw, sh) = fit(p, p.asset(&parent.asset)?);
    let [w, h] = [sw as f32, sh as f32];
    let end = req.end.unwrap_or(req.frame.saturating_add(1));
    ensure!(
        c.start <= req.frame && req.frame < end && end <= c.end(),
        "映射范围须在平面片段内"
    );
    ensure!(
        !req.points.is_empty() && (end - req.frame) as usize * req.points.len() <= 8192,
        "请分批查询，每次最多 8192 个点帧"
    );
    if matches!(req.space, Space::Surface) {
        ensure!(
            req.points.iter().flatten().all(|v| (0.0..=1.).contains(v)),
            "正视坐标应在 0 到 1 之间"
        );
    }
    let mut frames = Vec::new();
    for t in req.frame..end {
        let Some(hit) = a.sample(c, t) else {
            frames.push(json!({"frame":t,"status":"missing","points":[]}));
            continue;
        };
        let host = if crate::bend::attachment(c).is_some() {
            crate::bend::receiver(p, c, t)
        } else {
            Some(parent)
        };
        let Some(host) = host.filter(|v| v.active(t)) else {
            frames.push(json!({"frame":t,"status":"missing_parent","points":[]}));
            continue;
        };
        let placement = Placement::displayed(p, host, t)?;
        let projection = Projection::new(sized(hit.q, w, h), a, c, t);
        let status = if hit.score < crate::plane::MIN_SCORE
            || projection.pose.as_ref().is_some_and(|m| m.limited)
        {
            "review"
        } else {
            "tracked"
        };
        let points = req
            .points
            .iter()
            .map(|&xy| {
                let uv = match req.space {
                    Space::Surface => {
                        let Some([x, y]) = projection.project(xy.map(|v| v as f32)) else {
                            return json!({"geometry":"clipped","surface":xy,"source":null,"canvas":null});
                        };
                        [(x / w) as f64, (y / h) as f64]
                    }
                    Space::Source => xy,
                    Space::Canvas => placement.source(CanvasPx(xy)).0,
                };
                let canvas = placement.canvas(SourceUv(uv)).0;
                let surface = projection.local([uv[0] as f32 * w, uv[1] as f32 * h]);
                let state = if surface.is_none() {
                    "outside_surface"
                } else if !uv.iter().all(|v| (0.0..=1.).contains(v)) {
                    "outside_source"
                } else if !(0.0..=p.width as f64).contains(&canvas[0])
                    || !(0.0..=p.height as f64).contains(&canvas[1])
                {
                    "outside_canvas"
                } else {
                    "inside"
                };
                json!({"surface":surface,"source":uv,"canvas":canvas,"geometry":state})
            })
            .collect::<Vec<_>>();
        frames.push(json!({"frame":t,"score":hit.score,"status":status,"points":points}));
    }
    Ok(
        json!({"id":c.id,"space":req.space,"sourceSize":[sw,sh],"canvasSize":[p.width,p.height],"reference":a.design_size(sw,sh)?,"aspect":a.aspect,"frames":frames}),
    )
}
