use anyhow::Result;
use frameweft::{media::Media, model::Project, sam::Net};
use image::{GrayImage, Luma};
use std::{path::Path, time::Instant};
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let p = Project::load(Path::new(&args[1]))?;
    let mut media = Media::default();
    let first: i64 = args[2].parse()?;
    let n: i64 = args[3].parse()?;
    let points: Vec<[f32; 3]> = serde_json::from_str(&args[4])?;
    let start = Instant::now();
    let mut engine = Net::open(args[5] == "dml")?;
    println!("{} init {:?}", args[5], start.elapsed());
    let mut bank = None;
    let mut times = vec![];
    for step in 0..n.abs() {
        let f = first + step * n.signum();
        let im = media.get("vos", &p.assets[0], f, p.rate(), 512, 512)?;
        let now = Instant::now();
        let feat = engine.features(&im)?;
        let mask = if let Some(b) = &mut bank {
            let x = engine.predict(b, &feat, f)?;
            engine.push(b, &feat, &x, f)?;
            x
        } else {
            let x = engine.prompt(&feat, &points)?;
            bank = Some(engine.begin(&feat, &x, f, n.abs())?);
            x
        };
        times.push(now.elapsed().as_secs_f64() * 1000.);
        if step < 4 || step % 10 == 0 {
            println!(
                "f={} area={} score={:.3} object={:.2} time={:.2} ms {:?} ms",
                f,
                mask.map.iter().filter(|&&v| v > 0.).count(),
                mask.iou,
                mask.logit,
                times.last().unwrap(),
                engine.timings.map(|x| (x * 100.).round() / 100.)
            );
        }
        if let Some(d) = args.get(6) {
            let m = GrayImage::from_fn(512, 512, |x, y| {
                Luma([(128. + mask.map[(x + 512 * y) as usize] * 15.) as u8])
            });
            m.save(Path::new(d).join(format!("{}-{f:03}.png", args[5])))?;
        }
        if step == 2 {
            engine.timings.fill(0.)
        }
    }
    let avg = engine.timings.map(|x| x / (n.abs() - 3) as f64);
    println!(
        "total {:?} warm mean {:.2} ms stages {:?}",
        start.elapsed(),
        avg.iter().sum::<f64>(),
        avg
    );
    Ok(())
}
