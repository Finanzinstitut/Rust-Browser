//! Zeichnet eine HTML-Datei in ein Bild: `schau seite.html bild.ppm [Breite] [Höhe] [Vergrößerung]`
use oxide_engine::{css, font::Fonts, page::*, raster::Pixmap};
use std::io::Write;
use std::path::Path;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let num = |i: usize, d: f32| a.get(i).and_then(|v| v.parse().ok()).unwrap_or(d);
    let (w, h, k) = (num(3, 1200.0), num(4, 800.0), num(5, 1.0));
    let file = Path::new(&a[1]);
    let mut t = std::time::Instant::now();
    let mut lap = |n: &str| {
        eprintln!("{n}: {:.1} ms", t.elapsed().as_secs_f64() * 1000.0);
        t = std::time::Instant::now();
    };
    let fonts = Fonts::default();
    lap("Schriften");
    let mut p = Page::new(&String::from_utf8_lossy(&std::fs::read(file).unwrap()), w, h);
    p.scale = k;
    lap("Lesen");
    for _ in 0..5 {
        let need = p.update(&fonts);
        lap("Layout");
        if need.is_empty() {
            break;
        }
        for n in need {
            let load = |u: &str| std::fs::read(file.parent().unwrap().join(u.trim_start_matches('/').split(['?', '#']).next().unwrap())).ok();
            match n {
                Need::Sheet(u) => drop(p.sheets.insert(u.clone(), load(&u).map(|d| css::parse(&String::from_utf8_lossy(&d)).into()))),
                Need::Image(u) => drop(p.images.insert(u.clone(), load(&u).and_then(|d| Picture::read(&d)))),
                Need::Font { url, family, weight, italic } => drop(load(&url).map(|d| fonts.add_web(&family, weight, italic, d))),
            }
        }
        lap("Laden");
    }
    let mut out = Pixmap::new((w * k) as usize, (h * k) as usize);
    p.paint(&fonts, &mut out);
    lap("Zeichnen");
    p.paint(&fonts, &mut out);
    lap("Zeichnen noch einmal");
    let mut f = std::fs::File::create(&a[2]).unwrap();
    write!(f, "P6 {} {} 255\n", out.width, out.height).unwrap();
    f.write_all(&out.data.iter().flat_map(|p| [p[0], p[1], p[2]]).collect::<Vec<u8>>()).unwrap();
    // Was liegt an einer Stelle übereinander? `schau … x y`
    if a.len() > 7 {
        let (x, y) = (num(6, 0.0), num(7, 0.0));
        for c in p.cmds.iter().filter(|c| c.extent().has(x, y)) {
            let n = c.node.map_or(String::new(), |n| format!("{} #{} .{}", p.dom.tag(n), p.dom.attr(n, "id").unwrap_or(""), p.dom.attr(n, "class").unwrap_or("")));
            eprintln!("{n} | {}", c.about());
        }
    }
}
