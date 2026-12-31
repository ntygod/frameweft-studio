//! A local list of verified observations. Neither agent can rewrite geometry,
//! time ranges or the shared parameter while accepting numbered candidates.
use super::*;
use std::collections::BTreeSet;

pub(crate) struct AppearancePlan {
    token: String,
    source: String,
    layers: Vec<Value>,
    revision: String,
}
impl AppearancePlan {
    pub fn new(p: &Project, source: &str, layers: Vec<Value>) -> Self {
        Self {
            token: uid(),
            source: source.into(),
            layers,
            revision: p.revision.clone(),
        }
    }
    pub fn valid(&self, p: &Project, request: &Value) -> bool {
        request["plan"] == self.token && p.revision == self.revision
    }
    pub fn page(&self, offset: usize, count: usize) -> Value {
        let page=self.layers.iter().enumerate().skip(offset).take(count).map(|(i,x)|{
            let mut item=json!({"number":i+1,"start":x["start"],"end":x["end"],"frame":x["t"],
                "reference":x["reference"],"ambiguous":x["ambiguous"],"matchedRange":x["matchedRange"],
                "similarity":x["confidence"],"role":x["role"],"solid":x["solid"]});
            if let Some(shot)=x.get("shot") {
                item["shot"]=shot.clone();
                item["box"]=x["box"].clone();
            } else {
                item["scene"]=x["scene"].clone();
                item["rect"]=x["rect"].clone();
                for key in ["view", "referenceFrame", "previousRange", "gap"] {
                    if let Some(value) = x.get(key) {
                        item[key] = value.clone();
                    }
                }
            }
            item
        }).collect::<Vec<_>>();
        json!({"plan":self.token,"offset":offset,"items":page,"total":self.layers.len()})
    }
    /// The host owns the draft transaction and the final protection check.
    pub fn apply(
        &self,
        p: &mut Project,
        request: &Value,
        replacement: Option<&str>,
        tick: impl FnMut(f64) -> Result<()>,
    ) -> Result<std::ops::Range<usize>> {
        ensure!(self.valid(p, request), "请使用当前候选编号");
        ensure!(
            !p.protected(p.clip(&self.source)?),
            "该原片已设为仅手工编辑"
        );
        let picks = serde_json::from_value::<Vec<usize>>(request["include"].clone())?;
        let mut chosen = BTreeSet::new();
        ensure!(
            (1..=128).contains(&picks.len())
                && picks
                    .iter()
                    .all(|&i| i > 0 && i <= self.layers.len() && chosen.insert(i - 1)),
            "请指定 1–128 个不同的候选编号"
        );
        let asset = if let Some(id) = replacement {
            let donor = p.clip(id)?;
            ensure!(
                !donor.hidden && matches!(donor.kind.as_str(), "image" | "video"),
                "请选择已有的可见图片或视频片段"
            );
            Some(donor.asset.clone())
        } else {
            None
        };
        let items = chosen
            .into_iter()
            .map(|i| {
                let mut row = self.layers[i].clone();
                row["enabled"] = true.into();
                if let Some(asset) = &asset {
                    row["replacement"] = json!(asset)
                }
                row
            })
            .collect::<Vec<_>>();
        let first = p.clips.len();
        let mut op = json!({"id":self.source,"base":self.revision});
        op["layers"] = Value::Array(items);
        crate::template::reconstruct(p, &op, tick)?;
        Ok(first..p.clips.len())
    }
}
