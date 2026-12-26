//! Oxide Pur für Windows. Unter Linux dient `examples/probe.rs` zum Prüfen.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    use oxide_browser::{update, win};
    match update::run() {
        Ok(true) => return,
        Ok(false) => {}
        Err(e) => win::message_box(&format!("Oxide Pur konnte nicht aktualisiert werden.\n\n{e}")),
    }
    if let Err(e) = start() {
        win::message_box(&e);
    }
}

#[cfg(windows)]
fn start() -> Result<(), String> {
    use oxide_browser::{alt, jar::Jar, net::Net, store::Store, ui::Shell, win, worker::World};
    use std::sync::{mpsc::channel, Arc, Mutex};
    let dir = std::env::var_os("OXIDE_DATA").map(Into::into).or_else(|| dirs::data_local_dir().map(|d| d.join("Oxide"))).ok_or("Kein Datenordner gefunden")?;
    let own = dir.join("pur");
    std::fs::create_dir_all(&own).map_err(|e| e.to_string())?;
    let open = std::env::args().nth(1).filter(|u| u.starts_with("http"));
    let key: String = dir.to_string_lossy().chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).collect();
    if win::hand_over(&key, open.as_deref()) {
        return Ok(());
    }
    let core = Arc::new(oxide_core::Core::open(&dir)?);
    let file = own.join("cookies.json");
    let first = !own.join("uebernommen").exists();
    let jar = Jar::open(file);
    if first {
        // Anmeldungen aus dem bisherigen Oxide einmalig kopieren; dort bleibt alles, wie es ist.
        if let Some(list) = alt::migrate(&dir.join("web")) {
            list.into_iter().for_each(|c| jar.put(c));
            jar.save();
            let _ = std::fs::write(own.join("uebernommen"), "");
        }
    }
    let (news, from) = channel();
    let world = Arc::new(World { net: Net::new(core, jar), store: Store::open(&own.join("speicher.db"))?, news: Mutex::new(news), wake: Box::new(win::wake) });
    win::run(Shell::new(world, from, open))
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Oxide Pur läuft bisher nur unter Windows. Zum Prüfen gibt es examples/probe.rs.");
}
