// Shared by the Windows build script and the cross-build runtime fallback.
use anyhow::{Context, Result, bail};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
pub fn compile(source: &[u8]) -> Result<Vec<u8>> {
    unsafe {
        let mut code = None;
        let mut error = None;

        if let Err(e) = D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            windows::core::PCSTR::null(),
            None,
            None,
            windows::core::s!("main"),
            windows::core::s!("cs_5_0"),
            1 << 13,
            0,
            &mut code,
            Some(&mut error),
        ) {
            if let Some(msg) = error {
                let s =
                    std::slice::from_raw_parts(msg.GetBufferPointer().cast(), msg.GetBufferSize());
                bail!("D3D compile {}", String::from_utf8_lossy(s));
            }
            return Err(e.into());
        }
        let code = code.context("compute shader")?;
        let bytes =
            std::slice::from_raw_parts(code.GetBufferPointer().cast(), code.GetBufferSize());
        Ok(bytes.to_vec())
    }
}
