//! Anmeldungen behalten: Servo schreibt seine Cookies nur beim Beenden. Hier liegt eine laufende
//! Sicherung für den Fall eines Absturzes, und einmalig die Übernahme aus dem Profil der
//! bisherigen Ausgabe (WebView2), damit sich niemand neu anmelden muss.

use cookie::time::OffsetDateTime;
use cookie::{Cookie, SameSite};
use serde_json::{json, Value};
use servo::{CookieSource, SiteDataManager};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use url::Url;

const EVERY: Duration = Duration::from_secs(20);

pub struct Keeper {
    dir: PathBuf,
    /// Seit der letzten Sicherung besuchte Adressen.
    seen: RefCell<HashSet<String>>,
    saved: RefCell<BTreeMap<String, Vec<String>>>,
    last: RefCell<Instant>,
}

impl Keeper {
    pub fn new(dir: &Path) -> Keeper {
        Keeper { dir: dir.into(), seen: RefCell::default(), saved: RefCell::default(), last: RefCell::new(Instant::now()) }
    }

    fn backup(&self) -> PathBuf {
        self.dir.join("cookies-sicherung.json")
    }

    /// Bleibt liegen, wenn Oxide nicht sauber beendet wurde.
    fn mark(&self) -> PathBuf {
        self.dir.join("laeuft")
    }

    pub fn start(&self, data: &SiteDataManager) {
        let first = !self.dir.join("cookie_jar.json").exists() && !self.backup().exists();
        if first {
            let old = self.dir.with_file_name("web");
            for (url, cookie) in migrate(&old).unwrap_or_default() {
                data.set_cookie_for_url(url, cookie, None);
            }
        } else if self.mark().exists() {
            let old = fs::read(self.backup()).ok().and_then(|b| serde_json::from_slice(&b).ok());
            let old: BTreeMap<String, Vec<String>> = old.unwrap_or_default();
            for (url, cookies) in &old {
                let Ok(url) = Url::parse(url) else { continue };
                for c in cookies.iter().filter_map(|c| Cookie::parse(c.clone()).ok()) {
                    data.set_cookie_for_url(url.clone(), c, None);
                }
            }
            *self.saved.borrow_mut() = old;
        }
        let _ = fs::write(self.mark(), "");
    }

    /// Nach dem sauberen Ende steht alles in Servos eigener Datei.
    pub fn done(dir: &Path) {
        let _ = fs::remove_file(dir.join("laeuft"));
        let _ = fs::remove_file(dir.join("cookies-sicherung.json"));
    }

    pub fn visit(&self, url: &Url) {
        if let Ok(root) = url.join("/") {
            self.seen.borrow_mut().insert(root.into());
        }
    }

    pub fn save(&self, data: &SiteDataManager) {
        if self.last.borrow().elapsed() < EVERY || self.seen.borrow().is_empty() {
            return;
        }
        *self.last.borrow_mut() = Instant::now();
        let mut saved = self.saved.borrow_mut();
        for root in self.seen.borrow_mut().drain() {
            let Ok(url) = Url::parse(&root) else { continue };
            let cookies = data.cookies_for_url(url, CookieSource::HTTP);
            // Reine Sitzungscookies enden wie gewohnt mit dem Browser.
            let keep = cookies.iter().filter(|c| c.expires_datetime().is_some() || c.max_age().is_some()).map(|c| c.to_string()).collect();
            saved.insert(root, keep);
        }
        let (text, path) = (json!(*saved).to_string(), self.backup());
        std::thread::spawn(move || {
            let part = path.with_extension("teil");
            if fs::write(&part, text).is_ok() {
                let _ = fs::rename(part, path);
            }
        });
    }
}

