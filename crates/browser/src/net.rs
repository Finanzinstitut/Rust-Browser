//! Holt Dateien aus dem Netz: Werbeblocker, Cookies, Weiterleitungen und ein kleiner Zwischenspeicher.

use crate::jar::{self, From, Jar};
use oxide_core::adblock::Verdict;
use oxide_core::Core;
use oxide_engine::url::Url;
use oxide_engine::web::{Request, Response};
use std::collections::HashMap;
use std::io::Read;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use ureq::http;

pub const AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36 Oxide/1.0";
const MAX: u64 = 96 << 20;

struct Saved {
    response: Response,
    until: Instant,
    used: Instant,
}

#[derive(Default)]
struct Store {
    map: HashMap<String, Saved>,
    size: usize,
}

/// Begrenzt, wie viele Anfragen gleichzeitig laufen.
struct Gate(Mutex<usize>, Condvar);

pub struct Net {
    agent: ureq::Agent,
    pub jar: Jar,
    pub core: Arc<Core>,
    cache: Mutex<Store>,
    gate: Gate,
}

/// Aufnahme echter Seiten für die Fehlersuche; nur das Prüfprogramm setzt sie. `true`: abspielen statt laden
pub static TAPE: std::sync::OnceLock<(std::path::PathBuf, bool)> = std::sync::OnceLock::new();

fn tape(url: &str, whole: bool) -> String {
    let url = url.split('#').next().unwrap_or("");
    let url = if whole { url } else { url.split('?').next().unwrap_or("") };
    use sha2::Digest;
    sha2::Sha256::digest(url).iter().take(12).map(|b| format!("{b:02x}")).collect()
}

fn play(dir: &std::path::Path, url: &str) -> Response {
    let read = |n: String| std::fs::read(dir.join(n)).ok();
    let Some(d) = read(tape(url, true)).or_else(|| read(tape(url, false))) else { return failed(url, "nicht aufgenommen") };
    let cut = d.iter().position(|b| *b == b'\n').unwrap_or(d.len());
    let Ok((status, url, headers)) = serde_json::from_slice(&d[..cut]) else { return failed(url, "Aufnahme beschädigt") };
    Response { status, url, headers, body: d[(cut + 1).min(d.len())..].to_vec(), error: None }
}

fn record(dir: &std::path::Path, url: &str, r: &Response) {
    let headers: Vec<_> = r.headers.iter().filter(|h| h.0 != "set-cookie").collect();
    let mut d = serde_json::to_vec(&(r.status, &r.url, headers)).unwrap_or_default();
    d.push(b'\n');
    d.extend(&r.body);
    for n in [tape(url, true), tape(url, false)] {
        let _ = std::fs::write(dir.join(n), &d);
    }
}

/// Seite, für die geladen wird, und ihr Zähler für Blockiertes
pub struct Page {
    pub url: String,
    pub blocked: AtomicU32,
}

fn failed(url: &str, e: impl std::fmt::Display) -> Response {
    Response { url: url.into(), error: Some(e.to_string()), ..Response::default() }
}

/// Verständliche Worte statt technischer Meldungen
pub fn explain(e: &str) -> &'static str {
    let e = e.to_ascii_lowercase();
    if e.contains("dns") || e.contains("resolve") || e.contains("host not found") || e.contains("lookup") {
        "Diese Adresse gibt es nicht, oder du bist gerade nicht mit dem Internet verbunden."
    } else if e.contains("cert") || e.contains("tls") || e.contains("handshake") {
        "Die Verbindung ist nicht sicher: Das Zertifikat der Seite stimmt nicht. Oxide öffnet sie deshalb nicht."
    } else if e.contains("timeout") || e.contains("timed out") {
        "Die Seite antwortet nicht."
    } else if e.contains("refused") {
        "Der Server nimmt keine Verbindung an."
    } else if e.contains("redirect") {
        "Die Seite leitet im Kreis weiter."
    } else if e.contains("blockiert") {
        "Der Werbeblocker hat diese Adresse gesperrt."
    } else {
        "Die Seite konnte nicht geladen werden."
    }
}

