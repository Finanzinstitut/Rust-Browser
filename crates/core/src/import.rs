//! Übernahme von Daten aus anderen Browsern und Passwortmanagern.
//!
//! Dateien: Passwort-CSV (Chrome, Edge, Brave, Opera, Vivaldi, Firefox, Safari, Bitwarden, 1Password,
//! LastPass, KeePass …), Lesezeichen-HTML, Google-Takeout (JSON oder ZIP), Safari-Export (ZIP),
//! Chromium-`Bookmarks`/`History` und Firefox-`places.sqlite`.
//! Am Desktop zusätzlich direkt aus den installierten Browserprofilen.

use crate::store::{Bookmark, Visit};
use crate::vault::Login;
use rusqlite::{Connection, OpenFlags};
use serde::Serialize;
use serde_json::Value;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

#[derive(Default, Debug)]
pub struct Found {
    pub logins: Vec<Login>,
    pub history: Vec<Visit>,
    pub bookmarks: Vec<Bookmark>,
}

impl Found {
    pub fn is_empty(&self) -> bool {
        self.logins.is_empty() && self.history.is_empty() && self.bookmarks.is_empty()
    }

    fn extend(&mut self, other: Found) {
        self.logins.extend(other.logins);
        self.history.extend(other.history);
        self.bookmarks.extend(other.bookmarks);
    }
}

/// Obergrenze pro ZIP-Eintrag, schützt vor Zip-Bomben.
const MAX_ENTRY: u64 = 512 * 1024 * 1024;

pub fn parse(data: &[u8]) -> Result<Found, String> {
    if data.starts_with(b"PK\x03\x04") {
        return parse_zip(data);
    }
    if data.starts_with(b"SQLite format 3\0") {
        let tmp = TempFile::new()?;
        std::fs::write(&tmp.0, data).map_err(|e| e.to_string())?;
        return parse_sqlite(&tmp.0);
    }
    let text = String::from_utf8_lossy(data);
    let text = text.trim_start_matches('\u{feff}').trim_start();
    if text.starts_with('{') || text.starts_with('[') {
        return parse_json(&serde_json::from_str(text).map_err(|e| e.to_string())?);
    }
    if text.starts_with('<') {
        return Ok(Found { bookmarks: parse_bookmark_html(text), ..Default::default() });
    }
    parse_csv(text)
}

struct TempFile(PathBuf);

impl TempFile {
    fn new() -> Result<Self, String> {
        let name = format!("oxide-import-{:016x}.tmp", rand::random::<u64>());
        Ok(Self(std::env::temp_dir().join(name)))
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm"] {
            let mut p = self.0.clone().into_os_string();
            p.push(suffix);
            let _ = std::fs::remove_file(p);
        }
    }
}

fn parse_zip(data: &[u8]) -> Result<Found, String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(data)).map_err(|e| e.to_string())?;
    let mut found = Found::default();
    for i in 0..zip.len() {
        let Ok(entry) = zip.by_index(i) else { continue };
        let name = entry.name().to_ascii_lowercase();
        // Takeout enthält oft Gigabytes fremder Daten; nur Browserdateien lesen.
        let file = name.rsplit('/').next().unwrap_or("");
        let relevant = (name.contains("chrome") || !name.contains('/') || name.contains("safari"))
            && [".json", ".csv", ".html"].iter().any(|e| file.ends_with(e));
        if !relevant || file == "archive_browser.html" {
            continue;
        }
        let mut buf = Vec::new();
        if entry.take(MAX_ENTRY).read_to_end(&mut buf).is_err() {
            continue;
        }
        if let Ok(f) = parse(&buf) {
            found.extend(f);
        }
    }
    Ok(found)
}

// --- Passwörter -------------------------------------------------------------------------------

