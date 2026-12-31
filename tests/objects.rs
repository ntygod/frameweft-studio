//! The sample has four editable titles, two unrelated appearances sharing
//! a template field, and the flattened source. No model or service needed.
use anyhow::Result;
use frameweft::{api, model::*, objects, pick, text_index};
use serde_json::json;
use std::path::Path;

fn sample(file: &str) -> Result<Project> {
    Project::load(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("sample/海岸手记")
            .join(file),
    )
}

#[test]
fn a_visible_title_cannot_stand_in_for_an_occluded_one() -> Result<()> {
    use frameweft::{audit, render::Renderer};
    let mut p = sample("scene.fw")?;
    let cover = &mut p.clips[0];
    cover.x = p.width as f64;
    cover.track = 3;
    cover.len = 8;
    for (id, track, x) in [("left", 1, 215.), ("right", 2, 720.)] {
        p.clips.push(Clip {
            id: id.into(),
            track,
            x,
            y: 270.,
            len: 8,
            width: 300.,
            size: 42.,
            font: "Arial".into(),
            text: format!("HELLO {}", if track == 1 { "A" } else { "B" }),
            ..Default::default()
        });
    }
    let mut draw = Renderer::default();
    for covered in [true, false] {
        p.clips[0].hidden = !covered;
        let a = json!({"op":"set","id":"left","values":{"text":"WORLD A"}});
        let b = json!({"op":"set","id":"right","values":{"text":"WORLD B"}});
        let (mut both, _) = api::run(&p, &json!({"ops":[a,b]}))?;
        let (left, _) = api::run(&p, &a)?;
        for t in [0, 3, 7] {
            let evidence = audit::inspect_text(
                &p,
                &both,
                t,
                &mut draw,
                &[None, Some([0., 0., 0.5, 1.])],
                &["left", "right"],
                &false.into(),
            )?;
            let isolated = audit::compare(&left, &both, t, &mut draw, None)?;
            assert_eq!(isolated["pixels"].as_u64(), evidence.targets[1].pixels);
            assert_eq!(evidence.targets[1].pixels == Some(0), covered);
            assert!(evidence.targets[0].pixels.unwrap() > 0);
            assert_eq!(evidence.deltas[1]["outside"] == 0, covered);
            assert_eq!(evidence.within[1].rect, evidence.targets[0].rect);
            assert_eq!(Some(evidence.within[1].pixels), evidence.targets[0].pixels);
            assert!(!evidence.reused);
            eprintln!(
                "cover={covered} {}",
                serde_json::to_string(&evidence.targets)?
            );
        }
        both.clips.push(Clip {
            start: 8,
            text: "Next".into(),
            ..Default::default()
        });
        both.revision = uid();
        let again = audit::inspect_text(
            &p,
            &both,
            3,
            &mut draw,
            &[None, Some([0., 0., 0.5, 1.])],
            &["left", "right"],
            &false.into(),
        )?;
        assert!(again.reused && again.comparisons == 0);
    }
    Ok(())
}

