//! Which observations were available when a stroke was solved. The opacity
//! of the saved correction is a blending weight, not a provenance mask.
use super::*;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Footprint {
    pub pixels: usize,
    pub map: Matte,
}

const PALETTE: [[u8; 4]; 4] = [
    [0; 4],               // outside the solve
    [245, 156, 58, 255],  // spatial estimate only
    [13, 183, 163, 255],  // registered neighbour
    [158, 118, 242, 255], // selected clean frame
];

impl Footprint {
    pub fn capture(hole: &Hole, vote: impl Fn(usize) -> (bool, bool)) -> Self {
        let mut map = vec![0; (hole.w * hole.h).div_ceil(4)];
        for &i in &hole.pixels {
            let (observed, still) = vote(i);
            let code = if still {
                3
            } else if observed {
                2
            } else {
                1
            };
            map[i / 4] |= code << (2 * (i % 4));
        }
        Self {
            pixels: hole.pixels.len(),
            map: Matte::new(map),
        }
    }

    fn at(&self, i: usize) -> usize {
        ((self.map[i / 4] >> (2 * (i % 4))) & 3) as usize
    }
}

pub(in crate::retouch) fn inspect(p: &Project, c: &Clip, t: i64) -> Result<(Value, RgbaImage)> {
    let e = at(c, t).context("此帧没有生效的邻帧补底")?;
    let footprint = e
        .footprint
        .as_ref()
        .context("旧稿仅存取样总数，重新试修后才能查看取样位置")?;
    let parent = p.clip(&c.parent)?;
    let (w, h) = fit(p, p.asset(&parent.asset)?);
    let [x, y, width, height] = e.area;
    ensure!(
        x.saturating_add(width) <= w && y.saturating_add(height) <= h,
        "取样图和当前画面尺寸不符"
    );
    let mut im = RgbaImage::new(w, h);
    let mut counts = [0usize; 4];
    for j in 0..height {
        for i in 0..width {
            let index = footprint.at((j * width + i) as usize);
            counts[index] += 1;
            im[(x + i, y + j)] = Rgba(PALETTE[index]);
        }
    }
    ensure!(
        counts[1..].iter().sum::<usize>() == footprint.pixels
            && counts[2] + counts[3] == e.observed
            && counts[3] == e.still.as_ref().map_or(0, |s| s.pixels),
        "取样图与工程记录不一致"
    );
    let mut info = e.report(c, footprint.pixels);
    info["frame"] = json!(t);
    info["sourceFrame"] = json!(parent.local(t));
    info["crop"] = json!(e.area);
    info["samples"] = json!({
        "space":"source","width":w,"height":h,
        "spatial":{"rgba":PALETTE[1],"pixels":counts[1]},
        "neighbor":{"rgba":PALETTE[2],"pixels":counts[2]},
        "still":{"rgba":PALETTE[3],"pixels":counts[3]}
    });
    Ok((info, im))
}
