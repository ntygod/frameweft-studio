use frameweft::{api::*, encode::*, localize::*, media::*, model::*, render::*, vision::*};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};
fn sample() -> Project {
    Project::load(Path::new("sample/向海而行.fw")).unwrap()
}
fn dir() -> PathBuf {
    let d = Path::new(".ai-work/studio/test").join(uid());
    fs::create_dir_all(&d).unwrap();
    d
}
#[test]
fn transaction_does_not_partially_commit() {
    let p = sample();
    let old = json!(p);
    assert!(transaction(&p, &json!({"base":"older","ops":[]})).is_err());
    assert!(
        transaction(
            &p,
            &json!([{"op":"text","text":"新字"},{"op":"set","id":"$last","values":{"opacity":5}}])
        )
        .is_err()
    );
    assert_eq!(json!(p), old)
}
#[test]
fn history_merges_typing_and_branches() {
    let mut h = History::new(sample());
    let saved = h.saved.clone();
    for name in ["S", "Su", "Sun"] {
        let mut p = h.p.clone();
        p.name = name.into();
        h.commit(p, "g").unwrap()
    }
    assert_eq!(h.past.len(), 1);
    h.travel(false).unwrap();
    assert_eq!(h.p.revision, saved);
    h.travel(true).unwrap();
    assert_eq!(h.p.name, "Sun");
    h.travel(false).unwrap();
    h.commit(Project::new("other", 1280, 720, 25), "").unwrap();
    assert!(h.future.is_empty())
}
#[test]
fn split_moves_children_and_preserves_keys() {
    let mut p = sample();
    let cid = p.clips[0].id.clone();
    p.edit(&json!({"op":"set","id":cid,"t":0,"key":true,"values":{"x":300.}}))
        .unwrap();
    p.edit(&json!({"op":"set","id":cid,"t":100,"values":{"x":500.}}))
        .unwrap();
    let id = p.edit(&json!({"op":"split","id":cid,"t":42})).unwrap();
    let child = p.clips.iter().find(|c| c.parent == id).unwrap().id.clone();
    assert_eq!(p.clip(&id).unwrap().val("x", 50), 400.);
    assert_eq!(p.clip(&child).unwrap().len, 78);
    assert_eq!(p.clip(&id).unwrap().offset, 42);
    p.edit(&json!({"op":"move","id":id,"start":300,"track":4}))
        .unwrap();
    assert_eq!(p.clip(&child).unwrap().start, 300);
    p.edit(&json!({"op":"trim","id":id,"start":312,"end":352}))
        .unwrap();
    assert_eq!(p.clip(&child).unwrap().offset, 54);
    assert_eq!(p.clip(&child).unwrap().len, 40);
    p.edit(&json!({"op":"delete","id":id})).unwrap();
    assert!(p.clip(&child).is_err());
    p.check().unwrap();
}
#[test]
fn duplicate_and_timing_are_instance_local() {
    let mut p = sample();
    let c = p.clips[0].clone();
    let id = p.edit(&json!({"op":"copy","id":c.id})).unwrap();
    let orig = p.clips.iter().find(|x| x.parent == c.id).unwrap().clone();
    let new = p.clips.iter().find(|x| x.parent == id).unwrap().clone();
    p.edit(&json!({"op":"set","id":new.id,"values":{"text":"新副本"}}))
        .unwrap();
    assert_ne!(orig.id, new.id);
    assert_ne!(
        p.clip(&new.id).unwrap().text,
        p.clip(&orig.id).unwrap().text
    );
    assert_eq!(new.start, c.end());
    assert!(!orig.active(c.end()));
    assert!(new.active(c.end()))
}
#[test]
fn project_roundtrip_and_source_protection() {
    let mut p = sample();
    let d = dir();
    let f = d.join("中文 路径.fw");
    p.save(&f).unwrap();
    let q = Project::load(&f).unwrap();
    assert_eq!(json!(q), json!(p));
    let v = q.assets[0].clone();
    assert!(p.protect(&v.path).is_err());
    p.assets[0].path = d.join("lost.mp4");
    assert!(!issues(&p).is_empty());
    assert!(ready(&p).is_err());
    command(
        &mut p,
        &json!({"op":"relink", "id":v.id, "path":v.path, "policy":"confirm"}),
    ).unwrap();
    ready(&p).unwrap();
}
#[test]
fn no_audio_still_image_and_single_frame_erase() {
    let mut p = Project::new("still", 320, 180, 24);
    let id = import(&mut p, Path::new("art/headland.png"), true).unwrap();
    extract(&mut p,&json!({"op":"patch","id":id,"t":10,"start":10,"end":11,"rect":[0.3,0.4,0.3,0.3],"text":"","repair":"flat"})).unwrap();
    let mut r = Renderer::default();
    for t in 9..12 {
        let a = r.frame(&p, t, true).unwrap();
        let b = r.frame(&p, t, false).unwrap();
        assert_eq!(a == b, t != 10);
        assert_eq!(a[(4, 5)], b[(4, 5)])
    }
    assert!(sound(&p, 0).unwrap().is_empty())
}
#[test]
fn srt_and_webvtt_roundtrip() {
    let p = sample();
    let d = dir();
    for ext in ["srt", "vtt"] {
        let file = d.join(format!("字幕 1.{ext}"));
        subtitle(&p, &file).unwrap();
        let mut q = Project::new("字幕", 640, 360, p.fps);
        assert_eq!(captions(&mut q, &file).unwrap(), 2);
        for (a, b) in q
            .clips
            .iter()
            .zip(p.clips.iter().filter(|c| c.kind == "caption"))
        {
            assert_eq!((&a.text, a.start, a.len), (&b.text, b.start, b.len))
        }
    }
}
#[test]
fn csv_and_localized_text_do_not_mutate_original() {
    let p = sample();
    let path = dir().join("字幕 表.csv");
    csv_out(&p, &path).unwrap();
    let rows = csv_in(&path).unwrap();
    assert_eq!(rows, p.variants);
    let (en, report) = variant(&p, &rows[1]);
    assert!(report.is_empty());
    assert_eq!(params(&en)["title"], "Seaward");
    assert_ne!(params(&en), params(&p))
}
#[test]
fn cancelled_export_preserves_prior_file() {
    let p = sample();
    let d = dir();
    let path = d.join("原有成片.mp4");
    fs::write(&path, b"keep").unwrap();
    let stop = AtomicBool::new(false);
    let e = export(&p, &path, 18, &stop, |r| {
        if r > 0.02 {
            stop.store(true, std::sync::atomic::Ordering::Relaxed)
        }
    })
    .unwrap_err();
    assert!(e.to_string().contains("取消"));
    assert_eq!(fs::read(&path).unwrap(), b"keep");
    assert_eq!(fs::read_dir(d).unwrap().count(), 1)
}
#[test]
fn input_path_and_documents_are_validated() {
    let p = sample();
    let mut j: Value = json!(p);
    j["clips"][0]["len"] = json!(i64::MAX);
    assert!(
        serde_json::from_value::<Project>(j)
            .unwrap()
            .check()
            .is_err()
    );
    assert!(canonical(Path::new(r"\\remote\media\sample.mp4")).is_err());
    assert!(canonical(Path::new("https://invalid.test/video")).is_err());
    assert!(transaction(&p, &json!({"op":"editX"})).is_err())
}

