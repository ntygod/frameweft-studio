//! Transfer the measured tonal variation of the old paint to a new line.
//! Both measurements use the same rectified pixels. No noise is generated.
use super::*;

#[derive(Serialize, Deserialize, Debug)]
pub(in crate::surface) struct Relief {
    paper: f32,
    gain: f32,
    limit: f32,
    bias: Color,
}

impl Relief {
    pub fn fit(atlas: &Atlas, ink: Color) -> Result<Option<Self>> {
        let layers = atlas.layers()?;
        let (w, h) = layers.old.dimensions();
        let stock = atlas.substrate(&layers.paint);
        let axis = d(ink, stock);
        let contrast = dot(axis, axis);
        let core = |x, y| {
            if layers.paint[(x, y)][3] < 224 {
                return false;
            }
            if let Some(map) = &atlas.estimates {
                // Only invertible strokes have a measured relation between
                // the dye and the blank surface. Opaque paint stays opaque.
                let i = (y * w + x) as usize;
                return (map[i / 4] >> (2 * (i % 4))) & 3 == 3;
            }
            let p = rgb4(layers.old[(x, y)].0.map(f32::from));
            dot(d(p, stock), axis) > 0.55 * contrast && separation(p, stock, ink) < 18.
        };
        let mut color = [0.; 3];
        let (mut n, mut x, mut y, mut xx, mut yy, mut xy) = (0., 0., 0., 0., 0., 0.);
        let r = (h / 50).clamp(1, 3);
        for v in r..h - r {
            for u in r..w - r {
                if !core(u, v)
                    || !core(u - r, v)
                    || !core(u + r, v)
                    || !core(u, v - r)
                    || !core(u, v + r)
                {
                    continue;
                }
                let p = rgb4(layers.old[(u, v)].0.map(f32::from));
                let a = lum(rgb4(layers.paint[(u, v)].0.map(f32::from))) as f64;
                let b = lum(p) as f64;
                color = add(color, p);
                n += 1.;
                x += a;
                y += b;
                xx += a * a;
                yy += b * b;
                xy += a * b;
            }
        }
        if n < 60. {
            return Ok(None);
        }
        xx -= x * x / n;
        yy -= y * y / n;
        xy -= x * y / n;
        if xx < 4. * n || yy < n || xy <= 0. || xy * xy < 0.36 * xx * yy {
            return Ok(None);
        }
        // Match contrast rather than regressing it away a second time.
        // A few deep cuts in the wood must not turn into holes in the type.
        Ok(Some(Self {
            paper: (x / n) as f32,
            gain: (yy / xx).sqrt().min(1.8) as f32,
            limit: (2.6 * (yy / n).sqrt()).min(48.) as f32,
            bias: d(mul(color, 1. / n as f32), ink).map(|v| v.clamp(-20., 20.)),
        }))
    }

    // Work in the same signal space as the pigment measurement. Leave
    // strokes of a different colour, including shadows and outlines, alone.
    pub fn print(&self, sample: Color, pigment: Color, material: Color, weight: f32) -> Color {
        let strength = weight * (1. - smooth((length(d(sample, pigment)) - 8.) / 20.));
        if strength <= 0. {
            return sample;
        }
        let delta = (lum(material) - self.paper) * self.gain;
        let limit = self.limit.abs().min(48.);
        let offset = delta.clamp(-limit, limit);
        add(sample, mul(add(self.bias, [offset; 3]), strength)).map(|v| v.clamp(0., 255.))
    }
}
