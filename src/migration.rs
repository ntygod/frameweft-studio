//! Compare *source* clips before any overlays, grading, or parent placements.
//! Only the two requested clips are observed. Project mutations, language
//! approval and the choice of old appearances stay with the caller.
use crate::{camera, media::Media, model::Project, scenes};
use anyhow::{Result, ensure};
pub use frameweft_core::migration::project_rect;
use frameweft_core::migration::{Candidate, Range, TimeStatus, resolve};
use image::GrayImage;
use serde_json::{Value, json};
mod aperture;
mod region;
mod register;
pub use region::{compare_region, plane_seed, supports_plane};

const W: usize = 192;
const H: usize = 112;
struct Picture {
    t: i64,
    image: GrayImage,
    colour: [f32; 3],
}
struct Take {
    range: Range,
    to_source: crate::homography::H,
    frames: Vec<Picture>,
    // Low frequency appearance for shortlisting only. Never sufficient
    // to transfer a title, a mask, or a time range.
    key: [f32; 4 * 4 * 3],
}

fn observe(
    p: &Project,
    id: &str,
    mut progress: impl FnMut(f64) -> Result<()>,
) -> Result<Vec<Take>> {
    let c = p.clip(id)?;
    ensure!(
        matches!(c.kind.as_str(), "video" | "image") && c.parent.is_empty(),
        "请选择一条原片"
    );
    let asset = p.asset(&c.asset)?;
    ensure!(!asset.preview && asset.online(), "请先定位原片");
    let mut solo = Project::new("", p.width, p.height, p.fps).with_rate(p.rate());
    solo.assets.push(asset.clone());
    let mut clip = c.clone();
    clip.hidden = false;
    solo.clips.push(clip);
    let (shots, _) = scenes::index(&solo, c.start, c.end(), |v| progress(0.5 * v))?;
    let mut media = Media::default();
    let (w, h) = aperture::size(asset.w, asset.h);
    let limit = (3072 / shots.len().max(1)).clamp(3, 64);
    let mut out = Vec::with_capacity(shots.len());
    for (j, shot) in shots.iter().enumerate() {
        let span = shot.end - shot.start;
        let n = if c.kind == "image" {
            1
        } else {
            span.min(limit as i64)
        };
        let mut observations = Vec::with_capacity(n as usize);
        for i in 0..n {
            if i % 8 == 0 {
                progress(0.5 + 0.5 * (j as f64 + i as f64 / n as f64) / shots.len() as f64)?;
            }
            let t = shot.start + ((2 * i + 1) * span) / (2 * n);
            observations.push((t, media.observation(c, asset, t, p.rate(), w, h)?));
        }
        let region = aperture::Aperture::detect(&observations);
        let mut frames = Vec::with_capacity(n as usize);
        let mut key = [0f32; 48];
        for (t, rgb) in observations {
            let rgb = region.picture(rgb);
            let mut colour = [0.; 3];
            for y in (2..H).step_by(4) {
                for x in (2..W).step_by(4) {
                    let slot = (y * 4 / H * 4 + x * 4 / W) * 3;
                    let pixel = rgb[(x as u32, y as u32)];
                    for k in 0..3 {
                        colour[k] += pixel[k] as f32;
                        key[slot + k] += pixel[k] as f32;
                    }
                }
            }
            let colour = colour.map(|v| v / ((W / 4) * (H / 4)) as f32);
            frames.push(Picture {
                t,
                image: camera::gray(&rgb, W as u32, H as u32),
                colour,
            });
        }
        let key = key.map(|v| v / (n as usize * (W / 16) * (H / 16)) as f32);
        out.push(Take {
            range: [shot.start, shot.end],
            to_source: region.to_source,
            frames,
            key,
        });
    }
    progress(1.)?;
    Ok(out)
}

