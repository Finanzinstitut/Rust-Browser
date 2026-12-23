//! Gibt das Filterskript für eine Adresse aus (Fehlersuche und Browsertests), optional mit
//! eigenen Regeln statt der mitgelieferten: page_script <url> [regeln.txt]
use oxide_core::adblock::{build_engine, Shield};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let shield = match args.get(1) {
        Some(f) => Shield::with_engine(build_engine(vec![(std::fs::read_to_string(f).unwrap(), true)])),
        None => Shield::start(std::env::temp_dir().join("oxide-page-script")),
    };
    let t = std::time::Instant::now();
    let js = shield.page_script(&args[0]);
    eprintln!("erstes Skript {:?}, {} Bytes", t.elapsed(), js.len());
    let t = std::time::Instant::now();
    for _ in 0..1000 {
        shield.check("https://securepubads.g.doubleclick.net/tag/js/gpt.js", &args[0], "script", "GET");
    }
    eprintln!("Prüfung je Anfrage {:?}", t.elapsed() / 1000);
    println!("{js}");
}
