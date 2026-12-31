//! End-to-end screen rendering without a WebView. Timing includes decoding,
//! composition, scaling and destination allocation. No wall-clock assertions.
use anyhow::{Context, Result, ensure};
use frameweft::{
    frames::{Batch, Request},
    model::Project,
    preview,
    render::Renderer,
};
use std::{hint::black_box, path::Path, time::Instant};

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let file = args.first().context(
        "display FILE.fw [WIDTH] [FRAMES] [--interactive] [--compare] [--batch] [--timings]",
    )?;
    let p = Project::load(Path::new(file))?;
    let width = args
        .get(1)
        .and_then(|x| x.parse::<u32>().ok())
        .unwrap_or(1440)
        .min(p.width);
    let height = (p.height as f64 * width as f64 / p.width as f64)
        .round()
        .max(1.) as u32;
    let count = args
        .get(2)
        .and_then(|x| x.parse::<i64>().ok())
        .unwrap_or(90)
        .min(p.duration());
    ensure!(
        width > 0 && count > 1,
        "choose a non-empty display and at least two frames"
    );
    let mut r = Renderer::default();
    let watch = frameweft::av::Superseded::default();
    let interactive = args.iter().any(|a| a == "--interactive");
    println!("{}x{} -> {width}x{height}", p.width, p.height);
    let display = |engine: &mut Renderer, t: i64, settled: bool| {
        let draw = |r: &mut Renderer| r.display_frame(&p.frame_view(t), t, false, width, height);
        if interactive {
            engine.interactive(&watch, 1, settled, draw)
        } else {
            draw(engine)
        }
    };
    let seek = (0..24)
        .map(|i| (i * 337 + 73) % p.duration())
        .collect::<Vec<_>>();
    let play = (0..count).collect::<Vec<_>>();
    let shuttle = (0..count.min(48)).rev().collect::<Vec<_>>();
    for (name, times) in [("play", play), ("reverse", shuttle), ("jump", seek.clone())] {
        let mut ms = Vec::new();
        for t in times {
            let start = Instant::now();
            let out = display(&mut r, t, name != "play")?;
            ms.push(start.elapsed().as_secs_f64() * 1000.);
            black_box(out);
        }
        if name == "play" && args.iter().any(|a| a == "--timings") {
            for (t, dt) in ms.iter().enumerate() {
                println!("{t},{dt:.3}");
            }
            return Ok(());
        }
        let first = ms.remove(0);
        ms.sort_by(f64::total_cmp);
        println!(
            "{name} first {first:.2} median {:.2} p95 {:.2} mean {:.2} ms",
            ms[ms.len() / 2],
            ms[ms.len() * 95 / 100],
            ms.iter().sum::<f64>() / ms.len() as f64
        );
    }
    if args.iter().any(|a| a == "--batch") {
        let mut r = Renderer::default();
        let begin = Instant::now();
        for &t in &seek {
            black_box(r.display_frame(&p, t, false, width, height)?);
        }
        let separate = begin.elapsed().as_secs_f64();
        drop(r);
        let begin = Instant::now();
        let req = Request {
            frames: seek,
            width: Some(width),
            ..Default::default()
        };
        let batch = Batch::new(&p, &req)?;
        batch.render(|_, pic| {
            black_box(pic);
            Ok(())
        })?;
        println!(
            "{} requests, {} unique, input order {:.1} ms, planned {:.1} ms",
            req.frames.len(),
            batch.jobs().len(),
            separate * 1000.,
            begin.elapsed().as_secs_f64() * 1000.
        );
    }
    if args.iter().any(|a| a == "--compare") {
        let mut reference = Renderer::sdr_reference();
        let mut different = 0;
        let mut peak = 0;
        for i in 0..9 {
            let t = i * (p.duration() - 1) / 8;
            let slice = p.frame_view(t);
            let a = display(&mut r, t, true)?;
            let b = preview::resize(&reference.frame(&slice, t, false)?, width, height);
            ensure!(a.dimensions() == b.dimensions());
            for (&u, &v) in a.as_raw().iter().zip(b.as_raw()) {
                peak = peak.max(u.abs_diff(v));
                different += usize::from(u != v);
            }
        }
        println!("9 reference frames, {different} differing channel values, peak error {peak}");
        ensure!(
            p.managed() || different == 0,
            "SDR display differs from the render grid"
        );
    }
    Ok(())
}
