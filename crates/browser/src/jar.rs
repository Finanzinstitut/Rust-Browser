//! Cookies: wer sie setzen darf, wohin sie gehen, und wie sie den Neustart überleben.

use oxide_engine::url::Url;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, PartialEq)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    pub domain: String,
    /// Gilt nur für genau diesen Rechner, nicht für seine Unteradressen.
    pub only: bool,
    pub path: String,
    /// Sekunden seit 1970; ohne endet es mit dem Browser.
    pub expires: Option<i64>,
    pub secure: bool,
    pub http_only: bool,
    /// 0 überall, 1 lax, 2 streng
    pub site: u8,
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// Die eigenständige Domain, also „beispiel.co.uk“ zu „www.beispiel.co.uk“
pub fn site(host: &str) -> String {
    if host.parse::<std::net::IpAddr>().is_ok() || !host.contains('.') {
        return host.into();
    }
    psl::domain_str(host).unwrap_or(host).to_string()
}

fn days(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// Liest Zeitangaben wie „Wed, 21 Oct 2026 07:28:00 GMT“ in allen üblichen Schreibweisen.
pub fn date(s: &str) -> Option<i64> {
    const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    let (mut day, mut month, mut year, mut time) = (None, None, None, None);
    for p in s.split([' ', '-', ',']).filter(|p| !p.is_empty()) {
        if p.contains(':') {
            let t: Vec<i64> = p.split(':').filter_map(|n| n.parse().ok()).collect();
            time = (t.len() >= 2).then(|| t[0] * 3600 + t[1] * 60 + t.get(2).unwrap_or(&0));
        } else if let Ok(n) = p.parse::<i64>() {
            if day.is_none() && n <= 31 {
                day = Some(n);
            } else {
                year = Some(if n < 70 { n + 2000 } else if n < 100 { n + 1900 } else { n });
            }
        } else if let Some(m) = p.get(..3).and_then(|p| MONTHS.iter().position(|m| p.eq_ignore_ascii_case(m))) {
            month = Some(m as i64 + 1);
        }
    }
    Some(days(year?, month?, day?) * 86_400 + time.unwrap_or(0))
}

fn covers(domain: &str, host: &str) -> bool {
    host == domain || host.strip_suffix(domain).is_some_and(|h| h.ends_with('.'))
}

impl Cookie {
    /// Liest eine `Set-Cookie`-Zeile; `None`, wenn die Seite dieses Cookie nicht setzen darf.
    pub fn parse(line: &str, url: &Url, script: bool) -> Option<Cookie> {
        let mut parts = line.split(';');
        let first = parts.next()?;
        let (name, value) = first.split_once('=').unwrap_or(("", first));
        let secure = matches!(url.scheme.as_str(), "https" | "wss");
        let dir = url.path.rfind('/').filter(|i| *i > 0).map_or("/", |i| &url.path[..i]);
        let mut c = Cookie { name: name.trim().into(), value: value.trim().into(), domain: url.host.clone(), only: true, path: dir.into(), expires: None, secure: false, http_only: false, site: 1 };
        if (c.name.is_empty() && c.value.is_empty()) || line.len() > 8192 || line.contains(['\r', '\n', '\0']) {
            return None;
        }
        let mut age = None;
        for p in parts {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            let v = v.trim();
            match k.trim().to_ascii_lowercase().as_str() {
                "domain" => {
                    let d = v.trim_start_matches('.').to_ascii_lowercase();
                    if d.is_empty() {
                        continue;
                    }
                    // Niemand darf Cookies für ganze Endungen wie „.de“ oder für Fremde setzen.
                    if !covers(&d, &url.host) || (d != url.host && psl::domain_str(&d).is_none()) {
                        return None;
                    }
                    (c.domain, c.only) = (d, false);
                }
                "path" if v.starts_with('/') => c.path = v.into(),
                "expires" => c.expires = date(v),
                "max-age" => age = v.parse::<i64>().ok(),
                "secure" => c.secure = true,
                "httponly" => c.http_only = true,
                "samesite" => c.site = match v.to_ascii_lowercase().as_str() { "none" => 0, "strict" => 2, _ => 1 },
                _ => {}
            }
        }
        if let Some(a) = age {
            c.expires = Some(if a <= 0 { 0 } else { now().saturating_add(a.min(400 * 86_400)) });
        }
        let strict = (c.secure && !secure) || (script && c.http_only) || (c.name.starts_with("__Secure-") && !c.secure) || (c.name.starts_with("__Host-") && !(c.secure && c.only && c.path == "/"));
        (!strict).then_some(c)
    }

    fn fits(&self, url: &Url) -> bool {
        let host = if self.only { url.host == self.domain } else { covers(&self.domain, &url.host) };
        let path = url.path == self.path || url.path.strip_prefix(&self.path).is_some_and(|r| self.path.ends_with('/') || r.starts_with('/'));
        host && path && (!self.secure || matches!(url.scheme.as_str(), "https" | "wss") || url.host == "localhost") && self.expires.is_none_or(|e| e > now())
    }

    fn to_json(&self) -> Value {
        json!([self.name, self.value, self.domain, self.only, self.path, self.expires, self.secure, self.http_only, self.site])
    }

    fn from_json(v: &Value) -> Option<Cookie> {
        let s = |i: usize| v[i].as_str().map(str::to_string);
        Some(Cookie { name: s(0)?, value: s(1)?, domain: s(2)?, only: v[3].as_bool()?, path: s(4)?, expires: v[5].as_i64(), secure: v[6].as_bool()?, http_only: v[7].as_bool()?, site: v[8].as_u64()? as u8 })
    }
}

/// Woher eine Anfrage kommt: davon hängt ab, welche Cookies mitdürfen.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum From {
    Same,
    /// Der Mensch folgt einem Link von einer anderen Seite.
    Link,
    Foreign,
}