#[test]
fn mask_geometry_is_bounded_and_ordered() {
    let p = sample();
    let id = &p.clips[0].id;
    let op = json!({"op":"cutout","id":id,"t":0,"mask":"subject","rect":[0.1,0.3,0.2,0.4],
        "matte":{"w":32,"h":21,"runs":[[0,1,21],[2,1,25]]}});
    let (draft, layer) = transaction(&p, &op).unwrap();
    assert!(draft.clip(&layer).unwrap().muted);
    let matte = draft.clip(&layer).unwrap().matte.as_ref().unwrap();
    let out = matte.raster(32, 21);
    assert_eq!(out[(2, 0)][0], 255);
    assert_eq!(out[(2, 1)][0], 0);
    for runs in [
        json!([]),
        json!([[23, 2, 8]]),
        json!([[0, 10, 7]]),
        json!([[2, 0, 50]]),
        json!([[1, 8, 10], [1, 4, 11]]),
    ] {
        let mut bad = op.clone();
        bad["matte"]["runs"] = runs;
        assert!(transaction(&p, &bad).is_err());
    }
}
#[test]
fn legacy_ink_is_independent_after_reopen() {
    let mut p = sample();
    let d = dir();
    let f = d.join("legacy.fw");
    let c = p.clips.iter_mut().find(|a| a.kind == "patch").unwrap();
    c.color = "#efefee".into();
    let id = c.id.clone();
    let mut doc = json!(p);
    for c in doc["clips"].as_array_mut().unwrap() {
        c.as_object_mut().unwrap().remove("inkColor");
    }
    fs::write(&f, serde_json::to_vec(&doc).unwrap()).unwrap();
    let mut q = Project::load(&f).unwrap();
    q.edit(&json!({"op":"set","id":id,"values":{"color":"#101010"}}))
        .unwrap();
    assert_eq!(q.clip(&id).unwrap().ink_color, "#efefee");
}
#[test]
fn discovery_rejects_unbounded_work_and_can_stop() {
    let p = sample();
    let id = &p.clips[0].id;
    assert!(frameweft::spans::discover(&p, id, 0, 120, 0, |_| Ok(())).is_err());
    assert!(frameweft::spans::discover(&p, id, -1, 120, 5, |_| Ok(())).is_err());
    let early = frameweft::spans::discover(&p, id, 0, 120, 5, |_| anyhow::bail!("stopped"));
    assert_eq!(early.unwrap_err().to_string(), "stopped")
}
