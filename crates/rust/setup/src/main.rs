//! Einrichten, Aktualisieren und Starten von Oxide mit der Rust-Engine. Die Engine steckt gepackt in
//! dieser Datei und wird je Version einmal neben sie gelegt.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::{fs, io};

#[cfg(windows)]
#[allow(dead_code)] // `install` ruft die Engine auf.
#[path = "../../../desktop/src/update.rs"]
mod update;
#[cfg(windows)]
#[path = "../../../desktop/src/version.rs"]
mod version;
#[cfg(windows)]
mod win {
    use windows::core::{w, HSTRING};
    use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, IDYES, MB_ICONERROR, MB_ICONQUESTION, MB_YESNO};

    pub fn message_box(text: &str) {
        unsafe { MessageBoxW(None, &HSTRING::from(text), w!("Oxide"), MB_ICONERROR) };
    }

    pub fn ask(text: &str) -> bool {
        unsafe { MessageBoxW(None, &HSTRING::from(text), w!("Oxide"), MB_YESNO | MB_ICONQUESTION) == IDYES }
    }
}

/// Eigener Ordner und eigene Verknüpfung, damit die bisherige Ausgabe daneben bestehen bleibt.
pub const PLACE: &str = "Oxide Rust";
static ENGINE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/engine.tar.xz"));
const PREFIX: &str = "engine-";

fn main() {
    #[cfg(windows)]
    match update::run() {
        Ok(true) => return,
        Ok(false) => {}
        Err(e) => win::message_box(&format!("Oxide konnte nicht aktualisiert werden.\n\n{e}")),
    }
    if let Err(e) = start() {
        #[cfg(windows)]
        win::message_box(&format!("Oxide konnte nicht gestartet werden.\n\n{e}"));
        eprintln!("{e}");
    }
}

fn start() -> io::Result<()> {
    let place = dirs::data_local_dir().ok_or(io::ErrorKind::NotFound)?.join("Programs").join(PLACE);
    let engine = unpack(ENGINE, &place)?;
    let exe = engine.join(if cfg!(windows) { "oxide-rust.exe" } else { "oxide-rust" });
    Command::new(exe).args(std::env::args_os().skip(1).filter(|a| a != "--install")).spawn()?;
    // Ältere Engines wegräumen; was noch läuft, lässt sich nicht löschen und bleibt bis zum nächsten Mal.
    for old in fs::read_dir(&place)?.flatten() {
        if old.file_name().to_string_lossy().starts_with(PREFIX) && old.path() != engine {
            let _ = fs::remove_dir_all(old.path());
        }
    }
    Ok(())
}

/// Legt die Engine ab, falls sie noch fehlt. Erst das Umbenennen am Ende macht sie gültig, ein
/// abgebrochener Versuch bleibt also folgenlos.
fn unpack(engine: &[u8], place: &Path) -> io::Result<PathBuf> {
    let done = place.join(format!("{PREFIX}{}", env!("ENGINE")));
    if done.exists() {
        return Ok(done);
    }
    let part = place.join(format!("{PREFIX}neu-{}", std::process::id()));
    fs::create_dir_all(&part)?;
    let result = tar::Archive::new(liblzma::read::XzDecoder::new(engine)).unpack(&part).and_then(|()| fs::rename(&part, &done));
    if result.is_err() {
        let _ = fs::remove_dir_all(&part);
    }
    // Zwei gleichzeitige Starts: Der andere war schneller.
    if done.exists() { Ok(done) } else { result.map(|()| done) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn unpacks_once_and_leaves_nothing_after_a_failure() {
        let place = std::env::temp_dir().join(format!("oxide-setup-{}", std::process::id()));
        fs::create_dir_all(&place).unwrap();
        assert!(unpack(b"kaputt", &place).is_err());
        assert_eq!(fs::read_dir(&place).unwrap().count(), 0);

        let mut tar = tar::Builder::new(Vec::new());
        let mut head = tar::Header::new_gnu();
        head.set_size(3);
        tar.append_data(&mut head, "oxide-rust.exe", &b"exe"[..]).unwrap();
        let mut xz = liblzma::write::XzEncoder::new(Vec::new(), 6);
        xz.write_all(&tar.into_inner().unwrap()).unwrap();
        let dir = unpack(&xz.finish().unwrap(), &place).unwrap();
        assert_eq!(fs::read(dir.join("oxide-rust.exe")).unwrap(), b"exe");
        assert_eq!(unpack(b"egal", &place).unwrap(), dir);
        fs::remove_dir_all(place).unwrap();
    }
}
