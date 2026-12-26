//! Übernimmt einmalig die Anmeldungen aus dem bisherigen Oxide (WebView2), damit sich niemand neu anmelden muss.
//! Das alte Profil wird nur gelesen.

use crate::jar::Cookie;
use std::fs;
use std::path::Path;

/// Alle Anmeldungen, die seit `since` entstanden sind, und der Zeitpunkt der neuesten. So kommt auch mit, was beim
/// letzten Mal noch nicht in der Datei stand, aber nichts zurück, was hier inzwischen gelöscht wurde.
/// `None`, wenn das Profil gerade gesperrt ist und es später noch einmal versucht werden soll.
pub fn migrate(profile: &Path, since: i64) -> Option<(Vec<Cookie>, i64)> {
    let root = profile.join("EBWebView");
    let state = root.join("Local State");
    if !state.exists() {
        return Some((Vec::new(), since));
    }
    let key = master_key(&state)?;
    let copy = std::env::temp_dir().join(format!("oxide-pur-cookies-{}", std::process::id()));
    fs::copy(root.join("Default").join("Network").join("Cookies"), &copy).ok()?;
    let rows = read(&copy, &key, since);
    let _ = fs::remove_file(&copy);
    rows.ok()
}

fn read(db: &Path, key: &[u8], since: i64) -> rusqlite::Result<(Vec<Cookie>, i64)> {
    let db = rusqlite::Connection::open(db)?;
    // Ab Schema 24 steht vor dem Wert der Hash der Domain.
    let schema: i64 = db.query_row("select value from meta where key='version'", [], |r| r.get::<_, String>(0)).ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    let mut q = db.prepare("select host_key,name,encrypted_value,path,expires_utc,is_secure,is_httponly,samesite,value from cookies where has_expires=1 and creation_utc>?1")?;
    let rows = q.query_map([since], |r| {
        let sealed: Vec<u8> = r.get(2)?;
        let value = if sealed.is_empty() { Some(r.get::<_, String>(8)?) } else { open(&sealed, key, schema >= 24) };
        let host: String = r.get(0).unwrap_or_default();
        Ok(value.map(|value| Cookie {
            name: r.get(1).unwrap_or_default(),
            value,
            only: !host.starts_with('.'),
            domain: host.trim_start_matches('.').into(),
            path: r.get(3).unwrap_or_else(|_| "/".into()),
            // Mikrosekunden seit 1601
            expires: Some(r.get::<_, i64>(4).unwrap_or_default() / 1_000_000 - 11_644_473_600),
            secure: r.get(5).unwrap_or_default(),
            http_only: r.get(6).unwrap_or_default(),
            site: match r.get::<_, i64>(7).unwrap_or(-1) { 0 => 0, 2 => 2, _ => 1 },
        }))
    })?;
    let list = rows.filter_map(|r| r.ok().flatten()).collect();
    let last = db.query_row("select max(creation_utc) from cookies", [], |r| r.get::<_, Option<i64>>(0))?;
    Ok((list, last.unwrap_or(0).max(since)))
}

/// AES-256-GCM, wie Chromium es unter Windows ablegt: `v10`, 12 Byte Nonce, Daten, Prüfsumme.
fn open(sealed: &[u8], key: &[u8], hashed: bool) -> Option<String> {
    use aes_gcm::{aead::Aead, Aes256Gcm, KeyInit};
    let body = sealed.strip_prefix(b"v10").filter(|b| b.len() > 28)?;
    let plain = Aes256Gcm::new_from_slice(key).ok()?.decrypt(body[..12].into(), &body[12..]).ok()?;
    String::from_utf8(plain.get(if hashed { 32 } else { 0 }..)?.to_vec()).ok()
}

fn master_key(state: &Path) -> Option<Vec<u8>> {
    use base64::prelude::{Engine, BASE64_STANDARD};
    let state: serde_json::Value = serde_json::from_slice(&fs::read(state).ok()?).ok()?;
    unseal(BASE64_STANDARD.decode(state["os_crypt"]["encrypted_key"].as_str()?).ok()?.strip_prefix(b"DPAPI")?.to_vec())
}

/// Verschlüsselt mit dem Schlüssel des Windows-Kontos, damit andere Konten und Kopien der Datei nichts lesen können.
#[cfg(windows)]
fn dpapi(data: &[u8], lock: bool) -> Option<Vec<u8>> {
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB};
    let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr().cast_mut() };
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe {
        if lock { CryptProtectData(&input, None, None, None, None, 0, &mut out) } else { CryptUnprotectData(&input, None, None, None, None, 0, &mut out) }.ok()?;
        let plain = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(out.pbData.cast())));
        Some(plain)
    }
}

#[cfg(not(windows))]
fn dpapi(data: &[u8], _: bool) -> Option<Vec<u8>> {
    Some(data.to_vec())
}

pub fn seal(data: &[u8]) -> Option<Vec<u8>> {
    dpapi(data, true)
}

pub fn unseal(data: Vec<u8>) -> Option<Vec<u8>> {
    dpapi(&data, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_chromium_values() {
        use aes_gcm::{aead::Aead, Aes256Gcm, KeyInit};
        let key = [7u8; 32];
        let mut plain = vec![1u8; 32];
        plain.extend(b"geheim");
        let mut sealed = b"v10".to_vec();
        sealed.extend([3u8; 12]);
        sealed.extend(Aes256Gcm::new_from_slice(&key).unwrap().encrypt((&[3u8; 12]).into(), &plain[..]).unwrap());
        assert_eq!(open(&sealed, &key, true).as_deref(), Some("geheim"));
        assert_eq!(open(&sealed, &[8u8; 32], true), None);
    }
}
