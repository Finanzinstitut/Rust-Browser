//! Werbe- und Trackingblocker auf Basis von Braves `adblock-rust`.

use adblock::lists::{FilterSet, ParseOptions};
use adblock::request::Request;
use adblock::resources::{PermissionMask, Resource};
use adblock::Engine;
use base64::{prelude::BASE64_STANDARD, Engine as _};
use serde_json::json;
use std::collections::HashSet;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::{Duration, SystemTime};

static RESOURCES: &str = include_str!("../assets/resources.json");
static BUNDLED_ENGINE: &[u8] = include_bytes!("../assets/engine.dat.gz");
static CONTENT_JS: &str = include_str!("../assets/content.js");

pub struct List {
    pub name: &'static str,
    pub url: &'static str,
    /// Vertrauenswürdige Listen dürfen `trusted-*`-Scriptlets verwenden.
    trusted: bool,
}

impl List {
    pub fn is_trusted(&self) -> bool {
        self.trusted
    }
}

const fn list(name: &'static str, url: &'static str, trusted: bool) -> List {
    List { name, url, trusted }
}

macro_rules! ubo {
    ($p:literal) => {
        concat!("https://raw.githubusercontent.com/uBlockOrigin/uAssetsCDN/main/", $p)
    };
}
macro_rules! adguard {
    ($p:literal) => {
        concat!(
            "https://raw.githubusercontent.com/AdguardTeam/FiltersRegistry/master/platforms/extension/ublock/filters/",
            $p
        )
    };
}

pub static LISTS: &[List] = &[
    list("uBlock Filter", ubo!("filters/filters.min.txt"), true),
    list("uBlock Schnellkorrekturen", ubo!("filters/quick-fixes.min.txt"), true),
    list("uBlock Unbreak", ubo!("filters/unbreak.min.txt"), true),
    list("uBlock Privatsphäre", ubo!("filters/privacy.min.txt"), true),
    list("uBlock Badware", ubo!("filters/badware.min.txt"), true),
    list("uBlock Belästigungen", ubo!("filters/annoyances.min.txt"), true),
    list("EasyList", ubo!("thirdparties/easylist.txt"), false),
    list("EasyPrivacy", ubo!("thirdparties/easyprivacy.txt"), false),
    list("EasyList Cookie-Banner", ubo!("thirdparties/easylist-cookies.txt"), false),
    list("EasyList Belästigungen", ubo!("thirdparties/easylist-annoyances.txt"), false),
    list("EasyList Newsletter", ubo!("thirdparties/easylist-newsletters.txt"), false),
    list("EasyList Benachrichtigungen", ubo!("thirdparties/easylist-notifications.txt"), false),
    list("AdGuard Deutsch", adguard!("6_optimized.txt"), false),
    list("AdGuard Mobil", adguard!("11_optimized.txt"), false),
    list("AdGuard Pop-ups", adguard!("19_optimized.txt"), false),
    list("Brave Unbreak", "https://raw.githubusercontent.com/brave/adblock-lists/master/brave-unbreak.txt", true),
];

#[derive(Debug, PartialEq)]
pub enum Verdict {
    Allow,
    Block,
    /// Anfrage durch harmlosen Ersatzinhalt beantworten.
    Replace { mime: String, body: Vec<u8> },
    /// Tracking-Parameter wurden entfernt; stattdessen diese Adresse laden.
    Rewrite(String),
}

struct Inner {
    engine: RwLock<Option<Engine>>,
    ready: (Mutex<bool>, Condvar),
    enabled: AtomicBool,
    /// Registrierbare Domains, auf denen der Schutz abgeschaltet ist.
    off: RwLock<HashSet<String>>,
    cache: PathBuf,
}

#[derive(Clone)]
pub struct Shield(Arc<Inner>);

/// Was auf einer Seite ausgeblendet und eingespielt wird
#[derive(Clone, Debug, Default)]
pub struct Cosmetics {
    pub css: String,
    pub script: String,
    /// Dürfen auch allgemeine Regeln gelten?
    pub generic: bool,
    pub exceptions: HashSet<String>,
}

fn resources() -> Vec<Resource> {
    serde_json::from_str(RESOURCES).unwrap_or_default()
}

/// Wertet eine `!#if`-Bedingung aus uBlock- und AdGuard-Listen aus. Im Format kommen nur flache
/// Verknüpfungen vor. `env_mobile` gilt immer in beiden Richtungen, weil Android und Windows
/// dieselbe mitgelieferte Engine benutzen.
fn condition(expr: &str) -> bool {
    let term = |t: &str| {
        let t = t.trim();
        let (on, name) = t.strip_prefix('!').map_or((true, t), |n| (false, n.trim()));
        name == "env_mobile" || on == matches!(name, "ext_ublock" | "env_chromium" | "cap_user_stylesheet" | "true")
    };
    expr.replace(['(', ')'], "").split("||").any(|part| part.split("&&").all(term))
}

