//! Einrichten und Aktualisieren: Wird eine neue Oxide.exe geöffnet, ersetzt sie die installierte.
//! Die Daten liegen getrennt davon in `%LOCALAPPDATA%\\Oxide` und bleiben unberührt.

use crate::version::number;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use windows::core::{Interface, BOOL, HSTRING, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WAIT_OBJECT_0, WPARAM};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, WaitForSingleObject, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowTextW, GetWindowThreadProcessId, PostMessageW, WM_CLOSE};

const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Eigener Ordner und eigene Verknüpfung: Das bisherige Oxide bleibt daneben unverändert.
const PLACE: &str = "Oxide Pur";

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn dir() -> Result<PathBuf, String> {
    Ok(dirs::data_local_dir().ok_or("Kein Programmordner gefunden")?.join("Programs").join(PLACE))
}

/// Legt die geladene Version ab und startet sie; sie schließt dieses Fenster, ersetzt die
/// installierte Datei und öffnet Oxide wieder.
pub fn install(bytes: &[u8]) -> Result<(), String> {
    let dir = dir()?;
    fs::create_dir_all(&dir).map_err(err)?;
    let file = dir.join("Oxide-Pur.update.exe");
    fs::write(&file, bytes).map_err(err)?;
    Command::new(&file).arg("--install").spawn().map_err(err)?;
    Ok(())
}

/// `true`, wenn dieser Prozess enden soll, weil das installierte Oxide übernommen hat.
pub fn run() -> Result<bool, String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let silent = args.iter().any(|a| a == "--install");
    if std::env::var_os("OXIDE_DATA").is_some() && !silent {
        return Ok(false);
    }
    let me = std::env::current_exe().map_err(err)?;
    let dir = dir()?;
    let (target, old, note) = (dir.join("Oxide-Pur.exe"), dir.join("Oxide-Pur.alt.exe"), dir.join("version.txt"));
    if same(&me, &target) {
        // Reste der letzten Aktualisierung; die Datei, die uns gestartet hat, endet erst noch.
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(5));
            let _ = fs::remove_file(old);
            let _ = fs::remove_file(dir.join("Oxide-Pur.update.exe"));
        });
        return Ok(false);
    }
    let bytes = fs::read(&me).map_err(err)?;
    let installed = target.exists().then(|| fs::read_to_string(&note).unwrap_or_default());
    let current = installed.as_ref().is_some_and(|v| number(v) > number(VERSION)) || fs::read(&target).is_ok_and(|b| b == bytes);
    if !current {
        let question = match &installed {
            Some(v) => format!("Oxide Pur {} auf Version {VERSION} aktualisieren?", v.trim()),
            None => format!("Oxide Pur {VERSION} auf diesem PC einrichten?\n\nDu findest es danach im Startmenü und auf dem Desktop. Dein bisheriges Oxide bleibt daneben unverändert."),
        };
        let keep = "\n\nPasswörter, Anmeldungen, Verlauf und Tabs bleiben erhalten. Ein offenes Oxide Pur wird kurz geschlossen.";
        if !silent && !crate::win::ask(&(question + keep)) {
            return Ok(false);
        }
        close_running()?;
        fs::create_dir_all(&dir).map_err(err)?;
        let fresh = dir.join("Oxide-Pur.neu.exe");
        fs::write(&fresh, &bytes).map_err(err)?;
        let _ = fs::remove_file(&old);
        if target.exists() {
            fs::rename(&target, &old).map_err(err)?;
        }
        if let Err(e) = fs::rename(&fresh, &target) {
            // Lieber die alte Version behalten als gar keine.
            let _ = fs::rename(&old, &target);
            return Err(err(e));
        }
        fs::write(&note, VERSION).map_err(err)?;
        let menu = dirs::data_dir().map(|d| d.join("Microsoft\\Windows\\Start Menu\\Programs"));
        let desktop = dirs::desktop_dir().filter(|_| installed.is_none());
        for place in [menu, desktop].into_iter().flatten() {
            // Ohne Verknüpfung läuft Oxide trotzdem.
            let _ = shortcut(&target, &place.join(format!("{PLACE}.lnk")));
        }
    }
    Command::new(&target).args(args.iter().filter(|a| *a != "--install")).spawn().map_err(err)?;
    Ok(true)
}

fn same(a: &Path, b: &Path) -> bool {
    matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

fn shortcut(target: &Path, link: &Path) -> windows::core::Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        shell.SetPath(&HSTRING::from(target))?;
        shell.cast::<IPersistFile>()?.Save(&HSTRING::from(link), true)
    }
}

/// Bittet offene Oxide-Fenster, sich zu schließen (dabei sichern sie ihre Tabs), und wartet darauf.
fn close_running() -> Result<(), String> {
    unsafe extern "system" fn each(hwnd: HWND, list: LPARAM) -> BOOL {
        let mut title = [0u16; 16];
        let n = unsafe { GetWindowTextW(hwnd, &mut title) } as usize;
        if String::from_utf16_lossy(&title[..n]) == "Oxide Pur" {
            unsafe { &mut *(list.0 as *mut Vec<HWND>) }.push(hwnd);
        }
        true.into()
    }
    let mut windows: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&raw mut windows as isize));
        let mut closed = false;
        for hwnd in windows {
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == std::process::id() {
                continue;
            }
            let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, false, pid) else { continue };
            let (mut path, mut len) = ([0u16; 1024], 1024);
            let known = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut len).is_ok();
            // Der Titel allein genügt nicht: Auch ein Ordner namens „Oxide Pur“ heißt so.
            let file = PathBuf::from(String::from_utf16_lossy(&path[..len as usize]));
            let ours = known && file.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase().starts_with("oxide-pur"));
            let mut done = true;
            if ours {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                done = WaitForSingleObject(process, 10_000) == WAIT_OBJECT_0;
                closed = true;
            }
            let _ = CloseHandle(process);
            if !done {
                return Err("Oxide Pur läuft noch und ließ sich nicht schließen. Bitte schließe es und öffne die neue Datei noch einmal.".into());
            }
        }
        if closed {
            std::thread::sleep(Duration::from_millis(300));
        }
    }
    Ok(())
}
