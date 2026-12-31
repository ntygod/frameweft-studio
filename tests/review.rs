//! Review the same packet via the command layer that backs the editor.
use frameweft::{model::*, review::*};
use serde_json::{Value, json};
use std::{path::Path, sync::atomic::AtomicBool};

fn base() -> Project {
    load_project(Path::new("sample/逐浪/审阅起点.fw")).unwrap()
}
fn packet() -> Value {
    read_json("sample/逐浪/寻潮.fwp").unwrap()
}
fn parse(p: &Project) -> Proposal {
    Proposal::open(p, packet(), &AtomicBool::new(false)).unwrap()
}
fn draft(p: &Project, ops: Value) -> Proposal {
    Proposal::from_ops(
        p,
        &json!({"intent":"测试","base":p.revision,"ops":ops}),
        Base::capture(p, &AtomicBool::new(false)).unwrap(),
    )
    .unwrap()
}
#[test]
fn exact_subset_and_single_undo() {
    let p = base();
    let s = parse(&p);
    assert_eq!(s.groups.len(), 4);
    assert_eq!(s.groups[2].spans, vec![[4, 46]]);
    let selected = s.select(&p, Some(&["g3".to_owned()])).unwrap();
    for c in &p.clips {
        let other = selected.clip(&c.id).unwrap();
        if c.id == "line1" {
            assert_ne!(c.text, other.text)
        } else {
            assert_eq!(json!(c), json!(other))
        }
    }
    let mut h = History::new(p.clone());
    let mut edited = p.clone();
    edited.clips[2].x += 1.;
    h.commit(edited, "drag").unwrap();
    h.travel(false).unwrap();
    h.commit(selected, "").unwrap();
    assert_eq!(h.past.len(), 1);
    assert!(h.future.is_empty());
    let post = json!(&h.p);
    h.travel(false).unwrap();
    assert_eq!(json!(&h.p), json!(p));
    h.travel(true).unwrap();
    assert_eq!(json!(&h.p), post)
}
#[test]
fn cannot_edit_a_stale_or_tampered_base() {
    let mut p = base();
    let s = parse(&p);
    let bad = AtomicBool::new(true);
    assert!(s.base.check(&p, &bad).is_err());
    for key in ["groups", "base", "path", "ops", "program"] {
        let mut m = packet();
        m[key] = json!("invalid");
        assert!(Proposal::open(&p, m, &AtomicBool::new(false)).is_err())
    }
    let mut m = packet();
    m["groups"][1]["spans"] = json!([[0, 1]]);
    assert!(Proposal::open(&p, m, &AtomicBool::new(false)).is_err());
    let mut m = packet();
    m["groups"][0]["edits"][0]["fields"]["asset"] = json!("file");
    assert!(Proposal::open(&p, m, &AtomicBool::new(false)).is_err());
    p.clips[1].x += 0.1;
    assert!(s.select(&p, None).is_err());
}
#[test]
fn structural_edits_preserve_split_links() {
    let p = load_project(Path::new("sample/潮汐图志/潮汐图志.fw")).unwrap();
    let s = draft(&p, json!([{"op":"split","id":p.clips[0].id,"t":55}]));
    assert_eq!(s.groups.len(), 1);
    let b = s.select(&p, None).unwrap();
    assert_eq!(b.clips.len(), 4);
    b.check().unwrap();
    for t in [15, 55, 92] {
        assert_eq!(picture(&p, t).unwrap(), picture(&b, t).unwrap());
    }
    let p = base();
    let s = draft(
        &p,
        json!([{"op":"split","id":"line2","t":63},{"op":"set","id":"title","values":{"size":43}}]),
    );
    assert_eq!(s.groups.len(), 2);
    assert!(
        s.groups
            .iter()
            .any(|g| g.objects.len() == 2 && g.objects.contains(&"line2".into()))
    );
}
#[test]
fn version_links_and_keys() {
    let p = base();
    let s = draft(
        &p,
        json!([{"op":"set","id":"title","values":{"text":"关联"}},{"op":"variants","rows":[{"name":"one","标题":"测试"}]},{"op":"set","id":"fish","key":true,"t":30,"values":{"x":333.0}}]),
    );
    assert_eq!(s.groups.len(), 2);
    let q = s.select(&p, None).unwrap();
    assert_eq!(q.clip("fish").unwrap().keys["x"][0], (30, 333.0));
    assert_eq!(q.variants[0]["标题"], "测试");
    assert_eq!(
        json!(q.clip("fish").unwrap().rig),
        json!(p.clip("fish").unwrap().rig)
    );
    assert_eq!(
        s.summary(&p).unwrap()["groups"][1]["items"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}
#[test]
fn sparse_ranges_and_mask_corrections() {
    let mut p = load_project(Path::new("sample/潮汐图志/潮汐图志.fw")).unwrap();
    let c = p.clips.iter_mut().find(|x| x.id == "title").unwrap();
    std::sync::Arc::make_mut(c.type_track.as_mut().unwrap()).retain(|h| h.f != 43);
    let s = draft(
        &p,
        json!([{"op":"set","id":"title","values":{"halo":4.9,"color":"#445566"}},{"op":"typeKey","id":"title","t":77,"tilt":4.3}]),
    );
    assert_eq!(s.groups[0].spans, vec![[11, 54], [55, 107]]);
    let b = s.select(&p, None).unwrap();
    let layer = b.clip("title").unwrap();
    assert_eq!(layer.word_pose(77).tilt, 4.3);
    assert!(layer.word_pose(77).key);
    assert!(layer.word_pose(48).key);
    assert_eq!(layer.clean_frame, Some(3));
    assert_eq!(picture(&b, 54).unwrap(), picture(&p, 54).unwrap());
}
#[test]
fn out_of_scope_commands_fail_closed() {
    let p = base();
    let s = Base::capture(&p, &AtomicBool::new(false)).unwrap();
    for op in [
        "import",
        "relink",
        "add",
        "captions",
        "csv",
        "export",
        "transcribe",
        "voice",
        "translate",
        "name",
        "reframe",
        "apply",
    ] {
        assert!(
            Proposal::from_ops(
                &p,
                &json!({"intent":"检查","ops":[{"op":op,"path":"N/A"}]}),
                s.clone()
            )
            .is_err()
        )
    }
    let v = json!({"intent":"文字","base":"wrong","ops":[{"op":"set","id":"title","values":{"text":"one"}}]});
    assert!(Proposal::from_ops(&p, &v, s.clone()).is_err());
    let mut copy = p.clone();
    copy.fps = 30;
    assert!(Proposal::compare(&p, &copy, "帧率", s.clone()).is_err());
    let mut copy = p.clone();
    copy.assets[0].name = "changed".into();
    assert!(Proposal::compare(&p, &copy, "素材", s).is_err());
}

#[test]
fn partial_insert_keeps_order_and_identifies_parameter_targets() {
    let p = base();
    let mut q = p.clone();
    for (index, id) in [(1, "before"), (4, "after")] {
        let mut c = p.clip("line1").unwrap().clone();
        c.id = id.to_owned();
        c.text = id.to_owned();
        q.clips.insert(index, c)
    }
    let s = Proposal::compare(
        &p,
        &q,
        "insert",
        Base::capture(&p, &AtomicBool::new(false)).unwrap(),
    )
    .unwrap();
    assert_eq!(s.groups.len(), 2);
    let s = Proposal::open(&p, json!(s), &AtomicBool::new(false)).unwrap();
    let selected = s.select(&p, Some(&["g2".to_owned()])).unwrap();
    q.clips.remove(1);
    assert_eq!(json!(selected), json!(q));
    let s = draft(
        &p,
        json!([{"op":"variants","rows":[{"name":"标题版","标题":"测试"}]}]),
    );
    assert!(s.groups[0].objects.iter().any(|id| id == "title"));
    assert_eq!(s.groups[0].spans, vec![[0, 96]]);
}

#[test]
fn timeline_positions_for_reference_and_property_changes() {
    let p = load_project(Path::new("sample/潮汐图志/潮汐图志.fw")).unwrap();
    let s = draft(
        &p,
        json!([{"op":"typeKey","id":"title","t":77,"tilt":4.3},{"op":"set","id":"title","key":true,"t":61,"values":{"y":12.0}}]),
    );
    let summary = s.summary(&p).unwrap();
    let rows = summary["groups"][0]["items"][0]["fields"]
        .as_array()
        .unwrap();
    let pose = rows.iter().find(|r| r["key"] == "typeTrack").unwrap();
    let key = rows.iter().find(|r| r["key"] == "keys").unwrap();
    assert_eq!(pose["detail"]["count"], 1);
    assert_eq!(pose["detail"]["rows"][0]["frame"], 77);
    assert_eq!(pose["detail"]["rows"][0]["after"]["tilt"], 4.3);
    assert_eq!(key["detail"]["rows"][0]["frame"], 61);
}