fn parse_csv(text: &str) -> Result<Found, String> {
    let first = text.lines().next().unwrap_or("");
    let delimiter = if first.matches(';').count() > first.matches(',').count() { b';' } else { b',' };
    let mut reader = csv::ReaderBuilder::new().delimiter(delimiter).flexible(true).from_reader(text.as_bytes());
    let headers: Vec<String> =
        reader.headers().map_err(|e| e.to_string())?.iter().map(|h| h.trim().to_lowercase()).collect();
    let col = |names: &[&str]| names.iter().find_map(|n| headers.iter().position(|h| h == n));
    let url = col(&["url", "login_uri", "website", "web site", "login url", "uri", "hostname", "adresse"]);
    let user = col(&["username", "login_username", "user name", "login", "login name", "benutzername", "email"]);
    let pass = col(&["password", "login_password", "passwort", "kennwort"]);
    let title = col(&["name", "title", "account", "titel"]);
    let note = col(&["note", "notes", "extra", "comments", "notizen", "notesplain"]);
    let Some(pass) = pass else { return Err("unknown_format".into()) };
    if url.is_none() && title.is_none() {
        return Err("unknown_format".into());
    }
    let mut found = Found::default();
    for record in reader.records().flatten() {
        let get = |i: Option<usize>| i.and_then(|i| record.get(i)).unwrap_or("").trim().to_string();
        // Passwörter unverändert lassen: führende/abschließende Leerzeichen können dazugehören.
        let password = record.get(pass).unwrap_or("").to_string();
        if password.is_empty() {
            continue;
        }
        let mut address = get(url).split(',').next().unwrap_or("").to_string();
        // Firefox legt hier auch die eigenen Synchronisationsdaten ab.
        if address.starts_with("chrome://") {
            continue;
        }
        if !address.is_empty() && !address.contains("://") {
            address = format!("https://{address}");
        }
        let mut login = Login::new(address, get(user), password);
        login.title = get(title);
        login.note = get(note);
        found.logins.push(login);
    }
    Ok(found)
}

// --- Lesezeichen (Netscape-HTML) -----------------------------------------------------------------

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let decoded = rest.find(';').filter(|&e| e <= 10).and_then(|e| {
            let c = match &rest[1..e] {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                n if n.starts_with("#x") => char::from_u32(u32::from_str_radix(&n[2..], 16).ok()?)?,
                n if n.starts_with('#') => char::from_u32(n[1..].parse().ok()?)?,
                _ => return None,
            };
            Some((c, e + 1))
        });
        let (c, len) = decoded.unwrap_or(('&', 1));
        out.push(c);
        rest = &rest[len..];
    }
    out.push_str(rest);
    out
}

fn attr(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let start = lower.find(&format!("{name}=\""))? + name.len() + 2;
    let end = start + tag[start..].find('"')?;
    Some(unescape(&tag[start..end]))
}

fn parse_bookmark_html(html: &str) -> Vec<Bookmark> {
    let mut out = Vec::new();
    let mut folders: Vec<String> = Vec::new();
    let mut pending: Option<String> = None;
    let mut rest = html;
    while let Some(i) = rest.find('<') {
        rest = &rest[i + 1..];
        let Some(end) = rest.find('>') else { break };
        let tag = &rest[..end];
        rest = &rest[end + 1..];
        let text = || unescape(rest[..rest.find('<').unwrap_or(rest.len())].trim());
        let name = tag.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
        match name.as_str() {
            "h3" => {
                // Leisten- und „Weitere“-Ordner sind Behälter des alten Browsers, keine Nutzerordner.
                let root = ["personal_toolbar_folder", "unfiled_bookmarks_folder"].iter().any(|a| attr(tag, a).is_some());
                pending = Some(if root { String::new() } else { text() });
            }
            "dl" => folders.push(pending.take().unwrap_or_default()),
            "/dl" => {
                folders.pop();
            }
            "a" => {
                if let Some(url) = attr(tag, "href") {
                    out.push(Bookmark { url, title: text(), folder: join(&folders) });
                }
            }
            _ => {}
        }
    }
    out
}

fn join(folders: &[String]) -> String {
    folders.iter().filter(|f| !f.is_empty()).cloned().collect::<Vec<_>>().join(" / ")
}

