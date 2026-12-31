//! Lay out random frame requests in presentation order with one decode per
//! distinct position. Retain all original indices, including repeated frames.
use anyhow::{Result, ensure};

#[derive(Debug, PartialEq, Eq)]
pub struct Job {
    pub frame: i64,
    pub slots: Vec<usize>,
}

pub fn plan(duration: i64, frames: &[i64]) -> Result<Vec<Job>> {
    ensure!(!frames.is_empty(), "请指定要渲染的帧");
    let mut order = Vec::with_capacity(frames.len());
    for (i, &t) in frames.iter().enumerate() {
        ensure!(
            (0..duration).contains(&t),
            "第 {} 个请求的帧 {t} 超出时间线",
            i + 1
        );
        order.push((t, i));
    }
    order.sort_unstable();
    Ok(order
        .chunk_by(|a, b| a.0 == b.0)
        .map(|group| Job {
            frame: group[0].0,
            slots: group.iter().map(|&(_, i)| i).collect(),
        })
        .collect())
}

/// Allocate a unique-frame budget across targets, then across their separate
/// visits. Visits are disjoint half-open timeline intervals per target. The
/// caller has already applied the authorization window. Explicit rules win,
/// even if there are more of them than the automatic budget.
pub fn sample_visits(visits: &[Vec<[i64; 2]>], explicit: &[i64], budget: usize) -> Vec<i64> {
    use std::collections::BTreeSet;
    let mut chosen: BTreeSet<_> = explicit.iter().copied().collect();
    let mut unseen = vec![true; visits.len()];
    let mut intervals = Vec::new();
    let mut events = Vec::new();
    for (i, spans) in visits.iter().enumerate() {
        for &[a, b] in spans {
            if b <= a {
                continue;
            }
            if chosen.range(a..b).next().is_some() {
                unseen[i] = false;
            } else {
                let j = intervals.len();
                intervals.push((i, a, b, false));
                events.push((a, j, 1i32));
                events.push((b, j, -1));
            }
        }
    }
    // Sweep the interval endpoints once per probe, never the movie frames.
    // Prefer an interior frame shared by several as-yet unseen targets.
    events.sort_unstable();
    while chosen.len() < budget {
        let (mut targets, mut windows, mut left) = (0, 0, 0);
        let mut best = (0, 0, 0);
        let mut frame = None;
        for &(at, j, dir) in &events {
            let (i, _, _, covered) = intervals[j];
            if covered {
                continue;
            }
            if windows > 0 && at > left && (targets, windows, at - left) > best {
                best = (targets, windows, at - left);
                frame = Some(left + (at - left - 1) / 2);
            }
            windows += dir;
            if unseen[i] {
                targets += dir;
            }
            left = at;
        }
        let Some(t) = frame else { break };
        chosen.insert(t);
        for &mut (i, a, b, ref mut covered) in &mut intervals {
            if a <= t && t < b {
                unseen[i] = false;
                *covered = true;
            }
        }
    }
    // Inspect the reappearance boundaries only after each visit got a turn.
    for spans in visits {
        for &[a, b] in spans {
            if a < b {
                for t in [a, b - 1] {
                    if chosen.len() >= budget {
                        return chosen.into_iter().collect();
                    }
                    chosen.insert(t);
                }
            }
        }
    }
    chosen.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn coverage_uses_actual_visits_and_never_counts_a_rule_twice() {
        let spans = [vec![[0, 8], [20, 25]], vec![[21, 24]], vec![[50, 57]]];
        assert_eq!(sample_visits(&spans, &[], 1), [22]);
        assert_eq!(sample_visits(&spans, &[22, 22], 2), [22, 53]);
        assert_eq!(sample_visits(&spans, &[22, 22], 3), [3, 22, 53]);
        assert_eq!(sample_visits(&spans, &[19, 0, 22], 1), [0, 19, 22]);
    }
    #[test]
    fn requests_are_validated_and_keep_their_original_slots() -> Result<()> {
        let jobs = plan(120, &[119, 0, 73, 0, 119])?;
        assert_eq!(
            jobs,
            [
                Job {
                    frame: 0,
                    slots: vec![1, 3]
                },
                Job {
                    frame: 73,
                    slots: vec![2]
                },
                Job {
                    frame: 119,
                    slots: vec![0, 4]
                },
            ]
        );
        assert!(plan(120, &[0, 120]).is_err());
        Ok(())
    }
}