type Found = Vec<(Url, Cookie<'static>)>;

/// Eine Zeile der Cookie-Tabelle von Chromium.
struct Row {
    host: String,
    name: String,
    value: String,
    path: String,
    /// Mikrosekunden seit 1601.
    expires: i64,
    secure: bool,
    http_only: bool,
    same_site: i64,
}

fn convert(r: Row) -> Option<(Url, Cookie<'static>)> {
    let scheme = if r.secure { "https" } else { "http" };
    let url = Url::parse(&format!("{scheme}://{}{}", r.host.trim_start_matches('.'), r.path)).ok()?;
    let expires = OffsetDateTime::from_unix_timestamp(r.expires / 1_000_000 - 11_644_473_600).ok()?;
    let mut c = Cookie::build((r.name, r.value)).path(r.path).secure(r.secure).http_only(r.http_only).expires(expires);
    if r.host.starts_with('.') {
        c = c.domain(r.host.trim_start_matches('.').to_string());
    }
    c = match r.same_site {
        0 if r.secure => c.same_site(SameSite::None),
        1 => c.same_site(SameSite::Lax),
        2 => c.same_site(SameSite::Strict),
        _ => c,
    };
    Some((url, c.build()))
}

fn migrate(profile: &Path) -> Option<Found> {
    let root = profile.join("EBWebView");
    let key = master_key(&root.join("Local State"))?;
    // Auf einer Kopie arbeiten; das alte Profil bleibt unverändert.
    let copy = std::env::temp_dir().join(format!("oxide-cookies-{}", std::process::id()));
    fs::copy(root.join("Default").join("Network").join("Cookies"), &copy).ok()?;
    let rows = read(&copy, &key);
    let _ = fs::remove_file(&copy);
    Some(rows.ok()?.into_iter().filter_map(convert).collect())
}

fn read(db: &Path, key: &[u8]) -> rusqlite::Result<Vec<Row>> {
    let db = rusqlite::Connection::open(db)?;
    // Ab Schema 24 steht vor dem Wert der Hash der Domain.
    let schema: i64 = db.query_row("select value from meta where key='version'", [], |r| r.get::<_, String>(0)).ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    let mut q = db.prepare("select host_key,name,encrypted_value,path,expires_utc,is_secure,is_httponly,samesite,value from cookies where has_expires=1")?;
    let rows = q.query_map([], |r| {
        let sealed: Vec<u8> = r.get(2)?;
        let value = if sealed.is_empty() { Some(r.get::<_, String>(8)?) } else { open(&sealed, key, schema >= 24) };
        Ok(value.map(|value| Row {
            host: r.get(0).unwrap_or_default(),
            name: r.get(1).unwrap_or_default(),
            value,
            path: r.get(3).unwrap_or_default(),
            expires: r.get(4).unwrap_or_default(),
            secure: r.get(5).unwrap_or_default(),
            http_only: r.get(6).unwrap_or_default(),
            same_site: r.get(7).unwrap_or(-1),
        }))
    })?;
    Ok(rows.filter_map(|r| r.ok().flatten()).collect())
}

/// AES-256-GCM, wie Chromium es unter Windows ablegt: `v10`, 12 Byte Nonce, Daten, Prüfsumme.
fn open(sealed: &[u8], key: &[u8], hashed: bool) -> Option<String> {
    use aes_gcm::{aead::Aead, Aes256Gcm, KeyInit};
    let body = sealed.strip_prefix(b"v10").filter(|b| b.len() > 28)?;
    let plain = Aes256Gcm::new_from_slice(key).ok()?.decrypt(body[..12].into(), &body[12..]).ok()?;
    String::from_utf8(plain.get(if hashed { 32 } else { 0 }..)?.to_vec()).ok()
}

#[cfg(windows)]
fn master_key(state: &Path) -> Option<Vec<u8>> {
    use base64::prelude::{Engine, BASE64_STANDARD};
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Cryptography::{CryptUnprotectData, CRYPT_INTEGER_BLOB};
    let state: Value = serde_json::from_slice(&fs::read(state).ok()?).ok()?;
    let mut sealed = BASE64_STANDARD.decode(state["os_crypt"]["encrypted_key"].as_str()?).ok()?.strip_prefix(b"DPAPI")?.to_vec();
    let input = CRYPT_INTEGER_BLOB { cbData: sealed.len() as u32, pbData: sealed.as_mut_ptr() };
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptUnprotectData(&input, None, None, None, None, 0, &mut out).ok()?;
        let key = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(out.pbData.cast())));
        Some(key)
    }
}

#[cfg(not(windows))]
fn master_key(_: &Path) -> Option<Vec<u8>> {
    None::<Value>.map(|_| Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_chromium_cookies() {
        use aes_gcm::{aead::Aead, Aes256Gcm, KeyInit};
        let key = [7u8; 32];
        let mut plain = vec![1u8; 32];
        plain.extend(b"geheim");
        let mut sealed = b"v10".to_vec();
        sealed.extend([3u8; 12]);
        sealed.extend(Aes256Gcm::new_from_slice(&key).unwrap().encrypt((&[3u8; 12]).into(), &plain[..]).unwrap());
        assert_eq!(open(&sealed, &key, true).as_deref(), Some("geheim"));
        assert_eq!(open(&sealed, &[8u8; 32], true), None);

        let row = Row { host: ".beispiel.de".into(), name: "sid".into(), value: "x".into(), path: "/".into(), expires: 13_500_000_000_000_000, secure: true, http_only: true, same_site: 0 };
        let (url, c) = convert(row).unwrap();
        assert_eq!(url.as_str(), "https://beispiel.de/");
        assert_eq!((c.domain(), c.http_only(), c.same_site()), (Some("beispiel.de"), Some(true), Some(SameSite::None)));
        assert_eq!(c.expires_datetime().unwrap().year(), 2028);
    }
}
