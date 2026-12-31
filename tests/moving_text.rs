//! Public command-layer regression tests. No GUI, models or private media.
use frameweft::{api::*, inscription::*, localize::variant, model::*, render::Renderer, retouch};
use image::{Rgba, RgbaImage};
use serde_json::json;
use std::path::Path;
fn atlas() -> Project {
    Project::load(Path::new("sample/潮汐图志/潮汐图志.fw")).unwrap()
}
#[test]
fn reference_edits_are_local_and_cancellable() {
    let mut p = atlas();
    let orig = p.clip("title").unwrap().clone();
    let old = orig.word_pose(72);
    command(
        &mut p,
        &json!({"op":"typeKey","id":"title","t":72,"tilt":old.tilt+0.1}),
    )
    .unwrap();
    let dirty = serde_json::to_vec(&p).unwrap();
    assert!(
        follow(&mut p, "title", 60, true, |r| {
            anyhow::ensure!(r < 0.2, "stop");
            Ok(())
        })
        .is_err()
    );
    assert_eq!(dirty, serde_json::to_vec(&p).unwrap());
    let report = follow(&mut p, "title", 60, true, |_| Ok(())).unwrap();
    assert_eq!(report["anchors"], json!([48, 72]));
    assert_eq!(report["tracked"], 96);
    let c = p.clip("title").unwrap();
    for t in 11..107 {
        if !(49..=72).contains(&t) {
            assert_eq!(json!(c.word_hit(t)), json!(orig.word_hit(t)))
        }
    }
    assert_eq!(c.size, orig.size);
    assert_eq!(c.text, orig.text);
    assert_eq!(c.color, orig.color);
    assert_eq!(c.clean_frame, Some(3));
    assert_eq!(c.word_pose(72).tilt, old.tilt + 0.1);
    command(&mut p, &json!({"op":"dropTypeKey","id":"title","t":72})).unwrap();
    assert!(!p.clip("title").unwrap().word_hit(72).unwrap().key);
    assert!(command(&mut p, &json!({"op":"dropTypeKey","id":"title","t":48})).is_err())
}
#[test]
fn split_and_trim_keep_source_timing() {
    let mut p = atlas();
    let original = p.clip("title").unwrap().clone();
    let right = command(&mut p, &json!({"op":"split","id":"title","t":50})).unwrap();
    p.check().unwrap();
    assert_eq!(
        json!(p.clip(&right).unwrap().word_hit(68)),
        json!(original.word_hit(68))
    );
    command(&mut p, &json!({"op":"move","id":right,"start":60})).unwrap();
    let c = p.clip(&right).unwrap();
    assert_eq!(json!(c.word_hit(68)), json!(original.word_hit(68)));
    assert!(!c.applies(110));
    let parent = c.parent.clone();
    command(&mut p, &json!({"op":"move","id":parent,"start":20})).unwrap();
    assert_eq!(
        json!(p.clip(&right).unwrap().word_hit(88)),
        json!(original.word_hit(68))
    );
    command(&mut p, &json!({"op":"trim","id":right,"start":85,"end":99})).unwrap();
    assert_eq!(
        json!(p.clip(&right).unwrap().word_hit(88)),
        json!(original.word_hit(68))
    );
    p.check().unwrap();
}
#[test]
fn automatic_repair_keeps_a_local_correction_attached_to_the_print() {
    use frameweft::compose::{band, replace};
    let mut c = atlas().clip("title").unwrap().clone();
    // A replacement that changes only one character may reuse the print.
    replace(&mut c, "TIDAL ATLA5".into());
    assert!(band(&c).is_some());
    c.keys.insert("x".into(), vec![(39, 6.)]);
    assert!(band(&c).is_none());
    c.keys.clear();
    assert!(band(&c).is_some());
    replace(&mut c, "TIDE MAP".into());
    assert!(band(&c).is_none());
}

