//! Local comparison panels only open files chosen by the user or passed in
//! the desktop command line. Nothing here is reachable from MCP or a model.
use super::*;
use frameweft::{
    coords::{CanvasPx, Placement, SourceUv},
    reuse::recut::{self as transfer, Draft, Request, Survey, running},
    review,
};

pub(super) struct Session {
    handle: String,
    epoch: String,
    base: String,
    file: PathBuf,
    old: Arc<Project>,
    survey: Option<Arc<Survey>>,
    draft: Option<(String, Arc<Draft>)>,
    localized: Option<(String, Arc<Project>)>,
}
fn checked<'a>(s: &'a mut Option<Session>, v: &Value, e: &Editor) -> Result<&'a mut Session> {
    let s = s.as_mut().context("请重新打开旧工程")?;
    ensure!(
        s.epoch == e.epoch
            && s.base == e.h.p.revision
            && s.handle == v["session"]
            && e.review.is_none(),
        "当前工程已改变，请重新打开换版清单"
    );
    Ok(s)
}
fn remember(req: &Request) -> Result<()> {
    let dir = home().join("recuts");
    fs::create_dir_all(&dir)?;
    atomic(
        &dir.join(format!("{}.json", req.key)),
        &serde_json::to_vec(req)?,
    )
}
fn sources(p: &Project) -> Vec<Value> {
    p.clips
        .iter()
        .filter(|c| c.kind == "video")
        .map(|c| {
            json!({
                "id":c.id,"start":c.start,"end":c.end(),"track":c.track,
                "name":p.asset(&c.asset).map(|a|a.name.as_str()).unwrap_or("视频")
            })
        })
        .collect()
}
impl Studio {
    pub(super) fn recut(&self, v: &Value, op: &str, view: &Value) -> Result<Data> {
        if op == "recutDismiss" {
            let mut slot = self.recut.lock().unwrap();
            if slot.as_ref().is_some_and(|s| v["session"] == s.handle) {
                slot.take();
            }
            return reply(Value::Null);
        }
        let e = self.edit.lock().unwrap();
        ensure!(e.review.is_none(), "请先处理审阅中的提案");
        // Do not build a trial on a project file that another program has
        // rewritten since this editor read or saved it.
        if op == "recutStage"
            && let Err(why) = e.disk_state()
        {
            bail!("{why}，未试迁移。请另存当前修改，或重新打开最新版后再试");
        }
        let epoch = e.epoch.clone();
        let base = e.h.snapshot();
        let t = num(v, "t", 0);
        if op == "recutOpen" {
            ensure!(v["base"] == base.revision, "请重新选择工程");
            drop(e);
            let file = if v["source"] == "coast" {
                Some(coast_sample("mixed.fw"))
            } else if v["startup"] == true {
                launch("--from-cut")
            } else {
                rfd::FileDialog::new()
                    .set_title("选择包含原编辑的旧工程")
                    .add_filter("Frameweft", &["fw"])
                    .pick_file()
            };
            let Some(file) = file else {
                return reply(Value::Null);
            };
            let old = Arc::new(review::load_project(&file)?);
            let handle = uid();
            let result = json!({"session":handle,"name":old.name,"old":sources(&old),"current":sources(&base)});
            let e = self.edit.lock().unwrap();
            ensure!(
                e.epoch == epoch && e.h.p.revision == base.revision && e.review.is_none(),
                "当前工程已改变"
            );
            *self.recut.lock().unwrap() = Some(Session {
                handle,
                epoch,
                base: base.revision.clone(),
                file,
                old,
                survey: None,
                draft: None,
                localized: None,
            });
            return reply(result);
        }
        let mut slot = self.recut.lock().unwrap();
        let s = checked(&mut slot, v, &e)?;
        let old = s.old.clone();
        let file = s.file.clone();
        let survey = s.survey.clone();
        let draft = s
            .draft
            .as_ref()
            .filter(|(id, _)| v["draftId"] == *id)
            .map(|(_, d)| d.clone());
        let locale = v["locale"].as_str().unwrap_or("");
        let cached = s
            .localized
            .as_ref()
            .filter(|(tag, _)| tag == locale)
            .map(|(_, p)| p.clone());
        // Only an unchanged review can name the previous handle. Keep it
        // usable if repeating that exact trial is cancelled.
        if op == "recutStage" && draft.is_none() || op == "recutCompare" {
            s.draft = None;
            s.localized = None;
        }
        drop(slot);
        drop(e);
        if op == "recutListen" {
            let d = draft.as_ref().context("请先试迁移")?;
            let id = v["id"].as_str().context("请先选择字幕")?;
            ensure!(
                d.report["rows"]
                    .as_array()
                    .is_some_and(|rows| rows.iter().any(|row| row["targetId"] == id
                        && row["language"]
                            .as_array()
                            .is_some_and(|events| events.iter().any(|e| e["locale"] == locale
                                && e["kind"] == "voice"
                                && (e["status"] == "inherited" || e["status"] == "kept"))))),
                "这句没有已绑定的录音"
            );
            return Ok((
                "application/octet-stream",
                frameweft::dub::audition(
                    &d.project,
                    &json!({"locale":locale,"id":id,"mode":"solo"}),
                )?,
            ));
        }
        if op == "recutFrame" {
            let translated;
            let p = match v["side"].as_str() {
                Some("after") if !locale.is_empty() => {
                    let d = draft.as_ref().context("请重新生成预览")?;
                    ensure!(
                        d.resume.language.locales.iter().any(|l| l == locale),
                        "请选择本轮已迁移的语言"
                    );
                    translated = if let Some(p) = cached {
                        p
                    } else {
                        let p = Arc::new(frameweft::dub::audition_project(&d.project, locale));
                        if let Some(s) = self.recut.lock().unwrap().as_mut()
                            && s.draft
                                .as_ref()
                                .is_some_and(|(_, active)| Arc::ptr_eq(active, d))
                        {
                            s.localized = Some((locale.to_owned(), p.clone()));
                        }
                        p
                    };
                    translated.as_ref()
                }
                Some("old") => old.as_ref(),
                Some("before") => base.as_ref(),
                Some("after") => &draft.as_ref().context("请重新生成预览")?.project,
                _ => bail!("请选择预览画面"),
            };
            ensure!((0..p.duration()).contains(&t), "预览时刻超出工程");
            // The front view of one plane on this side: the old design, the
            // rebuilt plane before writing, or the trial result.
            if v["front"] == true {
                let c = p.clip(v["plane"].as_str().context("请选择平面")?)?;
                ensure!(c.plane.is_some(), "请选择四角平面");
                let view = self
                    .draw
                    .lock()
                    .unwrap()
                    .artboard(p, c, t, "result", 1160)?;
                return self.display.bitmap(v, &view.image, 96);
            }
            // Both views of the new cut use the same tracked box, even
            // when the "before" project does not have that layer yet.
            let crop = if let Some(id) = v["focus"].as_str() {
                let reference = if v["side"] == "old" {
                    old.as_ref()
                } else {
                    &draft.as_ref().context("请先试迁移")?.project
                };
                let c = reference.clip(id)?;
                Some(frameweft::pick::detail(
                    reference,
                    id,
                    t.clamp(c.start, c.end() - 1),
                )?)
            } else if v["side"] == "before" && !v["region"].is_null() {
                let rect = serde_json::from_value(v["region"].clone())?;
                ensure!(valid_rect(rect), "请重新框选原片");
                let source = survey.as_ref().context("请先比对新旧镜头")?.target_id();
                Some(frameweft::pick::detail_region(p, source, t, rect)?)
            } else {
                None
            };
            return self.detail_frame(v, &p.frame_view(t), t, crop);
        }
        let pulse = |f: f64, label: &str| {
            running(&self.job.cancel)?;
            self.job.set(f, label);
            Ok(())
        };
        if op == "recutCompare" {
            let mut req: Request = serde_json::from_value(v["request"].clone())?;
            if v["startup"] == true
                && let Some(path) = launch("--rebind")
            {
                req = serde_json::from_value(review::read_json(
                    path.to_str().context("清单路径无效")?,
                )?)?;
            }
            let compare = self
                .job
                .work(|| transfer::survey(&old, &base, &req, |f| pulse(f, "按画面核对新旧镜头")))?;
            let initial = req.key.is_empty();
            let mut result = compare.inspect(&old, &base, req)?;
            if initial {
                let key = result["request"]["key"].as_str().unwrap();
                let path = home().join("recuts").join(format!("{key}.json"));
                if let Ok(bytes) = fs::read(path)
                    && let Ok(saved) = serde_json::from_slice::<Request>(&bytes)
                    && let Ok(restored) = compare.inspect(&old, &base, saved)
                {
                    result = restored;
                    result["restored"] = true.into();
                }
            }
            let e = self.edit.lock().unwrap();
            checked(&mut self.recut.lock().unwrap(), v, &e)?.survey = Some(Arc::new(compare));
            return reply(result);
        }
        let survey = survey.context("请先比对新旧镜头")?;
        if op == "recutBox" {
            let c = base.clip(survey.target_id())?;
            ensure!(c.active(t), "请在目标原片时段内重新框选");
            let xf = Placement::displayed(&base, c, t)?;
            let [w, h] = [base.width as f64, base.height as f64];
            let [x, y, a, b]: [f64; 4] = serde_json::from_value(v["rect"].clone())?;
            ensure!(valid_rect([x, y, a, b]), "请在画面内框选文字或图形");
            let mut l = [f64::MAX; 2];
            let mut r = [f64::MIN; 2];
            for [u, z] in [[x, y], [x + a, y], [x, y + b], [x + a, y + b]] {
                let corner = if v["toSource"] == true {
                    xf.source(CanvasPx([u * w, z * h])).0
                } else {
                    let [cx, cy] = xf.canvas(SourceUv([u, z])).0;
                    [cx / w, cy / h]
                };
                for i in 0..2 {
                    l[i] = l[i].min(corner[i]);
                    r[i] = r[i].max(corner[i]);
                }
            }
            let rect = [l[0], l[1], r[0] - l[0], r[1] - l[1]];
            ensure!(valid_rect(rect), "选框超出原片，请重新框选");
            return reply(json!(rect));
        }
        if op == "recutCommit" {
            let draft = draft.context("请先查看对应结果")?;
            ensure!(
                draft.report["changed"] == true && v["acknowledge"] == true,
                "请先人工核对预览"
            );
            self.job.work(|| {
                review::check_disk(&old, &file)?;
                survey.fresh(&old, &base, &self.job.cancel)?;
                draft.check_assets(&self.job.cancel)
            })?;
            let mut e = self.edit.lock().unwrap();
            let mut guard = self.recut.lock().unwrap();
            let slot = checked(&mut guard, v, &e)?;
            ensure!(
                slot.draft
                    .as_ref()
                    .is_some_and(|(_, d)| Arc::ptr_eq(&draft, d)),
                "预览已过期"
            );
            // The last check before History: compare the project file with
            // what this editor read or saved, not only the revision in memory.
            if let Err(why) = e.disk_state() {
                bail!("{why}，未采纳这次试迁移。请另存当前修改，或重新打开最新版后重新试迁移");
            }
            let id = draft.report["rows"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["status"] == "inherited")
                .and_then(|r| r["targetId"].as_str())
                .unwrap_or("")
                .to_string();
            e.change(draft.project.clone(), "")?;
            guard.take();
            drop(guard);
            // Build the new binding from the revision actually published by History.
            let next =
                transfer::resume(&old, &e.h.p, draft.resume.clone(), &AtomicBool::new(false))
                    .and_then(|req| remember(&req));
            e.notice = match next {
                Ok(_) => "已采纳换版结果。重新选择同一旧工程可继续处理余项".into(),
                Err(err) => format!("已采纳，但未能记录剩余清单 · {err}"),
            };
            return reply(e.state(&id, view));
        }
        let req: Request = serde_json::from_value(v["request"].clone())?;
        if op == "recutInspect" || op == "recutSave" {
            let result = survey.inspect(&old, &base, req.clone())?;
            if op == "recutSave" {
                remember(&req)?;
                if v["export"] == true
                    && let Some(path) = rfd::FileDialog::new()
                        .add_filter("换版清单", &["json"])
                        .set_file_name("换版清单.json")
                        .save_file()
                {
                    atomic(&path, &serde_json::to_vec_pretty(&req)?)?;
                }
                return reply(json!(true));
            }
            return reply(result);
        }
        if op == "recutStage" {
            survey.inspect(&old, &base, req.clone())?;
            remember(&req)?;
            let draft = self.job.work(|| {
                review::check_disk(&old, &file)?;
                survey.stage(&old, &base, &req, &self.job.cancel, |f| {
                    pulse(f, "重新定位、排版和核对画面")
                })
            })?;
            let draft_id = uid();
            let result = json!({"draftId":draft_id,"preview":draft.report});
            let e = self.edit.lock().unwrap();
            let mut slot = self.recut.lock().unwrap();
            let current = checked(&mut slot, v, &e)?;
            current.localized = None;
            current.draft = Some((draft_id, Arc::new(draft)));
            return reply(result);
        }
        bail!("未知的换版请求")
    }
}