impl Net {
    pub fn new(core: Arc<Core>, jar: Jar) -> Net {
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .allow_non_standard_methods(true)
            .max_redirects(0)
            .max_redirects_will_error(false)
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_recv_response(Some(Duration::from_secs(45)))
            .timeout_recv_body(Some(Duration::from_secs(120)))
            .max_idle_connections(60)
            .max_idle_connections_per_host(8)
            .build()
            .into();
        Net { agent, jar, core, cache: Mutex::default(), gate: Gate(Mutex::new(0), Condvar::new()) }
    }

    fn cached(&self, url: &str) -> Option<Response> {
        let mut c = self.cache.lock().ok()?;
        let s = c.map.get_mut(url).filter(|s| s.until > Instant::now())?;
        s.used = Instant::now();
        Some(s.response.clone())
    }

    fn keep(&self, url: &str, r: &Response, kind: &str) {
        let rule = r.header("cache-control").unwrap_or("").to_ascii_lowercase();
        if r.status != 200 || rule.contains("no-store") || rule.contains("no-cache") || r.body.len() > 8 << 20 || !matches!(kind, "script" | "stylesheet" | "image" | "font") {
            return;
        }
        let age = rule.split(',').find_map(|p| p.trim().strip_prefix("max-age=")).and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(120).min(86_400);
        let Ok(mut c) = self.cache.lock() else { return };
        let now = Instant::now();
        if let Some(old) = c.map.insert(url.into(), Saved { response: r.clone(), until: now + Duration::from_secs(age), used: now }) {
            c.size -= old.response.body.len();
        }
        c.size += r.body.len();
        while c.size > 96 << 20 {
            let Some(k) = c.map.iter().min_by_key(|s| s.1.used).map(|s| s.0.clone()) else { break };
            if let Some(s) = c.map.remove(&k) {
                c.size -= s.response.body.len();
            }
        }
    }

    pub fn forget(&self) {
        if let Ok(mut c) = self.cache.lock() {
            *c = Store::default();
        }
    }

    /// Lädt eine Datei; blockiert, läuft also auf einem eigenen Faden.
    pub fn fetch(&self, r: &Request, page: &Page) -> Response {
        if let Ok(mut n) = self.gate.0.lock() {
            while *n >= 24 {
                match self.gate.1.wait(n) {
                    Ok(g) => n = g,
                    Err(_) => return failed(&r.url, "abgebrochen"),
                }
            }
            *n += 1;
        }
        let out = match TAPE.get() {
            Some((dir, true)) => play(dir, &r.url),
            tape => {
                let out = self.follow(r, page);
                if let (Some((dir, _)), None) = (tape, &out.error) {
                    record(dir, &r.url, &out);
                }
                out
            }
        };
        if std::env::var_os("OXIDE_LOG").is_some() && r.kind != "image" {
            eprintln!("Netz {} {} {} {}", r.kind, out.status, out.error.as_deref().unwrap_or("-"), r.url.chars().take(200).collect::<String>());
        }
        if let Ok(mut n) = self.gate.0.lock() {
            *n -= 1;
        }
        self.gate.1.notify_one();
        out
    }

