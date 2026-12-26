//! Eingebaute Seiten. Sie laufen in derselben Engine wie Webseiten, dürfen aber mit dem Kern sprechen.

const STYLE: &str = include_str!("../seiten/stil.css");
const HELP: &str = include_str!("../seiten/helfer.js");

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn page(title: &str, script: &str) -> String {
    format!("<!DOCTYPE html><html lang=\"de\"><head><meta charset=\"utf-8\"><title>{title}</title><style>{STYLE}</style></head><body><main id=\"seite\"></main><script>{HELP}\n{script}</script></body></html>")
}

pub fn get(name: &str) -> Option<String> {
    Some(match name {
        "start" => page("Neuer Tab", include_str!("../seiten/start.js")),
        "tresor" => page("Passwörter", include_str!("../seiten/tresor.js")),
        "verlauf" => page("Verlauf", include_str!("../seiten/verlauf.js")),
        "lesezeichen" => page("Lesezeichen", include_str!("../seiten/lesezeichen.js")),
        "downloads" => page("Downloads", include_str!("../seiten/downloads.js")),
        "einstellungen" => page("Einstellungen", include_str!("../seiten/einstellungen.js")),
        "import" => page("Übernehmen", include_str!("../seiten/import.js")),
        _ => return None,
    })
}

pub fn error(url: &str, text: &str) -> String {
    let u = escape(url);
    format!(
        "<!DOCTYPE html><html lang=\"de\"><head><meta charset=\"utf-8\"><title>Nicht erreichbar</title><style>{STYLE}</style></head><body><main class=\"fehler\"><div class=\"ball\"></div><h1>Das hat nicht geklappt</h1><p>{}</p><p class=\"adresse\">{u}</p><a class=\"knopf wichtig\" href=\"{u}\">Noch einmal versuchen</a></main></body></html>",
        escape(text)
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn error_pages_show_addresses_as_text() {
        let s = super::error("https://a.de/<script>\"", "x");
        assert!(s.contains("https://a.de/&lt;script&gt;&quot;") && !s.contains("a.de/<script>"));
    }
}
