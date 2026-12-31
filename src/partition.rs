//! A four-connected binary Potts cut. Keep the two terminal capacities
//! as a signed excess and combine opposite arcs. Only the uncertain
//! boundary participates in the residual searches after the first sweep.
#[derive(Default, Clone, Copy)]
struct Node {
    cap: [u16; 4],
    value: i16,
    level: u32,
    next: u8,
}
const FAR: u32 = u32::MAX;

pub(super) fn solve(w: usize, score: &[f32], rgb: &[u8]) -> Vec<u8> {
    let n = score.len();
    let mut v = vec![Node::default(); n];
    let step = [1, usize::MAX, w, 0usize.wrapping_sub(w)];
    // The gradient is measured over neighbouring samples so a blurred edge still costs less to cut than either plateau.
    for i in 0..n {
        v[i].value = (score[i].clamp(-32., 32.) * 96.).round() as i16;
        if score[i].abs() < 0.005 {
            v[i].value = -1
        }
        for (d, j) in [(0, i + 1), (2, i + w)] {
            if j >= n || (d == 0 && j % w == 0) {
                continue;
            }
            let mut s = 0;
            for k in 0..3 {
                let a = rgb[4 * i + k] as i32 - rgb[4 * j + k] as i32;
                s += a * a
            }
            let a = (10. + 350. / (1. + s as f32 / 480.)) as u16;
            v[i].cap[d] = a;
            v[j].cap[d + 1] = a;
        }
    }
    // Cancel length-one paths. A source/sink can only lose excess
    // toward zero. A negative vertex can be a terminal only if it
    // touches a nonnegative vertex (including one saturated later).
    let mut boundary = Vec::new();
    for i in 0..n {
        if v[i].value <= 0 {
            continue;
        }
        for (d, &s) in step.iter().enumerate() {
            if v[i].cap[d] == 0 {
                continue;
            }
            let j = i.wrapping_add(s);
            if v[j].value >= 0 {
                continue;
            }
            let f = v[i].value.min(-v[j].value).min(v[i].cap[d] as i16);
            v[i].value -= f;
            v[j].value += f;
            v[i].cap[d] -= f as u16;
            v[j].cap[d ^ 1] += f as u16;
            if v[i].value == 0 {
                break;
            }
        }
    }
    for i in 0..n {
        v[i].level = FAR;
        if v[i].value >= 0
            && step
                .iter()
                .enumerate()
                .any(|(d, s)| v[i].cap[d] > 0 && v[i.wrapping_add(*s)].value < 0)
        {
            boundary.push(i)
        }
    }
    let mut queue = Vec::<usize>::new();
    let mut roots = Vec::<usize>::new();
    let mut path = Vec::<(usize, usize)>::new();
    loop {
        for i in queue.drain(..) {
            v[i].level = FAR
        }
        roots.clear();
        for &i in &boundary {
            if v[i].value < 0 || v[i].level != FAR {
                continue;
            }
            for (d, &s) in step.iter().enumerate() {
                if v[i].cap[d] > 0 {
                    let j = i.wrapping_add(s);
                    if v[j].value < 0 {
                        if v[j].level == FAR {
                            queue.push(j);
                            v[j].level = 0;
                        }
                        v[i].level = 1;
                    }
                }
            }
            if v[i].level == 1 {
                queue.push(i);
                v[i].next = 0;
                if v[i].value > 0 {
                    roots.push(i)
                }
            }
        }
        let mut idx = 0;
        while idx < queue.len() {
            let i = queue[idx];
            idx += 1;
            if v[i].value != 0 {
                continue;
            }
            let level = v[i].level + 1;
            for (d, &s) in step.iter().enumerate() {
                let j = i.wrapping_add(s);
                if j >= n || v[j].level != FAR || v[j].value < 0 || v[j].cap[d ^ 1] == 0 {
                    continue;
                }
                v[j].level = level;
                v[j].next = 0;
                queue.push(j);
                if v[j].value > 0 {
                    roots.push(j)
                }
            }
        }
        if roots.is_empty() {
            break;
        }
        for &r in &roots {
            path.clear();
            let mut i = r;
            while v[r].value > 0 {
                if v[i].value < 0 {
                    let mut f = v[r].value.min(-v[i].value) as u16;
                    for &(a, d) in &path {
                        f = f.min(v[a].cap[d])
                    }
                    v[r].value -= f as i16;
                    v[i].value += f as i16;
                    for (a, d) in path.drain(..) {
                        let j = a.wrapping_add(step[d]);
                        v[a].cap[d] -= f;
                        v[j].cap[d ^ 1] += f;
                    }
                    if v[i].value == 0 {
                        v[i].level = FAR;
                        // New sink front created by saturation.
                        for (d, &s) in step.iter().enumerate() {
                            if v[i].cap[d] > 0 && v[i.wrapping_add(s)].value < 0 {
                                boundary.push(i);
                                break;
                            }
                        }
                    }
                    i = r;
                    continue;
                }
                if v[i].next == 4 {
                    v[i].level = FAR;
                    if let Some((a, _)) = path.pop() {
                        i = a;
                        v[i].next += 1;
                        continue;
                    }
                    break;
                }
                let d = v[i].next as usize;
                let j = i.wrapping_add(step[d]);
                if v[i].cap[d] > 0 && v[j].level < v[i].level {
                    path.push((i, d));
                    i = j;
                } else {
                    v[i].next += 1
                }
            }
        }
    }
    // Unreachable islands of zero excess go to the same side as
    // their enclosing foreground. A remaining negative terminal is
    // background even if it never entered the active boundary.
    v.into_iter()
        .map(|p| {
            if p.value < 0 || p.level != FAR {
                0
            } else {
                255
            }
        })
        .collect()
}
