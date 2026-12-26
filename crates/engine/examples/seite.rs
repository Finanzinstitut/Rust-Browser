//! Lädt eine Seite samt Skripten von der Festplatte: `seite datei.html [bild.ppm] [Breite] [Höhe]`
use oxide_engine::{font::Fonts, raster::Pixmap, tab::Tab, url::Url, web::*};
use std::io::Write;
use std::rc::Rc;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let run = move || {
        let num = |i: usize, d: f32| a.get(i).and_then(|v| v.parse().ok()).unwrap_or(d);
        let (w, h) = (num(3, 1200.0), num(4, 800.0));
        let file = std::fs::canonicalize(&a[1]).unwrap();
        let root = std::env::var("WURZEL").unwrap_or_else(|_| file.parent().unwrap().display().to_string());
        let url = Url::parse(&format!("http://seite.test/{}", file.strip_prefix(&root).unwrap().display())).unwrap();
        let from = std::time::Instant::now();
        let mut t = Tab::new(url, &String::from_utf8_lossy(&std::fs::read(&file).unwrap()), "", (w, h), 1.0, false, Rc::new(Fonts::default()), Box::new(NoHost));
        eprintln!("bereit nach {:?}", from.elapsed());
        let end = std::env::var("DAUER").ok().and_then(|d| d.parse().ok()).unwrap_or(1.0);
        while from.elapsed().as_secs_f64() < end {
            t.tick(true);
            for ask in t.asks() {
                match ask {
                    Ask::Fetch(r) => {
                        let u = Url::parse(&r.url).unwrap();
                        let body = std::fs::read(format!("{root}{}", u.path));
                        let kind = match u.path.rsplit('.').next().unwrap_or("") { "json" => "application/json", "js" | "mjs" => "text/javascript", _ => "text/plain" };
                        let res = match body {
                            Ok(body) => Response { status: 200, url: r.url.clone(), headers: vec![("Content-Type".into(), kind.into())], body, error: None },
                            Err(_) => Response { status: 404, url: r.url.clone(), ..Response::default() },
                        };
                        if res.status == 404 {
                            eprintln!("fehlt: {}", r.url);
                        }
                        t.feed(r.id, res);
                    }
                    a => println!("{a:?}"),
                }
            }
            let wait = t.due().unwrap_or(1000.0).min((end - from.elapsed().as_secs_f64()) * 1000.0);
            if wait > 0.0 && !t.is_loading() && t.due().is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_secs_f64((wait / 1000.0).max(0.0).min(0.02)));
        }
        eprintln!("fertig nach {:?}, Stand {}", from.elapsed(), t.vm.web.ready);
        if let Some(s) = t.eval("typeof out == 'object' && !out.nodeType ? out.map(x => typeof x === 'string' ? x : JSON.stringify(x) ?? String(x)).join('\\n') : ''") {
            println!("{s}");
        }
        for e in &t.vm.errors {
            println!("Konsole: {e}");
        }
        if let Some(f) = a.get(2) {
            let mut out = Pixmap::new(w as usize, h as usize);
            t.paint(&mut out);
            let mut f = std::fs::File::create(f).unwrap();
            write!(f, "P6 {} {} 255\n", out.width, out.height).unwrap();
            f.write_all(&out.data.iter().flat_map(|p| [p[0], p[1], p[2]]).collect::<Vec<u8>>()).unwrap();
        }
    };
    std::thread::Builder::new().stack_size(512 << 20).spawn(run).unwrap().join().unwrap();
}
