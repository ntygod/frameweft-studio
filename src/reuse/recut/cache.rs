//! Keep the successful reconstructions from just the previous trial on a
//! bound survey. Never cache a verdict, recording, field or user decision.
use super::*;
use crate::review::canvas::Selection;
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub(super) struct Layer {
    pub clip: Clip,
    pub region: Option<Value>,
    pub goal: Selection,
}

type Rows = BTreeMap<String, Arc<Layer>>;
#[derive(Default)]
pub(super) struct Cache(Mutex<Rows>);

pub(super) struct Trial {
    initial: usize,
    previous: Rows,
    next: Rows,
    pub hits: Vec<String>,
    pub reworded: Vec<String>,
}

impl Cache {
    pub fn begin(&self, base: &Project) -> Trial {
        Trial {
            initial: base.clips.len(),
            previous: self.0.lock().unwrap().clone(),
            next: Rows::new(),
            hits: vec![],
            reworded: vec![],
        }
    }
    pub fn finish(&self, trial: Trial) {
        *self.0.lock().unwrap() = trial.next;
    }
}

impl Trial {
    /// The survey already binds both projects, source clocks and media.
    /// An earlier inserted layer may affect hit testing or track placement
    /// in the same shot. A fresh insertion always receives a fresh ID.
    pub fn key(
        &self,
        p: &Project,
        req: &Request,
        row: &Item,
        answer: &Decision,
    ) -> Result<Option<String>> {
        if row.kind != "patch"
            || row.recovery.is_some()
            || answer.existing.is_some()
            || (row.status != "matched" && answer.candidate.is_none())
        {
            return Ok(None);
        }
        let Some(shot) = row
            .options
            .get(answer.candidate.unwrap_or(0))
            .filter(|s| s.registered && s.time_status == "aligned")
            .and_then(|s| s.new_range)
            .filter(|&s| row.range.is_some_and(|r| contains(s, r)))
        else {
            return Ok(None);
        };
        let dependencies = p
            .clips
            .iter()
            .skip(self.initial)
            .filter(|c| overlaps(shot, span(c)) > 0)
            .map(|c| &c.id)
            .collect::<Vec<_>>();
        let neighbors = req.neighbors && !row.projected && row.graphic.is_none();
        let mut observation = answer.clone();
        let mut witnesses = vec![];
        if row.text.is_some() && row.graphic.is_none() {
            // The new line cannot influence which original to track.
            // Source transcription, timing, candidate and region still bind it.
            observation.text = None;
            if let Some(original) = answer.original.as_ref().or(row.original.as_ref()) {
                witnesses = crate::typography::style_witnesses(p, &req.target_id, original);
            }
        }
        review::object_hash(&(&row.id, observation, neighbors, dependencies, witnesses)).map(Some)
    }

    pub fn find(
        &self,
        key: &Option<String>,
        row: &Item,
        answer: &Decision,
    ) -> Option<(Layer, bool)> {
        let previous = self.previous.get(key.as_ref()?)?;
        let mut layer = previous.as_ref().clone();
        let c = &mut layer.clip;
        if let review::canvas::Goal::Text { original, .. }
        | review::canvas::Goal::KeepText { original, .. } = &layer.goal.goal
        {
            let text = answer.text.as_deref().unwrap_or(if row.preserve {
                original
            } else {
                row.text.as_deref()?
            });
            if c.text != text {
                // Weak, automatically contained replacements can depend on
                // the new word. Re-run that fit. Never transplant local runs.
                if original.trim().is_empty()
                    || c.typeset.as_ref().is_some_and(|s| !s.runs.is_empty())
                    || crate::typography::board_spacing(c, &c.text)
                        != crate::typography::board_spacing(c, text)
                    || c.plane.is_none() && c.finish.as_ref().is_none_or(|f| f.similarity < 0.68)
                {
                    return None;
                }
                c.id = uid();
                c.text = text.into();
                return Some((layer, true));
            }
        }
        Some((layer, false))
    }

    pub fn remember(
        &mut self,
        key: String,
        clip: &Clip,
        region: Option<Value>,
        goal: Selection,
        id: &str,
        hit: Option<bool>,
    ) {
        if let Some(reworded) = hit {
            self.hits.push(id.to_owned());
            if reworded {
                self.reworded.push(id.to_owned());
            }
        }
        self.next.insert(
            key,
            Arc::new(Layer {
                clip: clip.clone(),
                region,
                goal,
            }),
        );
    }
}
