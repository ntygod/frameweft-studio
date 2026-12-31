//! Same frame, canvas units and working copy for gestures and external edits.
use anyhow::Result;
use frameweft::{
    action::{Edit, Span},
    api,
    dependency::Analysis,
    model::*,
};
use serde_json::json;

#[test]
fn canvas_delta_is_local_to_the_selected_pose() -> Result<()> {
    let mut p = Project::new("edit", 1280, 720, 24);
    let mut video = Clip::default();
    video.kind = "video".into();
    video.angle = 90.;
    video.scale = 2.;
    video.len = 60;
    let parent = p.push(video);
    let mut text = p.title("patch", "A", 5, 40);
    text.parent = parent;
    text.x = 0.;
    text.y = 0.;
    text.keys.insert("x".into(), vec![(0, 0.), (15, 0.)]);
    let id = p.push(text);
    let v = json!({"op":"set","id":id,"t":10,"values":{"dy":8}});
    let e = Edit::from_wire(&p, &v)?.unwrap().apply(&mut p)?;
    let c = p.clip(&id)?;
    assert_eq!(c.val("x", 10), 4.);
    assert_eq!(c.val("y", 10), 0.);
    assert_eq!(e.affected, Some(Span(6, 20)));
    assert_eq!(c.val("x", 20), 0.);
    let fixed = Edit::Keys(id.clone(), 10, true).apply(&mut p)?;
    assert!(fixed.fields.iter().any(|k| k == "x"));
    assert_eq!(p.clip(&id)?.val("x", 20), 4.);
    Ok(())
}

fn project_with_source() -> Result<Project> {
    let mut base = Project::new("job", 1280, 720, 24);
    base.assets.push(Asset {
        id: "a".into(),
        path: std::env::current_dir()?.join("Cargo.toml"),
        kind: "video".into(),
        audio: true,
        w: 1280,
        h: 720,
        name: "a".into(),
        rate: 24.,
        seconds: 5.,
        signal: None,
        audio_offset: None,
        audio_duration: None,
        display_rotation: None,
        digest: String::new(),
        preview: false,
    });
    Ok(base)
}

#[test]
fn rotation_and_zoom_keep_the_tracked_point_under_the_pointer() -> Result<()> {
    use frameweft::coords::subject_center;
    let mut p = project_with_source()?;
    let layer = Clip {
        asset: "a".into(),
        kind: "cutout".into(),
        x: 400.,
        y: 250.,
        len: 30,
        rect: [0.1, 0.1, 0.2, 0.2],
        motion: vec![(0, [0.1, 0.1, 0.2, 0.2]), (15, [0.25, 0.13, 0.3, 0.3])],
        ..Clip::default()
    };
    let before = subject_center((1280, 720), &layer, 15);
    let id = p.push(layer);
    let op = json!({"op":"set","id":id,"t":15,"values":{"angle":90,"scale":1.2,"dx":6,"dy":-3,"pivot":"subject"}});
    Edit::from_wire(&p, &op)?.unwrap().apply(&mut p)?;
    let after = subject_center((1280, 720), p.clip(&id)?, 15);
    assert!((after.0 - before.0 - 6.).abs() < 1e-6 && (after.1 - before.1 + 3.).abs() < 1e-6);
    Ok(())
}

#[test]
fn source_job_preserves_user_gain_but_requires_its_original_window() -> Result<()> {
    let mut h = History::new(project_with_source()?);
    let mut p = h.p.clone();
    let source = p.place("a", 0, 1)?;
    h.commit(p, "")?;
    let a = Analysis::start(h.snapshot(), &source, "typeset")?;
    let b = Analysis::start(h.snapshot(), &source, "typeset")?;
    let (work, id) = api::transaction(&h.p, &json!({"op":"caption","t":6,"len":28,"text":"A"}))?;
    let gain = Edit::from_wire(
        &h.p,
        &json!({"op":"set","id":source,"values":{"volume":0.4}}),
    )?
    .unwrap();
    h.gesture(gain, "")?;
    let (draft, merged) = a.finish(&h.p, work.clone())?;
    assert!(merged && draft.clip(&id)?.start == 6 && draft.clip(&source)?.volume == 0.4);
    let (trimmed, _) = api::transaction(&h.p, &json!({"op":"trim","id":source,"start":8}))?;
    assert!(b.finish(&trimmed, work).is_err());
    Ok(())
}
