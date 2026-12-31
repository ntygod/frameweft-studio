//! Exercise the same two history writers as Studio, without a window,
//! a recovery writer or a writable copy of the sample.
use super::*;
use frameweft::{
    api,
    inscription::WordPose,
    retime::{Binding, Curve, Sampling},
};
use serde_json::json;
use std::{path::Path, sync::Arc};

const FIRST: &str = "663a8bed8018129";
const SECOND: &str = "663a8bedbfb60eb";
const THIRD: &str = "663a8bee647e1196";

fn pier() -> Project {
    Project::load(Path::new("sample/流光/pier.fw")).unwrap()
}

fn edit(e: &Editor, id: &str, t: i64, delta: bool) -> Value {
    json!({
        "base":e.h.p.revision, "delta":delta,
        "direct":{"epoch":e.epoch, "turn":e.edit_turn, "id":id, "t":t},
        "ops":[{"op":"set", "id":id, "t":t, "values":{"text":"星河渡口"}}]
    })
}

fn rejected(e: &mut Editor, request: &Value, reason: &str) {
    let before = e.h.snapshot();
    let history = |e: &Editor| {
        (
            e.h.past.len(),
            e.h.future.len(),
            e.h.saved.clone(),
            e.h.group.clone(),
            e.dirty(),
            e.edit_turn,
        )
    };
    let old = history(e);
    let err = e
        .apply_edit(request)
        .err()
        .expect("an invalid gesture wrote to history");
    assert!(err.to_string().contains(reason), "{err:#} for {request}");
    assert!(Arc::ptr_eq(&before, &e.h.snapshot()));
    assert_eq!(history(e), old);
}

#[test]
fn same_text_is_not_the_same_appearance() -> Result<()> {
    for delta in [false, true] {
        let mut e = Editor::new(pier(), None, false);
        for t in [i64::MIN, -1, 16, 31, 64, 95, i64::MAX] {
            let v = edit(&e, SECOND, t, delta);
            rejected(&mut e, &v, "不在当前时段");
        }
        for (id, t) in [(SECOND, 32), (SECOND, 48), (SECOND, 63), (FIRST, 16)] {
            let v = edit(&e, id, t, delta);
            let result = e.apply_edit(&v)?;
            assert_eq!(matches!(result, Applied::Delta(_)), delta);
            for name in [FIRST, SECOND, THIRD] {
                let expected = if name == id {
                    "星河渡口"
                } else if name == THIRD {
                    "晚风港口"
                } else {
                    "晚风码头"
                };
                assert_eq!(e.h.p.clip(name)?.text, expected);
            }
            assert_eq!((e.h.past.len(), e.h.future.len(), e.dirty()), (1, 0, true));
            rejected(&mut e, &v, "工程已变化");
            e.travel(false)?;
            assert_eq!(e.h.p.revision, v["base"]);
            assert_eq!((e.h.past.len(), e.h.future.len(), e.dirty()), (0, 1, false));
            rejected(&mut e, &v, "工程已变化");
            e.travel(true)?;
            assert_eq!(e.h.p.clip(id)?.text, "星河渡口");
            e.travel(false)?;
        }
    }
    Ok(())
}

#[test]
fn document_epoch_target_clock_and_command_are_all_bound() {
    let mut e = Editor::new(pier(), None, false);
    let mut other = Editor::new(pier(), None, false);
    for delta in [false, true] {
        let r = edit(&e, SECOND, 48, delta);
        assert_eq!(other.h.p.revision, r["base"]);
        rejected(&mut other, &r, "已切换工程");
        for (pointer, value, reason) in [
            ("/direct", Value::Null, "无效"),
            ("/direct/t", json!(48.5), "无效"),
            ("/direct/turn", json!(1), "工程已变化"),
            ("/base", Value::Null, "工程已变化"),
            ("/ops/0/id", json!(FIRST), "图层不一致"),
            ("/ops/0/t", json!(47), "帧不一致"),
            ("/ops/0/t", Value::Null, "帧不一致"),
            ("/ops/0/op", json!("field"), "不支持"),
            ("/ops", json!([]), "一项操作"),
            (
                "/ops",
                json!([r["ops"][0],{"op":"delete","id":FIRST}]),
                "一项操作",
            ),
        ] {
            let mut v = r.clone();
            *v.pointer_mut(pointer).unwrap() = value;
            rejected(&mut e, &v, reason);
        }
        for op in ["set", "key", "unkey", "region", "delete", "typeset"] {
            let mut v = edit(&e, SECOND, 16, delta);
            v["ops"][0]["op"] = op.into();
            rejected(&mut e, &v, "不在当前时段");
            if matches!(op, "set" | "typeset") {
                v.as_object_mut().unwrap().remove("direct");
                rejected(&mut e, &v, "缺少直接编辑");
            }
        }
    }
}

