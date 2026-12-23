//! Übernahme von Daten aus anderen Browsern und Passwortmanagern.
//!
//! Dateien: Passwort-CSV (Chrome, Edge, Brave, Opera, Vivaldi, Firefox, Safari, Bitwarden, 1Password,
//! LastPass, KeePass …), Bitwarden-JSON, Lesezeichen-HTML, Google-Takeout (JSON oder ZIP),
//! Safari-Export (ZIP), Chromium-`Bookmarks`/`History`, Firefox-Lesezeichensicherung (JSON) und
//! `places.sqlite`.
//! Am Desktop zusätzlich direkt aus den installierten Browserprofilen.

use crate::store::{Bookmark, Visit};
use crate::vault::Login;
use rusqlite::Connection;
use serde::de::{Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::borrow::Cow;
use std::collections::HashMap;
use std::fs::File;
use std::io::{Cursor, Read, Seek};
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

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

/// Obergrenzen für eine Datei bzw. alle gelesenen Dateien eines Archivs: schützt vor Zip-Bomben
/// und davor, dass Android die App wegen Speichermangels beendet.
const MAX_FILE: u64 = 256 * 1024 * 1024;
const MAX_TOTAL: u64 = 2 * MAX_FILE;

const ZIP: &[u8] = b"PK\x03\x04";

fn unknown(_: impl std::fmt::Display) -> String {
    "unknown_format".into()
}

fn read_limited(from: impl Read, limit: u64) -> Result<Vec<u8>, String> {
    let mut buf = Vec::new();
    from.take(limit + 1).read_to_end(&mut buf).map_err(|e| e.to_string())?;
    if buf.len() as u64 > limit { Err("file_too_large".into()) } else { Ok(buf) }
}

/// Wie [`parse`], lädt ein ZIP aber nicht ganz in den Speicher (Takeout kann viele GB haben).
pub fn parse_file(file: &mut File) -> Result<Found, String> {
    let mut head = Vec::new();
    // Ein Datenstrom (etwa aus der Cloud) lässt sich nicht zurückspulen; dann alles einlesen.
    if file.stream_position().is_ok() {
        file.take(4).read_to_end(&mut head).map_err(|e| e.to_string())?;
        file.rewind().map_err(|e| e.to_string())?;
    }
    if head == ZIP {
        return parse_zip(file);
    }
    parse(&Zeroizing::new(read_limited(file, MAX_FILE)?))
}

pub fn parse(data: &[u8]) -> Result<Found, String> {
    if data.starts_with(ZIP) {
        return parse_zip(Cursor::new(data));
    }
    if data.starts_with(b"SQLite format 3\0") {
        return parse_sqlite(&memory_db(data).map_err(unknown)?).map_err(unknown);
    }
    parse_text(data)
}

fn parse_text(data: &[u8]) -> Result<Found, String> {
    let text = decode(data);
    let text = text.trim_start_matches('\u{feff}').trim_start();
    if text.starts_with('{') || text.starts_with('[') {
        return parse_json(text);
    }
    if text.starts_with('<') {
        // Beliebige Webseiten (etwa „Meine Aktivitäten“ aus Takeout) sind keine Lesezeichen.
        if !["NETSCAPE-Bookmark", "<DT>", "<dt>"].iter().any(|m| text.contains(m)) {
            return Err("unknown_format".into());
        }
        return Ok(Found { bookmarks: parse_bookmark_html(text), ..Default::default() });
    }
    parse_csv(text)
}

/// UTF-8, UTF-16 (mit oder ohne BOM) oder, wie ältere Windows-Programme, Windows-1252.
fn decode(data: &[u8]) -> Cow<'_, str> {
    let utf16 = |unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = data.chunks_exact(2).map(|c| unit([c[0], c[1]])).collect();
        Cow::Owned(String::from_utf16_lossy(&units))
    };
    match data {
        [0xff, 0xfe, ..] | [1..=255, 0, 1..=255, 0, ..] => return utf16(u16::from_le_bytes),
        [0xfe, 0xff, ..] | [0, 1..=255, 0, 1..=255, ..] => return utf16(u16::from_be_bytes),
        _ => {}
    }
    const HIGH: &str = "€\u{81}‚ƒ„…†‡ˆ‰Š‹Œ\u{8d}Ž\u{8f}\u{90}‘’“”•–—˜™š›œ\u{9d}žŸ";
    std::str::from_utf8(data).map(Cow::Borrowed).unwrap_or_else(|_| {
        let high: Vec<char> = HIGH.chars().collect();
        data.iter().map(|&b| if (0x80..0xa0).contains(&b) { high[b as usize - 0x80] } else { b as char }).collect()
    })
}

