//! A host with no desktop, media library, local model or filesystem.
use anyhow::Result;
use frameweft_core::{
    objects::{Appearance, Change, plan},
    ranges,
    retime::{Curve, Sampling},
};
use serde_json::json;

#[test]
fn object_scope_is_atomic_and_independent_of_row_order() -> Result<()> {
    let row = |id, group, protected| Appearance {
        id,
        group,
        protected,
        kind: "text",
    };
    let rows = [
        row("a", "first", false),
        row("b", "second", false),
        row("c", "first", false),
        row("d", "private", true),
    ];
    let resolve = |v| plan("rev", rows.iter().copied(), &v);
    let link = resolve(json!({"op":"linkObject","ids":["b","c","a"]}))?;
    assert_eq!(link.targets, [1, 2, 0]);
    assert_eq!(
        link.change,
        Change::Link {
            existing: Some("second".into())
        }
    );
    assert!(resolve(json!({"op":"linkObject","ids":["a","b"]})).is_err());
    assert!(resolve(json!({"op":"unlinkObject","ids":["a","d"]})).is_err());
    assert!(resolve(json!({"op":"unlinkObject","ids":["a"],"base":"old"})).is_err());
    let change = json!({"op":"setObjectText","objectId":"first","text":"海岸","scope":"object"});
    assert_eq!(resolve(change)?.targets, [0, 2]);
    Ok(())
}

#[test]
fn a_hold_does_not_join_separate_visits() -> Result<()> {
    let mut c = Curve::fit(&[(0, 0.), (12, 12.), (24, 0.)], false, Sampling::Nearest)?;
    let inbound = c.fence(18, 0.);
    c.freeze(5, 3)?;
    c.check()?;
    assert_eq!(c.crossing(inbound), 21);
    assert_eq!(c.sample(6.).0, 5.);
    assert!(c.turning());
    assert_eq!(
        ranges::subtract(&[[0, c.end()]], &[[5, 8], [12, 16]]),
        [[0, 5], [8, 12], [16, 27]]
    );
    Ok(())
}
