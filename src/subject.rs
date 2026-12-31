//! A local, reversible transaction shared by the desktop, JSON commands
//! and proposal tools. The only input from vision is a spatial hint.
use crate::{
    model::*,
    rotoscope::{self as roto, Scope},
};
use anyhow::{Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};

pub const ARGS: &str = "id t rect points start end mode dx dy scale expand shade reference";
#[derive(Clone, Copy, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
enum Mode {
    #[default]
    Copy,
    Lift,
    Remove,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Subject {
    pub id: String,
    pub t: i64,
    rect: Option<[f64; 4]>,
    #[serde(default)]
    points: Vec<[f32; 3]>,
    start: Option<i64>,
    end: Option<i64>,
    #[serde(default)]
    mode: Mode,
    #[serde(default)]
    dx: f64,
    #[serde(default)]
    dy: f64,
    scale: Option<f64>,
    expand: Option<f32>,
    shade: Option<f32>,
    reference: Option<i64>,
}
/// One transaction for the desktop (optionally with its local selection),
/// API, CLI and proposals. External requests can only supply geometric hints.
pub fn execute(
    p: &mut Project,
    command: &Value,
    seed: Option<&Value>,
    mut progress: impl FnMut(f64, &str) -> Result<()>,
) -> Result<(crate::action::Effect, Value)> {
    use crate::action::{Address, Effect, Span};
    let op = text(command, "op")?;
    if op == "subject" {
        let task: Subject = serde_json::from_value(command.clone())?;
        let info = task.apply(p, seed, progress)?;
        let effect = Effect::created(p, "subject", text(&info, "id")?);
        return Ok((effect, info));
    }
    ensure!(op == "roto", "请选择主体操作");
    let id = text(command, "id")?;
    let c = p.clip(&id)?;
    let address = Address::of(p, c);
    let plate = c.lift.is_some();
    if let Some(seed) = seed {
        crate::motion::anchor(
            p,
            &json!({"op":"anchor","id":id,"t":command["t"],"rect":seed["rect"],"matte":seed["matte"],"paint":seed["paint"]}),
        )?;
    }
    let info = roto::correct(p, command, |f| {
        progress(
            f,
            if plate && f >= 0.65 {
                "更新受影响的原位底图"
            } else {
                "更新逐帧轮廓与柔边"
            },
        )
    })?;
    let mut effect = Effect::created(p, "roto", id);
    effect.before.push(address);
    effect.fields.push("rig".into());
    if plate {
        effect.fields.push("lift".into());
    }
    if let (Some(a), Some(b)) = (info["affected"][0].as_i64(), info["affected"][1].as_i64())
        && a < b
    {
        effect.affected = Some(Span(a, b));
    }
    Ok((effect, info))
}

impl Subject {
    fn apply(
        self,
        p: &mut Project,
        seed: Option<&Value>,
        mut progress: impl FnMut(f64, &str) -> Result<()>,
    ) -> Result<Value> {
        let c = p.clip(&self.id)?;
        let t = self.t;
        ensure!(
            c.kind == "video" && c.active(t) && !c.hidden,
            "请选中可见视频并移到主体清楚的一帧"
        );
        progress(0.002, "确认主体与时段")?;
        let [l, h] =
            match (self.start, self.end) {
                (Some(l), Some(b)) => [l, b],
                (None, None) => {
                    crate::locate::Window::scan(p, c, t, || progress(0.01, "确定镜头边界"))?
                        .resolve(p, c, None, || progress(0.015, "延续镜头边界"))?
                }
                _ => anyhow::bail!("请同时指定起点和终点"),
            };
        ensure!(
            c.start <= l && l <= t && t < h && h <= c.end(),
            "请在视频范围内选择包含当前帧的区间"
        );
        let mut mask = match seed {
            Some(seed) => seed.clone(),
            None => {
                let mut points = self.points;
                if let Some(r) = self.rect {
                    ensure!(valid_rect(r), "请在原图上选择有效区域");
                    points.insert(
                        0,
                        [
                            (r[0] + r[2]).min(1.) as f32,
                            (r[1] + r[3]).min(1.) as f32,
                            3.,
                        ],
                    );
                    points.insert(0, [r[0] as f32, r[1] as f32, 2.]);
                }
                roto::segment(p, &self.id, t, &json!(points))?[0].take()
            }
        };
        let rect = mask["rect"].clone();
        // Only take the selection, never a project edit from the UI hint.
        let key = crate::vision::extract(
            p,
            &json!({"op":"cutout","id":self.id,"t":t,"mask":"subject","rect":rect,"matte":mask["matte"],"start":l,"end":h}),
        )?;
        if mask["paint"].as_array().is_some_and(|a| !a.is_empty()) {
            mask["id"] = json!(key);
            mask["op"] = "anchor".into();
            mask["t"] = t.into();
            crate::motion::anchor(p, &mask)?;
        }
        let split = if self.mode == Mode::Copy { 1. } else { 0.59 };
        let mut info = roto::follow(p, &key, t, Scope::All, |s| {
            progress(0.02 + (split - 0.02) * s, "双向跟踪主体与细化边缘")
        })?;
        if self.mode != Mode::Remove && (self.scale.is_some() || self.dx != 0. || self.dy != 0.) {
            let c = p.clip(&key)?;
            let values = json!({"dx":self.dx,"dy":self.dy,"pivot":"subject","scale":self.scale.unwrap_or(1.)*c.scale});
            let a = crate::properties::Patch::parse(p, c, t, false, &values, false)?;
            crate::action::Edit::Set(key.clone(), a).apply(p)?;
        }
        if self.mode != Mode::Copy {
            let args = json!({"mode":if self.mode==Mode::Lift{"lift"}else{"remove"},"method":"texture","expand":self.expand.unwrap_or(4.),"shade":self.shade.unwrap_or(0.),"strength":if self.shade.unwrap_or(0.)>0.{0.8}else{0.},"reference":self.reference});
            let plate =
                crate::lift::bake(p, &key, &args, |s, m| progress(split + (1. - split) * s, m))?;
            info["background"] =
                json!({"seen":plate["seen"],"painted":plate["painted"],"review":plate["review"]});
        }
        info["rect"] = rect;
        info["id"] = key.into();
        p.check()?;
        Ok(info)
    }
}
