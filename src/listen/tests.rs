use super::*;
use crate::{api, listen};

#[test]
fn fractional_spoken_anchors_survive_correction_split_and_move() -> Result<()> {
    let mut p = Project::new("test", 1280, 720, 30);
    p.frame_rate = Some("30000/1001".parse()?);
    let signal = listen::Packet {
        from: 0,
        until: 3000,
        level: vec![0.2; 150],
        signal: Vec::new().into(),
        key: String::new(),
        offset: 0,
        count: 48_000,
    };
    let words = listen::align(
        &signal,
        &json!({"text":"我们在海上，记录。","words":[
 {"word":"我们","start":0.12,"end":0.36},{"word":"在","start":0.37,"end":0.61},
 {"word":"海上","start":0.62,"end":0.86},{"word":"记录","start":0.87,"end":1.13}]}),
    )?;
    listen::install(
        &mut p,
        &listen::Request {
            end: 90,
            ..Default::default()
        },
        &words,
        &[],
    )?;
    let id = p.clips[0].id.clone();
    let mut shortened = p.clips[0].clone();
    shortened.start += 18;
    shortened.offset += 18;
    shortened.len -= 18;
    let partial = aligned(&shortened, p.rate());
    assert_eq!(partial[0].timing, Timing::Estimated);
    assert!(partial.windows(2).all(|w| w[0].end <= w[1].start));
    assert_eq!(partial.last().unwrap().start, 870);
    assert_eq!(partial.last().unwrap().timing, Timing::Word);
    let times = |p: &Project| aligned(&p.clips[0], p.rate());
    assert_eq!(times(&p)[0].start, 120);
    api::command(
        &mut p,
        &json!({"op":"set","id":id,"values":{"text":"我们在海边，记录。"}}),
    )?;
    let t = times(&p);
    assert_eq!(t[0].timing, Timing::Word);
    assert_eq!(t.last().unwrap().start, 870);
    assert!(t.iter().any(|w| w.timing == Timing::Estimated));
    let next = api::command(
        &mut p,
        &json!({"op":"dialogue","id":id,"change":{"kind":"split","index":2}}),
    )?;
    api::command(
        &mut p,
        &json!({"op":"dialogue","id":id,"change":{"kind":"merge","next":next}}),
    )?;
    assert_eq!(p.clip(&id)?.text, "我们在海边，记录。");
    let t = times(&p)[0].start;
    let at = p.clips[0].start;
    api::command(&mut p, &json!({"op":"move","id":id,"start":at+30}))?;
    let reloaded: Project = serde_json::from_value(json!(p))?;
    assert_eq!(times(&reloaded)[0].start - t, 1001);
    Ok(())
}
