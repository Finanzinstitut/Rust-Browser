//! Führt eine JavaScript-Datei aus: `js datei.js`
use oxide_engine::{js::Vm, page::Page};

fn main() {
    let file = std::env::args().nth(1).expect("Datei");
    let src = std::fs::read_to_string(file).expect("lesbar");
    let run = move || {
        let mut vm = Vm::new(Page::new("", 800.0, 600.0));
        vm.start(std::time::Duration::from_secs(std::env::var("GRENZE").map_or(60, |g| g.parse().unwrap_or(60))));
        let from = std::time::Instant::now();
        if let Err(e) = vm.eval(&src) {
            println!("Fehler: {}", vm.describe(&e));
        }
        vm.run_jobs();
        if let Ok(v) = vm.eval("typeof out == 'object' ? out.map(x => typeof x === 'string' ? x : JSON.stringify(x) ?? String(x)).join('\\n') : ''") {
            println!("{}", vm.string(&v).unwrap_or_default());
        }
        for e in &vm.errors {
            println!("{e}");
        }
        if std::env::var("ZEIT").is_ok() {
            eprintln!("{:?}", from.elapsed());
        }
    };
    std::thread::Builder::new().stack_size(512 << 20).spawn(run).expect("Faden").join().expect("Lauf");
}