/// Entfernt Abschnitte, die für andere Browser gedacht sind; `adblock-rust` hält `!#if` für einen
/// Kommentar und würde sonst auch Safari- und Firefox-Regeln samt deren Ausnahmen anwenden.
fn preprocess(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    // Je Ebene: gilt der Abschnitt, und gilt auch der andere Zweig (env_mobile)?
    let mut stack: Vec<(bool, bool)> = Vec::new();
    for line in text.lines() {
        if let Some(expr) = line.strip_prefix("!#if") {
            stack.push((condition(expr), expr.contains("env_mobile")));
        } else if line.starts_with("!#else") {
            if let Some((on, both)) = stack.last_mut() {
                *on = !*on || *both;
            }
        } else if line.starts_with("!#endif") {
            stack.pop();
        } else if stack.iter().all(|(on, _)| *on) {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// Baut eine Engine aus Listentexten (in der Reihenfolge von [`LISTS`]).
pub fn build_engine(texts: Vec<(String, bool)>) -> Engine {
    let mut set = FilterSet::new(false);
    for (text, trusted) in texts {
        let permissions = PermissionMask::from_bits(trusted as u8);
        set.add_filter_list(preprocess(&text), ParseOptions { permissions, ..Default::default() });
    }
    let mut engine = Engine::new_with_filter_set(set);
    engine.use_resources(resources());
    engine
}

pub fn pack(engine: &Engine) -> Vec<u8> {
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    enc.write_all(&engine.serialize()).expect("in-memory");
    enc.finish().expect("in-memory")
}

fn unpack(data: &[u8]) -> Option<Engine> {
    let mut raw = Vec::new();
    flate2::read::GzDecoder::new(data).read_to_end(&mut raw).ok()?;
    let mut engine = Engine::default();
    engine.deserialize(&raw).ok()?;
    engine.use_resources(resources());
    Some(engine)
}

pub fn site_of(url: &str) -> Option<String> {
    let host = url::Url::parse(url).ok()?.host_str()?.to_ascii_lowercase();
    Some(registrable(&host))
}

pub fn registrable(host: &str) -> String {
    // Für die Suffixliste wäre 192.168.0.1 die Domain „0.1“.
    if host.parse::<std::net::Ipv4Addr>().is_ok() {
        return host.to_string();
    }
    psl::domain_str(host).unwrap_or(host).to_string()
}

impl Shield {
    fn new(cache_dir: PathBuf) -> Self {
        Shield(Arc::new(Inner {
            engine: RwLock::new(None),
            ready: (Mutex::new(false), Condvar::new()),
            enabled: AtomicBool::new(true),
            off: RwLock::default(),
            cache: cache_dir.join("engine.dat.gz"),
        }))
    }

    pub fn with_engine(engine: Engine) -> Self {
        let shield = Self::new(std::env::temp_dir());
        shield.install(engine);
        shield
    }

    /// Lädt die Engine im Hintergrund. Anfragen warten, bis sie bereit ist, damit beim
    /// Kaltstart keine Werbung durchrutscht.
    pub fn start(cache_dir: PathBuf) -> Self {
        let shield = Self::new(cache_dir);
        let bg = shield.clone();
        std::thread::spawn(move || {
            let cached = std::fs::read(&bg.0.cache).ok().and_then(|d| unpack(&d));
            bg.install(cached.or_else(|| unpack(BUNDLED_ENGINE)).unwrap_or_default());
        });
        shield
    }

    fn install(&self, engine: Engine) {
        *self.0.engine.write().unwrap() = Some(engine);
        *self.0.ready.0.lock().unwrap() = true;
        self.0.ready.1.notify_all();
    }

    fn wait(&self) {
        let guard = self.0.ready.0.lock().unwrap();
        let _ = self.0.ready.1.wait_timeout_while(guard, Duration::from_secs(20), |r| !*r);
    }

    pub fn set_enabled(&self, on: bool) {
        self.0.enabled.store(on, Ordering::Relaxed);
    }

    pub fn set_disabled_sites(&self, sites: impl IntoIterator<Item = String>) {
        *self.0.off.write().unwrap() = sites.into_iter().collect();
    }

    pub fn active_on(&self, page: &str) -> bool {
        self.0.enabled.load(Ordering::Relaxed)
            && site_of(page).map_or(true, |s| !self.0.off.read().unwrap().contains(&s))
    }

    /// `page` ist die Adresse des obersten Dokuments bzw. des anfragenden Frames.
    pub fn check(&self, url: &str, page: &str, kind: &str, method: &str) -> Verdict {
        if !url.starts_with("http") && !url.starts_with("ws") || !self.active_on(page) {
            return Verdict::Allow;
        }
        self.wait();
        self.match_kind(url, page, kind, method).0
    }

    /// Wie [`Shield::check`], wenn nur feststeht, dass die Anfrage eine der Arten `kinds` hat. Eine
    /// Ausnahmeregel zu einer davon gewinnt: Sonst sperrt die XHR-Prüfung ein Skript, das die
    /// Listen ausdrücklich erlauben, damit die Seite funktioniert.
    pub fn check_any(&self, url: &str, page: &str, kinds: &[&str], method: &str) -> Verdict {
        if !url.starts_with("http") || !self.active_on(page) {
            return Verdict::Allow;
        }
        self.wait();
        let mut best = Verdict::Allow;
        for kind in kinds {
            let (verdict, excepted) = self.match_kind(url, page, kind, method);
            if excepted {
                return Verdict::Allow;
            }
            best = match (best, verdict) {
                (old, Verdict::Allow) => old,
                (old @ Verdict::Replace { .. }, _) | (old @ Verdict::Block, Verdict::Block | Verdict::Rewrite(_)) => old,
                (_, new) => new,
            };
        }
        best
    }

    /// Entscheidung und ob sie auf einer Ausnahmeregel beruht.
    fn match_kind(&self, url: &str, page: &str, kind: &str, method: &str) -> (Verdict, bool) {
        let guard = self.0.engine.read().unwrap();
        let (Some(engine), Ok(request)) = (guard.as_ref(), Request::new(url, page, kind, method)) else {
            return (Verdict::Allow, false);
        };
        let result = engine.check_network_request(&request);
        if result.should_block() {
            let verdict = match result.redirect.as_deref().and_then(parse_data_url) {
                Some((mime, body)) => Verdict::Replace { mime, body },
                None => Verdict::Block,
            };
            return (verdict, false);
        }
        let excepted = result.exception.is_some();
        match result.rewritten_url {
            Some(new) if new != url => (Verdict::Rewrite(new), excepted),
            _ => (Verdict::Allow, excepted),
        }
    }

    /// Skript, das vor jedem Seitenskript im jeweiligen Frame laufen muss: Scriptlets,
    /// kosmetische Filter und prozedurale Filter. Leer, wenn der Schutz hier aus ist.
    pub fn page_script(&self, url: &str) -> String {
        if !url.starts_with("http") || !self.active_on(url) {
            return String::new();
        }
        self.wait();
        let guard = self.0.engine.read().unwrap();
        let Some(engine) = guard.as_ref() else { return String::new() };
        let res = engine.url_cosmetic_resources(url);
        let mut css = String::new();
        let mut procedural: Vec<serde_json::Value> = Vec::new();
        for s in &res.hide_selectors {
            css.push_str(s);
            css.push_str("{display:none!important}\n");
        }
        for raw in &res.procedural_actions {
            let Ok(filter) = serde_json::from_str::<adblock::cosmetic_filter_cache::ProceduralOrActionFilter>(raw) else {
                continue;
            };
            match filter.as_css() {
                Some((selector, style)) => css.push_str(&format!("{selector}{{{style}}}\n")),
                None => procedural.extend(serde_json::from_str::<serde_json::Value>(raw)),
            }
        }
        let config = json!({
            "css": css,
            "procedural": procedural,
            "generic": !res.generichide,
            "exceptions": res.exceptions,
        });
        // `scriptletGlobals` ist die von uBO-Scriptlets erwartete Umgebung.
        format!(
            "(()=>{{{}\n}})();\n(()=>{{const scriptletGlobals={{canDebug:false}};\n{}\n}})();",
            CONTENT_JS.replacen("__CONFIG__", &config.to_string(), 1),
            res.injected_script
        )
    }

    /// Regeln zum Ausblenden und Skripte für eine Seite, getrennt für die eigene Engine
    pub fn cosmetics(&self, url: &str) -> Cosmetics {
        let mut c = Cosmetics::default();
        if !url.starts_with("http") || !self.active_on(url) {
            return c;
        }
        self.wait();
        let guard = self.0.engine.read().unwrap();
        let Some(engine) = guard.as_ref() else { return c };
        let res = engine.url_cosmetic_resources(url);
        for s in &res.hide_selectors {
            c.css.push_str(s);
            c.css.push_str("{display:none!important}\n");
        }
        for raw in &res.procedural_actions {
            let filter = serde_json::from_str::<adblock::cosmetic_filter_cache::ProceduralOrActionFilter>(raw);
            if let Some((selector, style)) = filter.ok().and_then(|f| f.as_css()) {
                c.css.push_str(&format!("{selector}{{{style}}}\n"));
            }
        }
        c.generic = !res.generichide;
        c.exceptions = res.exceptions;
        if !res.injected_script.is_empty() {
            c.script = format!("(()=>{{const scriptletGlobals={{canDebug:false}};\n{}\n}})();", res.injected_script);
        }
        c
    }

    /// Generische Regeln zu den auf der Seite tatsächlich vorkommenden Klassen und IDs.
    pub fn generic_css(&self, classes: &[String], ids: &[String], exceptions: &HashSet<String>) -> String {
        let guard = self.0.engine.read().unwrap();
        let Some(engine) = guard.as_ref() else { return String::new() };
        let mut css = String::new();
        for s in engine.hidden_class_id_selectors(classes, ids, exceptions) {
            css.push_str(&s);
            css.push_str("{display:none!important}\n");
        }
        css
    }

    pub fn last_update(&self) -> Option<SystemTime> {
        std::fs::metadata(&self.0.cache).ok()?.modified().ok()
    }

    /// Lädt alle Listen neu. Bricht ab, falls eine fehlt: lieber der alte vollständige Stand
    /// als ein neuer lückenhafter.
    pub fn update(&self) -> Result<usize, String> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(60)))
            .build()
            .into();
        let mut texts = Vec::new();
        for l in LISTS {
            match agent.get(l.url).call().and_then(|mut r| r.body_mut().with_config().limit(30_000_000).read_to_string()) {
                Ok(text) => texts.push((text, l.trusted)),
                // Eine eingestellte Liste darf die Aktualisierung der übrigen nicht für immer aufhalten.
                Err(ureq::Error::StatusCode(404 | 410)) => {}
                Err(e) => return Err(format!("{}: {e}", l.name)),
            }
        }
        if texts.len() + 2 < LISTS.len() {
            return Err("Zu viele Filterlisten fehlen".into());
        }
        let count = texts.len();
        let engine = build_engine(texts);
        let tmp = self.0.cache.with_extension("tmp");
        std::fs::write(&tmp, pack(&engine)).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &self.0.cache).map_err(|e| e.to_string())?;
        self.install(engine);
        Ok(count)
    }
}

