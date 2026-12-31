//! Query-by-example on a single source clip. A hit is evidence at a frame,
//! not a track, an object identity, or permission to change the shot.
use super::*;
use crate::{
    homography::{H, Template, pyramid, size, sized},
    media::Media,
    ocr,
    plane::{self, Quad},
};
use image::{Rgba, RgbaImage};
use std::{sync::Arc, time::Instant};

#[path = "relocate.rs"]
mod relocate;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Example {
    clip: String,
    t: i64,
    search: Span,
    quad: Option<Quad>,
    rect: Option<[f64; 4]>,
    limit: Option<usize>,
    #[serde(default)]
    read: bool,
    #[serde(default, rename = "extraReads")]
    extra_reads: usize,
}

struct Source<'a> {
    project: &'a Project,
    clip: &'a Clip,
    size: [u32; 2],
    media: Media,
}
impl<'a> Source<'a> {
    fn new(p: &'a Project, c: &'a Clip) -> Result<Self> {
        let a = p.asset(&c.asset)?;
        let k = (1600. / a.w.max(a.h) as f64).min(1.);
        let size = [a.w, a.h].map(|d| (d as f64 * k).round() as u32);
        Ok(Self {
            project: p,
            clip: c,
            size,
            media: Media::default(),
        })
    }
    fn frame(&mut self, t: i64) -> Result<Arc<RgbaImage>> {
        let [w, h] = self.size;
        self.media.observation(
            self.clip,
            self.project.asset(&self.clip.asset)?,
            t,
            self.project.rate(),
            w,
            h,
        )
    }
}

fn inside(q: Quad) -> bool {
    plane::valid(q) && q.iter().flatten().all(|v| (0.0..=1.).contains(v))
}

fn front(im: &RgbaImage, quad: Quad, w: u32, h: u32) -> RgbaImage {
    let map = H::new(sized(quad, im.width() as f32, im.height() as f32));
    RgbaImage::from_fn(w, h, |x, y| {
        let at = map.at(
            (2 * x + 1) as f32 / w as f32 - 1.,
            (2 * y + 1) as f32 / h as f32 - 1.,
        );
        let [r, g, b] = ocr::rgb(im, at).map(|v| v.round() as u8);
        Rgba([r, g, b, 255])
    })
}

// Registration can be supported by a frame or a similar line outside
// the label. Check the interior separately, allowing exposure changes.
fn likeness(a: &RgbaImage, b: &RgbaImage) -> f32 {
    let luma = |p: &Rgba<u8>| (p[0] as f64 + 2. * p[1] as f64 + p[2] as f64) * 0.25;
    let (mut x, mut y, mut xx, mut yy, mut xy) = (0., 0., 0., 0., 0.);
    for (u, v) in a.pixels().zip(b.pixels()) {
        let (p, q) = (luma(u), luma(v));
        x += p;
        y += q;
        xx += p * p;
        yy += q * q;
        xy += p * q;
    }
    let n = a.len() as f64 / 4.;
    let (u, v) = (xx - x * x / n, yy - y * y / n);
    if u.min(v) < n * 16. {
        return 0.;
    }
    ((xy - x * y / n) / (u * v).sqrt()).clamp(0., 1.) as f32
}

struct Match {
    quad: Quad,
    score: f32,
}

struct Finder {
    model: Template,
    pattern: relocate::Pattern,
    patch: RgbaImage,
}
impl Finder {
    fn new(image: &RgbaImage, quad: Quad) -> Result<Self> {
        let [w, h] = size(sized(quad, image.width() as f32, image.height() as f32));
        ensure!(w.min(h) >= 6., "样例太小，请放大范围");
        let patch = front(image, quad, (36. * w / h).clamp(24., 256.) as u32, 36);
        ensure!(
            likeness(&patch, &patch) > 0.,
            "样例内部没有足够的对比，请框住有细节的区域"
        );
        let reference = pyramid(image);
        Ok(Self {
            model: Template::new(&reference, quad, 0.04),
            pattern: relocate::Pattern::new(&reference, quad),
            patch,
        })
    }
    fn locate(&mut self, image: &RgbaImage, hint: Quad) -> Option<Match> {
        let compare = |q| {
            likeness(
                &self.patch,
                &front(image, q, self.patch.width(), self.patch.height()),
            )
        };
        let mut best = Match {
            quad: hint,
            score: compare(hint),
        };
        if best.score >= 0.998 {
            return Some(best);
        }
        let pyr = pyramid(image);
        let mut refine = |hint: Quad, best: &mut Match| {
            self.model.seed(hint);
            if let Some((mut q, _, _)) = self.model.track(&pyr) {
                // Registration at an image edge can drift fractionally.
                for (point, prior) in q.iter_mut().zip(hint) {
                    for (k, d) in [image.width(), image.height()].into_iter().enumerate() {
                        if (prior[k] == 0. || prior[k] == 1.)
                            && (point[k] - prior[k]).abs() * (d as f32) < 0.5
                        {
                            point[k] = prior[k];
                        }
                    }
                }
                if inside(q) {
                    let score = compare(q);
                    if score > best.score {
                        *best = Match { quad: q, score }
                    }
                }
            }
        };
        refine(hint, &mut best);
        // A sub-character translation can destroy correlation on a tiny
        // label. Try the native pixel grid before a decimated global search.
        let [w, h] = [image.width() as f32, image.height() as f32];
        if best.score < 0.86 && size(sized(hint, w, h)).iter().any(|&v| v < 48.) {
            for y in -4..=4 {
                for x in -4..=4 {
                    let q = hint.map(|[u, v]| [u + x as f32 / w, v + y as f32 / h]);
                    if inside(q) {
                        let score = compare(q);
                        if score > best.score {
                            best = Match { quad: q, score };
                        }
                    }
                }
            }
        }
        for (oblique, enough) in [(false, 0.86), (true, 0.76)] {
            if best.score >= enough {
                break;
            }
            for q in self.pattern.seeds(&pyr, oblique) {
                let score = compare(q);
                if score > best.score {
                    best = Match { quad: q, score }
                }
                refine(q, &mut best);
                if best.score >= 0.94 {
                    break;
                }
            }
        }
        (best.score >= 0.76).then_some(best)
    }
}