// --- JSON -----------------------------------------------------------------------------------------

fn parse_json(v: &Value) -> Result<Found, String> {
    let mut found = Found::default();
    if let Some(roots) = v.get("roots").and_then(Value::as_object) {
        for root in roots.values() {
            chromium_bookmarks(root, &mut Vec::new(), true, &mut found.bookmarks);
        }
    }
    // Takeout: {"Browser History":[{title,url,time_usec}]}, Safari: {"history":[{url,title,time_usec}]}
    let lists = v.as_object().into_iter().flat_map(|o| o.values()).chain(std::iter::once(v));
    for item in lists.filter_map(Value::as_array).flatten() {
        let Some(url) = item.get("url").and_then(Value::as_str) else { continue };
        let Some(usec) = item.get("time_usec").and_then(Value::as_i64) else { continue };
        found.history.push(Visit {
            url: url.into(),
            title: item.get("title").and_then(Value::as_str).unwrap_or("").into(),
            last: usec / 1000,
            visits: item.get("visit_count").and_then(Value::as_i64).unwrap_or(1),
        });
    }
    if found.is_empty() {
        return Err("unknown_format".into());
    }
    Ok(found)
}

fn chromium_bookmarks(node: &Value, path: &mut Vec<String>, root: bool, out: &mut Vec<Bookmark>) {
    let name = node.get("name").and_then(Value::as_str).unwrap_or("").to_string();
    if let Some(url) = node.get("url").and_then(Value::as_str) {
        out.push(Bookmark { url: url.into(), title: name, folder: join(path) });
    } else if let Some(children) = node.get("children").and_then(Value::as_array) {
        path.push(if root { String::new() } else { name });
        for c in children {
            chromium_bookmarks(c, path, false, out);
        }
        path.pop();
    }
}

// --- SQLite ------------------------------------------------------------------------------------------

/// Chromium zählt Mikrosekunden seit 1601.
const WEBKIT_EPOCH_MS: i64 = 11_644_473_600_000;

fn parse_sqlite(path: &Path) -> Result<Found, String> {
    let e = |e: rusqlite::Error| e.to_string();
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE).map_err(e)?;
    let has = |t: &str| db.query_row("SELECT 1 FROM sqlite_master WHERE name=?", [t], |_| Ok(())).is_ok();
    let mut found = Found::default();
    let visit = |r: &rusqlite::Row| {
        Ok(Visit {
            url: r.get(0)?,
            title: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
            last: r.get::<_, Option<i64>>(2)?.unwrap_or(0),
            visits: r.get(3)?,
        })
    };
    if has("moz_places") {
        let mut q = db
            .prepare("SELECT url,title,last_visit_date/1000,visit_count FROM moz_places WHERE visit_count>0")
            .map_err(e)?;
        found.history = q.query_map([], visit).map_err(e)?.flatten().collect();
        let mut q = db
            .prepare(
                "SELECT p.url, COALESCE(b.title,p.title,''), CASE WHEN f.guid IN
                 ('menu________','toolbar_____','unfiled_____','mobile______') THEN '' ELSE COALESCE(f.title,'') END
                 FROM moz_bookmarks b JOIN moz_places p ON p.id=b.fk JOIN moz_bookmarks f ON f.id=b.parent
                 JOIN moz_bookmarks g ON g.id=f.parent
                 WHERE b.type=1 AND g.guid<>'tags________' AND p.url LIKE 'http%'",
            )
            .map_err(e)?;
        found.bookmarks = q
            .query_map([], |r| Ok(Bookmark { url: r.get(0)?, title: r.get(1)?, folder: r.get(2)? }))
            .map_err(e)?
            .flatten()
            .collect();
    } else if has("urls") {
        let mut q = db
            .prepare("SELECT url,title,last_visit_time/1000-?1,visit_count FROM urls WHERE hidden=0")
            .map_err(e)?;
        found.history = q.query_map([WEBKIT_EPOCH_MS], visit).map_err(e)?.flatten().collect();
    } else {
        return Err("unknown_format".into());
    }
    Ok(found)
}