#[test]
fn confirmed_identity_survives_roundtrip_and_undo_but_does_not_spread_on_copy() -> Result<()> {
    let mut p = sample("headlines.fw")?;
    assert_eq!(
        objects::snapshot(&p)["objects"].as_array().unwrap().len(),
        p.clips.len()
    );
    let ids = p
        .clips
        .iter()
        .filter(|c| c.object_kind() == "text")
        .map(|c| c.id.clone())
        .collect::<Vec<_>>();
    let [a, b, d, ..] = &ids[..] else {
        panic!("missing sample titles")
    };
    let before = p.clip(b)?.text.clone();
    let (next, _) = api::run(&p, &json!({"op":"linkObject","ids":[a,b]}))?;
    let identity = next.clip(a)?.object_id().to_owned();
    assert_eq!(identity, next.clip(b)?.object_id());
    assert!(api::run(&next, &json!({"op":"linkObject","ids":[b,d]})).is_err());
    p = serde_json::from_slice(&serde_json::to_vec(&next)?)?;
    let mut h = History::new(p.clone());
    let mut cmd = json!({"op":"setObjectText","objectId":identity,"scope":"appearance","appearanceId":a,"text":"远 山"});
    let (edit, _) = api::run(&p, &cmd)?;
    assert_eq!(edit.clip(a)?.text, "远 山");
    assert_eq!(edit.clip(b)?.text, before);
    cmd["scope"] = "allConfirmedAppearances".into();
    let (edit, _) = api::run(&p, &cmd)?;
    assert_eq!(edit.clip(b)?.text, "远 山");
    assert_eq!(edit.clip(d)?.text, p.clip(d)?.text);
    h.commit(edit, "")?;
    h.travel(false)?;
    assert_eq!(h.snapshot().clip(b)?.text, before);
    h.travel(true)?;
    assert_eq!(h.snapshot().clip(a)?.object_id(), identity);
    let (split, change) = api::run(&p, &json!({"op":"split","id":a,"t":15}))?;
    assert_eq!(split.clip(&change.id)?.object_id(), identity);
    assert_eq!(split.clip(a)?.end(), 15);
    let id = p.edit(&json!({"op":"copy","id":a}))?;
    assert_eq!(p.clip(&id)?.object_id(), id);
    let protected = p.clips.iter().position(|c| c.id == *b).unwrap();
    p.clips[protected].manual_only = true;
    assert!(p.edit(&cmd).is_err());
    assert_eq!(p.clip(a)?.text, next.clip(a)?.text);
    p.clips[protected].manual_only = false;
    p.edit(&json!({"op":"unlinkObject","ids":[a]}))?;
    assert_eq!(p.clip(a)?.object_id(), a);
    assert_eq!(p.clip(b)?.object_id(), identity);
    p.check()
}

#[test]
fn a_rejection_survives_a_split_and_cannot_be_bypassed_by_linking() -> Result<()> {
    let mut p = sample("headlines.fw")?;
    let mut titles = p
        .clips
        .iter()
        .filter(|c| c.object_kind() == "text")
        .map(|c| c.id.clone());
    let (a, b) = (titles.next().unwrap(), titles.next().unwrap());
    let mut cmd = json!({"op":"setObjectExclusion","ids":[a,b],"excluded":true});
    p.edit(&cmd)?;
    p = serde_json::from_slice(&serde_json::to_vec(&p)?)?;
    let other = p.edit(&json!({"op":"split","id":a,"t":15}))?;
    assert!(objects::excluded(p.clip(&other)?, p.clip(&b)?));
    assert!(!objects::excluded(p.clip(&other)?, p.clip(&a)?));
    let copy = p.edit(&json!({"op":"copy","id":a}))?;
    assert!(!objects::excluded(p.clip(&copy)?, p.clip(&b)?));
    let link = json!({"op":"linkObject","ids":[a,b,other]});
    assert!(p.edit(&link).is_err());
    cmd["excluded"] = false.into();
    let result = objects::execute(&mut p, &cmd)?;
    assert_eq!(result.after.len(), 3);
    p.edit(&link)?;
    p.check()
}

#[test]
fn lost_frames_are_excluded_from_the_object_index_and_receipt() -> Result<()> {
    let mut p = Project::new("gap", 640, 360, 30);
    let mut layer = p.title("patch", "old", 10, 30);
    layer.coverage = vec![[0, 7], [15, 30]];
    let id = layer.id.clone();
    p.push(layer);
    let ranges = [[10, 17], [25, 40]];
    assert_eq!(
        objects::snapshot(&p)["objects"][0]["appearances"][0]["visits"],
        json!(ranges)
    );
    let gap = objects::observe(&p, &id, 22)?;
    assert_eq!(gap["state"], "gap");
    assert!(gap.get("rect").is_none());
    let effect = objects::execute(
        &mut p,
        &json!({"op":"setObjectText","objectId":id,
        "scope":"appearance","appearanceId":id,"text":"new"}),
    )?;
    assert_eq!(effect.ranges, ranges);
    assert_eq!(effect.after[0].visible.as_deref(), Some(ranges.as_slice()));
    Ok(())
}

