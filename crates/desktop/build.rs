fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    // edge: Seiten zeichnet WebView2; servo: die Rust-Engine (crates/rust).
    println!("cargo:rustc-check-cfg=cfg(edge, servo)");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rustc-cfg=edge");
        winresource::WindowsResource::new()
            .set_icon("assets/icon.ico")
            .set("ProductName", "Oxide")
            .set("FileDescription", "Oxide Browser")
            .set_manifest(include_str!("assets/app.manifest"))
            .compile()
            .expect("Windows-Ressourcen");
    }
}
