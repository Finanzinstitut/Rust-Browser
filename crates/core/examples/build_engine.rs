//! Baut `assets/engine.dat.gz` aus heruntergeladenen Listen (siehe tools/update-filters.sh).
//! Aufruf: cargo run --release -p oxide-core --example build_engine -- <listen-ordner> <ausgabe>
//! Der Ordner enthält je Liste eine Datei `<index>.txt` in der Reihenfolge von `LISTS`;
//! ohne Argumente werden Index und Adresse jeder Liste ausgegeben.
use oxide_core::adblock::{build_engine, pack, LISTS};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [dir, out] = args.as_slice() else {
        for (i, l) in LISTS.iter().enumerate() {
            println!("{i} {}", l.url);
        }
        return;
    };
    let texts = LISTS
        .iter()
        .enumerate()
        .map(|(i, l)| (std::fs::read_to_string(format!("{dir}/{i}.txt")).expect(l.url), l.is_trusted()))
        .collect();
    let data = pack(&build_engine(texts));
    println!("{} Bytes", data.len());
    std::fs::write(out, data).unwrap();
}