// --- Installierte Browser (Desktop) --------------------------------------------------------------------

#[derive(Serialize, Debug, Clone)]
pub struct Profile {
    pub browser: String,
    pub profile: String,
    pub path: PathBuf,
    pub firefox: bool,
}

pub fn detect() -> Vec<Profile> {
    let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
    let (chromium, firefox): (Vec<(&str, Option<PathBuf>)>, Vec<Option<PathBuf>>) = if cfg!(windows) {
        let local = |p: &str| env("LOCALAPPDATA").map(|d| d.join(p));
        let roaming = |p: &str| env("APPDATA").map(|d| d.join(p));
        (
            vec![
                ("Google Chrome", local("Google/Chrome/User Data")),
                ("Microsoft Edge", local("Microsoft/Edge/User Data")),
                ("Brave", local("BraveSoftware/Brave-Browser/User Data")),
                ("Vivaldi", local("Vivaldi/User Data")),
                ("Chromium", local("Chromium/User Data")),
                ("Opera", roaming("Opera Software/Opera Stable")),
                ("Opera GX", roaming("Opera Software/Opera GX Stable")),
            ],
            vec![roaming("Mozilla/Firefox/Profiles")],
        )
    } else {
        let home = |p: &str| env("HOME").map(|d| d.join(p));
        (
            vec![
                ("Google Chrome", home(".config/google-chrome")),
                ("Microsoft Edge", home(".config/microsoft-edge")),
                ("Brave", home(".config/BraveSoftware/Brave-Browser")),
                ("Vivaldi", home(".config/vivaldi")),
                ("Chromium", home(".config/chromium")),
                ("Opera", home(".config/opera")),
            ],
            vec![home(".mozilla/firefox")],
        )
    };
    let mut out = Vec::new();
    for (browser, dir) in chromium {
        let Some(dir) = dir else { continue };
        let subs = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path());
        let mut profiles: Vec<PathBuf> =
            subs.chain(std::iter::once(dir.clone())).filter(|p| p.join("History").is_file()).collect();
        profiles.sort();
        for path in profiles {
            let profile = profile_name(&path).unwrap_or_else(|| "Standard".into());
            out.push(Profile { browser: browser.into(), profile, path, firefox: false });
        }
    }
    for dir in firefox.into_iter().flatten() {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            if e.path().join("places.sqlite").is_file() {
                let name = e.file_name().to_string_lossy().into_owned();
                let profile = name.split_once('.').map_or(name.clone(), |(_, n)| n.into());
                out.push(Profile { browser: "Firefox".into(), profile, path: e.path(), firefox: true });
            }
        }
    }
    out
}

fn profile_name(path: &Path) -> Option<String> {
    let prefs: Value = serde_json::from_slice(&std::fs::read(path.join("Preferences")).ok()?).ok()?;
    Some(prefs.get("profile")?.get("name")?.as_str()?.to_string())
}

/// Liest Verlauf und Lesezeichen eines erkannten Profils. Arbeitet auf einer Kopie, weil der
/// andere Browser seine Datenbank im laufenden Betrieb sperrt.
pub fn read_profile(p: &Profile) -> Result<Found, String> {
    let mut found = Found::default();
    let db = p.path.join(if p.firefox { "places.sqlite" } else { "History" });
    let tmp = TempFile::new()?;
    std::fs::copy(&db, &tmp.0).map_err(|e| format!("{}: {e}", db.display()))?;
    let side = |p: &Path| {
        let mut s = p.as_os_str().to_owned();
        s.push("-wal");
        PathBuf::from(s)
    };
    let _ = std::fs::copy(side(&db), side(&tmp.0));
    found.extend(parse_sqlite(&tmp.0)?);
    if !p.firefox {
        for file in ["Bookmarks", "AccountBookmarks"] {
            if let Ok(data) = std::fs::read(p.path.join(file)) {
                found.extend(parse(&data).unwrap_or_default());
            }
        }
    }
    Ok(found)
}
