use anyhow::Result;
use frameweft::{api, captiming::*, dialogue, listen, model::*, multilingual as ml};
use serde_json::json;

#[test]
fn timed_take_preserves_spoken_samples_and_staleness_on_split() -> Result<()> {
    use frameweft::dub;
    let mut p = Project::new("dub", 1280, 720, 30);
    p.frame_rate = Some("30000/1001".parse()?);
    let mut c = p.title("caption", "one two", 0, 60);
    let id = c.id.clone();
    let text = c.text.clone();
    script(&mut c).takes.insert(
        "source".into(),
        serde_json::from_value(json!({
            "kind":"file","voice":"import","stamp":"","text":text,"mix":{},
            "parts":[{"asset":"mic","first":60,"len":104000,"rests":[[38000,66000]]}]
        }))?,
    );
    p.push(c);
    let layout = dub::layout(&p, "source");
    assert!(layout[0].fit > 0 && layout[0].rate < 1.001);
    assert!(layout[0].end() <= p.rate().samples(60));
    // With breathing room a real onset is worth more than global tempo.
    let mut anchored = p.clone();
    let c = &mut anchored.clips[0];
    c.len = 90;
    script(c).words = vec![
        Word::new("one".into(), 0, 900, Timing::Word),
        Word::new("two".into(), 1600, 2400, Timing::Manual),
    ];
    let events = dub::layout(&anchored, "source");
    assert_eq!(events[0].status()["alignedPauses"], 1);
    assert_eq!(events[0].n, 104000 + 200 * 48);
    let split = json!({"op":"dialogue","id":id,"change":{"kind":"split","index":1}});
    let next = api::command(&mut p, &split)?;
    let left = dub::take(p.clip(&id)?, "source").unwrap();
    let right = dub::take(p.clip(&next)?, "source").unwrap();
    assert_eq!(left.parts[0].len, 52000);
    assert_eq!(
        left.parts[0].first + left.parts[0].len,
        right.parts[0].first
    );
    api::command(
        &mut p,
        &json!({"op":"dialogue","id":id,"change":{"kind":"merge","next":next}}),
    )?;
    assert_eq!(dub::take(p.clip(&id)?, "source").unwrap().parts.len(), 2);
    api::command(
        &mut p,
        &json!({"op":"set","id":id,"values":{"text":"three four"}}),
    )?;
    api::command(&mut p, &split)?;
    assert!(
        dub::layout(&p, "source")
            .iter()
            .all(|e| e.issue.contains("文案"))
    );
    Ok(())
}

#[test]
fn same_dialogue_one_read_two_cells_and_no_second_visible_caption() -> Result<()> {
    let mut p = Project::new("test", 1920, 1080, 30);
    let text = "从 {{site}} 出发 12.5 km";
    let mut printed = p.title("patch", text, 570, 90);
    printed.hidden = true;
    script(&mut printed).version_only = true;
    p.push(printed);
    p.push(p.title("caption", text, 601, 80));
    assert_eq!(dialogue::link_existing(&mut p, 1)?, 1);
    let request = ml::Request {
        locale: "en-us".into(),
        ..Default::default()
    };
    let plan = ml::plan(&p, &request)?;
    assert_eq!(plan.batches[0].len(), 1);
    let (out, err) = plan.decode(0, r#"{"rows":[[1,"[[1]] from [[0]]"]]}"#)?;
    assert_eq!((out.len(), err.len()), (2, 0));
    assert_eq!(out[0].1, "12.5 km from {{site}}");
    assert!(
        plan.decode(0, r#"{"rows":[[1,"[[1]] from nowhere"]]}"#)?
            .0
            .is_empty()
    );
    let mut slots = ml::Slots::new(&p);
    for (id, value) in out {
        slots.put(
            &mut p,
            ml::Update {
                id: &id,
                lang: "en-US",
                text: &value,
                locked: false,
                approved: false,
                machine: true,
            },
        )?;
    }
    let (q, _) = frameweft::template::variant_inner(&p, &p.variants[0], false);
    assert!(!q.clips[0].hidden && q.clips[1].hidden);
    assert_eq!(ml::plan(&p, &request)?.total, 0);
    p.clips[0].text += "!";
    assert_eq!(ml::plan(&p, &request)?.total, 1);
    Ok(())
}

#[test]
fn human_memory_is_scoped_and_does_not_displace_manual_versions() -> Result<()> {
    let mut p = Project::new("test", 1280, 720, 30);
    let id = p.push(p.title("caption", "我们在海上记录水深。", 0, 130));
    let mut next = p.clone();
    api::command(
        &mut p,
        &json!({"op":"dialogue","id":id,"change":{"kind":"translation","locale":"en-US","text":"We log water depths at sea.","approved":true}}),
    )?;
    let memory = ml::Memory::approved(&p, "en-US")?;
    assert_eq!(memory.reuse(&mut next)?["matched"], 1);
    assert_eq!(memory.reuse(&mut next)?["matched"], 0);
    assert_eq!(
        ml::plan(
            &p,
            &ml::Request {
                locale: "en-GB".into(),
                ..Default::default()
            }
        )?
        .total,
        1
    );
    let mut st = ml::Style::default();
    st.terms.insert("水深".into(), "depth".into());
    ml::prefs(&mut p, "", "en-US", st)?;
    let state = ml::state(&p, &p.clips[0], "en-US");
    assert!(state.locked && state.stale && !state.approved);
    Ok(())
}

#[test]
fn overlapping_windows_keep_real_repeats() {
    let build = |s: &str, t: i64| Word::new(s.into(), t, t + 180, Timing::Word);
    let mut first = vec![build("再", 0), build("再", 350), build("走", 650)];
    listen::append(
        &mut first,
        vec![build("再", 360), build("走", 650), build("吧", 850)],
        (300, 810),
    );
    assert_eq!(join(&first), "再再走吧")
}
#[test]
fn service_words_attach_to_existing_cues_before_reflow() -> Result<()> {
    let mut p = Project::new("alignment", 1280, 720, 25);
    for (i, s) in ["上半句", "下半句"].into_iter().enumerate() {
        let mut c = p.title("caption", s, i as i64 * 25, 25);
        script(&mut c);
        p.push(c);
    }
    let words = vec![
        Word::new("上半句，".into(), 60, 850, Timing::Word),
        Word::new("下半句。".into(), 1040, 1790, Timing::Word),
    ];
    let report = listen::install(
        &mut p,
        &listen::Request {
            end: 50,
            ..Default::default()
        },
        &words,
        &[],
    )?;
    assert_eq!(report["anchored"], 2);
    assert_eq!(p.clips.len(), 2);
    assert_eq!(aligned(&p.clips[1], p.rate())[0].start, 1040);
    assert_eq!(p.clips[0].text, "上半句");
    Ok(())
}