#[test]
fn type_transform_and_variants_do_not_modify_ink_or_reference() {
    let mut p = atlas();
    let a = p.clip("title").unwrap().clone();
    command(&mut p,&json!({"op":"set","id":"title","t":50,"key":true,"values":{"color":"#cc2288","x":6.0,"scale":1.4,"angle":9.0}})).unwrap();
    let (variant, w) = variant(&p, &p.variants[1]);
    assert!(w.is_empty());
    let b = variant.clip("title").unwrap();
    assert_eq!(b.text, "TIDE MAP");
    assert_eq!(b.ink_color, a.ink_color);
    assert_eq!(b.val("angle", 50), 9.);
    assert_eq!(json!(b.type_track), json!(a.type_track));
    let (_, a) = retouch::inspect(&atlas(), "title", 50, "erase").unwrap();
    let (info, b) = retouch::inspect(&variant, "title", 50, "erase").unwrap();
    assert_eq!(info["method"], "plate");
    assert!(a == b, "changing a replacement must preserve the source repair");
    assert!(transaction(&p, &json!({"op":"plate","id":"title","t":48})).is_err());
    assert!(
        transaction(
            &p,
            &json!({"op":"set","id":"title","values":{"typeTrack":[]}})
        )
        .is_err()
    );
}
#[test]
fn missing_hits_never_modify_the_picture() {
    let mut p = atlas();
    let c = p.clips.iter_mut().find(|a| a.id == "title").unwrap();
    std::sync::Arc::make_mut(c.type_track.as_mut().unwrap()).retain(|h| h.f != 44);
    assert_eq!(report(c, false).unwrap()["lost"], json!([[55, 56]]));
    let mut draw = Renderer::default();
    assert_eq!(
        draw.frame(&p, 55, false).unwrap(),
        draw.frame(&p, 55, true).unwrap()
    );
    assert_ne!(
        draw.frame(&p, 56, false).unwrap(),
        draw.frame(&p, 56, true).unwrap()
    );
}
#[test]
fn clean_plate_rejects_other_shots_and_repeated_letters() {
    let mut c = atlas().clip("title").unwrap().clone();
    c.type_track = None;
    c.rect = [0.25, 0.25, 0.5, 0.5];
    c.tilt = 15.;
    c.ink_color = "#ffffff".into();
    let bg = RgbaImage::from_fn(224, 128, |x, y| {
        Rgba([40 + ((x * 17 + y * 11) % 100) as u8, 32, 80, 255])
    });
    let mut src = bg.clone();
    for x in 65..152 {
        for y in 60..66 {
            src[(x, y)] = Rgba([248, 248, 248, 255])
        }
    }
    let other = RgbaImage::from_pixel(224, 128, Rgba([225, 164, 65, 255]));
    for bad in [&src, &other] {
        assert_eq!(
            retouch::apply(&mut src.clone(), &c, 48, Some(bad), false)["method"],
            "detail"
        );
    }
    let g = c.word_pose(48).axes(224, 128);
    let mut repaired = src.clone();
    assert_eq!(
        retouch::apply(&mut repaired, &c, 48, Some(&bg), false)["method"],
        "plate"
    );
    for (x, y, p) in repaired.enumerate_pixels() {
        if !g.contains(x as f64 + 0.5, y as f64 + 0.5) {
            assert_eq!(p, &src[(x, y)])
        }
    }
    let old = bg.clone();
    let mut clean = old.clone();
    assert_eq!(
        retouch::apply(&mut clean, &c, 48, None, false)["method"],
        "skip"
    );
    assert_eq!(clean, old);
}
#[test]
fn legacy_art_and_one_frame_edits_round_trip() {
    for name in ["sample/向海而行.fw", "sample/逐浪/逐浪.fw"] {
        let p = Project::load(Path::new(name)).unwrap();
        p.check().unwrap();
        assert!(
            p.clips
                .iter()
                .all(|v| v.type_track.is_none() && v.clean_frame.is_none())
        );
    }
    let mut p = atlas();
    let id = p.clip("title").unwrap().parent.clone();
    command(&mut p, &json!({"op":"delete","id":"title"})).unwrap();
    let mut d = Renderer::default();
    let c=command(&mut p,&json!({"op":"patch","id":id,"start":48,"end":49,"t":48,"rect":[0.26,0.365,0.447,0.213],"repair":"detail","text":"帧"})).unwrap();
    command(&mut p, &json!({"op":"fitLine","id":c,"t":48})).unwrap();
    let a = p.clip(&c).unwrap();
    assert!((a.tilt + 4.6).abs() < 0.4);
    for n in 47..=49 {
        assert_eq!(
            d.frame(&p, n, true).unwrap() != d.frame(&p, n, false).unwrap(),
            n == 48
        );
    }
}
