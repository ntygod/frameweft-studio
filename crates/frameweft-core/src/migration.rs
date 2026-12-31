//! Decisions over independent old/new source observations. No clip IDs,
//! media paths or prior approval are interpreted as visual evidence.
use serde::Serialize;

pub type Range = [i64; 2];
pub type Matrix = [f64; 9];

/// Forward project an unclipped source rectangle to another source. A
/// horizon crossing the rectangle has no finite bounding rectangle.
pub fn project_rect(m: Matrix, [x, y, w, h]: [f64; 4]) -> Option<[f64; 4]> {
    if !(w > 0. && h > 0.) {
        return None;
    }
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    let z = m[6] * x + m[7] * y + m[8];
    for (u, v) in [(x, y), (x + w, y), (x + w, y + h), (x, y + h)] {
        let d = m[6] * u + m[7] * v + m[8];
        if d * z <= 0. || d.abs() < 1e-10 {
            return None;
        }
        for k in 0..2 {
            let p = (m[k * 3] * u + m[k * 3 + 1] * v + m[k * 3 + 2]) / d;
            if !p.is_finite() {
                return None;
            }
            lo[k] = lo[k].min(p);
            hi[k] = hi[k].max(p);
        }
    }
    (hi[0] > lo[0] && hi[1] > lo[1]).then_some([lo[0], lo[1], hi[0] - lo[0], hi[1] - lo[1]])
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TimeStatus {
    Aligned,
    Partial,
    Unknown,
}

/// Anchors are frame centres, ranges are frame boundaries. Only call an
/// endpoint mapping aligned when independent anchors span the shot and
/// agree with it. A still image cannot establish speed or direction.
pub fn timing(old: Range, new: Range, pairs: &[[i64; 2]], resolution: f64) -> TimeStatus {
    let (a, b) = (old[1] - old[0], new[1] - new[0]);
    if pairs.len() < 2 || a <= 0 || b <= 0 {
        return TimeStatus::Unknown;
    }
    let covers = (pairs.last().unwrap()[0] - pairs[0][0]) * 2 >= a - 1;
    if pairs.len() >= 3
        && covers
        && pairs
            .windows(2)
            .all(|q| q[0][0] < q[1][0] && q[0][1] < q[1][1])
        && pairs.iter().all(|&[x, y]| {
            let predicted = (x - old[0]) as f64 + 0.5;
            let observed = (y - new[0]) as f64 + 0.5;
            (old[0]..old[1]).contains(&x)
                && (new[0]..new[1]).contains(&y)
                && (predicted * b as f64 / a as f64 - observed).abs() <= resolution.max(1.05)
        })
    {
        TimeStatus::Aligned
    } else {
        TimeStatus::Partial
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Candidate {
    pub target: usize,
    /// Measured visual similarity in [0, 1], not a probability.
    pub score: f32,
    /// Sufficient geometric and temporal support for this candidate.
    pub supported: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Matched,
    Review,
    Deleted,
    Added,
}

#[derive(Clone, Copy, Debug)]
pub struct Decision {
    pub old: Option<usize>,
    pub new: Option<usize>,
    pub status: Status,
    pub score: f32,
    pub margin: f32,
}

/// Both directions must identify a unique best match. A tie cannot be
/// resolved by input order or by consuming one of the two appearances.
/// Deleted/added mean no plausible visual match in this comparison.
pub fn resolve(rows: &[Vec<Candidate>], new_count: usize) -> Vec<Decision> {
    const PLAUSIBLE: f32 = 0.56;
    let mut reverse = vec![[(0f32, usize::MAX); 2]; new_count];
    let mut best = vec![[(0f32, usize::MAX); 2]; rows.len()];
    let record = |slot: &mut [(f32, usize); 2], v: (f32, usize)| {
        if v.0 > slot[0].0 {
            slot[1] = slot[0];
            slot[0] = v;
        } else if v.0 > slot[1].0 {
            slot[1] = v;
        }
    };
    for (i, row) in rows.iter().enumerate() {
        for (k, c) in row.iter().enumerate() {
            if c.target >= new_count || !(0.0..=1.0).contains(&c.score) {
                continue;
            }
            record(&mut best[i], (c.score, k));
            record(&mut reverse[c.target], (c.score, i));
        }
    }
    let mut selected = vec![false; new_count];
    let mut out = Vec::with_capacity(rows.len() + new_count);
    for (i, [(score, k), (runner, _)]) in best.into_iter().enumerate() {
        if score < PLAUSIBLE {
            out.push(Decision {
                old: Some(i),
                new: None,
                status: Status::Deleted,
                score,
                margin: 0.,
            });
            continue;
        }
        let c = rows[i][k];
        let [(other, index), (next, _)] = reverse[c.target];
        let margin = score - runner.max(if index == i { next } else { other });
        let status = if c.supported && score >= 0.79 && margin >= 0.075 {
            Status::Matched
        } else {
            Status::Review
        };
        selected[c.target] = true;
        out.push(Decision {
            old: Some(i),
            new: Some(c.target),
            status,
            score,
            margin,
        });
    }
    for (j, &[(score, _), _]) in reverse.iter().enumerate() {
        if !selected[j] {
            let status = if score < PLAUSIBLE {
                Status::Added
            } else {
                Status::Review
            };
            out.push(Decision {
                old: None,
                new: Some(j),
                status,
                score,
                margin: 0.,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn both_kinds_of_duplicate_require_review() {
        let hit = |target| Candidate {
            target,
            score: 0.96,
            supported: true,
        };
        let rows = vec![
            vec![hit(0), hit(1)],
            vec![hit(2)],
            vec![hit(2)],
            vec![hit(3)],
            vec![],
        ];
        let states = resolve(&rows, 5)
            .into_iter()
            .map(|d| d.status)
            .collect::<Vec<_>>();
        use Status::*;
        assert_eq!(
            states,
            [Review, Review, Review, Matched, Deleted, Review, Added]
        );
    }
}