#[derive(Default)]
struct Inner {
    list: Vec<Cookie>,
    dirty: bool,
}

pub struct Jar {
    file: PathBuf,
    inner: Mutex<Inner>,
}

impl Jar {
    pub fn open(file: PathBuf) -> Jar {
        let read = |f: &Path| std::fs::read(f).ok().and_then(|b| crate::alt::unseal(b)).and_then(|b| serde_json::from_slice::<Value>(&b).ok());
        let v = read(&file).or_else(|| read(&file.with_extension("alt"))).unwrap_or_default();
        let list = v.as_array().into_iter().flatten().filter_map(Cookie::from_json).filter(|c| c.expires.is_some_and(|e| e > now())).collect();
        Jar { file, inner: Mutex::new(Inner { list, dirty: false }) }
    }

    fn inner(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn put(&self, c: Cookie) {
        let mut j = self.inner();
        j.dirty |= c.expires.is_some();
        let same = |o: &Cookie| o.name == c.name && o.domain == c.domain && o.path == c.path && o.only == c.only;
        if c.expires.is_some_and(|e| e <= now()) {
            j.list.retain(|o| !same(o));
            return;
        }
        match j.list.iter().position(same) {
            Some(i) => j.list[i] = c,
            None => j.list.push(c),
        }
        if j.list.len() > 6000 {
            j.list.drain(..500);
        }
    }

    pub fn set(&self, url: &Url, line: &str, script: bool) {
        if let Some(c) = Cookie::parse(line, url, script) {
            if script && self.inner().list.iter().any(|o| o.http_only && o.name == c.name && o.domain == c.domain && o.path == c.path) {
                return;
            }
            self.put(c);
        }
    }

    /// Die `Cookie`-Zeile zu einer Adresse
    pub fn get(&self, url: &Url, from: From, script: bool) -> String {
        let j = self.inner();
        let mut l: Vec<&Cookie> = j.list.iter().filter(|c| c.fits(url) && !(script && c.http_only) && match from { From::Same => true, From::Link => c.site < 2, From::Foreign => c.site == 0 }).collect();
        l.sort_by_key(|c| std::cmp::Reverse(c.path.len()));
        l.iter().map(|c| if c.name.is_empty() { c.value.clone() } else { format!("{}={}", c.name, c.value) }).collect::<Vec<_>>().join("; ")
    }

    pub fn clear(&self) {
        let mut j = self.inner();
        j.list.clear();
        j.dirty = true;
    }

    /// Schreibt erst eine neue Datei und tauscht sie dann, damit nie eine halbe zurückbleibt.
    pub fn save(&self) {
        let text = {
            let mut j = self.inner();
            if !std::mem::take(&mut j.dirty) {
                return;
            }
            Value::Array(j.list.iter().filter(|c| c.expires.is_some()).map(Cookie::to_json).collect()).to_string()
        };
        if let Some(b) = crate::alt::seal(text.as_bytes()) {
            write(&self.file, &b);
        }
    }
}

pub fn write(file: &Path, data: &[u8]) {
    let part = file.with_extension("teil");
    if std::fs::write(&part, data).is_ok() {
        let _ = std::fs::rename(file, file.with_extension("alt"));
        let _ = std::fs::rename(&part, file);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_sends_cookies_like_other_browsers() {
        let dir = std::env::temp_dir().join(format!("oxide-jar-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let jar = Jar::open(dir.join("c.json"));
        let u = |s: &str| Url::parse(s).unwrap();
        let shop = u("https://www.shop.de/konto/a");
        for l in ["a=1", "b=2; Path=/; Domain=shop.de; Max-Age=1000; Secure; HttpOnly", "c=3; Domain=de", "d=4; Domain=fremd.de", "e=5; Path=/; SameSite=None; Secure", "f=6; Path=/; SameSite=Strict", "g=7; Expires=Wed, 21 Oct 2015 07:28:00 GMT"] {
            jar.set(&shop, l, false);
        }
        assert_eq!(jar.get(&shop, From::Same, false), "a=1; b=2; e=5; f=6");
        assert_eq!(jar.get(&shop, From::Same, true), "a=1; e=5; f=6");
        assert_eq!(jar.get(&u("https://www.shop.de/"), From::Link, false), "b=2; e=5");
        assert_eq!(jar.get(&u("https://www.shop.de/"), From::Foreign, false), "e=5");
        assert_eq!(jar.get(&u("https://api.shop.de/"), From::Same, false), "b=2");
        assert_eq!(jar.get(&u("http://api.shop.de/"), From::Same, false), "");
        jar.set(&shop, "b=böse; Path=/; Domain=shop.de; Secure", true);
        jar.save();
        assert_eq!(Jar::open(dir.join("c.json")).get(&u("https://shop.de/"), From::Same, false), "b=2");
        assert_eq!(date("Wed, 21 Oct 2015 07:28:00 GMT"), Some(1_445_412_480));
        assert_eq!(date("Thu, 01-Jan-70 00:00:01 GMT"), Some(1));
        assert_eq!(site("a.b.co.uk"), "b.co.uk");
        let _ = std::fs::remove_dir_all(dir);
    }
}
