//! Upload unscaled SDR code planes before applying the ordinary affine
//! transform. The intermediate texture contains the exact RGBA8 codes.
use super::*;
use crate::av::Canvas420;

pub(super) struct Unpack {
    planes: [Texture; 3],
    program: ID3D11ComputeShader,
}
impl Unpack {
    pub fn new(d: &Device, (w, h): Size) -> Result<Self> {
        let program = Device::program(
            &d.dev,
            include_bytes!(concat!(env!("OUT_DIR"), "/unpack420.dxbc")),
        )?;
        let plane = |n| texture(d, (w / n, h / n), DXGI_FORMAT_R8_UINT, true, false);
        Ok(Self {
            planes: [plane(1)?, plane(2)?, plane(2)?],
            program,
        })
    }

    pub fn upload(&self, d: &Device, src: &Canvas420, dst: &Texture) {
        let ctx = &d.ctx;
        let mut data = [0i32; PARAM_BYTES / 4];
        data[..8].copy_from_slice(src.conversion());
        let inputs = self.planes.each_ref().map(|tex| tex.read.clone());
        // UpdateSubresource snapshots the input. src owns all three plane
        // buffers until this call returns, regardless of the decoder cursor.
        unsafe {
            for (texture, (pixels, pitch)) in self.planes.iter().zip(src.planes()) {
                ctx.UpdateSubresource(&texture.tex, 0, None, pixels, pitch, 0);
            }
            ctx.UpdateSubresource(&d.constants, 0, None, data.as_ptr().cast(), 0, 0);
            ctx.CSSetShader(&self.program, None);
            ctx.CSSetConstantBuffers(0, Some(&[Some(d.constants.clone())]));
            ctx.CSSetShaderResources(0, Some(&inputs));
            ctx.CSSetUnorderedAccessViews(0, 1, Some(&dst.write), None);
            ctx.Dispatch(dst.size.0.div_ceil(32), dst.size.1.div_ceil(32), 1);
            ctx.CSSetShaderResources(0, Some(&[None, None, None]));
            ctx.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
        }
    }
}
