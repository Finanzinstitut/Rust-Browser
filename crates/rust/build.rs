fn main() {
    println!("cargo:rustc-check-cfg=cfg(edge, servo)");
    println!("cargo:rustc-cfg=servo");
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("../desktop/assets/icon.ico")
        .set("ProductName", "Oxide")
        .set("FileDescription", "Oxide Browser")
        .set_manifest(include_str!("../desktop/assets/app.manifest"))
        .compile()
        .expect("Windows-Ressourcen");
}
