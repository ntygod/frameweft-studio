//! Front-view layout on the same uncommitted replacement the canvas checks.
use super::*;
use frameweft::review::canvas::Goal;

pub(super) fn plane(c: &Clip, a: &frameweft::plane::Plane, retained: bool) -> Value {
    let frames = if retained { &[][..] } else { &a.frames[..] };
    json!({
        "frames":frames, "margin":a.margin, "method":a.method, "ink":a.ink,
        "halo":a.halo, "base":a.base, "decal":a.decal, "artwork":a.artwork,
        "aspect":a.aspect, "protect":a.protect, "optics":a.optics, "clean":a.clean,
        "report":frameweft::plane::report(c,false).ok()
    })
}

pub(super) fn text_info(c: &Clip, note: &str) -> Value {
    json!({
        "note":note,"font":c.font,"weight":c.font_weight(),
        "kept":frameweft::template::uses_original(c),"size":c.size,
        "similarity":c.finish.as_ref().filter(|v|v.samples>0).map(|v|v.similarity),
        "ranges":frameweft::quality::matched_ranges(c)
    })
}

pub(super) fn local(c: &Clip) -> bool {
    c.kind == "patch"
        && !frameweft::template::uses_original(c)
        && c.plane.as_ref().is_some_and(|a| {
            a.decal.is_empty()
                && a.mesh.is_none()
                && a.artwork.iter().all(|item| item.asset().is_none())
        })
}

fn plane_clip(c: &Clip) -> Value {
    let mut clip = c.clone();
    let a = clip.plane.take().unwrap();
    if let Some(s) = &mut clip.slot {
        s.omit_pixels();
    }
    let mut data = json!(clip);
    data["plane"] = plane(c, &a, false);
    let spans = c.observed_ranges();
    if spans != [[c.start, c.end()]] {
        data["observations"] = json!(spans);
    }
    data
}

impl FrameTrial {
    pub(super) fn matches(&self, epoch: &str, base: &str, session: &str, id: &str) -> bool {
        self.epoch == epoch && self.base == base && self.session == session && self.id == id
    }

    fn text_task(&self) -> Result<(&CanvasCheck, &Clip)> {
        let task = self.task.as_deref().context("请先预览原片改字")?;
        let c = self.project.clip(&self.id)?;
        ensure!(
            matches!(&task.selection.goal, Goal::Text { .. })
                && task.selection.source_id == c.parent
                && local(c),
            "当前对象请先完成建层，再打开正视编辑"
        );
        Ok((task, c))
    }

    pub(super) fn add_plane(&self, handle: &mut Value) {
        if let Ok((_, c)) = self.text_task() {
            handle["planeClip"] = plane_clip(c);
        }
    }

    pub(super) fn art_project(&self, active: &Project) -> Result<Arc<Project>> {
        self.text_task()?.0.current(active)?;
        Ok(self.project.clone())
    }

    pub(super) fn layout(&mut self, active: &Project, op: &Value) -> Result<Value> {
        let (task, _) = self.text_task()?;
        task.current(active)?;
        check_operation(op, &self.id)?;
        let mut next = (*self.project).clone();
        next.edit(op)?;
        let c = next.clip(&self.id)?;
        ensure!(local(c), "请在建层后添加外部素材或更换片源");

        // Carry the original source, time span and protected region forward.
        // A result for the previous pixels must never approve this revision.
        let mut selection = task.selection.clone();
        if let Goal::Text { text, .. } = &mut selection.goal {
            text.clone_from(&c.text);
        }
        let check = CanvasCheck::selected(active, selection)?;
        ensure!(check.media == task.media, "素材已变化，请重新预览");
        let session = uid();
        let reply = json!({
            "session": session, "id": self.id, "base": self.base, "verify": true,
            "text": text_info(c, "已调整正视排版，请重新核对画面"),
            "planeClip": plane_clip(c)
        });
        next.revision = uid();
        self.session = session;
        self.task = Some(check);
        self.project = Arc::new(next);
        Ok(reply)
    }
}

pub(super) fn check_operation(op: &Value, id: &str) -> Result<()> {
    ensure!(
        op["op"] == "surfaceArt" && op["id"] == id,
        "只能修改当前正视预览中的平面"
    );
    Ok(())
}
