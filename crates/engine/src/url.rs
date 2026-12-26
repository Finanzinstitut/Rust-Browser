//! Webadressen: zerlegen, zusammensetzen und relativ auflösen.

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Url {
    pub scheme: String,
    pub user: String,
    pub password: String,
    pub host: String,
    /// Nur, wenn er vom üblichen Wert abweicht
    pub port: Option<u16>,
    pub path: String,
    /// Ohne das führende Zeichen
    pub query: Option<String>,
    pub hash: Option<String>,
}

fn default_port(scheme: &str) -> Option<u16> {
    Some(match scheme {
        "http" | "ws" => 80,
        "https" | "wss" => 443,
        "ftp" => 21,
        _ => return None,
    })
}

/// Zeichen, die in Adressen nichts zu suchen haben, werden umschrieben.
fn escape(s: &str, extra: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_ascii_graphic() && !"\"<>".contains(c) && !extra.contains(c) {
            out.push(c);
        } else {
            c.encode_utf8(&mut [0; 4]).bytes().for_each(|b| out.push_str(&format!("%{b:02X}")));
        }
    }
    out
}

pub fn unescape(s: &str) -> String {
    let (b, mut out, mut i) = (s.as_bytes(), Vec::with_capacity(s.len()), 0);
    while i < b.len() {
        match s.get(i + 1..i + 3).filter(|_| b[i] == b'%').and_then(|h| u8::from_str_radix(h, 16).ok()) {
            Some(v) => {
                out.push(v);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Umlaut-Adressen in der Schreibweise, die das Netz versteht (Punycode).
fn ascii_label(label: &str) -> String {
    if label.is_ascii() {
        return label.into();
    }
    let chars: Vec<u32> = label.chars().map(|c| c as u32).collect();
    let mut out: String = label.chars().filter(char::is_ascii).collect();
    let basic = out.len() as u32;
    if basic > 0 {
        out.push('-');
    }
    let (mut n, mut delta, mut bias, mut done) = (128u32, 0u32, 72u32, basic);
    while (done as usize) < chars.len() {
        let next = chars.iter().copied().filter(|c| *c >= n).min().unwrap_or(n);
        delta = delta.saturating_add((next - n).saturating_mul(done + 1));
        n = next;
        for &c in &chars {
            if c < n {
                delta += 1;
            }
            if c == n {
                let (mut q, mut k) = (delta, 36);
                loop {
                    let t = if k <= bias { 1 } else { (k - bias).min(26) };
                    if q < t {
                        break;
                    }
                    let d = t + (q - t) % (36 - t);
                    out.push(char::from(if d < 26 { b'a' + d as u8 } else { b'0' + d as u8 - 26 }));
                    q = (q - t) / (36 - t);
                    k += 36;
                }
                out.push(char::from(if q < 26 { b'a' + q as u8 } else { b'0' + q as u8 - 26 }));
                let mut d = if done == basic { delta / 700 } else { delta / 2 };
                d += d / (done + 1);
                let mut k = 0;
                while d > 455 {
                    d /= 35;
                    k += 36;
                }
                bias = k + 36 * d / (d + 38);
                delta = 0;
                done += 1;
            }
        }
        delta += 1;
        n += 1;
    }
    format!("xn--{out}")
}

fn dots(path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let parts: Vec<&str> = path.split('/').skip(1).collect();
    for (i, p) in parts.iter().enumerate() {
        let last = i + 1 == parts.len();
        match p.to_ascii_lowercase().as_str() {
            "." | "%2e" => {
                if last {
                    out.push("");
                }
            }
            ".." | ".%2e" | "%2e." | "%2e%2e" => {
                out.pop();
                if last {
                    out.push("");
                }
            }
            _ => out.push(p),
        }
    }
    format!("/{}", out.join("/"))
}

impl Url {
    pub fn is_web(&self) -> bool {
        matches!(self.scheme.as_str(), "http" | "https" | "ws" | "wss" | "ftp")
    }

    /// Adressen mit Rechner und Pfad; `data:`, `about:` und Ähnliches haben keinen.
    fn has_host(scheme: &str) -> bool {
        matches!(scheme, "http" | "https" | "ws" | "wss" | "ftp" | "file" | "oxide")
    }

    pub fn parse(s: &str) -> Option<Url> {
        Self::join(None, s)
    }

    pub fn resolve(&self, s: &str) -> Option<Url> {
        Self::join(Some(self), s)
    }

    pub fn join(base: Option<&Url>, s: &str) -> Option<Url> {
        let s: String = s.trim_matches(|c: char| c <= ' ').chars().filter(|c| !matches!(c, '\t' | '\n' | '\r')).collect();
        let (s, hash) = match s.split_once('#') {
            Some((a, b)) => (a, Some(escape(b, "`"))),
            None => (s.as_str(), None),
        };
        let scheme = s.find(':').map(|i| (&s[..i], &s[i + 1..])).filter(|(n, _)| n.starts_with(|c: char| c.is_ascii_alphabetic()) && n.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)));
        let mut u = Url { hash, ..Url::default() };
        let rest = match scheme {
            Some((n, r)) => {
                u.scheme = n.to_ascii_lowercase();
                if !Self::has_host(&u.scheme) {
                    let (p, q) = r.split_once('?').map_or((r, None), |(p, q)| (p, Some(q)));
                    // Eingebettete Dateien bleiben, wie sie sind.
                    u.path = if u.scheme == "data" { p.into() } else { escape(p, "") };
                    u.query = q.map(str::to_string);
                    return Some(u);
                }
                let r = r.replace('\\', "/");
                if !r.starts_with('/') && base.is_some_and(|b| b.scheme == u.scheme) {
                    r
                } else {
                    format!("//{}", r.trim_start_matches('/'))
                }
            }
            None => {
                let b = base?;
                u.scheme = b.scheme.clone();
                if !Self::has_host(&u.scheme) {
                    // Zu `about:blank` und `data:` passt nur ein Anker.
                    if s.is_empty() || !b.path.starts_with('/') {
                        return s.is_empty().then(|| Url { hash: u.hash, ..b.clone() });
                    }
                    let (p, q) = s.split_once('?').map_or((s, None), |(p, q)| (p, Some(q)));
                    let dir = if p.starts_with('/') { "" } else { b.path.rfind('/').map_or("/", |i| &b.path[..=i]) };
                    (u.path, u.query) = (dots(&format!("{dir}{}", escape(p, ""))), q.map(str::to_string));
                    return Some(u);
                }
                let (p, q) = s.split_once('?').map_or((s, None), |(p, q)| (p, Some(q)));
                p.replace('\\', "/") + &q.map(|q| format!("?{q}")).unwrap_or_default()
            }
        };
        let (path, query) = rest.split_once('?').map_or((rest.as_str(), None), |(p, q)| (p, Some(q)));
        u.query = query.map(|q| escape(q, "'"));
        if let Some(r) = path.strip_prefix("//") {
            let i = r.find('/').unwrap_or(r.len());
            u.authority(&r[..i])?;
            u.path = dots(&escape(if i < r.len() { &r[i..] } else { "/" }, "`{}"));
            return Some(u);
        }
        let b = base?;
        (u.user, u.password, u.host, u.port) = (b.user.clone(), b.password.clone(), b.host.clone(), b.port);
        if path.is_empty() {
            u.path = b.path.clone();
            if u.query.is_none() {
                u.query = b.query.clone();
            }
        } else if path.starts_with('/') {
            u.path = dots(&escape(path, "`{}"));
        } else {
            let dir = b.path.rfind('/').map_or("/", |i| &b.path[..=i]);
            u.path = dots(&format!("{dir}{}", escape(path, "`{}")));
        }
        Some(u)
    }

    fn authority(&mut self, a: &str) -> Option<()> {
        let (login, host) = a.rsplit_once('@').map_or(("", a), |(l, h)| (l, h));
        if !login.is_empty() {
            let (n, p) = login.split_once(':').unwrap_or((login, ""));
            (self.user, self.password) = (escape(n, ":/"), escape(p, ":/"));
        }
        let (host, port) = match host.rfind(':').filter(|i| !host[*i..].contains(']')) {
            Some(i) => (&host[..i], &host[i + 1..]),
            None => (host, ""),
        };
        if !port.is_empty() {
            self.port = Some(port.parse().ok()?).filter(|p| default_port(&self.scheme) != Some(*p));
        }
        let host = unescape(host).to_lowercase();
        self.host = host.split('.').map(ascii_label).collect::<Vec<_>>().join(".");
        let bad = self.host.chars().any(|c| c.is_whitespace() || "<>^|\\/?#%@".contains(c));
        (!bad && (!self.host.is_empty() || matches!(self.scheme.as_str(), "file" | "oxide"))).then_some(())
    }

    /// Rechner samt Anschluss
    pub fn place(&self) -> String {
        self.port.map_or_else(|| self.host.clone(), |p| format!("{}:{p}", self.host))
    }

    pub fn origin(&self) -> String {
        if self.is_web() { format!("{}://{}", self.scheme, self.place()) } else { "null".into() }
    }

    /// Alles außer dem Anker
    pub fn base(&self) -> String {
        Url { hash: None, ..self.clone() }.to_string()
    }

    /// Pfad und Suche, wie sie an den Rechner gehen
    pub fn target(&self) -> String {
        self.query.as_ref().map_or_else(|| self.path.clone(), |q| format!("{}?{q}", self.path))
    }
}

impl std::fmt::Display for Url {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:", self.scheme)?;
        if Self::has_host(&self.scheme) {
            f.write_str("//")?;
            if !self.user.is_empty() || !self.password.is_empty() {
                f.write_str(&self.user)?;
                if !self.password.is_empty() {
                    write!(f, ":{}", self.password)?;
                }
                f.write_str("@")?;
            }
            f.write_str(&self.place())?;
        }
        f.write_str(&self.target())?;
        self.hash.as_ref().map_or(Ok(()), |h| write!(f, "#{h}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_like_the_standard() {
        let b = Url::parse("http://a.de/b/c/d?q#f").unwrap();
        for (rel, want) in [
            ("g", "http://a.de/b/c/g"), ("./g/", "http://a.de/b/c/g/"), ("/g", "http://a.de/g"), ("//h.de", "http://h.de/"), ("?y", "http://a.de/b/c/d?y"),
            ("#s", "http://a.de/b/c/d?q#s"), ("", "http://a.de/b/c/d?q"), ("..", "http://a.de/b/"), ("../../../g", "http://a.de/g"), ("g?a=/../b", "http://a.de/b/c/g?a=/../b"),
            ("https://X.de:443/ä b?ü=1", "https://x.de/%C3%A4%20b?%C3%BC=1"), ("mailto:a@b.de", "mailto:a@b.de"), ("javascript:void(0)", "javascript:void(0)"), ("data:text/html,<b>x</b>", "data:text/html,<b>x</b>"),
            ("http://u:p@h.de:81/", "http://u:p@h.de:81/"), ("http:\\\\h.de\\x", "http://h.de/x"), ("http://müller.de/", "http://xn--mller-kva.de/"),
        ] {
            assert_eq!(b.resolve(rel).unwrap().to_string(), want, "{rel}");
        }
        assert!(Url::parse("nur text").is_none() && Url::parse("http://").is_none() && Url::parse("http://a b/").is_none());
        let u = Url::parse("https://a.de:8443/x?y#z").unwrap();
        assert_eq!((u.origin().as_str(), u.target().as_str(), u.base().as_str()), ("https://a.de:8443", "/x?y", "https://a.de:8443/x?y"));
    }
}
