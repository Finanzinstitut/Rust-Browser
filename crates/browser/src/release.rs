//! Sucht neue Versionen in den GitHub-Releases und lädt sie herunter.

use crate::version::number;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::time::Duration;

const LIST: &str = "https://api.github.com/repos/Finanzinstitut/Rust-Browser/releases?per_page=40";
const DOWNLOADS: &str = "https://github.com/Finanzinstitut/Rust-Browser/releases/download/";
const FILE: &str = "Oxide-Pur.exe";
/// Oxide Pur hat eigene Versionsnummern und eigene Marken neben denen des bisherigen Oxide.
const TAG: &str = "pur-v";

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    pub notes: String,
    url: String,
    sha256: String,
    size: u64,
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn agent(limit: u64) -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(limit))).user_agent("Oxide").build().into()
}

/// Sucht die neueste Version in der Liste von GitHub; `None`, wenn es nichts Neueres gibt.
fn newest(list: &Value, current: &str, downloads: &str) -> Option<Release> {
    let all = list.as_array()?.iter().filter(|r| r["draft"] != true && r["prerelease"] != true);
    all.filter_map(|r| parse(r, current, downloads)).max_by_key(|r| number(&r.version))
}

fn parse(body: &Value, current: &str, downloads: &str) -> Option<Release> {
    let version = body["tag_name"].as_str()?.strip_prefix(TAG)?.to_string();
    let asset = body["assets"].as_array()?.iter().find(|a| a["name"] == FILE)?;
    let url = asset["browser_download_url"].as_str().filter(|u| u.starts_with(downloads))?;
    // Ohne Prüfsumme wird nichts angeboten.
    let sha256 = asset["digest"].as_str()?.strip_prefix("sha256:").filter(|d| d.len() == 64)?;
    (number(&version) > number(current)).then(|| Release {
        version,
        notes: body["body"].as_str().unwrap_or("").trim().chars().take(600).collect(),
        url: url.into(),
        sha256: sha256.to_ascii_lowercase(),
        size: asset["size"].as_u64().unwrap_or(0),
    })
}

pub fn check() -> Result<Option<Release>, String> {
    // Nur für Tests: andere Quelle, z. B. ein Server auf diesem Rechner.
    let test = std::env::var("OXIDE_UPDATE_URL").ok();
    let (latest, downloads) = test.as_deref().map_or((LIST, DOWNLOADS), |t| (t, "http://127.0.0.1"));
    match agent(20).get(latest).call() {
        Ok(mut r) => Ok(newest(&r.body_mut().read_json().map_err(err)?, env!("CARGO_PKG_VERSION"), downloads)),
        // Noch nichts veröffentlicht.
        Err(ureq::Error::StatusCode(404)) => Ok(None),
        Err(e) => Err(err(e)),
    }
}

/// Lädt die Datei vollständig und prüft sie, bevor irgendetwas davon ausgeführt werden kann.
pub fn download(release: &Release, mut progress: impl FnMut(u64)) -> Result<Vec<u8>, String> {
    const MAX: u64 = 400_000_000;
    let mut response = agent(900).get(&release.url).call().map_err(err)?;
    let mut reader = response.body_mut().with_config().limit(MAX).reader();
    let mut data = Vec::with_capacity(release.size.min(MAX) as usize);
    let (mut buffer, mut shown) = (vec![0u8; 1 << 16], 0);
    loop {
        let n = reader.read(&mut buffer).map_err(err)?;
        if n == 0 {
            break;
        }
        data.extend_from_slice(&buffer[..n]);
        let percent = (data.len() as u64 * 100).checked_div(release.size).unwrap_or(0).min(100);
        if percent != shown {
            shown = percent;
            progress(percent);
        }
    }
    let sum: String = Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect();
    if sum != release.sha256 {
        return Err("Die geladene Datei ist beschädigt. Bitte versuch es noch einmal.".into());
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn answer(tag: &str, url: &str, digest: Value) -> Value {
        json!({"tag_name": tag, "body": " Neu ", "assets": [{"name": FILE, "size": 3, "browser_download_url": url, "digest": digest}]})
    }

    #[test]
    fn offers_only_newer_and_safe_files() {
        let (good, sum) = (format!("{DOWNLOADS}pur-v0.10.0/Oxide-Pur.exe"), json!(format!("sha256:{}", "a".repeat(64))));
        let find = |b: &Value, now: &str| parse(b, now, DOWNLOADS);
        let new = find(&answer("pur-v0.10.0", &good, sum.clone()), "0.9.3").unwrap();
        assert_eq!((new.version.as_str(), new.notes.as_str()), ("0.10.0", "Neu"));
        assert!(find(&answer("pur-v0.10.0", &good, sum.clone()), "0.10.0").is_none());
        assert!(find(&answer("pur-v0.10.0", &good, sum.clone()), "1.0.0").is_none());
        assert!(find(&answer("pur-v0.10.0", "https://example.com/Oxide-Pur.exe", sum.clone()), "0.1.0").is_none());
        assert!(find(&answer("pur-v0.10.0", &good, Value::Null), "0.1.0").is_none());
        let old = answer("v9.0.0", &good, sum.clone());
        assert!(find(&old, "0.1.0").is_none());
        let list = json!([old, answer("pur-v0.2.0", &good, sum.clone()), answer("pur-v0.10.0", &good, sum)]);
        assert_eq!(newest(&list, "0.1.0", DOWNLOADS).unwrap().version, "0.10.0");
        assert!(newest(&json!({"message": "Not Found"}), "0.1.0", DOWNLOADS).is_none());
    }

    #[test]
    fn rejects_a_changed_file() {
        use std::io::Write;
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/Oxide.exe", server.local_addr().unwrap());
        std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut s, _) = server.accept().unwrap();
                let _ = s.read(&mut [0; 2048]);
                s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc").unwrap();
            }
        });
        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let mut r = Release { version: "9".into(), notes: String::new(), url, sha256: abc.into(), size: 3 };
        let mut last = 0;
        assert_eq!(download(&r, |p| last = p).unwrap(), b"abc");
        assert_eq!(last, 100);
        r.sha256 = "0".repeat(64);
        assert!(download(&r, |_| {}).is_err());
    }
}
