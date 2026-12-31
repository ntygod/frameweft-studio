//! Reuse the existing moving title to exercise the actual source/renderer path.
use frameweft::{
    api::{command, transaction},
    localize::variant,
    model::*,
    plane,
    render::Renderer,
};
use serde_json::json;
use std::path::Path;

fn chart() -> (Project, String) {
    let mut p = Project::load(Path::new("sample/潮汐图志/潮汐图志.fw")).unwrap();
    let base = p.clip("title").unwrap().parent.clone();
    command(&mut p, &json!({"op":"delete","id":"title"})).unwrap();
    let id = command(
        &mut p,
        &json!({"op":"plane","id":base,"t":48,"start":45,"end":53,
      "param":"主标题","text":"蓝海","quad":[[0.26,0.44],[0.704,0.37],[0.712,0.525],[0.27,0.592]]}),
    )
    .unwrap();
    p.check().unwrap();
    (p, id)
}

#[test]
fn plane_has_no_implicit_holds_and_roundtrips() {
    let (p, id) = chart();
    let wire = serde_json::to_vec(&p).unwrap();
    let q: Project = serde_json::from_slice(&wire).unwrap();
    let mut r = Renderer::default();
    let (replaced, warnings) = variant(&q, &q.variants[1]);
    assert!(
        warnings
            .iter()
            .any(|s| s.contains("7 帧未改动") && s.contains("TIDE MAP")),
        "{warnings:?}"
    );
    assert_eq!(replaced.clip(&id).unwrap().text, "TIDE MAP");
    let a = r.frame(&p, 48, false).unwrap();
    let b = r.frame(&p, 48, true).unwrap();
    assert_eq!(a, r.frame(&q.frame_view(48), 48, false).unwrap());
    assert_ne!(a, b);
    for (x, y, px) in a.enumerate_pixels() {
        if x < 248 || x > 684 || y < 199 || y > 320 {
            assert_eq!(px, &b[(x, y)]);
        }
    }
    assert_ne!(a, r.frame(&replaced, 48, false).unwrap());
    for t in [47, 49] {
        assert_eq!(
            r.frame(&p, t, false).unwrap(),
            r.frame(&p, t, true).unwrap()
        );
    }
    assert_eq!(
        plane::report(q.clip(&id).unwrap(), false).unwrap()["lost"],
        json!([[45, 48], [49, 53]])
    );
    assert!(
        transaction(
            &p,
            &json!({"op":"planeKey","id":id,"t":48,"quad":[[0,0],[0,1],[1,0],[1,1]]})
        )
        .is_err()
    );
}

#[test]
fn cancelled_solve_does_not_change_pins_or_atlas() {
    let (mut p, id) = chart();
    let row = json!({"op":"planeKey","id":id,"t":51,"quad":[[0.26,0.44],[0.704,0.37],[0.712,0.525],[0.27,0.592]]});
    command(&mut p, &row).unwrap();
    let data = serde_json::to_vec(&p).unwrap();
    assert!(plane::follow(&mut p, &id, 49, true, |_| anyhow::bail!("cancelled")).is_err());
    assert_eq!(data, serde_json::to_vec(&p).unwrap());
    let out = plane::follow(&mut p, &id, 49, true, |_| Ok(())).unwrap();
    assert_eq!(out["anchors"], json!([48, 51]));
    assert_eq!(out["lost"], json!([[45, 48], [52, 53]]));
    let split = command(&mut p, &json!({"op":"split","id":id,"t":50})).unwrap();
    p.check().unwrap();
    assert_eq!(
        plane::report(p.clip(&split).unwrap(), false).unwrap()["anchors"],
        json!([51])
    );
}