/// Direkt aus dem Speicher statt über eine temporäre Datei, die auf Android womöglich nicht
/// angelegt werden kann und den Verlauf im Klartext auf den Datenträger schriebe.
fn memory_db(data: &[u8]) -> rusqlite::Result<Connection> {
    let mut db = Connection::open_in_memory()?;
    // Bytes 18/19 = 2 heißt WAL; das gibt es im Speicher nicht. Ohne WAL-Datei ist 1 gleichwertig.
    let mode: &[u8] = &[1, 1];
    let rest = data.get(20..).unwrap_or_default();
    db.deserialize_read_exact("main", data[..data.len().min(18)].chain(mode).chain(rest), data.len().max(20), true)?;
    Ok(db)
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

fn parse_zip(source: impl Read + Seek) -> Result<Found, String> {
    let mut zip = zip::ZipArchive::new(source).map_err(unknown)?;
    let mut found = Found::default();
    let mut left = MAX_TOTAL;
    for i in 0..zip.len() {
        let Ok(entry) = zip.by_index(i) else { continue };
        let name = entry.name().to_ascii_lowercase();
        // Takeout enthält oft Gigabytes fremder Daten; nur Browserdateien lesen. Die Dateinamen
        // selbst sind übersetzt („Verlauf.json“, „Lesezeichen.html“), der Ordner „Chrome“ nicht.
        let file = name.rsplit('/').next().unwrap_or("");
        let relevant = (name.contains("chrome") || !name.contains('/') || name.contains("safari"))
            && [".json", ".csv", ".html"].iter().any(|e| file.ends_with(e));
        if !relevant || file == "archive_browser.html" {
            continue;
        }
        let buf = match read_limited(entry, MAX_FILE.min(left)) {
            Ok(b) => Zeroizing::new(b),
            Err(e) if e == "file_too_large" => return Err(e),
            Err(_) => continue,
        };
        left -= buf.len() as u64;
        // Nicht `parse`: Ein Archiv, das sich selbst enthält, liefe sonst endlos.
        if let Ok(f) = parse_text(&buf) {
            found.extend(f);
        }
    }
    Ok(found)
}

// --- Passwörter -------------------------------------------------------------------------------

fn parse_csv(text: &str) -> Result<Found, String> {
    let first = text.lines().next().unwrap_or("");
    let delimiter = *b";\t,".iter().max_by_key(|&&d| first.matches(d as char).count()).expect("nicht leer");
    let mut builder = csv::ReaderBuilder::new();
    builder.delimiter(delimiter).flexible(true);
    if first.contains("\"Login Name\"") {
        // KeePass schreibt \" und \\ statt "".
        builder.double_quote(false).escape(Some(b'\\'));
    }
    let mut reader = builder.from_reader(text.as_bytes());
    let headers: Vec<String> =
        reader.headers().map_err(unknown)?.iter().map(|h| h.trim().to_lowercase()).collect();
    let col = |names: &[&str]| names.iter().find_map(|n| headers.iter().position(|h| h == n));
    let url = col(&["url", "login_uri", "website", "web site", "login url", "uri", "hostname", "adresse"]);
    let user = col(&["username", "login_username", "user name", "login", "login name", "benutzername"]);
    let email = col(&["email", "e-mail"]);
    let pass = col(&["password", "login_password", "passwort", "kennwort", "pwd"]);
    let title = col(&["name", "title", "account", "titel"]);
    let note = col(&["note", "notes", "extra", "comments", "notizen", "notesplain"]);
    let otp = col(&["otpauth", "totp", "login_totp", "otpsecret", "one-time password"]);
    // Nur Bitwarden trennt mehrere Adressen mit Komma; sonst gehört es zur Adresse.
    let many = headers.iter().any(|h| h == "login_uri");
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
        let mut address = get(url);
        if many {
            address.truncate(address.find(',').unwrap_or(address.len()));
        }
        let username = Some(get(user)).filter(|u| !u.is_empty()).unwrap_or_else(|| get(email));
        found.logins.extend(login(address, username, password, get(title), get(note), &get(otp)));
    }
    Ok(found)
}