#[test]
fn known_line_reuses_its_own_visit_and_source_without_a_decode() -> Result<()> {
    let p = sample("headlines.fw")?;
    let layer = p.clips.iter().find(|c| c.param == "title_1").unwrap();
    let row = pick::text_span(&p, &layer.parent, 14, layer.rect, || Ok(()))?;
    assert_eq!(row["linked"], layer.id);
    assert_eq!(row["currentText"], "晨 光");
    assert_eq!(row["original"], "朝 潮");
    assert_eq!(row["end"], 30);
    assert_eq!(objects::observe(&p, &layer.id, 30)?["state"], "outside");

    let mut raw = sample("scene.fw")?;
    let src = raw.clips[0].id.clone();
    let rect = [0.1, 0.2, 0.24, 0.1];
    let q = |x: f32| [[x, 0.2], [x + 0.24, 0.2], [x + 0.24, 0.3], [x, 0.3]];
    let data = json!({"base":raw.revision,"clip":src,"start":0,"end":120,"ops":[
        {"id":src,"t":12,"rect":rect,"start":2,"end":26,"original":"标题","param":"first",
            "path":[[4,q(0.1)],[20,q(0.4)]],"readId":4}
    ]});
    text_index::attach(&mut raw, &src, &data)?;
    let mut calls = 0;
    let r = pick::text_span(&raw, &src, 12, [0.25, 0.2, 0.24, 0.1], || {
        calls += 1;
        Ok(())
    })?;
    assert_eq!(calls, 1);
    assert_eq!(r["reason"], "index");
    assert_eq!(r["readId"], 4);
    assert_eq!(r["original"], "标题");
    assert_eq!(r["end"], 26);
    Ok(())
}

#[test]
fn edit_one_reverse_visit_preserves_fades_and_the_other_passes() -> Result<()> {
    use frameweft::retime::Curve;
    let mut p = Project::new("repeat", 640, 360, 30);
    let mut title = p.title("text", "before", 2, 28);
    title.fade_in = 15;
    title.fade_out = 13;
    title.object_id = "confirmed".into();
    title.keys.insert("x".into(), vec![(0, 140.), (7, 235.)]);
    title.warp = Some(std::sync::Arc::new(Curve {
        knots: vec![
            (0, 0., 1., 1.),
            (8, 8., 1., 0.),
            (12, 8., 0., -1.),
            (20, 0., -1., 1.),
            (28, 8., 1., 1.),
        ],
        sampling: Default::default(),
        smooth: false,
    }));
    let id = p.push(title.clone());
    let cmd = json!({"op":"setTextSpan","id":id,"visit":17,"text":"after"});
    let mut invalid = cmd.clone();
    invalid["range"] = json!([4, 7]);
    assert!(p.edit(&invalid).is_err());
    let original = p.clone();
    let effect = objects::execute(&mut p, &cmd)?;
    assert_eq!(effect.ranges, [[14, 22]]);
    assert_eq!(effect.after.len(), 3);
    assert_eq!(p.clip(&effect.id)?.text, "after");
    let p: Project = serde_json::from_slice(&serde_json::to_vec(&p)?)?;
    p.check()?;
    let mut renderer = frameweft::render::Renderer::default();
    for t in [13, 17, 22] {
        let proof = frameweft::audit::inspect_text_pairs(
            &original,
            &p,
            t,
            &mut renderer,
            &[None],
            &[(&id, &effect.id)],
            &false.into(),
        )?;
        let changed = proof.within[0].pixels;
        assert_eq!(changed > 0, t == 17);
        if t == 17 {
            assert_eq!(proof.targets[0].pixels, Some(changed));
        }
    }
    for t in 2..30 {
        let part = p.clips.iter().find(|c| c.active(t)).unwrap();
        assert_eq!(part.object_id(), "confirmed");
        assert_eq!(
            part.text,
            if (14..22).contains(&t) {
                "after"
            } else {
                "before"
            }
        );
        assert_eq!(title.local(t), part.local(t));
        assert_eq!(title.fade(t), part.fade(t));
        assert_eq!(title.val("x", t), part.val("x", t));
    }
    Ok(())
}
