use anyhow::{Result, ensure};
use frameweft::{
    frames::{Batch, Request},
    model::{Project, uid},
    preview,
    render::Renderer,
};
use std::{fs, path::Path};

#[test]
fn sparse_review_preserves_slots_and_publishes_only_complete_sets() -> Result<()> {
    let mut p = Project::new("Sparse check", 640, 360, 30);
    p.push(p.title("text", "FIRST", 0, 15));
    p.push(p.title("text", "SECOND", 15, 15));
    let mut req = Request {
        frames: vec![29, 0, 15, 0, 14],
        width: Some(311),
        base: Some("stale".into()),
        ..Default::default()
    };
    assert!(Batch::new(&p, &req).is_err());
    req.base = Some(p.revision.clone());
    let batch = Batch::new(&p, &req)?;
    assert_eq!(batch.jobs().len(), 4);
    let root = Path::new(".ai-work/frame-set").join(uid());
    fs::create_dir_all(&root)?;
    let dest = root.join("stills");
    let cancelled = batch.save(&dest, |k| {
        ensure!(k < 0.5, "stop");
        Ok(())
    });
    assert_eq!(cancelled.unwrap_err().to_string(), "stop");
    assert!(fs::read_dir(&root)?.next().is_none());
    let info = batch.save(&dest, |_| Ok(()))?;
    assert_eq!(
        info,
        serde_json::from_slice::<serde_json::Value>(&fs::read(dest.join("frames.json"))?)?
    );
    assert_eq!(fs::read_dir(&dest)?.count(), 5);
    let mut renderer = Renderer::default();
    for (i, &t) in req.frames.iter().enumerate() {
        let entry = &info["images"][i];
        assert_eq!(entry["frame"], t);
        let pic = image::open(dest.join(entry["file"].as_str().unwrap()))?.into_rgba8();
        let expected = preview::resize(&renderer.frame(&p, t, false)?, 311, 175);
        assert!(pic == expected, "different pixels at {t}");
    }
    assert!(batch.save(&dest, |_| Ok(())).is_err());
    req.frames = vec![15];
    req.width = Some(1);
    let tiny = preview::resize(&renderer.frame(&p, 15, false)?, 1, 1);
    Batch::new(&p, &req)?.render(|_, pic| {
        assert_eq!(pic, tiny);
        Ok(())
    })?;
    fs::remove_dir_all(root)?;
    Ok(())
}
