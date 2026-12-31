//! A bounded session has its own projection. A clip that only crosses a
//! boundary can explain a composite, never authorize a read of its metadata.
use super::*;

impl Session {
    pub(super) fn visible(&self, c: &Clip, frame: Option<i64>) -> bool {
        let Some([l, r]) = self.range else {
            return true;
        };
        if c.muted
            || c.kind == "audio"
            || c.start >= r
            || c.end() <= l
            || !crate::api::objects::present(&self.project, c, frame)
        {
            return false;
        }
        if let Some(t) = frame {
            return (l..r).contains(&t);
        }
        crate::review::windows(c)
            .into_iter()
            .any(|[a, b]| a < r && b > l)
    }

    pub(super) fn permits(&self, c: &Clip) -> bool {
        self.whole(c) && self.visible(c, None) && !self.project.protected(c)
    }

    pub(super) fn projection(&self, c: &Clip, frame: Option<i64>) -> Option<Value> {
        let [l, r] = self.range?;
        if !self.visible(c, frame) {
            return None;
        }
        let mut node = json!({"id":c.id,"kind":c.kind,"start":c.start.max(l),"end":c.end().min(r),
            "editable":self.permits(c)});
        if !self.whole(c) {
            return Some(node);
        }
        node["track"] = json!(c.track);
        node["manualOnly"] = json!(self.project.protected(c));
        if c.object_kind() == "text" {
            node["text"] = json!(c.text);
            node["color"] = json!(c.color);
            node["size"] = json!(c.size);
        }
        if let Some(t) = frame {
            for k in ["x", "y", "scale", "angle", "opacity"] {
                node[k] = json!(c.val(k, t));
            }
        }
        Some(node)
    }

    // Do not serialize Proposal::summary and then try to remove secrets.
    // It includes media labels, raw change values and source-clock details.
    pub(super) fn summary(&self, d: &Proposal) -> Result<Value> {
        let p = &self.project;
        let Some([l, r]) = self.range else {
            return d.summary(p);
        };
        let mut groups = vec![];
        for g in &d.groups {
            let mut items = vec![];
            ensure!(
                g.spans.iter().all(|[a, b]| l <= *a && *b <= r),
                "操作超出授权"
            );
            for (id, fields) in g.updates()? {
                let c = p.clip(id)?;
                ensure!(self.permits(c), "操作超出授权");
                let keys = fields
                    .keys()
                    .filter(|k| {
                        crate::properties::RANGE_FIELDS
                            .split_ascii_whitespace()
                            .any(|a| a == k.as_str())
                            || *k == "keys"
                    })
                    .collect::<Vec<_>>();
                items.push(
                    json!({"id":id,"action":"change","kind":c.kind,"fields":keys,
                    "beforeRange":[c.start,c.end()],"afterRange":[c.start,c.end()]}),
                )
            }
            groups.push(json!({"id":g.id,"spans":g.spans,"items":items,
                "objects":items.iter().map(|x|&x["id"]).collect::<Vec<_>>()}))
        }
        Ok(json!({"intent":d.intent,"base":p.revision,"range":[l,r],"groups":groups}))
    }

    pub(super) fn label_allowed(&self, c: &Clip, t: i64) -> bool {
        self.range.is_none() || self.whole(c) && self.visible(c, Some(t))
    }

    pub(super) fn scoped_error(&self, name: &str, err: &anyhow::Error, stop: &AtomicBool) -> Value {
        let message = if self.range.is_none() {
            err.to_string()
        } else if stop.load(Ordering::Relaxed) {
            "已取消，未继续操作".into()
        } else {
            // Do not reveal existence by distinguishing unknown and excluded
            // identifiers, nor echo a media error from dependency checks.
            match name {
                "preview_frame" | "audit_frame" | "scene_index" | "at_frame" => {
                    "请核对授权时段、帧号和草稿，或在本机检查素材"
                }
                "draft_proposal" => {
                    "请刷新 project_info，只使用授权内可编辑的完整图层、set 属性与帧"
                }
                "submit_proposal" => "请核对草稿、提案目录和提交状态",
                _ => "当前授权内无法完成此请求，请核对参数或重新打开会话",
            }
            .into()
        };
        json!({"content":[{"type":"text","text":message}],"isError":true})
    }
}