    fn follow(&self, r: &Request, page: &Page) -> Response {
        let Some(mut url) = Url::parse(&r.url) else { return failed(&r.url, "Ungültige Adresse") };
        let top = Url::parse(&page.url).unwrap_or_default();
        let from = Url::parse(&r.referrer).unwrap_or_default();
        let (mut method, mut body) = (r.method.clone(), &r.body[..]);
        let main = r.kind == "document";
        let kind = match r.kind {
            "xhr" => "xmlhttprequest",
            k => k,
        };
        let plain = r.method == "GET" && r.headers.is_empty() && !main && r.kind != "xhr";
        if r.ask_first {
            if let Err(e) = self.ask(r, &url, &from) {
                return failed(&r.url, e);
            }
        }
        for _ in 0..20 {
            if !matches!(url.scheme.as_str(), "http" | "https") {
                return failed(&url.to_string(), "Diese Art von Adresse kann Oxide nicht laden");
            }
            // Sichere Seiten laden nichts Unsicheres nach; der Mensch selbst darf es.
            if !main && from.scheme == "https" && url.scheme == "http" && url.host != "localhost" && url.host != "127.0.0.1" {
                url.scheme = "https".into();
            }
            let address = url.base();
            if !main {
                match self.core.shield.check(&address, &page.url, kind, &method) {
                    Verdict::Allow => {}
                    Verdict::Block => {
                        page.blocked.fetch_add(1, Ordering::Relaxed);
                        return failed(&address, "blockiert");
                    }
                    Verdict::Replace { mime, body } => {
                        page.blocked.fetch_add(1, Ordering::Relaxed);
                        return Response { status: 200, url: address, headers: vec![("content-type".into(), mime.to_string()), ("access-control-allow-origin".into(), "*".into())], body: body.to_vec(), error: None };
                    }
                    Verdict::Rewrite(u) => {
                        if let Some(u) = Url::parse(&u) {
                            url = u;
                        }
                    }
                }
            }
            let address = url.base();
            if plain {
                if let Some(r) = self.cached(&address) {
                    return r;
                }
            }
            let same = url.origin() == from.origin();
            let near = jar::site(&url.host) == jar::site(&if main { &from } else { &top }.host);
            let origin = if main && from.host.is_empty() || near { From::Same } else if main && method == "GET" { From::Link } else { From::Foreign };
            let cookies = main || r.credentials == "include" || (r.credentials != "omit" && same);
            let mut q = http::Request::builder().method(method.as_str()).uri(format!("{}://{}{}", url.scheme, url.place(), url.target())).header("user-agent", AGENT).header("accept-language", "de-DE,de;q=0.9,en-US;q=0.7,en;q=0.6");
            let accept = match r.kind {
                "document" => "text/html,application/xhtml+xml,application/xml;q=0.9,image/png,image/jpeg,*/*;q=0.8",
                "stylesheet" => "text/css,*/*;q=0.1",
                "image" => "image/png,image/svg+xml,image/jpeg,image/gif,image/*;q=0.8,*/*;q=0.5",
                _ => "*/*",
            };
            if !r.headers.iter().any(|h| h.0.eq_ignore_ascii_case("accept")) {
                q = q.header("accept", accept);
            }
            if !from.host.is_empty() && !(from.scheme == "https" && url.scheme == "http") {
                q = q.header("referer", if same { from.base() } else { format!("{}/", from.origin()) });
            }
            if (r.kind == "xhr" && !same && r.mode != "no-cors") || !matches!(method.as_str(), "GET" | "HEAD") {
                q = q.header("origin", if from.host.is_empty() { url.origin() } else { from.origin() });
            }
            q = q.header("sec-fetch-site", if from.host.is_empty() { "none" } else if same { "same-origin" } else if near { "same-site" } else { "cross-site" });
            q = q.header("sec-fetch-mode", if main { "navigate" } else if r.mode.is_empty() { "no-cors" } else { &r.mode });
            q = q.header("sec-fetch-dest", match r.kind { "stylesheet" => "style", "xhr" => "empty", k => k });
            if main {
                q = q.header("upgrade-insecure-requests", "1").header("sec-gpc", "1");
            }
            for (k, v) in &r.headers {
                let low = k.to_ascii_lowercase();
                let own = matches!(low.as_str(), "host" | "cookie" | "origin" | "referer" | "content-length" | "connection" | "transfer-encoding" | "accept-encoding" | "user-agent" | "te" | "trailer" | "upgrade" | "keep-alive" | "expect" | "via" | "dnt" | "date") || low.starts_with("sec-") || low.starts_with("proxy-");
                if !own {
                    q = q.header(k, v);
                }
            }
            if cookies {
                let c = self.jar.get(&url, origin, false);
                if !c.is_empty() {
                    q = q.header("cookie", c);
                }
            }
            let got = if matches!(method.as_str(), "GET" | "HEAD" | "OPTIONS") || (method == "DELETE" && body.is_empty()) { q.body(()).map_err(|e| e.to_string()).and_then(|q| self.agent.run(q).map_err(|e| e.to_string())) } else { q.body(body).map_err(|e| e.to_string()).and_then(|q| self.agent.run(q).map_err(|e| e.to_string())) };
            let mut got = match got {
                Ok(g) => g,
                Err(e) => return failed(&address, e),
            };
            let status = got.status().as_u16();
            let headers: Vec<(String, String)> = got.headers().iter().map(|(k, v)| (k.as_str().to_string(), v.to_str().map_or_else(|_| String::from_utf8_lossy(v.as_bytes()).into_owned(), str::to_string))).collect();
            if cookies {
                for (_, v) in headers.iter().filter(|h| h.0 == "set-cookie") {
                    // Fremde Cookies nur, wenn sie ausdrücklich dafür gedacht sind
                    if origin != From::Foreign || v.to_ascii_lowercase().replace(' ', "").contains("samesite=none") {
                        self.jar.set(&url, v, false);
                    }
                }
            }
            let to = headers.iter().find(|h| h.0 == "location").filter(|_| matches!(status, 301 | 302 | 303 | 307 | 308)).and_then(|h| url.resolve(&h.1));
            if let Some(mut u) = to {
                if u.hash.is_none() {
                    u.hash.clone_from(&url.hash);
                }
                if status == 303 || (matches!(status, 301 | 302) && method == "POST") {
                    method = "GET".into();
                    body = &[];
                }
                url = u;
                continue;
            }
            let mut data = Vec::new();
            if let Err(e) = got.body_mut().with_config().limit(MAX).reader().read_to_end(&mut data) {
                // Abgeschnittene Seiten zeigen, was da ist.
                if data.is_empty() {
                    return failed(&address, e);
                }
            }
            let out = Response { status, url: url.to_string(), headers, body: data, error: None };
            if plain {
                self.keep(&address, &out, r.kind);
            }
            return out;
        }
        failed(&url.to_string(), "redirect")
    }

