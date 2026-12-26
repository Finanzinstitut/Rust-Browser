//! Bedient die Oberfläche ohne Fenster: liest Befehle von der Standardeingabe und speichert Bilder.
//! `probe Ordner Breite Höhe [Skalierung]`
use oxide_browser::{jar::Jar, net::Net, store::Store, ui::*, worker::World};
use oxide_engine::raster::Pixmap;
use std::io::{BufRead, Write};
use std::sync::{mpsc::channel, Arc, Mutex};
use std::time::{Duration, Instant};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let dir = std::path::PathBuf::from(&a[1]);
    let num = |i: usize, d: f32| a.get(i).and_then(|v| v.parse().ok()).unwrap_or(d);
    let (w, h, s) = (num(2, 1280.0) as usize, num(3, 800.0) as usize, num(4, 1.0));
    // AUFNAHME=ordner nimmt alles Geladene auf, ABSPIELEN=ordner lädt nur von dort.
    for (name, play) in [("AUFNAHME", false), ("ABSPIELEN", true)] {
        if let Some(d) = std::env::var_os(name) {
            std::fs::create_dir_all(&d).unwrap();
            let _ = oxide_browser::net::TAPE.set((d.into(), play));
        }
    }
    let core = Arc::new(oxide_core::Core::open(&dir).unwrap());
    let (tx, rx) = channel();
    let world = Arc::new(World { net: Net::new(core, Jar::open(dir.join("cookies.json"))), store: Store::open(&dir.join("speicher.db")).unwrap(), news: Mutex::new(tx), wake: Box::new(|| {}) });
    let mut ui = Shell::new(world, rx, None);
    let mut px = Pixmap::new(w, h);
    ui.resize(w, h, s);
    let mut clip = String::new();
    let (mut frames, mut spent, mut worst) = (0u32, Duration::ZERO, Duration::ZERO);
    let mut run = |ui: &mut Shell, px: &mut Pixmap, clip: &mut String, ms: u64, idle: bool| {
        let from = Instant::now();
        while from.elapsed() < Duration::from_millis(ms) {
            let t = Instant::now();
            if ui.frame(px) {
                frames += 1;
                spent += t.elapsed();
                worst = worst.max(t.elapsed());
            }
            for w in std::mem::take(&mut ui.wishes) {
                match w {
                    Wish::Copy(s) => *clip = s,
                    Wish::Paste => ui.paste(&clip.clone()),
                    Wish::Cursor(_) => {}
                    Wish::Pick(t, c) => ui.picked(t, c, Some(std::fs::read(std::env::var("DATEI").unwrap_or_default()).map_err(|e| e.to_string()))),
                    w => println!("Wunsch: {w:?}"),
                }
            }
            if idle && from.elapsed() > Duration::from_millis(150) && ui.state()["tabs"].as_array().is_some_and(|t| t.iter().all(|t| t["loading"] == false)) {
                break;
            }
            std::thread::sleep(Duration::from_millis(16).saturating_sub(t.elapsed()));
        }
        (frames, spent, worst)
    };
    for l in std::io::stdin().lock().lines().map_while(Result::ok) {
        let (c, r) = l.split_once(' ').unwrap_or((&l, ""));
        let two: Vec<f32> = r.split_whitespace().filter_map(|v| v.parse().ok()).collect();
        match c {
            "open" => ui.go(r),
            "wait" => drop(run(&mut ui, &mut px, &mut clip, r.parse().unwrap_or(500), false)),
            "idle" => drop(run(&mut ui, &mut px, &mut clip, 15000, true)),
            "cmd" => ui.command(r),
            "type" => r.chars().for_each(|c| { ui.key(true, &c.to_string(), "", 0, false); ui.key(false, &c.to_string(), "", 0, false); }),
            "key" => {
                let p: Vec<&str> = r.split(' ').collect();
                let m = p.get(1).and_then(|m| m.parse().ok()).unwrap_or(0);
                ui.key(true, p[0], p[0], m, false);
                ui.key(false, p[0], p[0], m, false);
            }
            "click" | "menu" | "move" | "double" => match if two.len() == 2 { Some((two[0], two[1])) } else { ui.zone_named(r) } {
                Some((x, y)) => {
                    ui.pointer_at("move", x, y, 0, 0, 0);
                    match c {
                        "click" => { ui.pointer_at("down", x, y, 0, 0, 1); ui.pointer_at("up", x, y, 0, 0, 1); }
                        "double" => (1..3).for_each(|n| { ui.pointer_at("down", x, y, 0, 0, n); ui.pointer_at("up", x, y, 0, 0, n); }),
                        "menu" => ui.pointer_at("menu", x, y, 2, 0, 1),
                        _ => {}
                    }
                }
                None => println!("nicht gefunden: {r}"),
            },
            "down" => ui.pointer_at("down", two[0], two[1], 0, 0, 1),
            "up" => ui.pointer_at("up", two[0], two[1], 0, 0, 1),
            "wheel" => ui.wheel(two[0], two[1], 0.0, two[2], 0),
            "js" => { ui.eval(r); run(&mut ui, &mut px, &mut clip, 1200, false); }
            "clip" => println!("Ablage: {clip}"),
            "state" => println!("{}", ui.state()),
            "speed" => {
                let (f, s, w) = run(&mut ui, &mut px, &mut clip, 0, false);
                println!("{f} Bilder, im Mittel {:.1} ms, längstes {:.1} ms", s.as_secs_f64() * 1000.0 / f64::from(f.max(1)), w.as_secs_f64() * 1000.0);
            }
            "shot" => {
                run(&mut ui, &mut px, &mut clip, 40, false);
                let mut f = std::fs::File::create(r).unwrap();
                write!(f, "P6 {} {} 255\n", px.width, px.height).unwrap();
                f.write_all(&px.data.iter().flat_map(|p| [p[0], p[1], p[2]]).collect::<Vec<u8>>()).unwrap();
            }
            "" | "#" => {}
            c => println!("unbekannter Befehl: {c}"),
        }
    }
    ui.finish();
}