#[path = "read_examples.rs"]
mod read_examples;

pub(super) fn search(p: &Project, args: &Value) -> Result<Value> {
    let start = Instant::now();
    let ex: Example = serde_json::from_value(args["example"].clone())?;
    let mut opts: Options = serde_json::from_value(args.clone())?;
    let c = p.clip(&ex.clip)?;
    let [l, r] = ex.search;
    let q = match (ex.quad, ex.rect) {
        (Some(q), None) => q,
        (None, Some(rect)) => plane::corners(rect),
        _ => anyhow::bail!("请给出一组四角或一个矩形"),
    };
    ensure!(
        inside(q)
            && c.kind == "video"
            && !c.hidden
            && (c.start..c.end()).contains(&ex.t)
            && c.start <= l
            && l < r
            && r <= c.end(),
        "需要可见视频片段内的参考帧、原片四角与搜索范围"
    );
    ensure!(
        args.get("frame").is_none()
            && opts.anchor.is_none()
            && opts.exclude.is_empty()
            && opts
                .skip
                .iter()
                .all(|&[a, b]| 0 <= a && a < b && b <= p.duration()),
        "按样例查原片请用 search 和 skip 限定时段"
    );
    ensure!(
        ex.extra_reads <= 24 && (ex.extra_reads == 0 || ex.read),
        "追加识读需要启用 read，最多 24 帧"
    );
    let limit = ex.limit.unwrap_or(24);
    let budget = opts.budget.unwrap_or(6);
    let probes: BTreeSet<_> = opts.probes.into_iter().collect();
    ensure!(
        (1..=96).contains(&limit)
            && opts.ordinal != Some(0)
            && budget <= 48
            && probes.len() <= budget,
        "检查 1–96 个镜头，预览 0–48 帧，出现序号从 1 开始"
    );
    let query = args["query"].as_str().unwrap_or("").trim().to_lowercase();
    opts.skip = union(opts.skip);
    let mut local = p.clone();
    local.clips.retain(|x| x.id == c.id);
    let (shots, _) = crate::scenes::index(&local, l, r, |_| Ok(()))?;
    let mut src = Source::new(p, c)?;
    let anchor = src.frame(ex.t)?;
    let mut finder = Finder::new(&anchor, q)?;
    let mut reader = read_examples::Reader::default();
    let mut events = vec![];
    let mut checks = vec![];
    let mut unsearched = vec![];
    let mut examined = vec![];
    let mut pictures = BTreeMap::new();
    let mut suggestions = vec![];
    let mut accepted = BTreeSet::new();
    let mut n = 0;
    for shot in shots.iter() {
        let span = [shot.start, shot.end];
        let ranges = subtract(&[span], &opts.skip);
        let Some(&[a, b]) = ranges.iter().max_by_key(|[a, b]| b - a) else {
            continue;
        };
        if checks.len() >= limit {
            unsearched.extend(ranges);
            continue;
        }
        let t = if ranges.iter().any(|[a, b]| (*a..*b).contains(&ex.t)) {
            ex.t
        } else {
            a + (b - a) / 2
        };
        let im = if t == ex.t {
            anchor.clone()
        } else {
            src.frame(t)?
        };
        examined.push([t, t + 1]);
        let found = finder.locate(&im, q);
        checks.push(
            json!({"shot":shot.n,"range":span,"frame":t,"hit":found.is_some(),"split":shot.split}),
        );
        let Some(hit) = found else { continue };
        n += 1;
        let mut reading = Value::Null;
        let mut observed = vec![[t, t + 1]];
        let layers: Vec<_> = p
            .clips
            .iter()
            .filter(|x| {
                x.parent == c.id
                    && x.applies(t)
                    && ocr::overlap(x.region(t), plane::rect(hit.quad)) > 0.
            })
            .map(|x| &x.id)
            .collect();
        let (status, reason) = if p.protected(c) {
            ("protected", "片段或轨道受保护")
        } else if opts.ordinal.is_some_and(|want| want != n) {
            ("excluded", "不在指定的相似镜头顺序")
        } else {
            if ex.read {
                reading = reader.check(
                    &mut src,
                    &mut finder,
                    &ex,
                    &im,
                    t,
                    hit.quad,
                    &ranges,
                    &query,
                );
                for entry in reading["samples"].as_array().into_iter().flatten() {
                    let at = entry["frame"].as_i64().unwrap();
                    observed.push([at, at + 1]);
                }
            }
            suggestions.push(t);
            pictures.insert(t, hit.quad);
            for &[left, right] in &ranges {
                for &extra in probes.range(left..right) {
                    if extra != t {
                        let image = src.frame(extra)?;
                        let at = finder
                            .locate(&image, hit.quad)
                            .context("追加帧无法确认样例位置，请手动查看")?;
                        pictures.insert(extra, at.quad);
                    }
                    accepted.insert(extra);
                    observed.push([extra, extra + 1]);
                }
            }
            if !layers.is_empty() {
                ("review", "已有图层与样例相交，请核对上稿")
            } else if shot.split {
                ("review", "这是长镜头中的取样段，请确认是否同一次出现")
            } else if reading["conflict"] == true {
                ("review", "同一镜头的识读结果不一致，请对照各帧")
            } else if reading["matches"] == true && reading["reliable"] == true {
                ("candidate", "画面和本机读数相符，请确认对象与范围")
            } else {
                ("review", "仅按画面相似度定位，请确认文字和身份")
            }
        };
        examined.extend_from_slice(&observed);
        events.push(
            json!({"n":n,"shot":shot.n,"range":span,"available":ranges,"observed":union(observed),
            "frame":t,"quad":hit.quad,"similarity":(hit.score as f64*1000.).round()/1000.,"layers":layers,
            "reading":reading,"status":status,"reason":reason}),
        );
    }
    ensure!(accepted == probes, "追加帧必须在未排除的相似镜头内");
    let mut chosen = accepted;
    for &t in &suggestions {
        if chosen.len() < budget {
            chosen.insert(t);
        }
    }
    pictures.retain(|t, _| chosen.contains(t));
    examined.extend(reader.extra.iter().map(|&t| [t, t + 1]));
    let unsampled = subtract(&subtract(&[ex.search], &opts.skip), &union(examined));
    let unplanned = suggestions.iter().filter(|t| !chosen.contains(*t)).count();
    let items = if events.is_empty() {
        vec![]
    } else {
        vec![json!({"id":ex.clip,"kind":"observation","editable":false,
        "status":"review","events":events})]
    };
    let source = crate::memo::visual(p, c, || Ok(()))?;
    Ok(
        json!({"base":p.revision,"items":items,"offset":0,"total":items.len(),
      "context":{"network":false,"order":n,"visits":n,"budget":budget,"samples":chosen,
        "unplanned":unplanned,"checks":checks,"unsearched":unsearched,"unsampled":unsampled,"skipped":opts.skip,
        "example":{"source":source,"clip":ex.clip,"t":ex.t,"quad":q,"pictures":pictures},
        "reader":{"requested":ex.read,"backend":reader.backend,"error":reader.error,
            "count":reader.count,"elapsedMs":reader.ms,"extra":reader.extra},"elapsedMs":start.elapsed().as_millis()}}),
    )
}

