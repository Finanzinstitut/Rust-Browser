//! Liest Bilder und legt sie als PPM daneben: `bild a.jpg b.webp …`
use oxide_engine::page::Picture;

fn main() {
    for f in std::env::args().skip(1) {
        match Picture::read(&std::fs::read(&f).unwrap()) {
            Some(p) => {
                let mut out = format!("P6 {} {} 255\n", p.pixels.width, p.pixels.height).into_bytes();
                out.extend(p.pixels.data.iter().flat_map(|c| [c[0], c[1], c[2]]));
                std::fs::write(format!("{f}.ppm"), out).unwrap();
            }
            None => println!("{f}: nicht lesbar"),
        }
    }
}
