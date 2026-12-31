use frameweft::{encode::*, localize::*, media::*, model::*, vision::*};
use serde_json::json;
use std::path::Path;
fn main() -> anyhow::Result<()> {
    let base = Path::new("sample");
    let mut p = Project::new("向海而行", 1280, 720, 24);
    let id = import(&mut p, &base.join("岬角·原片.mp4"), true)?;
    let im = Media::default().source(&p, p.clip(&id)?, 24)?;
    println!("{}", json!(scan(&im, [0., 0., 1., 1.])?));
    println!("{}", json!(scan(&im, [0.07, 0.165, 0.34, 0.19])?));
    import(&mut p, &base.join("海边车站.mp4"), true)?;
    import(&mut p, &base.join("日落港湾.mp4"), true)?;
    import(&mut p, &base.join("潮声.wav"), true)?;
    let patch = extract(
        &mut p,
        &json!({"op":"patch","id":id,"rect":[0.0703125,0.169444444444,0.3265625,0.175],"text":"向海而行","original":"夏日来信","param":"title"}),
    )?;
    p.edit(&json!({"op":"set","id":patch,"values":{"size":98.,"color":"#fffef5"}}))?;
    for (t, duration, name, param) in [
        (126, 58, "坐上开往海边的列车。", "sub_001"),
        (200, 76, "在天黑以前，抵达港湾。", "sub_002"),
    ] {
        let mut c = p.title("caption", name, t, duration);
        c.param = param.into();
        c.fade_in = 5;
        c.fade_out = 6;
        p.push(c);
    }
    p.variants = serde_json::from_value(json!([
        {"name":"中文","title":"向海而行","sub_001":"坐上开往海边的列车。","sub_002":"在天黑以前，抵达港湾。"},
        {"name":"English","title":"Seaward","sub_001":"Take the train to the coast.","sub_002":"Reach the harbor before nightfall."},
        {"name":"日本語","title":"海へ行こう","sub_001":"海辺へ向かう列車に乗る。","sub_002":"日が暮れる前に、港へ。"}
    ]))?;
    p.save(&base.join("向海而行.fw"))?;
    csv_out(&p, &base.join("versions.csv"))?;
    subtitle(&p, &base.join("字幕.srt"))?;
    snapshot(&p, 24, Path::new(".ai-work/studio/after.png"), false)?;
    snapshot(&p, 24, Path::new(".ai-work/studio/before.png"), true)?;
    Ok(())
}