fn login(mut url: String, user: String, password: String, title: String, note: String, otp: &str) -> Option<Login> {
    // Firefox legt hier auch die eigenen Synchronisationsdaten ab.
    if url.starts_with("chrome://") {
        return None;
    }
    if !url.is_empty() && !url.contains("://") {
        url = format!("https://{url}");
    }
    let mut l = Login::new(url, user, password);
    l.title = title;
    if l.title.is_empty() && l.url.starts_with("android://") {
        l.title = crate::vault::host(&l.url).unwrap_or_default();
    }
    l.note = note;
    if !otp.is_empty() {
        // Einmalcodes erzeugt der Tresor nicht; das Geheimnis soll beim Umzug trotzdem nicht verloren gehen.
        l.note = format!("{}\nOTP: {otp}", l.note).trim_start().into();
    }
    Some(l)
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

fn parse_json(text: &str) -> Result<Found, String> {
    let mut found = Found::default();
    // Verläufe können Hunderte MB groß sein, deshalb ohne den Umweg über `Value`.
    if text.contains("\"time_usec\"") {
        let mut visits = Visits::default();
        serde_json::Deserializer::from_str(text).deserialize_any(&mut visits).map_err(unknown)?;
        found.history = visits.0.into_values().collect();
    } else {
        let v: Value = serde_json::from_str(text).map_err(unknown)?;
        // Chromium: {"roots":{…}}, Firefox: {"guid":"root________","children":[…]}
        for root in v.get("roots").and_then(Value::as_object).into_iter().flat_map(|r| r.values()) {
            bookmark_tree(root, &mut Vec::new(), true, &mut found.bookmarks);
        }
        if v.get("guid").and_then(Value::as_str) == Some("root________") {
            for root in v.get("children").and_then(Value::as_array).into_iter().flatten() {
                bookmark_tree(root, &mut Vec::new(), true, &mut found.bookmarks);
            }
        }
        bitwarden(&v, &mut found.logins);
    }
    if found.is_empty() {
        return Err("unknown_format".into());
    }
    Ok(found)
}

/// Sammelt Besuche aus {"Browser History":[{title,url,time_usec}]} (Takeout, ein Eintrag je
/// Besuch) und {"history":[{url,title,time_usec,visit_count}]} (Safari), je Adresse zusammengefasst.
#[derive(Default)]
struct Visits(HashMap<String, Visit>);

#[derive(Deserialize)]
struct Entry {
    url: Option<String>,
    title: Option<String>,
    time_usec: Option<i64>,
    visit_count: Option<i64>,
    page_transition: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Lenient {
    Entry(Entry),
    Other(IgnoredAny),
}

impl<'de> Visitor<'de> for &mut Visits {
    type Value = ();

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("Verlauf")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        while map.next_key::<IgnoredAny>()?.is_some() {
            map.next_value_seed(&mut *self)?;
        }
        Ok(())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        while let Some(item) = seq.next_element::<Lenient>()? {
            let Lenient::Entry(Entry { url: Some(url), title, time_usec: Some(usec), visit_count, page_transition }) = item
            else {
                continue;
            };
            // Werbe- und Einbettungsrahmen hat niemand bewusst besucht.
            if page_transition.is_some_and(|t| t.contains("SUBFRAME")) {
                continue;
            }
            let title = title.unwrap_or_default();
            let v = self.0.entry(url).or_insert_with_key(|url| Visit { url: url.clone(), title: String::new(), last: 0, visits: 0 });
            v.visits = v.visits.saturating_add(visit_count.unwrap_or(1).max(1));
            if !title.is_empty() && (v.title.is_empty() || usec / 1000 >= v.last) {
                v.title = title;
            }
            v.last = v.last.max(usec / 1000);
        }
        Ok(())
    }

    fn visit_bool<E>(self, _: bool) -> Result<(), E> {
        Ok(())
    }
    fn visit_i64<E>(self, _: i64) -> Result<(), E> {
        Ok(())
    }
    fn visit_u64<E>(self, _: u64) -> Result<(), E> {
        Ok(())
    }
    fn visit_f64<E>(self, _: f64) -> Result<(), E> {
        Ok(())
    }
    fn visit_str<E>(self, _: &str) -> Result<(), E> {
        Ok(())
    }
    fn visit_unit<E>(self) -> Result<(), E> {
        Ok(())
    }
}

impl<'de> serde::de::DeserializeSeed<'de> for &mut Visits {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        d.deserialize_any(self)
    }
}