    /// Fragt vorab, ob ein fremder Rechner diese Anfrage überhaupt will.
    fn ask(&self, r: &Request, url: &Url, from: &Url) -> Result<(), String> {
        let mut names: Vec<String> = r.headers.iter().map(|h| h.0.to_ascii_lowercase()).filter(|h| !matches!(h.as_str(), "accept" | "accept-language" | "content-language")).collect();
        names.sort();
        let mut q = http::Request::builder().method("OPTIONS").uri(url.base()).header("user-agent", AGENT).header("origin", from.origin()).header("access-control-request-method", &r.method);
        if !names.is_empty() {
            q = q.header("access-control-request-headers", names.join(","));
        }
        let got = self.agent.run(q.body(()).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        let get = |n: &str| got.headers().get(n).and_then(|v| v.to_str().ok()).unwrap_or("").to_ascii_lowercase();
        let secret = r.credentials == "include";
        let origin = get("access-control-allow-origin");
        let list = |n: &str| get(n).split(',').map(|s| s.trim().to_string()).collect::<Vec<_>>();
        let (methods, heads) = (list("access-control-allow-methods"), list("access-control-allow-headers"));
        let any = |l: &[String]| !secret && l.iter().any(|x| x == "*");
        let ok = got.status().is_success()
            && (origin == from.origin() || (origin == "*" && !secret))
            && (matches!(r.method.as_str(), "GET" | "HEAD" | "POST") || any(&methods) || methods.contains(&r.method.to_ascii_lowercase()))
            && names.iter().all(|n| heads.contains(n) || (any(&heads) && n != "authorization") || n == "content-type" && r.headers.iter().any(|h| h.0.eq_ignore_ascii_case("content-type") && ["application/x-www-form-urlencoded", "multipart/form-data", "text/plain"].iter().any(|t| h.1.starts_with(t))));
        if ok { Ok(()) } else { Err("CORS".into()) }
    }

    /// Lädt eine Datei in einen Ordner und meldet unterwegs, wie weit sie ist.
    pub fn download(&self, address: &str, name: &str, dir: &std::path::Path, referrer: &str, mut progress: impl FnMut(u64, u64)) -> Result<std::path::PathBuf, String> {
        let mut url = Url::parse(address).filter(|u| matches!(u.scheme.as_str(), "http" | "https")).ok_or("Ungültige Adresse")?;
        for _ in 0..20 {
            let mut q = http::Request::builder().uri(url.base()).header("user-agent", AGENT);
            if !referrer.is_empty() {
                q = q.header("referer", referrer);
            }
            let c = self.jar.get(&url, From::Link, false);
            if !c.is_empty() {
                q = q.header("cookie", c);
            }
            let mut got = self.agent.run(q.body(()).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
            let get = |n: &str| got.headers().get(n).map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned());
            if let Some(u) = get("location").filter(|_| got.status().is_redirection()).and_then(|l| url.resolve(&l)) {
                url = u;
                continue;
            }
            if !got.status().is_success() {
                return Err(format!("Der Server antwortet mit {}", got.status().as_u16()));
            }
            let size = get("content-length").and_then(|l| l.parse().ok()).unwrap_or(0);
            let given = get("content-disposition").and_then(|d| named(&d));
            let name = clean(&given.unwrap_or_else(|| if name.is_empty() { oxide_engine::url::unescape(url.path.rsplit('/').next().unwrap_or("")) } else { name.into() }));
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            let mut file = dir.join(&name);
            let (stem, end) = name.rsplit_once('.').map_or((name.as_str(), String::new()), |(a, b)| (a, format!(".{b}")));
            let mut n = 1;
            while file.exists() {
                file = dir.join(format!("{stem} ({n}){end}"));
                n += 1;
            }
            let part = file.with_extension("teil");
            let mut out = std::fs::File::create(&part).map_err(|e| e.to_string())?;
            let mut reader = got.body_mut().with_config().limit(u64::MAX).reader();
            let (mut buf, mut done) = (vec![0u8; 1 << 16], 0u64);
            loop {
                let n = match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => n,
                    Err(e) => {
                        drop(out);
                        let _ = std::fs::remove_file(&part);
                        return Err(e.to_string());
                    }
                };
                std::io::Write::write_all(&mut out, &buf[..n]).map_err(|e| e.to_string())?;
                done += n as u64;
                progress(done, size);
            }
            drop(out);
            std::fs::rename(&part, &file).map_err(|e| e.to_string())?;
            return Ok(file);
        }
        Err("redirect".into())
    }
}

