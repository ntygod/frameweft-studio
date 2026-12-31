use anyhow::Result;
use frameweft::{encode, inbetween::Motion, media, model::*};
use serde_json::json;
#[test]
fn changing_speed_then_cutting_never_refits_source_time() -> Result<()> {
    let mut p = Project::new("cut", 720, 480, 24);
    p.assets.push(Asset {
        id: "a".into(),
        kind: "video".into(),
        path: std::path::absolute("Cargo.toml")?,
        name: "".into(),
        seconds: 6.,
        w: 720,
        h: 480,
        rate: 24.,
        audio: false,
        signal: None,
        audio_offset: None,
        audio_duration: None,
        display_rotation: None,
        digest: String::new(),
        preview: false,
    });
    let id = p.place("a", 0, 0)?;
    let mut patch = p.title("patch", "title", 13, 97);
    patch.parent = id.clone();
    let title = p.push(patch);
    // A trimmed-out layer consumes no frames but retains its authored
    // source coordinates through save, reopen, slip and curve changes.
    let mut cropped = p.clone();
    let mut matte = cropped.clip(&id)?.clone();
    matte.kind = "cutout".into();
    matte.track = 3;
    matte.origin = id.clone();
    matte.id = uid();
    matte.start = 13;
    matte.offset = 13;
    matte.len = 97;
    let mask = cropped.push(matte);
    cropped.edit(&json!({"op":"trim","id":id,"start":112,"end":140}))?;
    cropped.check()?;
    for k in [&title, &mask] {
        assert_eq!(cropped.clip(k)?.len, 0);
    }
    let mut cropped: Project = serde_json::from_slice(&serde_json::to_vec(&cropped)?)?;
    cropped.edit(&json!({"op":"trim","id":id,"start":2,"end":142}))?;
    for k in [&title, &mask] {
        let c = cropped.clip(k)?;
        assert_eq!((c.start, c.len), (13, 97));
    }
    cropped.edit(&json!({"op":"sequence","id":id,"change":{"kind":"slip","delta":2}}))?;
    assert_eq!(cropped.clip(&title)?.start, 11);
    cropped.edit(
        &json!({"op":"retime","id":id,"change":{"sourceIn":111,"sourceOut":142,"duration":42}}),
    )?;
    for k in [&title, &mask] {
        assert_eq!(cropped.clip(k)?.len, 0);
    }
    cropped.edit(&json!({"op":"retime","id":id,"change":{"sourceIn":0,"sourceOut":144,"duration":216,"reverse":true}}))?;
    for k in [&title, &mask] {
        let c = cropped.clip(k)?;
        assert!(c.len > 100);
        for t in c.start..c.end() {
            let f = cropped.clip(&id)?.position(t);
            assert!((f - c.position(t) - if k == &title { 13. } else { 0. }).abs() < 1e-6)
        }
    }
    let rev = cropped.clip(&id)?.clone();
    cropped.edit(&json!({"op":"retime","id":id,"change":{"reverse":false}}))?;
    let fwd = cropped.clip(&id)?;
    for t in 0..216 {
        assert!((rev.position(rev.start + t) - fwd.position(fwd.end() - 1 - t)).abs() < 1e-6);
    }
    cropped.check()?;
    p.edit(&json!({"op":"retime","id":id,"change":{"pins":[[0,144],[53,100],[71,100],[92,57],[193,0]]}}))?;
    let original = p.clip(&id)?.clone();
    let text = p.clip(&title)?.clone();
    assert_eq!(original.local(0), 143);
    assert_eq!(original.local(192), 0);
    assert_eq!(original.position(53), original.position(70));
    for t in text.start..text.end() {
        assert!((text.position(t) + 13. - original.position(t)).abs() < 0.0001);
    }
    p.edit(&json!({"op":"split","id":id,"t":89}))?;
    for t in 0..193 {
        let c = p
            .clips
            .iter()
            .find(|c| c.kind == "video" && c.active(t))
            .unwrap();
        assert_eq!(original.position(t), c.position(t));
    }
    p.edit(&json!({"op":"sequence","change":{"kind":"rippleDelete","start":36,"end":93}}))?;
    for t in 0..136 {
        let c = p
            .clips
            .iter()
            .find(|c| c.kind == "video" && c.active(t))
            .unwrap();
        assert_eq!(
            original.position(if t < 36 { t } else { t + 57 }),
            c.position(t)
        );
    }
    Ok(())
}
#[test]
fn word_range_uses_timed_dialogue_and_leaves_detached_tracks_alone() -> Result<()> {
    let mut p = Project::new("words", 720, 480, 24);
    let id = p.push(p.title("caption", "one two three", 0, 96));
    let untouched = p.push(p.title("text", "Overlay", 0, 96));
    let words = frameweft::captiming::aligned(p.clip(&id)?, p.rate());
    let n = p.rate().frame(words[1].end, 1000) - p.rate().frame(words[1].start, 1000);
    p.edit(&json!({"op":"sequence","ids":[id],"change":{"kind":"rippleDelete","from":1,"to":2,"excludeTracks":[2]}}))?;
    assert_eq!(p.clip(&untouched)?.len, 96);
    let rows = p
        .clips
        .iter()
        .filter(|c| c.kind == "caption")
        .collect::<Vec<_>>();
    assert_eq!(
        rows.iter().map(|c| c.text.trim()).collect::<Vec<_>>(),
        ["one", "three"]
    );
    assert_eq!(rows[1].end(), 96 - n);
    Ok(())
}
/// Optional check against a real, unlabelled clip. The withheld centre frame
/// never participates in building the motion fields.
#[test]
#[ignore]
fn temporal_error() -> Result<()> {
    use std::path::Path;
    let path = std::env::var("FW_MOTION_INPUT")?;
    let a = media::probe(Path::new(&path))?;
    let mut m = media::Media::default();
    let r = frameweft::clock::Rate::infer(a.rate);
    let mut error = [0.; 3];
    let mut count = 0.;
    let mut dt = 0.;
    for f in [10, 23, 36, 49, 62] {
        let mut read = |n| m.get("src", &a, n, r, 960, 540);
        let (first, middle, last) = (read(f - 1)?, read(f)?, read(f + 1)?);
        let started = std::time::Instant::now();
        let field = Motion::new(&first, &last);
        let out = field.draw(&first, &last, 0.5);
        dt += started.elapsed().as_secs_f64();
        for i in 0..first.len() {
            let x = first.as_raw()[i] as f64;
            let y = last.as_raw()[i] as f64;
            if (x - y).abs() > 15. {
                let gt = middle.as_raw()[i] as f64;
                for (j, v) in [x, (x + y) * 0.5, out.as_raw()[i] as f64]
                    .into_iter()
                    .enumerate()
                {
                    error[j] += (v - gt).abs()
                }
                count += 1.;
            }
        }
        eprintln!(
            "f={f} cut={} time={:.1}ms",
            field.cut,
            started.elapsed().as_secs_f64() * 1000.
        );
    }
    eprintln!(
        "Motion MAE [hold, blend, interpolated] {:?}, {:.1} ms/frame",
        error.map(|v| v / count),
        dt * 200.
    );
    Ok(())
}
#[test]
#[ignore]
fn sample_blocks_are_seek_invariant() -> Result<()> {
    let mut p = Project::load(std::path::Path::new(&std::env::var("FW_PCM_INPUT")?))?;
    let id = p.clips[0].id.clone();
    p.edit(&json!({"op":"retime","id":id,"change":{"pins":[[0,210],[42,130],[55,130],[105,80],[297,0]]}}))?;
    let raw = encode::mix_block(&p, 0, 297)?;
    let extract = encode::mix_block(&p, 17, 168)?;
    assert_eq!(raw.len() as i64, 8 * p.rate().samples(297));
    assert!(raw[8 * p.rate().samples(17) as usize..8 * p.rate().samples(168) as usize] == extract);
    assert!(
        raw[8 * p.rate().samples(42) as usize..8 * p.rate().samples(55) as usize]
            .iter()
            .all(|v| *v == 0)
    );
    assert!(raw.iter().any(|v| *v != 0));
    // An editorial cut alone must not restart EQ or compressor history,
    // including after reverse playback, a freeze and source-keyed gain.
    let mut mix = p.clone();
    mix.edit(&json!({"op":"mix","id":id,"t":71,"change":{"point":-6.,"set":{"hp":75,"mid":2,"threshold":-30,"ratio":3}}}))?;
    mix.edit(&json!({"op":"mix","id":id,"t":112,"change":{"point":1.5}}))?;
    let wet = encode::mix_block(&mix, 17, 168)?;
    assert_ne!(wet.len(), 0);
    mix.edit(&json!({"op":"split","id":id,"t":88}))?;
    assert!(wet == encode::mix_block(&mix, 17, 168)?);
    p.edit(&json!({"op":"split","id":id,"t":61}))?;
    assert!(raw == encode::mix_block(&p, 0, 297)?);
    Ok(())
}
