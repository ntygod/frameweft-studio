//! Multi-shot search is available only for a shared contact sheet. One
//! reference may be reused, but a gap between shots is never scanned.
use super::*;
use crate::{
    blueprint::{AppearancePlan, Matcher},
    coords::{Placement, SourceUv},
};

fn visible_box(p: &Project, c: &Clip, t: i64, [x, y, w, h]: Rect) -> Option<[i64; 4]> {
    let view = Placement::displayed(p, c, t).ok()?;
    let point = |a, b| view.canvas(SourceUv([a, b])).0;
    let center = point(x + w * 0.5, y + h * 0.5);
    if crate::pick::visible(p, t, center).first()?.id != c.id {
        return None;
    }
    let mut bounds = [1000., 1000., 0., 0.];
    for [u, v] in [
        point(x, y),
        point(x + w, y),
        point(x, y + h),
        point(x + w, y + h),
    ] {
        let (a, b) = (u * 1000. / p.width as f64, v * 1000. / p.height as f64);
        if a < -0.5 || b < -0.5 || a > 1000.5 || b > 1000.5 {
            return None;
        }
        bounds[0] = a.min(bounds[0]);
        bounds[1] = b.min(bounds[1]);
        bounds[2] = a.max(bounds[2]);
        bounds[3] = b.max(bounds[3]);
    }
    Some(bounds.map(|a| a.round().clamp(0., 1000.) as i64))
}

impl Desk {
    // Only return temporary references. Neither the field name nor any
    // count from outside the shared scope is required to compare candidates.
    pub(super) fn object_scope(&self, v: &Value) -> Result<Value> {
        let id = self.refs.id(&text(v, "id")?)?;
        let scope = text(v, "scope")?;
        let allowed = |c: &Clip| {
            crate::api::objects::present(&self.p, c,
                (!self.scope.sheet() && self.scope.text != "all").then_some(self.scope.t))
                && if self.scope.sheet() {
                    self.scope
                        .shots
                        .iter()
                        .any(|s| s.start <= c.start && c.end() <= s.end)
                } else {
                    self.scope.text == "all" || c.applies(self.scope.t)
                }
        };
        let c = self.p.clip(&id)?;
        ensure!(allowed(c), "请选择本轮可见的图层");
        let members = crate::api::objects::related(&self.p, &id, &scope)?;
        let offset = v["offset"].as_u64().unwrap_or(0) as usize;
        let items: Vec<_> = members
            .into_iter()
            .filter(|c| allowed(c))
            .skip(offset)
            .take(32)
            .map(|c| {
                json!({"id":self.refs.label(&c.id),"type":c.kind,
                "start":c.start,"end":c.end(),"manual_only":self.p.protected(c)})
            })
            .collect();
        Ok(json!({"scope":scope,"offset":offset,"items":items,"edited":false}))
    }

    pub(super) fn find_appearances(
        &mut self,
        v: &Value,
        check: &impl Fn() -> Result<()>,
    ) -> Result<Value> {
        ensure!(
            self.scope.sheet() && self.versions.is_empty(),
            "请先分享工作版本的镜头"
        );
        if v.get("plan").is_none() {
            let (p, t, crop) = self.shared_view(v)?;
            ensure!(Arc::ptr_eq(&p, &self.p), "请先查看当前草稿");
            let id = self.refs.id(&text(v, "id")?)?;
            let c = p.clip(&id)?;
            let rect = ground::object_box(&p, c, t, crop, &v["box"])?;
            ensure!(
                visible_box(&p, c, t, rect).is_some(),
                "请选择参考帧中可见的原片图形"
            );
            let mut matcher = Matcher::new(&p, c, t, rect)?;
            let mut layers = vec![];
            let mut end = c.start;
            for shot in &self.scope.shots {
                let (a, b) = (shot.start.max(end), shot.end.min(c.end()));
                if a >= b {
                    continue;
                }
                end = b;
                check()?;
                let (rows, _) = matcher.scan(a, b, |_| check())?;
                for mut row in rows {
                    let r = serde_json::from_value(row["rect"].clone())?;
                    if let Some(bounds) = visible_box(&p, c, num(&row, "t", a), r) {
                        row["shot"] = json!(shot.n);
                        row["box"] = json!(bounds);
                        layers.push(row);
                    }
                }
            }
            self.appearances = Some(AppearancePlan::new(&p, &id, layers));
        }
        let plan = self
            .appearances
            .as_ref()
            .filter(|plan| v.get("plan").is_none() || plan.valid(&self.p, v))
            .context("候选已过期，请重新查找")?;
        let page = plan.page(v["offset"].as_u64().unwrap_or(0) as usize, 24);
        self.choices=page["items"].as_array().unwrap().iter().map(|x|{
            let [a,b,r,d]:Rect=serde_json::from_value(x["box"].clone()).unwrap();
            let kind=if x["reference"]==true {"参考图形"} else if x["ambiguous"]==true {"同屏候选"} else {"相似图形"};
            json!({"shot":x["shot"],"t":x["frame"],"kind":kind,"start":x["start"],"end":x["end"],
                "text":format!("候选 {}",x["number"]),"region":[a/1000.,b/1000.,(r-a)/1000.,(d-b)/1000.]})
        }).collect();
        Ok(page)
    }
    pub(super) fn draft_appearances(
        &mut self,
        v: &Value,
        check: &impl Fn() -> Result<()>,
    ) -> Result<()> {
        let plan = self.appearances.as_ref().context("请先查找同一图形")?;
        let donor = v
            .get("replacement")
            .map(|_| self.refs.id(&text(v, "replacement")?))
            .transpose()?;
        let added = plan.apply(Arc::make_mut(&mut self.p), v, donor.as_deref(), |_| check())?;
        self.choices.clear();
        for index in added {
            let id = self.p.clips[index].id.clone();
            self.record(
                &id,
                if donor.is_some() {
                    "替换图形"
                } else {
                    "关联图形"
                },
            );
        }
        Ok(())
    }
}