#[test]
fn no_pose_fallback_for_plane_gaps_or_invisible_parents() -> Result<()> {
    let mut p = pier();
    let c = p.clips.iter_mut().find(|c| c.id == SECOND).unwrap();
    let parent = c.parent.clone();
    let plane = Arc::make_mut(c.plane.as_mut().unwrap());
    let missing = if plane.base == 15 { 14 } else { 15 };
    plane.frames.retain(|h| h.f != missing);
    assert!(c.active(32 + missing) && !c.applies(32 + missing));
    let mut e = Editor::new(p.clone(), None, false);
    let gap = edit(&e, SECOND, 32 + missing, true);
    rejected(&mut e, &gap, "没有跟踪结果");
    e.apply_edit(&edit(&e, SECOND, 48, true))?;

    for (id, hidden, why) in [
        (SECOND, true, "已隐藏"),
        (SECOND, false, "完全透明"),
        (&parent, true, "原片"),
        (&parent, false, "原片"),
    ] {
        let mut q = p.clone();
        let c = q.clips.iter_mut().find(|c| c.id == id).unwrap();
        if hidden {
            c.hidden = true
        } else {
            c.opacity = 0.
        }
        let mut e = Editor::new(q, None, false);
        let mut v = edit(&e, SECOND, 48, false);
        rejected(&mut e, &v, why);
        if id == SECOND && !hidden {
            v["ops"][0]["values"]["opacity"] = json!(1.);
            rejected(&mut e, &v, why);
            v["ops"][0]["values"] = json!({"opacity":1.});
            e.apply_edit(&v)?;
            assert_eq!(e.h.p.clip(id)?.opacity, 1.);
        }
    }
    Ok(())
}

#[test]
fn repeated_visits_use_timeline_identity_and_exact_source_hits() -> Result<()> {
    let mut p = Project::new("回程", 960, 540, 24);
    let mut c = p.title("patch", "旧", 10, 8);
    c.warp = Some(Arc::new(Curve {
        knots: vec![(0, 0., 1., 1.), (4, 4., 1., -1.), (8, 0., -1., -1.)],
        smooth: false,
        sampling: Sampling::Nearest,
    }));
    c.binding = Some(Binding {
        video: "v".into(),
        first: 1.,
        last: 3.,
        bias: 0.,
        cuts: None,
    });
    c.type_track = Some(Arc::new(vec![WordPose {
        f: 1,
        rect: [0.1, 0.1, 0.2, 0.1],
        zoom: 1.,
        tilt: 0.,
        score: 1.,
        support: 4,
        key: true,
    }]));
    assert_eq!(c.local(11), c.local(16));
    let id = p.push(c);
    let e = Editor::new(p, None, false);
    let allowed = |t, sent| {
        let mut v = edit(&e, &id, t, true);
        v["ops"][0]["t"] = json!(sent);
        e.check_direct(&v, v["ops"].as_array().unwrap()).is_ok()
    };
    assert!(allowed(11, 11) && allowed(16, 16));
    assert!(!allowed(11, 16));
    for t in [10, 12, 13, 14, 15, 17] {
        assert!(!allowed(t, t));
    }
    Ok(())
}

#[test]
fn intentional_management_and_manual_edits_keep_their_authority() -> Result<()> {
    let mut p = pier();
    let c = p.clips.iter_mut().find(|c| c.id == SECOND).unwrap();
    c.manual_only = true;
    let mut e = Editor::new(p, None, false);
    let v = edit(&e, SECOND, 48, true);
    assert!(api::run(&e.h.p, &v["ops"][0]).is_err());
    e.apply_edit(&v)?;
    assert!(e.h.p.clip(SECOND)?.manual_only);
    for hidden in [true, false] {
        e.apply_edit(&json!({"base":e.h.p.revision,"ops":[
            {"op":"set","id":SECOND,"t":16,"values":{"hidden":hidden}}
        ]}))?;
        assert_eq!(e.h.p.clip(SECOND)?.hidden, hidden);
    }
    e.apply_edit(&json!({"base":e.h.p.revision,"ops":[
        {"op":"set","id":FIRST,"values":{"text":"甲"}},
        {"op":"set","id":SECOND,"values":{"text":"乙"}}
    ]}))?;
    assert_eq!(e.h.p.clip(SECOND)?.text, "乙");
    Ok(())
}
