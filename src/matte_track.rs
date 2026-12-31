//! A source-space vote and the common final matte pass. This module has no
//! dependency on the optional segmentation runtime.
use crate::{
    motion::{Hit, Shape},
    soft,
};
use anyhow::Result;
use image::{GrayImage, RgbaImage};
use std::{collections::BTreeMap, sync::Arc};
#[derive(Clone)]
pub(crate) struct Sample {
    pub grid: [u32; 2],
    pub f: i64,
    pub key: u32,
    pub distance: i64,
    pub region: [usize; 4],
    pub data: Vec<u8>,
    pub info: [f32; 3],
    pub score: f32,
    pub scale: f32,
    pub paired: bool,
    pub marks: Vec<crate::brush::Mark>,
}
impl Sample {
    pub fn at(&self, x: usize, y: usize) -> u8 {
        let [l, u, r, d] = self.region;
        if x < l || y < u || x >= r || y >= d {
            0
        } else {
            self.data[(y - u) * (r - l) + x - l]
        }
    }
    pub fn bilinear(&self, x: f32, y: f32) -> u8 {
        let x = x.clamp(0., self.grid[0] as f32 - 1.);
        let y = y.clamp(0., self.grid[1] as f32 - 1.);
        let (i, j) = (x as usize, y as usize);
        let (a, b) = (
            (i + 1).min(self.grid[0] as usize - 1),
            (j + 1).min(self.grid[1] as usize - 1),
        );
        let lerp = |l: u8, r: u8| l as f32 + (r as f32 - l as f32) * x.fract();
        let h = lerp(self.at(i, j), self.at(a, j));
        let k = lerp(self.at(i, b), self.at(a, b));
        (h + (k - h) * y.fract() + 0.5) as u8
    }
    // Do not average two different identities. Blend boundary logits only
    // when the two walks agree on most of the foreground.
    pub fn combine(mut self, mut b: Self) -> Self {
        let weight = |a: &Self, b: &Self| {
            a.score.powi(3) * (0.15 + b.distance as f32 / (a.distance + b.distance).max(1) as f32)
        };
        let (mut wa, mut wb) = (weight(&self, &b), weight(&b, &self));
        if wb > wa {
            std::mem::swap(&mut self, &mut b);
            std::mem::swap(&mut wa, &mut wb)
        }
        let [l, u, r, d] = self.region;
        let [x0, y0, x1, y1] = b.region;
        let (l, u, r, d) = (l.min(x0), u.min(y0), r.max(x1), d.max(y1));
        let k = wb / (wa + wb).max(1e-6);
        let mut data = Vec::with_capacity((r - l) * (d - u));
        let (mut overlap, mut union) = (0, 0);
        for y in u..d {
            for x in l..r {
                let (p, q) = (self.at(x, y), b.at(x, y));
                overlap += usize::from(p >= 128 && q >= 128);
                union += usize::from(p >= 128 || q >= 128);
                data.push((p as f32 + k * (q as f32 - p as f32) + 0.5) as u8);
            }
        }
        let agree = overlap as f32 / union.max(1) as f32;
        if agree >= 0.65 {
            self.data = data;
            self.region = [l, u, r, d];
            self.paired = true;
            b.marks.extend(self.marks);
            self.marks = b.marks;
        } else if k > 0.14 {
            self.score = self.score.min(0.54)
        }
        self
    }
}
pub(crate) fn build(
    mut sample: Sample,
    src: &RgbaImage,
    guides: &mut BTreeMap<u32, crate::strand::Guides>,
    previous: &mut Option<Arc<soft::Previous>>,
    anchor: Option<&Shape>,
    basis: &mut Option<soft::Separation>,
    adaptive: bool,
) -> Result<Hit> {
    let (w, h) = src.dimensions();
    let radius = (w.max(h) as usize * 2 / 512).clamp(5, 12);
    let [a, b, c, d] = sample.region;
    let [gw, gh] = sample.grid;
    let pad = (w.max(h) / 10).clamp(44, 120);
    let x0 = (w * a as u32 / gw).saturating_sub(pad);
    let y0 = (h * b as u32 / gh).saturating_sub(pad);
    let x1 = (w * c as u32 / gw + pad).min(w);
    let y1 = (h * d as u32 / gh + pad).min(h);
    let (cw, ch) = (x1 - x0, y1 - y0);
    let rect = [
        x0 as f64 / w as f64,
        y0 as f64 / h as f64,
        cw as f64 / w as f64,
        ch as f64 / h as f64,
    ];
    let mut prior = GrayImage::new(cw, ch);
    if let Some(s) = anchor {
        // Directly sample hand-painted details at working resolution. Only the
        // motion estimate uses the reduced working grid.
        let [l, u, r, b] = crate::vision::pixels(src, s.rect);
        let mask = s.matte.raster(r, b);
        image::imageops::replace(
            &mut prior,
            &mask,
            l as i64 - x0 as i64,
            u as i64 - y0 as i64,
        );
    } else {
        for (j, line) in prior.as_mut().chunks_exact_mut(cw as usize).enumerate() {
            let y = (y0 as f32 + j as f32 + 0.5) * gh as f32 / h as f32 - 0.5;
            if y + 1. < b as f32 || y > d as f32 {
                continue;
            }
            let l = (a as u32 * w / gw).saturating_sub(x0 + 6);
            let r = (c as u32 * w / gw + 6 - x0).min(cw);
            for (i, v) in line
                .iter_mut()
                .enumerate()
                .take(r as usize)
                .skip(l as usize)
            {
                let x = (x0 as f32 + i as f32 + 0.5) * gw as f32 / w as f32 - 0.5;
                *v = sample.bilinear(x, y);
            }
        }
    }
    if anchor.is_some() {
        *previous = None
    }
    let lines =
        crate::strand::correct(guides, src, sample.f, sample.key, anchor, &mut sample.marks);
    let soft = soft::refine(
        src,
        rect,
        prior,
        basis,
        &sample.marks,
        &lines,
        sample.info,
        sample.paired,
        radius,
        previous,
        sample.f,
        adaptive,
    )?;
    let alpha = &previous.as_ref().unwrap().alpha;
    let subject = soft::extent(alpha, rect, cw, ch);
    Ok(Hit {
        f: sample.f,
        key: sample.key,
        center: [subject[0] + subject[2] / 2., subject[1] + subject[3] / 2.],
        scale: sample.scale,
        angle: 0.,
        rect,
        subject: Some(subject),
        score: sample.score,
        support: 0,
        grid: vec![],
        outline: None,
        soft: Some(Arc::new(soft)),
    })
}