// Rank the cheap observations in both directions in one pass. If one
// original title is repeated more than five times, its later copies must
// still be measured before we label anything as added. Keep at most five
// forward candidates per old shot plus one reverse candidate per new shot.
fn shortlist(
    before: &[Take],
    after: &[Take],
    mut progress: impl FnMut(f64) -> Result<()>,
) -> Result<Vec<Vec<usize>>> {
    const DISTANT: f32 = 52.;
    let mut reverse = vec![(0usize, DISTANT); after.len()];
    let mut rows = Vec::with_capacity(before.len());
    let mut ranks = Vec::with_capacity(after.len());
    let order = |a: &(usize, f32), b: &(usize, f32)| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0));
    for (i, a) in before.iter().enumerate() {
        if i % 16 == 0 {
            progress(i as f64 / before.len() as f64)?;
        }
        ranks.clear();
        for (j, b) in after.iter().enumerate() {
            let mut d = 0.;
            for (x, y) in a.key.iter().zip(b.key) {
                d += (x - y).abs().min(90.);
            }
            d /= a.key.len() as f32;
            if d < reverse[j].1 {
                reverse[j] = (i, d);
            }
            ranks.push((j, d));
        }
        if ranks.len() > 5 {
            ranks.select_nth_unstable_by(5, order);
            ranks.truncate(5);
        }
        ranks.sort_unstable_by(order);
        rows.push(
            ranks
                .iter()
                .enumerate()
                .take_while(|(k, (_, d))| *k == 0 || *d < DISTANT)
                .map(|(_, v)| v.0)
                .collect::<Vec<_>>(),
        );
    }
    for (j, (i, d)) in reverse.into_iter().enumerate() {
        if d < DISTANT && !rows[i].iter().take(5).any(|&x| x == j) {
            rows[i].push(j);
        }
    }
    Ok(rows)
}

/// A match is an observation, never an authorization. A review row may
/// have no old range when an extra copy competes with a stronger match.
pub fn compare(
    old: &Project,
    old_id: &str,
    new: &Project,
    new_id: &str,
    mut progress: impl FnMut(f64) -> Result<()>,
) -> Result<Value> {
    progress(0.)?;
    let before = observe(old, old_id, |v| progress(0.30 * v))?;
    let after = observe(new, new_id, |v| progress(0.30 + 0.30 * v))?;
    let candidates = shortlist(&before, &after, |f| progress(0.60 + 0.01 * f))?;
    let total = candidates.iter().map(Vec::len).sum::<usize>();
    let mut done = 0;
    let mut observations = Vec::with_capacity(before.len());
    let mut rows = Vec::with_capacity(before.len());
    for (src, top) in before.iter().zip(candidates) {
        let mut row = Vec::new();
        let mut candidates = Vec::new();
        for j in top {
            progress(0.61 + 0.39 * done as f64 / total as f64)?;
            done += 1;
            let m = register::align(src, &after[j]);
            row.push(Candidate {
                target: j,
                score: m.score,
                supported: m.spatial && m.time_status == TimeStatus::Aligned,
            });
            if m.appearance >= 0.50 {
                candidates.push((j, m));
            }
        }
        candidates.sort_by(|a, b| b.1.score.total_cmp(&a.1.score));
        observations.push(candidates);
        rows.push(row);
    }
    let mut shots = vec![];
    for d in resolve(&rows, after.len()) {
        let options = d.old.map_or(&[][..], |i| observations[i].as_slice());
        let hit = options
            .iter()
            .find(|(j, _)| Some(*j) == d.new)
            .map(|(_, m)| m);
        let candidates = options
            .iter()
            .map(|(j, m)| {
                json!({
                    "newRange":after[*j].range, "oldUvToNewUv":m.matrix,"score":m.score,
                    "appearanceScore":m.appearance, "motionAgreement":m.motion,
                    "timePairs":m.pairs, "timeStatus":m.time_status, "registered":m.spatial
                })
            })
            .collect::<Vec<_>>();
        shots.push(json!({"oldRange":d.old.map(|i|before[i].range),
            "newRange":d.new.map(|j|after[j].range),"oldUvToNewUv":hit.and_then(|m|m.matrix),
            "status":d.status,"score":d.score,"margin":d.margin,
            "appearanceScore":hit.map(|m|m.appearance),"motionAgreement":hit.and_then(|m|m.motion),
            "timePairs":hit.map_or(&[][..],|m|m.pairs.as_slice()),
            "timeStatus":hit.map_or(TimeStatus::Unknown,|m|m.time_status),
            "registered":hit.is_some_and(|m|m.spatial),"candidates":candidates}));
    }
    progress(1.)?;
    Ok(
        json!({"oldId":old_id,"newId":new_id,"oldRevision":old.revision,"newRevision":new.revision,
        "shots":shots,"invalidated":["track","mask","plate","compositeReview"]}),
    )
}
