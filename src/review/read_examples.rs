//! Read the localized mark, keeping disagreeing frames visible. Neither
//! registration nor the choice between strings is guided by the query text.
use super::*;

#[derive(Default)]
pub(super) struct Reader {
    engine: Option<ocr::Reader>,
    pub backend: Option<&'static str>,
    pub error: Option<String>,
    pub ms: u128,
    pub count: usize,
    pub extra: Vec<i64>,
}

#[derive(Serialize)]
struct Reading {
    frame: i64,
    quad: Quad,
    text: String,
    confidence: Option<f64>,
    reliable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    windows: Option<Value>,
}

impl Reader {
    fn one(
        &mut self,
        src: &mut Source<'_>,
        im: &RgbaImage,
        frame: i64,
        quad: Quad,
    ) -> Result<Reading> {
        self.count += 1;
        if !ocr::available() {
            self.backend = Some("Windows");
            let full = src.media.source(src.project, src.clip, frame)?;
            let v = crate::vision::line::suggest(&full, quad)?;
            ensure!(v["status"] != "unavailable", "本机没有可用的文字识别器");
            let text = v["candidates"][0]["text"].as_str().unwrap_or("").to_owned();
            return Ok(Reading {
                frame,
                quad,
                text,
                confidence: None,
                reliable: v["status"] == "agreement",
                windows: Some(v),
            });
        }
        if self.engine.is_none() {
            self.engine = Some(ocr::Reader::line_reader()?);
        }
        self.backend = Some("CPU");
        let mut line = ocr::Line {
            quad,
            rect: plane::rect(quad),
            ..Default::default()
        };
        self.engine
            .as_mut()
            .unwrap()
            .recognize(im, std::slice::from_mut(&mut line))?;
        Ok(Reading {
            frame,
            quad,
            reliable: ocr::useful(&line) && line.confidence >= 0.95,
            confidence: Some((line.confidence as f64 * 1000.).round() / 1000.),
            text: line.text,
            windows: None,
        })
    }

    pub fn check(
        &mut self,
        src: &mut Source<'_>,
        finder: &mut Finder,
        ex: &Example,
        im: &RgbaImage,
        t: i64,
        q: Quad,
        ranges: &[Span],
        query: &str,
    ) -> Value {
        if self.error.is_some() {
            return Value::Null;
        }
        let start = Instant::now();
        let result = (|| -> Result<Value> {
            let first = self.one(src, im, t, q)?;
            let needs_more =
                !first.reliable || (!query.is_empty() && first.text.trim().to_lowercase() != query);
            let mut samples = vec![first];
            if needs_more && self.extra.len() < ex.extra_reads {
                // Stay in the same continuous allowed span. Never count a
                // retimed hold on one exposure as two independent readings.
                let &[l, r] = ranges.iter().find(|&&[l, r]| l <= t && t < r).unwrap();
                let half = src.project.rate().nominal().div_euclid(2).max(1);
                let mut seen = BTreeSet::from([src.clip.local(t)]);
                let before = ((l + t) / 2).max(t - half);
                let after = ((t + r) / 2).min(t + half);
                for at in [before, after] {
                    if self.extra.len() >= ex.extra_reads || !seen.insert(src.clip.local(at)) {
                        continue;
                    }
                    self.extra.push(at);
                    let next = src.frame(at).and_then(|image| {
                        let seed = ex.quad.or_else(|| ex.rect.map(plane::corners)).unwrap();
                        finder
                            .locate(&image, seed)
                            .map(|hit| self.one(src, &image, at, hit.quad))
                            .transpose()
                    });
                    match next {
                        Ok(Some(value)) => samples.push(value),
                        Ok(None) => (),
                        Err(err) => {
                            self.error = Some(err.to_string());
                            break;
                        }
                    }
                }
            }
            let mut choices = BTreeMap::new();
            for s in &samples {
                if !s.text.trim().is_empty() {
                    *choices.entry(s.text.as_str()).or_insert(0usize) += 1;
                }
            }
            // Prefer the original on ties. A vote is still a suggestion:
            // any disagreement goes back to the operator for inspection.
            let support = choices.values().max().copied().unwrap_or(0);
            let winner = samples
                .iter()
                .find(|s| choices.get(s.text.as_str()) == Some(&support))
                .unwrap_or(&samples[0]);
            let conflict = choices.len() > 1;
            let matches = !query.is_empty() && winner.text.trim().to_lowercase() == query;
            Ok(
                json!({"text":winner.text,"confidence":winner.confidence,"matches":matches,
                "support":support,"conflict":conflict,"reliable":winner.reliable && !conflict && self.error.is_none(),
                "samples":samples}),
            )
        })();
        self.ms += start.elapsed().as_millis();
        result.unwrap_or_else(|err| {
            self.error = Some(err.to_string());
            Value::Null
        })
    }
}
