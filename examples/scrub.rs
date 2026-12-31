//! Time pairs of timeline draws. The first draw and an optional idle interval
//! are separate. Use --compare for a second, sequential pixel check.
use anyhow::{Context, Result, ensure};
use frameweft::{av::Superseded, model::Project, render::Renderer};
use std::{
    collections::BTreeMap,
    path::Path,
    time::{Duration, Instant},
};

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let usage = "scrub FILE.fw FIRST IDLE_MS LIST [--play=N] [--compare] [--live]";
    let project = Project::load(Path::new(args.first().context(usage)?))?;
    let first: i64 = args.get(1).context(usage)?.parse()?;
    let idle: u64 = args.get(2).context(usage)?.parse()?;
    let targets = args
        .get(3)
        .context(usage)?
        .split(',')
        .map(str::parse::<i64>)
        .collect::<Result<Vec<_>, _>>()?;
    let compare = args.iter().any(|a| a == "--compare");
    let live = args.iter().any(|a| a == "--live");
    let play = args
        .iter()
        .find_map(|a| a.strip_prefix("--play="))
        .map(str::parse::<usize>)
        .transpose()?
        .unwrap_or(0);
    let times = 0..project.duration();
    ensure!(
        times.contains(&first) && targets.iter().all(|t| times.contains(t)),
        "Frame outside project"
    );
    let full = (project.width, project.height);
    let half = ((full.0 / 2).max(1), (full.1 / 2).max(1));
    let scale = (1440. / full.0.max(full.1) as f64).min(1.);
    let playback = (
        (full.0 as f64 * scale).round() as u32,
        (full.1 as f64 * scale).round() as u32,
    );
    let sizes = [full, half, playback];
    let modes = ["stop", "drag", "play"];
    let watch = Superseded::default();
    let mut engine = Renderer::default();
    let mut frames = BTreeMap::new();
    let mut id = 0;
    let mut draw = |t, mode: usize| -> Result<f64> {
        let view = project.frame_view(t);
        let size = sizes[mode];
        id += 1;
        let begin = Instant::now();
        let image = engine.interactive(&watch, id, mode == 0, |r| {
            if live || mode == 2 {
                r.display_frame(&view, t, false, size.0, size.1)
            } else {
                r.timeline_frame(&view, t, false, size, mode == 1)
            }
        })?;
        let ms = begin.elapsed().as_secs_f64() * 1000.;
        if compare && let Some(old) = frames.insert((t, mode), image) {
            ensure!(
                old == frames[&(t, mode)],
                "Revisit mismatch at frame {t}, {}",
                modes[mode]
            );
        }
        Ok(ms)
    };
    println!("first {first} {:.3} ms, idle {idle} ms", draw(first, 0)?);
    std::thread::sleep(Duration::from_millis(idle));
    let mut pairs = vec![];
    for &t in &targets {
        let pair = [draw(t, 1)?, draw(t, 0)?];
        println!("frame {t} drag {:.3} stop {:.3} ms", pair[0], pair[1]);
        pairs.push(pair);
    }
    let mut playback_ms = vec![];
    for t in (targets.last().unwrap() + 1..times.end).take(play) {
        playback_ms.push(draw(t, 2)?);
    }
    drop(engine);
    let stats = |name: &str, mut series: Vec<f64>| {
        let first = series[0];
        series.sort_by(f64::total_cmp);
        let n = series.len();
        println!(
            "{name} n={n} first {first:.2} p50 {:.2} p95 {:.2} max {:.2} ms",
            series[n.div_ceil(2) - 1],
            series[(n * 95).div_ceil(100) - 1],
            series[n - 1]
        );
    };
    for (i, name) in ["drag", "stop"].iter().enumerate() {
        stats(name, pairs.iter().map(|pair| pair[i]).collect());
    }
    if !playback_ms.is_empty() {
        stats("play", playback_ms);
    }
    if compare {
        let count = frames.len();
        let mut reference = Renderer::default();
        let last = frames.keys().next_back().unwrap().0;
        for t in 0..=last {
            let view = project.frame_view(t);
            for (mode, size) in sizes.iter().enumerate() {
                let actual = frames.remove(&(t, mode));
                if mode != 0 && actual.is_none() {
                    continue;
                }
                let expected = reference.display_frame(&view, t, false, size.0, size.1)?;
                if let Some(image) = actual {
                    ensure!(
                        image == expected,
                        "Sequential mismatch at frame {t}, {}",
                        modes[mode]
                    );
                }
            }
        }
        println!("{count} distinct views match sequential decode");
    }
    Ok(())
}
