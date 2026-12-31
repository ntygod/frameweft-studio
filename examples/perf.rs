//! Measure equivalent work on the active engine, no wall-clock assertions.
use anyhow::Result;
use frameweft::{
    encode::sound,
    media::{Media, tool},
    model::Project,
    render::Renderer,
};
use std::{io::Write, path::Path, process::Stdio, time::Instant};
fn main() -> Result<()> {
    let name = std::env::args().nth(1).unwrap();
    let p = Project::load(Path::new(&name))?;
    let count = std::env::args()
        .nth(2)
        .unwrap_or_else(|| "86".into())
        .parse::<i64>()?;
    anyhow::ensure!(
        count > 1 && count <= p.duration(),
        "count must be in 2..=duration"
    );
    let mut dec = Media::default();
    let mut r = Renderer::default();
    let mut pix = 0usize;
    let tick = Instant::now();
    let buf = sound(&p, 0)?;
    println!(
        "audio {:.1} ms {} bytes",
        tick.elapsed().as_secs_f64() * 1000.,
        buf.len()
    );
    for i in 0..3 {
        let mut lat = vec![];
        for f in 0..count {
            let s = Instant::now();
            if i == 0 {
                for c in p.clips.iter().filter(|c| c.active(f) && c.visual()) {
                    pix += dec.source(&p, c, f)?[(0, 0)][0] as usize;
                }
            } else {
                let m = r.frame(&p, f, false)?;
                if i == 2 {
                    let start = Instant::now();
                    let q = frameweft::preview::resize(&m, 1440, 810);
                    pix += q[(0, 0)][0] as usize;
                    lat.push(start.elapsed().as_secs_f64() * 1000.);
                    continue;
                }
                pix += m[(0, 0)][0] as usize;
            }
            lat.push(s.elapsed().as_secs_f64() * 1000.);
        }
        let cold = lat.remove(0);
        lat.sort_by(f64::total_cmp);
        println!(
            "{} cold {:.2} mean {:.2} median {:.2} P95 {:.2}",
            ["decode", "compose-inclusive", "resize-only"][i],
            cold,
            lat.iter().sum::<f64>() / lat.len() as f64,
            lat[lat.len() / 2],
            lat[lat.len() * 95 / 100]
        );
    }
    if std::env::args().any(|s| s == "--stages") {
        std::hint::black_box(pix);
        return Ok(());
    }
    if std::env::args().any(|s| s == "--pin") {
        let mut draft = p.clone();
        let i = draft.clips.iter().position(|c| c.plane.is_some()).unwrap();
        for stride in [10, 2, 10, 2] {
            let mut lat = vec![];
            for n in 0..110 {
                // Ten vs two distinct source observations in the same GOP;
                // both re-render the same style and a new horizontal offset.
                let tick = Instant::now();
                draft.clips[i].x = (n % 30) as f64 * 0.25;
                let im = r.frame(&draft, 24 + n % stride, false)?;
                std::hint::black_box(im[(552, 300)]);
                if n >= 10 {
                    lat.push(tick.elapsed().as_secs_f64() * 1000.)
                }
            }
            lat.sort_by(f64::total_cmp);
            println!(
                "{} poses / 100 offset edits: mean {:.3} median {:.3} P95 {:.3}",
                stride,
                lat.iter().sum::<f64>() / 100.,
                lat[50],
                lat[95]
            );
        }
    }
    let mut enc = tool("ffmpeg")
        .args([
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
            "-s",
            &format!("{}x{}", p.width, p.height),
            "-r",
            &p.rate().to_string(),
            "-i",
            "pipe:0",
            "-c:v",
            "libx264",
            "-threads",
            "6",
            "-preset",
            "veryfast",
            "-pix_fmt",
            "yuv420p",
            "-crf",
            "18",
            "-f",
            "null",
            "-",
        ])
        .stdin(Stdio::piped())
        .spawn()?;
    let mut stdin = enc.stdin.take().unwrap();
    let mut blocked = 0.;
    let start = Instant::now();
    for f in 0..count {
        let m = r.frame(&p, f, false)?;
        let s = Instant::now();
        stdin.write_all(m.as_raw())?;
        blocked += s.elapsed().as_secs_f64();
    }
    drop(stdin);
    enc.wait()?;
    println!(
        "video pipe {:.2} ms/frame, total {:.2} ms/frame ({pix})",
        1000. * blocked / count as f64,
        1000. * start.elapsed().as_secs_f64() / count as f64
    );
    Ok(())
}
