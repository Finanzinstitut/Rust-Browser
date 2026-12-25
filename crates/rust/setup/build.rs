use std::{env, fs, path::Path};

fn main() {
    println!("cargo:rerun-if-env-changed=OXIDE_PAYLOAD");
    // Ohne Paket entsteht nur ein Gerüst, mit dem sich der Code prüfen lässt.
    let data = env::var("OXIDE_PAYLOAD").map(|p| {
        println!("cargo:rerun-if-changed={p}");
        fs::read(p).expect("OXIDE_PAYLOAD")
    });
    let data = data.unwrap_or_default();
    // FNV-1a: unterscheidet Bauten mit gleicher Versionsnummer.
    let id = data.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3));
    println!("cargo:rustc-env=ENGINE={}-{id:016x}", env::var("CARGO_PKG_VERSION").unwrap());
    fs::write(Path::new(&env::var("OUT_DIR").unwrap()).join("engine.tar.xz"), data).unwrap();
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("../../desktop/assets/icon.ico")
        .set("ProductName", "Oxide")
        .set("FileDescription", "Oxide Browser")
        .set_manifest(include_str!("../../desktop/assets/app.manifest"))
        .compile()
        .expect("Windows-Ressourcen");
}