fn parse_data_url(url: &str) -> Option<(String, Vec<u8>)> {
    let (mime, body) = url.strip_prefix("data:")?.split_once(";base64,")?;
    Some((mime.to_string(), BASE64_STANDARD.decode(body).ok()?))
}

/// Leitet den Ressourcentyp ab, wenn die Plattform (Android) keinen liefert.
pub fn guess_kind(url: &str, accept: &str, main_frame: bool) -> &'static str {
    if main_frame {
        return "document";
    }
    // `text/html` allein genügt nicht: Das schicken auch XHR-Anfragen (z. B. jQuery) mit.
    if accept.contains("application/xhtml+xml") {
        return "subdocument";
    }
    if accept.starts_with("text/css") {
        return "stylesheet";
    }
    if accept.starts_with("image/") {
        return "image";
    }
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let ext = path.rsplit('/').next().and_then(|f| f.rsplit_once('.')).map(|(_, e)| e.to_ascii_lowercase());
    match ext.as_deref().unwrap_or("") {
        "js" | "mjs" => "script",
        "css" => "stylesheet",
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "avif" | "svg" | "ico" | "bmp" => "image",
        "woff" | "woff2" | "ttf" | "otf" | "eot" => "font",
        "mp4" | "webm" | "mp3" | "m4a" | "ogg" | "m3u8" | "ts" | "mpd" => "media",
        "html" | "htm" => "subdocument",
        _ => "xmlhttprequest",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_not_domains() {
        assert_eq!(registrable("192.168.0.1"), "192.168.0.1");
        assert_eq!(registrable("a.example.co.uk"), "example.co.uk");
        assert_eq!(site_of("http://[::1]:80/").as_deref(), Some("[::1]"));
    }

    #[test]
    fn preprocessor() {
        let text = "a\n!#if cap_html_filtering\nb\n!#else\nc\n!#endif\n!#if env_mobile\nd\n!#else\ne\n!#endif\n\
                    !#if (adguard_app_ios || !ext_ublock)\nf\n!#if env_chromium\ng\n!#endif\n!#endif\n!#if !env_safari && ext_ublock\nh\n!#endif";
        assert_eq!(preprocess(text).lines().collect::<String>(), "acdeh");
    }

    #[test]
    fn exceptions_win_when_kind_is_ambiguous() {
        let shield = Shield::with_engine(build_engine(vec![("||x.test^\n@@||x.test/lib$script\n||pop.test^$popup".into(), true)]));
        let any = |url: &str| shield.check_any(url, "https://a.test/", &["script", "xmlhttprequest"], "GET");
        assert_eq!(any("https://x.test/lib"), Verdict::Allow);
        assert_eq!(any("https://x.test/ad"), Verdict::Block);
        assert_eq!(any("https://pop.test/"), Verdict::Allow);
        assert_eq!(shield.check("https://pop.test/", "https://a.test/", "popup", "GET"), Verdict::Block);
    }
}