pub(super) fn board(p: &Project, report: &Value) -> Result<RgbaImage> {
    let sample = &report["context"]["example"];
    let pictures: BTreeMap<i64, Quad> = serde_json::from_value(sample["pictures"].clone())?;
    ensure!(
        (1..=12).contains(&pictures.len()),
        "样例拼图需要 1 至 12 个已定位的画面"
    );
    let mut src = Source::new(p, p.clip(&text(sample, "clip")?)?)?;
    let q: Quad = serde_json::from_value(sample["quad"].clone())?;
    let [w, h] = size(sized(q, src.size[0] as f32, src.size[1] as f32));
    let k = (480. / w).min(240. / h).min(2.);
    let w = (w * k).round().max(1.) as u32;
    let h = (h * k).round().max(1.) as u32;
    let cols = if pictures.len() < 4 { 1 } else { 2 };
    let gap = w.max(62) + 6;
    let mut page = RgbaImage::from_pixel(
        gap * cols,
        (h + 29) * (pictures.len() as u32).div_ceil(cols),
        Rgba([17, 22, 29, 255]),
    );
    for (i, (t, quad)) in pictures.into_iter().enumerate() {
        let (x, y) = (gap * (i as u32 % cols), (h + 29) * (i as u32 / cols));
        crate::scenes::label(&mut page, i + 1, x + 5, y + 4);
        let im = src.frame(t)?;
        image::imageops::replace(
            &mut page,
            &front(&im, quad, w, h),
            (x + 3) as i64,
            (y + 24) as i64,
        );
    }
    Ok(page)
}
