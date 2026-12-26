//! Adressleiste: Eingaben deuten und Vorschläge sammeln.

use std::time::Duration;
use url::Url;

pub struct Engine {
    pub id: &'static str,
    pub name: &'static str,
    search: &'static str,
    suggest: Option<&'static str>,
}

pub static ENGINES: &[Engine] = &[
    Engine { id: "duckduckgo", name: "DuckDuckGo", search: "https://duckduckgo.com/?q=", suggest: Some("https://duckduckgo.com/ac/?type=list&q=") },
    Engine { id: "google", name: "Google", search: "https://www.google.com/search?q=", suggest: Some("https://suggestqueries.google.com/complete/search?client=firefox&q=") },
    Engine { id: "brave", name: "Brave Search", search: "https://search.brave.com/search?q=", suggest: Some("https://search.brave.com/api/suggest?q=") },
    Engine { id: "startpage", name: "Startpage", search: "https://www.startpage.com/do/search?q=", suggest: None },
    Engine { id: "ecosia", name: "Ecosia", search: "https://www.ecosia.org/search?q=", suggest: Some("https://ac.ecosia.org/autocomplete?type=list&q=") },
    Engine { id: "bing", name: "Bing", search: "https://www.bing.com/search?q=", suggest: Some("https://api.bing.com/osjson.aspx?query=") },
];

pub fn engine(id: &str) -> &'static Engine {
    ENGINES.iter().find(|e| e.id == id).unwrap_or(&ENGINES[0])
}

fn encode(q: &str) -> String {
    url::form_urlencoded::byte_serialize(q.as_bytes()).collect()
}

/// Macht aus einer Eingabe eine ladbare Adresse: entweder direkt oder als Suche.
pub fn resolve(input: &str, engine_id: &str) -> String {
    let input = input.trim();
    let search = || format!("{}{}", engine(engine_id).search, encode(input));
    if input.is_empty() {
        return String::new();
    }
    if input.contains(char::is_whitespace) {
        return search();
    }
    if let Some((scheme, _)) = input.split_once("://") {
        return match (scheme.to_ascii_lowercase().as_str(), Url::parse(input)) {
            ("http" | "https", Ok(u)) if u.has_host() => u.into(),
            _ => search(),
        };
    }
    let authority = input.split(['/', '?', '#']).next().unwrap_or("");
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => (h, true),
        _ => (authority, false),
    };
    let is_ip = host.parse::<std::net::Ipv4Addr>().is_ok();
    let local = host.eq_ignore_ascii_case("localhost") || is_ip;
    let known_tld = || {
        let h = host.to_ascii_lowercase();
        h.contains('.') && !h.contains("..") && psl::suffix(h.as_bytes()).is_some_and(|s| s.is_known()) && psl::domain_str(&h).is_some()
    };
    if host.is_empty() || host.contains('@') || !(local || known_tld() || (port && !host.contains(' '))) {
        return search();
    }
    let scheme = if local { "http" } else { "https" };
    Url::parse(&format!("{scheme}://{input}")).map_or_else(|_| search(), Into::into)
}

/// Vollständige Adressen können Vertrauliches enthalten und gehen die Suchmaschine nichts an.
fn private(input: &str) -> bool {
    let i = input.trim();
    if i.contains(char::is_whitespace) {
        return false;
    }
    let host = i.split(['/', '?', '#', ':']).next().unwrap_or("");
    let local = host.eq_ignore_ascii_case("localhost") || host.parse::<std::net::Ipv4Addr>().is_ok();
    i.contains("://") || i.contains('@') || local || (i.contains(['/', '?', '#', ':']) && !resolve(i, "").starts_with(engine("").search))
}

pub fn remote_suggestions(query: &str, engine_id: &str) -> Vec<String> {
    if private(query) {
        return vec![];
    }
    let Some(base) = engine(engine_id).suggest else { return vec![] };
    let agent: ureq::Agent =
        ureq::Agent::config_builder().timeout_global(Some(Duration::from_millis(1500))).build().into();
    let fetch = || -> Option<Vec<String>> {
        let body = agent.get(format!("{base}{}", encode(query))).call().ok()?.body_mut().read_to_string().ok()?;
        let v: serde_json::Value = serde_json::from_str(&body).ok()?;
        Some(v.get(1)?.as_array()?.iter().filter_map(|s| s.as_str().map(Into::into)).take(6).collect())
    };
    fetch().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::private;

    #[test]
    fn adressen_bleiben_privat() {
        for i in ["127.0.0.1:8123/login", "https://a.de/x?token=1", "ich@beispiel.de", "github.com/ich/geheim", "localhost"] {
            assert!(private(i), "{i}");
        }
        for i in ["wetter", "github.com", "ac/dc", "c++ kurs", "was ist 1/2"] {
            assert!(!private(i), "{i}");
        }
    }
}