/// Dateiname aus `Content-Disposition`
fn named(d: &str) -> Option<String> {
    let low = d.to_ascii_lowercase();
    if let Some(i) = low.find("filename*=") {
        let v = d[i + 10..].split(';').next()?.trim().trim_matches('"');
        return v.rsplit("''").next().map(oxide_engine::url::unescape);
    }
    let i = low.find("filename=")?;
    let v = d[i + 9..].trim_start();
    let v = if let Some(q) = v.strip_prefix('"') { q.split('"').next()? } else { v.split(';').next()?.trim() };
    Some(v.to_string())
}

/// Der Server darf keinen Ordner und kein Gerät bestimmen.
fn clean(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or("");
    let s: String = last.chars().filter(|c| !c.is_control() && !"<>:\"|?*".contains(*c)).take(150).collect();
    let s = s.trim().trim_matches('.').to_string();
    let stem = s.split('.').next().unwrap_or("").to_ascii_uppercase();
    if s.is_empty() || matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "COM1" | "LPT1") { format!("Download {s}").trim().to_string() } else { s }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_are_harmless() {
        assert_eq!(clean("../../a\\b/Bericht?.pdf"), "Bericht.pdf");
        assert_eq!(clean("con.txt"), "Download con.txt");
        assert_eq!(clean(".."), "Download");
        assert_eq!(named("attachment; filename=\"a b.zip\"; x=1").as_deref(), Some("a b.zip"));
        assert_eq!(named("attachment; filename=x; filename*=UTF-8''%C3%A4.txt").as_deref(), Some("ä.txt"));
    }
}
