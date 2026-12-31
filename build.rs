// Windows builds embed DXBC so each renderer can start with a hot kernel.
#[cfg(windows)]
#[path = "src/hlsl.rs"]
mod hlsl;
fn main() {
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    for name in [
        "affine",
        "display",
        "linear",
        "monitor",
        "pack",
        "unpack420",
    ] {
        let path = format!("src/{name}.hlsl");
        println!("cargo:rerun-if-changed={path}");
        let code = std::fs::read(path).expect("shader source");
        #[cfg(windows)]
        let code = hlsl::compile(&code).expect("shader compilation");
        std::fs::write(out.join(format!("{name}.dxbc")), code).expect("shader bytecode");
    }
    println!("cargo:rerun-if-changed=art/Frameweft.ico");
    let mut res = winresource::WindowsResource::new();
    res.set_icon("art/Frameweft.ico")
        .set("ProductName", "Frameweft")
        .set("FileVersion", env!("CARGO_PKG_VERSION"))
        .set("ProductVersion", env!("CARGO_PKG_VERSION"))
        .set("FileDescription", "Frameweft Studio");
    res.compile().expect("Windows resource compiler");
}