fn bookmark_tree(node: &Value, path: &mut Vec<String>, root: bool, out: &mut Vec<Bookmark>) {
    let text = |keys: [&str; 2]| keys.iter().find_map(|k| node.get(k)?.as_str());
    let name = text(["name", "title"]).unwrap_or("").to_string();
    if let Some(url) = text(["url", "uri"]) {
        out.push(Bookmark { url: url.into(), title: name, folder: join(path) });
    } else if let Some(children) = node.get("children").and_then(Value::as_array) {
        if text(["guid", "guid"]) == Some("tags________") {
            return;
        }
        path.push(if root { String::new() } else { name });
        for c in children {
            bookmark_tree(c, path, false, out);
        }
        path.pop();
    }
}

fn bitwarden(v: &Value, out: &mut Vec<Login>) {
    for item in v.get("items").and_then(Value::as_array).into_iter().flatten() {
        let Some(l) = item.get("login") else { continue };
        let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let password = text(l, "password");
        if password.is_empty() {
            continue;
        }
        let url = l.get("uris").and_then(|u| u.get(0)).map(|u| text(u, "uri")).unwrap_or_default();
        out.extend(login(url, text(l, "username"), password, text(item, "name"), text(item, "notes"), &text(l, "totp")));
    }
}

// --- SQLite ------------------------------------------------------------------------------------------

/// Chromium zählt Mikrosekunden seit 1601.
const WEBKIT_EPOCH_MS: i64 = 11_644_473_600_000;

fn parse_sqlite(db: &Connection) -> Result<Found, String> {
    let e = |e: rusqlite::Error| e.to_string();
    // Das Schema stammt aus einer fremden Datei.
    db.execute_batch("PRAGMA trusted_schema=OFF").map_err(e)?;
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
            .prepare("SELECT url,title,last_visit_date/1000,visit_count FROM moz_places WHERE visit_count>0 AND hidden=0")
            .map_err(e)?;
        found.history = q.query_map([], visit).map_err(e)?.flatten().collect();
        let mut q = db
            .prepare("SELECT id,parent,COALESCE(title,''),COALESCE(guid,'') FROM moz_bookmarks WHERE type=2")
            .map_err(e)?;
        let folders: HashMap<i64, (i64, String, String)> = q
            .query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?, r.get(3)?))))
            .map_err(e)?
            .flatten()
            .collect();
        let mut q = db
            .prepare(
                "SELECT p.url, COALESCE(b.title,p.title,''), b.parent FROM moz_bookmarks b
                 JOIN moz_places p ON p.id=b.fk WHERE b.type=1 AND p.url LIKE 'http%' ORDER BY b.parent, b.position",
            )
            .map_err(e)?;
        let rows = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)?))).map_err(e)?;
        for (url, title, mut parent) in rows.flatten() {
            let mut path = Vec::new();
            // Die Wurzelordner („menu________“ usw.) und alles darüber sind keine Nutzerordner.
            let root = loop {
                match folders.get(&parent) {
                    Some((up, name, guid)) if !guid.ends_with("________") && path.len() < 64 => {
                        path.insert(0, name.clone());
                        parent = *up;
                    }
                    Some((_, _, guid)) => break guid.as_str(),
                    None => break "",
                }
            };
            // Schlagwörter verweisen als eigene „Ordner“ noch einmal auf dieselben Seiten.
            if root != "tags________" {
                found.bookmarks.push(Bookmark { url, title, folder: join(&path) });
            }
        }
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
    found.extend(parse_sqlite(&Connection::open(&tmp.0).map_err(|e| e.to_string())?)?);
    if !p.firefox {
        for file in ["Bookmarks", "AccountBookmarks"] {
            if let Ok(data) = std::fs::read(p.path.join(file)) {
                found.extend(parse(&data).unwrap_or_default());
            }
        }
    }
    Ok(found)
}
