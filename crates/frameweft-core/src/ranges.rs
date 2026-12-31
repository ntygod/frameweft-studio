//! Half-open intervals in a single timeline. Operations on already sorted
//! ranges are linear in the number of runs, including long holds.
pub type Span = [i64; 2];

pub fn push(out: &mut Vec<Span>, [l, r]: Span) {
    if l >= r {
        return;
    }
    if let Some(last) = out.last_mut()
        && last[1] >= l
    {
        last[1] = last[1].max(r);
    } else {
        out.push([l, r]);
    }
}

pub fn union(mut spans: Vec<Span>) -> Vec<Span> {
    spans.sort_unstable();
    let mut out = Vec::new();
    for span in spans {
        push(&mut out, span);
    }
    out
}

pub fn intersect(a: &[Span], b: &[Span]) -> Vec<Span> {
    let mut out = vec![];
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        let ([l, r], [x, y]) = (a[i], b[j]);
        push(&mut out, [l.max(x), r.min(y)]);
        i += usize::from(r <= y);
        j += usize::from(y <= r);
    }
    out
}

pub fn subtract(a: &[Span], b: &[Span]) -> Vec<Span> {
    let mut out = vec![];
    let mut i = 0;
    for &[mut l, r] in a {
        while let Some(&[x, y]) = b.get(i) {
            if x >= r {
                break;
            }
            push(&mut out, [l, x]);
            l = l.max(y);
            if y > r {
                break;
            }
            i += 1;
        }
        push(&mut out, [l, r]);
    }
    out
}
