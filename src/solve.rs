//! Local source analysis. Entry points agree on the clip, clock and units.
//! There is no network, filesystem parameter, prompt or recognizer fallback.
use crate::{
    action::{Address, Effect, Span},
    model::*,
    rotoscope::Scope,
};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
mod plan;
pub use crate::surface::numerals::DigitSample;
pub use plan::plan;
#[derive(Default, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Task {
    #[default]
    Track,
    Subject,
    Geometry,
    Plane,
    Realign,
    Ink,
    Reveal,
    Letters,
    Digits,
    Plate,
    Template,
}
#[derive(Default, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Reach {
    #[default]
    All,
    Between,
    Nearby,
    Adjacent,
    #[serde(skip)]
    Range([i64; 2]),
}
#[derive(Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Change {
    pub task: Task,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub digit_samples: Vec<DigitSample>,
    pub reach: Reach,
    pub range: Option<[i64; 2]>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub preserve: Vec<[i64; 2]>,
    pub guard: Option<String>,
    pub reference: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opposite: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub still: Option<i64>,
    pub match_fade: bool,
    pub expand: Option<f64>,
    pub shade: Option<f64>,
    pub remove: bool,
}
pub fn schema() -> Value {
    json!({
        "task":"track(auto), subject(adaptive cutout), geometry(cutout), letters(patch), digits(printed numerals), plane(pinned), realign(shifted plane), ink(fading fixed text), reveal(moving background under fixed type), plate(cutout), template(video + saved index)",
        "digits":"digitSamples=[{digit: string, quad: four normalized corners of one tabular digit on the same source at t}]. Replaces the sample set. remove=true clears it. Use restore=glyph. Verify the labels and result.",
        "reach":"all or between reference frames; adjacent and nearby for subject",
        "range":"plate/template/realign/ink/reveal/subject: timeline [first,end) in project frames",
        "preserve":"optional timeline ranges [[first,end),...] for explicit subject/reveal ranges only. Local subject propagation stops at the nearest preserved interval. Reveal may read these frames but never replaces them.",
        "ink":"requires range and a clear reference frame on this title. matchFade optionally adds opacity keys",
        "reveal":"range with a reference before or after it on the same title. Optional opposite: inclusive frame at the other end or beyond for two-sided matching. Optional still: a text-free frame on the same source outside the title. remove clears corrections in range. Review estimates.",
        "plate":"guard=cutout id, reference=clean timeline frame, remove=hide moving subject, expand and shade=px",
        "evidence":"local consecutive source; results in timeline frames"
    })
}
pub fn available(c: &Clip) -> Option<Task> {
    if c.kind == "cutout" && c.mask == "subject" {
        Some(Task::Subject)
    } else if c.plane.is_some() {
        Some(Task::Plane)
    } else if c.kind == "patch" && !c.original.is_empty() {
        Some(Task::Letters)
    } else if c.kind == "video" && c.catalog.is_some() {
        Some(Task::Template)
    } else {
        None
    }
}
pub fn reach(between: bool) -> Reach {
    if between { Reach::Between } else { Reach::All }
}
pub fn follow(
    p: &mut Project,
    id: &str,
    t: i64,
    task: Task,
    reach: Reach,
    mut report: impl FnMut(f64) -> Result<()>,
) -> Result<Value> {
    let c = p.clip(id)?;
    let task = if task == Task::Track {
        available(c).unwrap_or(Task::Track)
    } else {
        task
    };
    let between = matches!(reach, Reach::Between);
    ensure!(
        matches!(reach, Reach::All | Reach::Between) || task == Task::Subject,
        "局部传播需要已有主体层"
    );
    let mut data = match task {
        Task::Subject => crate::rotoscope::follow(
            p,
            id,
            t,
            match reach {
                Reach::All => Scope::All,
                Reach::Between => Scope::Between,
                Reach::Adjacent => Scope::Adjacent,
                Reach::Nearby => Scope::Nearby,
                Reach::Range(span) => Scope::Range(span),
            },
            &mut report,
        )?,
        Task::Geometry => crate::motion::follow(p, id, t, between, &mut report)?,
        Task::Letters => crate::inscription::follow(p, id, t, between, &mut report)?,
        Task::Plane => crate::plane::follow(p, id, t, between, &mut report)?,
        _ => anyhow::bail!("请先选择有参考帧的字层、曲面或主体"),
    };
    let c = p.clip(id)?;
    let source = if c.parent.is_empty() {
        c
    } else {
        p.clip(&c.parent)?
    };
    crate::evidence::Window::new(source, c.start, c.end())?.stamp(&mut data);
    data["method"] = json!(task);
    Ok(data)
}
pub fn plate(
    p: &mut Project,
    id: &str,
    v: &Value,
    progress: impl FnMut(f64, &str) -> Result<()>,
) -> Result<Value> {
    let c = p.clip(id)?;
    let w = crate::evidence::Window::new(c, num(v, "first", c.start), num(v, "end", c.end()))?;
    let mut data = crate::lift::bake(p, id, v, progress)?;
    w.stamp(&mut data);
    data["visits"] = json!(c_visits(p.clip(id)?, w.film.bounds()));
    Ok(data)
}
fn c_visits(c: &Clip, (lo, hi): (i64, i64)) -> Vec<[i64; 2]> {
    c.visits(lo as f64 - 0.5, hi as f64 - 0.5)
}
impl Change {
    pub fn apply(
        &self,
        p: &mut Project,
        id: &str,
        t: i64,
        mut progress: impl FnMut(f64, &str) -> Result<()>,
    ) -> Result<Effect> {
        let c = p.clip(id)?;
        p.automatic_enabled()?;
        ensure!(!p.protected(c), "目标已设为仅手工编辑");
        self.check_preserve()?;
        ensure!(
            self.digit_samples.is_empty() || self.task == Task::Digits,
            "字样仅用于数字取样"
        );
        let input = crate::dependency::Source::of(
            p,
            if c.asset.is_empty() {
                p.clip(&c.parent)?
            } else {
                c
            },
        )?;
        let [a, b] = self.range.unwrap_or([c.start, c.end()]);
        ensure!(
            self.range.is_none()
                || matches!(
                    self.task,
                    Task::Plate
                        | Task::Template
                        | Task::Realign
                        | Task::Ink
                        | Task::Reveal
                        | Task::Subject
                ),
            "跟踪范围请使用参考帧或邻段"
        );
        let window = crate::evidence::Window::new(
            if c.parent.is_empty() {
                c
            } else {
                p.clip(&c.parent)?
            },
            a,
            b,
        )?;
        let mut effect = Effect::new("solve", id.to_string());
        effect.before.push(Address::of(p, c));
        let first = p.clips.len();
        let info = match self.task {
            Task::Digits => {
                effect.fields.push("plane".into());
                crate::surface::numerals::solve(p, id, t, self)?
            }
            Task::Ink => {
                let (Some(range), Some(reference)) = (self.range, self.reference) else {
                    anyhow::bail!("请指定局部去字范围和清晰参考帧")
                };
                effect.fields.push("slot".into());
                if self.match_fade {
                    effect.fields.push("keys".into());
                }
                crate::retouch::ink::correct(p, id, range, reference, self.match_fade, |f| {
                    progress(f, "对照清晰帧分离旧字与显字节奏")
                })?
            }
            Task::Reveal => {
                let Some(range) = self.range else {
                    anyhow::bail!("请指定要找回背景的局部时段")
                };
                effect.fields.push("slot".into());
                crate::retouch::reveal::correct(
                    p, id, range, self,
                    |r| progress(r, "从同镜头查找露出的背景，对齐运动与笔画"),
                )?
            }
            Task::Realign => {
                ensure!(
                    self.range.is_some() && matches!(self.reach, Reach::All),
                    "请指定局部校正的起止帧"
                );
                effect.fields.push("plane".into());
                crate::surface::inspection::realign(p, id, [a, b], |f| {
                    progress(f, "按原片笔画重新对位")
                })?
            }
            Task::Template => {
                let mut plan = crate::blueprint::indexed(p, id, a, b, |f| {
                    progress(f * 0.5, "读取已有字轨与连续源帧")
                })?;
                // Existing accepted layers are never covered by a second copy.
                let rows = plan["layers"].as_array_mut().unwrap();
                for layer in &mut *rows {
                    if layer["role"] == "text" {
                        crate::reading::describe(p, layer);
                        if layer["existing"] == true {
                            layer["enabled"] = false.into()
                        }
                    }
                }
                let ready = rows.iter().filter(|x| x["enabled"] != false).count();
                ensure!(ready > 0, "没有待创建的图层。可在提取模板中逐项选择");
                let skipped = rows.len() - ready;
                effect.id = crate::template::reconstruct(p, &plan, |f| {
                    progress(0.5 + 0.5 * f, "重建模板图层")
                })?;
                effect.fields.push("catalog".into());
                json!({"created":p.clips.len()-first,"skipped":skipped,"cachedIndex":true})
            }
            Task::Plate => {
                let opts = json!({"first":a,"end":b,"expand":self.expand,"shade":self.shade,"reference":self.reference,
                    "mode":if self.remove{"remove"}else{"lift"},"guard":self.guard,"method":"texture"});
                effect.fields.push("lift".into());
                plate(p, id, &opts, &mut progress)?
            }
            task => {
                effect.fields.push(
                    match available(c) {
                        Some(Task::Plane) => "plane",
                        Some(Task::Letters) => "typeTrack",
                        _ => "rig",
                    }
                    .into(),
                );
                let reach = match (task, self.range) {
                    (Task::Subject, Some(span)) => Reach::Range(self.around(c, t, span)?),
                    _ => self.reach,
                };
                follow(p, id, t, task, reach, |f| {
                    progress(f, "按连续源帧匹配与校准")
                })?
            }
        };
        let out = p.clip(id)?;
        ensure!(
            input
                == crate::dependency::Source::of(
                    p,
                    if out.asset.is_empty() {
                        p.clip(&out.parent)?
                    } else {
                        out
                    }
                )?,
            "分析时源片已变化，请重新求解"
        );
        effect.after.push(Address::of(p, out));
        effect
            .after
            .extend(p.clips[first..].iter().map(|c| Address::of(p, c)));
        effect.ranges = if let Some(v) = info["visits"].as_array() {
            serde_json::from_value(json!(v))?
        } else {
            if self.range.is_none() {
                out.visible_ranges()
            } else {
                window.edit.visible_ranges()
            }
        };
        effect.affected = effect
            .ranges
            .iter()
            .map(|&[a, b]| Span(a, b))
            .reduce(|u, v| Span(u.0.min(v.0), u.1.max(v.1)));
        let mut observations = json!({});
        for k in [
            "method",
            "tracked",
            "total",
            "lost",
            "review",
            "weakest",
            "strongFrames",
            "sampleRange",
            "opposite",
            "sourceFrames",
            "observedPixels",
            "still",
            "stillPixels",
            "alignedStillPixels",
            "strokePixels",
            "retained",
            "preserved",
            "removed",
            "seen",
            "painted",
            "reusedScenes",
            "created",
            "skipped",
            "cachedIndex",
            "sourceUpdated",
            "sourceRanges",
            "unresolved",
            "cuts",
            "gaps",
            "reference",
            "matchFade",
            "digitSamples",
            "shapeChecks",
        ] {
            if let Some(v) = info.get(k) {
                observations[k] = v.clone()
            }
        }
        observations["reused"] = info["analysis"]["reused"].clone();
        if self.task == Task::Subject && !self.preserve.is_empty() {
            observations["preserved"] = json!(crate::ranges::intersect(
                &[[a, b]],
                &crate::ranges::union(self.preserve.clone())
            ));
        }
        window.stamp(&mut observations);
        if let Some(updated) = info["sourceUpdated"].as_array() {
            observations["basis"]["source"] = json!(updated)
        }
        effect.observation = Some(observations);
        Ok(effect)
    }
}
