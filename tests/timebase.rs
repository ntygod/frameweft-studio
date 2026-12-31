use frameweft::{
    clock::Rate,
    localize::{captions, subtitle},
    model::*,
};
use std::{fs, path::Path};
#[test]
fn captions_round_trip_after_one_hour() {
    let dir = Path::new(".ai-work/deep/tests").join(uid());
    fs::create_dir_all(&dir).unwrap();
    for (i, r) in ["24000/1001", "30000/1001", "60000/1001", "30"]
        .iter()
        .enumerate()
    {
        let rate: Rate = r.parse().unwrap();
        let mut p = Project::new("长片", 1920, 1080, 30).with_rate(rate);
        p.check().unwrap();
        for f in [1, 301, rate.frames(3600) + 3, rate.frames(7200) - 1] {
            p.push(p.title("caption", "潮汐", f, 1));
        }
        let out = dir.join(format!("{i}.srt"));
        subtitle(&p, &out).unwrap();
        let mut q = p.clone();
        q.clips.clear();
        assert_eq!(captions(&mut q, &out).unwrap(), 4);
        for (a, b) in p.clips.iter().zip(&q.clips) {
            assert_eq!((a.start, a.end()), (b.start, b.end()))
        }
    }
}
#[test]
fn document_timebase_survives_old_and_new_edits() {
    let old = Project::load(Path::new("sample/向海而行.fw")).unwrap();
    assert_eq!(old.rate().den, 1);
    assert!(
        serde_json::to_value(&old)
            .unwrap()
            .get("frameRate")
            .is_none()
    );
    let rate: Rate = "29.97".parse().unwrap();
    let p = Project::new("时钟", 1920, 1080, 30).with_rate(rate);
    let mut h = History::new(p);
    for i in 0..125 {
        let mut q = h.p.clone();
        q.name = i.to_string();
        h.commit(q, "").unwrap()
    }
    assert_eq!(h.past.len(), 100);
    for i in [false, false, true, true] {
        h.travel(i).unwrap()
    }
    assert_eq!(h.p.rate(), rate);
    let mut bad = h.p.clone();
    bad.fps = 24;
    assert!(bad.check().is_err());
    assert_eq!(h.p.name, "124")
}
