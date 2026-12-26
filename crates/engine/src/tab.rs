//! Ein Tab: lädt eine Seite, führt ihre Skripte in der richtigen Reihenfolge aus und nimmt Eingaben entgegen.

use crate::css;
use crate::dom::{Dom, Id, ROOT};
use crate::font::Fonts;
use crate::js::vm::{Kind, Val, Vm};
use crate::page::{Need, Page, Picture};
use crate::paint;
use crate::raster::{Pixmap, Rect};
use crate::style::Overflow;
use crate::url::Url;
use crate::value::Color;
use crate::web::{self, buffer, call, flush, script_kind, up, Ask, Host, Request, Response};
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::time::Duration;

/// So lange darf eine Seite am Stück rechnen.
const LIMIT: Duration = Duration::from_secs(8);

enum Job {
    Script(Id),
    Sheet(String),
    Image(String),
    Font { family: String, weight: u16, italic: bool },
    Module(String),
    Page(Box<Request>),
}

struct Script {
    node: Id,
    text: Option<String>,
    module: bool,
    /// Adresse des Moduls oder leer
    url: String,
    /// Skripte weiter oben im Dokument, die vorher dran sind
    behind: Vec<Id>,
}

#[derive(Default)]
struct Loader {
    jobs: HashMap<u32, Job>,
    /// Halten das Ereignis `load` auf.
    hold: HashSet<u32>,
    first: VecDeque<Script>,
    defer: VecDeque<Script>,
    any: Vec<Script>,
    modules: HashSet<String>,
    map: Vec<(String, String)>,
    /// Bereits gemeldete Bilder
    told: HashSet<(Id, String)>,
    waiting: Vec<Id>,
}

pub struct Tab {
    pub vm: Vm,
    load: Loader,
    next: u32,
    /// Auswahl von Text auf der Seite
    mark: Option<((usize, usize), (usize, usize))>,
    marking: bool,
    field: Option<(Id, usize)>,
    pub cursor: Rc<str>,
    pub title: String,
    /// Muss neu gezeichnet werden.
    pub dirty: bool,
    pub blink: bool,
    pub refresh: Option<(f64, String)>,
}

/// Macht aus relativen Adressen in einem Stylesheet vollständige.
pub fn absolute(css: &str, base: &Url) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(i) = rest.find("url(").map(|i| (i, 4)).into_iter().chain(rest.find("@import").map(|i| (i, 7))).min() {
        let (at, n) = i;
        out.push_str(&rest[..at + n]);
        rest = &rest[at + n..];
        let t = rest.trim_start();
        let quote = t.chars().next().filter(|c| matches!(c, '"' | '\''));
        if n == 7 && quote.is_none() {
            continue;
        }
        let body = if quote.is_some() { &t[1..] } else { t };
        let Some(end) = body.find(|c: char| quote.map_or(c == ')', |q| c == q)) else { continue };
        let u = body[..end].trim();
        let q = quote.unwrap_or('"');
        let full = if u.starts_with("data:") || u.starts_with('#') || u.is_empty() { u.to_string() } else { base.resolve(u).map_or_else(|| u.to_string(), |u| u.to_string()) };
        if n == 7 {
            out.push(' ');
        }
        out.push(q);
        out.push_str(&full);
        out.push(q);
        rest = &body[end + usize::from(quote.is_some())..];
    }
    out + rest
}

pub fn data(url: &str) -> Option<Response> {
    let (kind, body) = url.strip_prefix("data:")?.split_once(',')?;
    let base64 = kind.trim_end().to_ascii_lowercase().ends_with("base64");
    let mut out = Vec::new();
    if base64 {
        let (mut v, mut n) = (0u32, 0);
        for c in crate::url::unescape(body).bytes() {
            let d = match c {
                b'A'..=b'Z' => c - b'A',
                b'a'..=b'z' => c - b'a' + 26,
                b'0'..=b'9' => c - b'0' + 52,
                b'+' | b'-' => 62,
                b'/' | b'_' => 63,
                _ => continue,
            };
            v = v << 6 | u32::from(d);
            n += 6;
            if n >= 8 {
                n -= 8;
                out.push((v >> n) as u8);
            }
        }
    } else {
        let b = body.as_bytes();
        let mut i = 0;
        while i < b.len() {
            match body.get(i + 1..i + 3).filter(|_| b[i] == b'%').and_then(|h| u8::from_str_radix(h, 16).ok()) {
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
    }
    let kind = kind.split(";base64").next().unwrap_or("").to_string();
    Some(Response { status: 200, url: url.into(), headers: vec![("content-type".into(), if kind.is_empty() { "text/plain".into() } else { kind })], body: out, error: None })
}

/// Darf die Seite diese Antwort eines fremden Rechners lesen?
pub fn readable(r: &Request, page: &Url, a: &Response) -> bool {
    let own = page.origin();
    if own != "null" && Url::parse(&a.url).is_some_and(|u| u.origin() == own) && Url::parse(&r.url).is_some_and(|u| u.origin() == own) {
        return true;
    }
    if a.url.starts_with("data:") {
        return true;
    }
    match a.header("access-control-allow-origin").map(str::trim) {
        Some("*") => r.credentials != "include",
        Some(o) => o == own && (r.credentials != "include" || a.header("access-control-allow-credentials").map(str::trim) == Some("true")),
        None => false,
    }
}

/// Für alles, was keine Webseite ist, eine schlichte Seite darum
pub fn wrap(r: &Response) -> Option<String> {
    let kind = r.header("content-type").unwrap_or("").to_ascii_lowercase();
    let kind = kind.split(';').next().unwrap_or("").trim();
    let safe = |t: &str| t.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;");
    let start = String::from_utf8_lossy(&r.body[..r.body.len().min(512)]).trim_start().to_ascii_lowercase();
    let html = kind.contains("html") || (kind.is_empty() && (start.starts_with("<!doctype") || start.starts_with("<html") || start.starts_with("<head")));
    if html {
        return Some(r.text());
    }
    if kind.starts_with("image/") {
        return Some(format!("<!DOCTYPE html><title>Bild</title><body style=\"margin:0;background:#14111d;display:flex;min-height:100vh;align-items:center;justify-content:center\"><img src=\"{}\" style=\"max-width:100%\">", safe(&r.url)));
    }
    if kind.starts_with("text/") || kind.ends_with("json") || kind.ends_with("xml") || kind.ends_with("javascript") || (kind.is_empty() && !r.body.contains(&0)) {
        return Some(format!("<!DOCTYPE html><title>{}</title><pre style=\"white-space:pre-wrap;word-break:break-word;margin:16px;font:13px monospace\">{}</pre>", safe(r.url.rsplit('/').next().unwrap_or("")), safe(&r.text())));
    }
    None
}

impl Tab {
    #[allow(clippy::too_many_arguments)]
    pub fn new(url: Url, html: &str, referrer: &str, size: (f32, f32), scale: f32, dark: bool, fonts: Rc<Fonts>, host: Box<dyn Host>) -> Tab {
        Tab::with(url, html, referrer, size, scale, dark, fonts, host, "", "")
    }

    /// Wie `new`, dazu Regeln und ein Skript des Werbeblockers, das vor allen anderen läuft.
    #[allow(clippy::too_many_arguments)]
    pub fn with(url: Url, html: &str, referrer: &str, size: (f32, f32), scale: f32, dark: bool, fonts: Rc<Fonts>, host: Box<dyn Host>, css: &str, script: &str) -> Tab {
        let mut page = Page::new(html, size.0, size.1);
        page.scale = scale;
        page.env.dark = dark;
        page.env.target = url.hash.clone().map(|h| crate::url::unescape(&h));
        page.dom.raise_shadows();
        page.dom.seal(ROOT);
        let mut vm = Vm::new(page);
        vm.web = web::Web::new(url, fonts, host);
        vm.web.referrer = referrer.into();
        web::setup(&mut vm);
        let mut t = Tab { vm, load: Loader::default(), next: 1 << 24, mark: None, marking: false, field: None, cursor: "default".into(), title: String::new(), dirty: true, blink: true, refresh: None };
        t.hide(css);
        if !script.is_empty() {
            // Nicht `eval`: Das brächte die Seite voran, bevor ihre eigenen Skripte bekannt sind.
            t.vm.start(LIMIT);
            web::run(&mut t.vm, None, script);
            t.vm.run_jobs();
        }
        let all: Vec<Id> = t.vm.page.dom.descendants(ROOT).filter(|n| t.vm.page.dom.tag(*n) == "script").collect();
        for n in all {
            t.vm.web.started.insert(n);
            t.add_script(n, true);
        }
        t.meta();
        t.advance();
        t
    }

    fn dom(&self) -> &Dom {
        &self.vm.page.dom
    }

    /// Zusätzliche Regeln des Browsers, die die Seite nicht sieht
    pub fn hide(&mut self, css: &str) {
        if !css.is_empty() {
            self.vm.page.extra.push(Rc::new(css::parse(css)));
            self.vm.page.nudge();
        }
    }

    /// Anmeldefelder: Benutzername (falls erkennbar) und Passwort
    pub fn login(&mut self) -> Option<(Option<Id>, Id)> {
        let dom = self.dom();
        let kind = |n: Id| dom.attr(n, "type").unwrap_or("text").to_ascii_lowercase();
        let seen = |n: &Id| self.vm.page.styles.contains_key(n) && dom.attr(*n, "disabled").is_none();
        let all: Vec<Id> = dom.descendants(ROOT).filter(|n| dom.tag(*n) == "input").filter(seen).collect();
        let at = all.iter().position(|n| kind(*n) == "password")?;
        let user = all[..at].iter().rev().find(|n| matches!(&*kind(**n), "text" | "email" | "tel")).copied();
        Some((user, all[at]))
    }

    /// Was gerade in den Anmeldefeldern steht
    pub fn typed(&mut self) -> Option<(String, String)> {
        let (user, pass) = self.login()?;
        let p = self.dom().value(pass);
        (!p.is_empty()).then(|| (user.map(|u| self.dom().value(u)).unwrap_or_default().to_string(), p.to_string()))
    }

    fn base(&self) -> Url {
        let b = self.dom().find("base").and_then(|b| self.dom().attr(b, "href")).and_then(|h| self.vm.web.url.resolve(h));
        b.unwrap_or_else(|| self.vm.web.url.clone())
    }

    fn meta(&mut self) {
        let dom = self.dom();
        let m = dom.descendants(ROOT).find(|n| dom.tag(*n) == "meta" && dom.attr(*n, "http-equiv").is_some_and(|h| h.eq_ignore_ascii_case("refresh")) && !dom.ancestors(*n).any(|a| dom.tag(a) == "noscript"));
        if let Some(c) = m.and_then(|m| dom.attr(m, "content")) {
            let (t, u) = c.split_once([';', ',']).unwrap_or((c, ""));
            let u = u.trim();
            let u = u.get(..3).filter(|p| p.eq_ignore_ascii_case("url")).map_or(u, |_| u[3..].trim_start().trim_start_matches('=')).trim().trim_matches(['"', '\'']);
            let to = self.base().resolve(u).map_or_else(|| self.vm.web.url.to_string(), |u| u.to_string());
            if let Ok(s) = t.trim().parse::<f64>() {
                self.refresh = Some((self.vm.web.now() + s * 1000.0, to));
            }
        }
    }

    // --- Laden -------------------------------------------------------------------------------

    /// Fordert eine Datei an. Eingebettete kommen sofort.
    fn fetch(&mut self, url: &str, kind: &'static str, job: Job, hold: bool) {
        let Some(u) = self.base().resolve(url) else {
            return self.finish(job, Response { error: Some("Ungültige Adresse".into()), ..Response::default() });
        };
        if u.scheme == "data" {
            let r = data(&u.to_string()).unwrap_or_default();
            return self.finish(job, r);
        }
        self.next += 1;
        let id = self.next;
        self.load.jobs.insert(id, job);
        if hold {
            self.load.hold.insert(id);
        }
        let referrer = self.vm.web.url.base();
        self.vm.web.asks.push(Ask::Fetch(Request { id, method: "GET".into(), url: u.to_string(), kind, referrer, mode: "no-cors".into(), credentials: "include".into(), ..Request::default() }));
    }

    fn add_script(&mut self, n: Id, parsed: bool) {
        let dom = self.dom();
        if dom.attr(n, "type").is_some_and(|t| t.trim().eq_ignore_ascii_case("importmap")) {
            let t = dom.text(n);
            self.import_map(&t);
            return;
        }
        let Some(module) = script_kind(dom, n) else { return };
        let src = dom.attr(n, "src").map(str::to_string);
        let now = dom.attr(n, "async").is_some();
        let defer = dom.attr(n, "defer").is_some();
        let text = dom.text(n);
        let mut s = Script { node: n, text: None, module, url: String::new(), behind: Vec::new() };
        if module {
            match &src {
                Some(u) => s.url = self.base().resolve(u).map_or_else(|| u.clone(), |u| u.to_string()),
                None => {
                    s.url = format!("{}#modul{n}", self.vm.web.url.base());
                    let u = s.url.clone();
                    self.module(&u, &text);
                }
            }
            s.text = Some(String::new());
        } else if src.is_none() {
            s.text = Some(text);
        }
        let url = s.url.clone();
        // Vom Skript eingefügte Dateien laufen, sobald sie da sind; die der Seite der Reihe nach.
        if now || (!parsed && src.is_some()) {
            if parsed {
                s.behind = self.load.first.iter().map(|s| s.node).collect();
            }
            self.load.any.push(s);
        } else if module || (defer && src.is_some()) {
            self.load.defer.push_back(s);
        } else {
            self.load.first.push_back(s);
        }
        match src {
            Some(_) if module => self.want(&url),
            Some(u) => self.fetch(&u, "script", Job::Script(n), true),
            None => {}
        }
    }

    fn import_map(&mut self, text: &str) {
        let base = self.base();
        let Ok(v) = crate::js::lib::json_parse(&mut self.vm, text) else { return };
        let imports = self.vm.get_s(&v, "imports").unwrap_or_default();
        let Val::Obj(o) = imports else { return };
        for k in self.vm.keys(o, false, false).unwrap_or_default() {
            let Ok(to) = self.vm.get(&imports, k) else { continue };
            let (k, to) = (self.vm.names.text(k).to_string(), self.vm.string(&to).unwrap_or_default());
            if let Some(u) = base.resolve(&to) {
                self.load.map.push((k, u.to_string()));
            }
        }
        self.load.map.sort_by_key(|m| std::cmp::Reverse(m.0.len()));
    }

    /// Findet die Adresse zu einem Modulnamen.
    fn find(map: &[(String, String)], base: &Url, spec: &str) -> String {
        for (k, v) in map {
            if k == spec {
                return v.clone();
            }
            if let Some(r) = spec.strip_prefix(k.as_str()).filter(|_| k.ends_with('/')) {
                return format!("{v}{r}");
            }
        }
        let plain = spec.starts_with('/') || spec.starts_with("./") || spec.starts_with("../");
        if plain { base.resolve(spec) } else { Url::parse(spec) }.map_or_else(|| spec.to_string(), |u| u.to_string())
    }

    fn want(&mut self, url: &str) {
        if self.load.modules.insert(url.into()) {
            self.fetch(url, "script", Job::Module(url.into()), true);
        }
    }

    fn module(&mut self, url: &str, text: &str) {
        self.load.modules.insert(url.into());
        let base = Url::parse(url).unwrap_or_default();
        let map = self.load.map.clone();
        match self.vm.add_module(url, text, |s| Self::find(&map, &base, s)) {
            Ok(deps) => {
                for d in deps {
                    self.want(&d);
                }
            }
            Err(e) => web::fault(&mut self.vm, &e),
        }
    }

    /// Ist ein Modul mit allem da, was es braucht?
    fn is_ready(&self, url: &str) -> bool {
        let (mut seen, mut todo) = (HashSet::new(), vec![url.to_string()]);
        while let Some(u) = todo.pop() {
            if !seen.insert(u.clone()) {
                continue;
            }
            match self.vm.modules.get(u.as_str()) {
                Some(m) => todo.extend(m.deps.iter().map(|d| d.to_string())),
                None if self.load.jobs.values().any(|j| matches!(j, Job::Module(m) if *m == u)) => return false,
                None => {}
            }
        }
        true
    }

    fn done(&self, s: &Script) -> bool {
        if s.module { self.is_ready(&s.url) } else { s.text.is_some() }
    }

    fn exec(&mut self, s: Script) {
        self.vm.start(LIMIT);
        if s.module {
            if self.vm.modules.contains_key(s.url.as_str()) {
                self.vm.run_module(&s.url);
            }
        } else if let Some(t) = &s.text {
            self.vm.origin = if s.url.is_empty() { self.vm.web.url.to_string().into() } else { s.url.as_str().into() };
            web::run(&mut self.vm, Some(s.node), t);
            self.vm.origin = "".into();
        }
        self.vm.run_jobs();
        if self.dom().attr(s.node, "src").is_some() {
            let ok = !s.module && s.text.is_some() || s.module && self.vm.modules.contains_key(s.url.as_str());
            let _ = call(&mut self.vm, "loaded", &[Val::Bool(ok)], Some(s.node));
            self.vm.run_jobs();
        }
        self.inserted();
    }

    /// Von Skripten eingefügte Skripte und Bilder, und offene `import()`
    fn inserted(&mut self) {
        let writing = self.vm.web.ready == "loading";
        for n in std::mem::take(&mut self.vm.web.scripts) {
            if writing && self.dom().attr(n, "src").is_some() && self.dom().attr(n, "async").is_none() {
                // Mit `document.write` geschrieben: gleich als Nächstes
                let before = self.load.first.len();
                let any = self.load.any.len();
                self.add_script(n, false);
                if self.load.any.len() > any && before == 0 {
                    continue;
                }
            } else {
                self.add_script(n, false);
            }
        }
        for n in std::mem::take(&mut self.vm.web.images) {
            if let Some(u) = self.dom().picture(n).map(str::to_string) {
                self.load.waiting.push(n);
                if self.vm.page.images.contains_key(&u) {
                    continue;
                }
                if !self.dom().connected(n) && !self.load.jobs.values().any(|j| matches!(j, Job::Image(i) if *i == u)) {
                    self.fetch(&u, "image", Job::Image(u.clone()), false);
                }
            }
        }
        let open = std::mem::take(&mut self.vm.web.imports);
        for (spec, base, p) in open {
            let url = match Url::parse(&spec) {
                Some(u) if self.load.modules.contains(&spec) => u.to_string(),
                _ => Self::find(&self.load.map, &Url::parse(&base).unwrap_or_default(), &spec),
            };
            self.want(&url);
            if !self.is_ready(&url) {
                self.vm.web.imports.push((url, base, p));
                continue;
            }
            self.vm.start(LIMIT);
            if !self.vm.modules.contains_key(url.as_str()) {
                let e = self.vm.error("TypeError", &format!("Failed to fetch dynamically imported module: {url}"));
                self.vm.reject(p, e);
                continue;
            }
            let run = self.vm.run_module(&url);
            let ns = self.vm.modules[url.as_str()].ns;
            match run {
                Some(r) => {
                    let f = self.vm.native_with("", 0, |_, a| Ok(a.data[0].clone()), vec![ns.into()]);
                    self.vm.then(r, f.into(), Val::Undef, Some(p));
                }
                None => self.vm.resolve(p, ns.into()),
            }
            self.vm.run_jobs();
        }
    }

    /// Lässt laufen, was laufen kann, und meldet der Seite ihren Stand.
    fn advance(&mut self) {
        loop {
            while let Some(i) = self.load.any.iter().position(|s| self.done(s) && !self.load.first.iter().any(|f| s.behind.contains(&f.node))) {
                let s = self.load.any.remove(i);
                self.exec(s);
            }
            if self.vm.web.ready == "loading" {
                if self.load.first.front().is_some_and(|s| self.done(s)) {
                    if let Some(s) = self.load.first.pop_front() {
                        self.exec(s);
                    }
                    continue;
                }
                if !self.load.first.is_empty() {
                    return;
                }
                self.state("interactive", "interactive");
                continue;
            }
            if self.load.defer.front().is_some_and(|s| self.done(s)) {
                if let Some(s) = self.load.defer.pop_front() {
                    self.exec(s);
                }
                continue;
            }
            if self.load.defer.is_empty() && self.vm.web.ready == "interactive" && self.load.told.insert((ROOT, String::new())) {
                self.state("interactive", "content");
                continue;
            }
            return;
        }
    }

    fn state(&mut self, state: &'static str, event: &str) {
        self.vm.web.ready = state;
        self.vm.start(LIMIT);
        let _ = call(&mut self.vm, "ready", &[event.into()], None);
        self.vm.run_jobs();
        self.inserted();
    }

    pub fn is_loading(&self) -> bool {
        self.vm.web.ready != "complete"
    }

    /// Fehlen noch Stylesheets? Dann lohnt sich das Zeigen noch nicht.
    pub fn is_bare(&self) -> bool {
        self.load.jobs.values().any(|j| matches!(j, Job::Sheet(_)))
    }

    fn finish(&mut self, job: Job, r: Response) {
        let ok = r.error.is_none() && (200..300).contains(&r.status);
        match job {
            Job::Script(n) => {
                let l = &mut self.load;
                if let Some(i) = l.first.iter().position(|s| s.node == n) {
                    if ok { l.first[i].text = Some(r.text()) } else { drop(l.first.remove(i)) }
                } else if let Some(i) = l.defer.iter().position(|s| s.node == n) {
                    if ok { l.defer[i].text = Some(r.text()) } else { drop(l.defer.remove(i)) }
                } else if let Some(i) = l.any.iter().position(|s| s.node == n) {
                    if ok { l.any[i].text = Some(r.text()) } else { drop(l.any.remove(i)) }
                }
                if !ok {
                    let _ = call(&mut self.vm, "loaded", &[Val::Bool(false)], Some(n));
                }
            }
            Job::Module(u) => {
                if ok {
                    self.module(&u, &r.text());
                }
            }
            Job::Sheet(h) => {
                let base = Url::parse(&r.url).unwrap_or_else(|| self.base());
                let sheet = ok.then(|| Rc::new(css::parse(&absolute(&r.text(), &base))));
                self.vm.page.sheets.insert(h.clone(), sheet);
                self.vm.page.nudge();
                let l: Vec<Id> = self.dom().descendants(ROOT).filter(|n| self.dom().tag(*n) == "link" && self.dom().attr(*n, "href") == Some(&h)).collect();
                for n in l {
                    let _ = call(&mut self.vm, "loaded", &[Val::Bool(ok)], Some(n));
                }
            }
            Job::Image(u) => {
                let p = if r.error.is_none() { Picture::read(&r.body) } else { None };
                if std::env::var_os("OXIDE_LOG").is_some() {
                    eprintln!("Bild {} {} {:?} {u}", if p.is_some() { "gut" } else { "schlecht" }, r.body.len(), String::from_utf8_lossy(&r.body[..r.body.len().min(16)]), u = u.chars().take(200).collect::<String>());
                }
                self.vm.page.picture(u.clone(), p);
                let l: Vec<Id> = self.dom().descendants(ROOT).filter(|n| self.dom().tag(*n) == "img" && self.dom().picture(*n) == Some(&u)).collect();
                self.load.waiting.extend(l);
            }
            Job::Font { family, weight, italic } => {
                if ok && self.vm.web.fonts.add_web(&family, weight, italic, r.body) {
                    self.vm.page.change += 1;
                    self.vm.page.forget();
                }
            }
            Job::Page(q) => {
                let own = self.vm.web.url.clone();
                let blocked = r.error.is_some() || (q.mode != "no-cors" && !readable(&q, &own, &r));
                let id = Val::Num(f64::from(q.id));
                let args = if blocked {
                    vec![id, Val::Num(0.0), "".into(), Val::Null, Val::Null, r.error.unwrap_or_else(|| "CORS".into()).into()]
                } else {
                    let same = Url::parse(&r.url).is_some_and(|u| u.origin() == own.origin());
                    let shown = r.header("access-control-expose-headers").unwrap_or("").to_ascii_lowercase();
                    let open: Vec<&str> = shown.split(',').map(str::trim).collect();
                    let opaque = q.mode == "no-cors" && !same;
                    let mut heads = Vec::new();
                    for (k, v) in &r.headers {
                        let k = k.to_ascii_lowercase();
                        let fine = same || open.contains(&"*") || open.contains(&k.as_str()) || matches!(k.as_str(), "cache-control" | "content-language" | "content-length" | "content-type" | "expires" | "last-modified" | "pragma");
                        if fine && !opaque && k != "set-cookie" {
                            heads.push(self.vm.array(vec![k.into(), v.as_str().into()]));
                        }
                    }
                    let heads = self.vm.array(heads);
                    let body = buffer(&mut self.vm, if opaque { Vec::new() } else { r.body });
                    vec![id, Val::Num(if opaque { 0.0 } else { f64::from(r.status) }), r.url.into(), heads, body, Val::Null]
                };
                let _ = call(&mut self.vm, "done", &args, None);
            }
        }
    }

    /// Eine Antwort aus dem Netz
    pub fn feed(&mut self, id: u32, r: Response) {
        let Some(job) = self.load.jobs.remove(&id) else { return };
        self.load.hold.remove(&id);
        self.vm.start(LIMIT);
        self.finish(job, r);
        self.vm.run_jobs();
        self.inserted();
        self.advance();
    }

    /// Antwort der Oberfläche an eine eingebaute Seite
    pub fn called(&mut self, id: u32, answer: Result<String, String>) {
        self.vm.start(LIMIT);
        let (ok, v) = answer.map_or_else(|e| (false, e), |v| (true, v));
        let _ = call(&mut self.vm, "called", &[Val::Num(f64::from(id)), Val::Bool(ok), v.into()], None);
        self.settle();
    }

    /// Wünsche der Seite seit dem letzten Mal
    pub fn asks(&mut self) -> Vec<Ask> {
        let l = std::mem::take(&mut self.vm.web.asks);
        for a in &l {
            match a {
                Ask::Fetch(r) if r.kind == "xhr" => drop(self.load.jobs.insert(r.id, Job::Page(Box::new(r.clone())))),
                Ask::Abort(id) => drop(self.load.jobs.remove(id)),
                _ => {}
            }
        }
        l
    }

    // --- Takt --------------------------------------------------------------------------------

    fn settle(&mut self) {
        self.vm.run_jobs();
        self.inserted();
        self.advance();
    }

    /// Wann spätestens wieder `tick` nötig ist, in Millisekunden
    pub fn due(&self) -> Option<f64> {
        if self.vm.web.frames || self.vm.page.motion.active() || !self.vm.page.is_fresh() || self.vm.web.renewed || !self.vm.web.scripts.is_empty() || !self.load.waiting.is_empty() {
            return Some(0.0);
        }
        let now = self.vm.web.now();
        let t = self.vm.web.timers.iter().map(|t| t.due).chain(self.refresh.as_ref().map(|r| r.0)).reduce(f64::min)?;
        Some((t - now).max(0.0))
    }

    /// Fällige Zeitgeber, Animationsschritt, neues Layout. `draw` sagt, ob gleich gezeichnet wird.
    pub fn tick(&mut self, draw: bool) {
        let now = self.vm.web.now();
        for _ in 0..500 {
            // Zwischendurch soll auch gezeichnet werden.
            if self.vm.web.now() - now > 100.0 {
                break;
            }
            self.vm.start(LIMIT);
            let Some(i) = self.vm.web.timers.iter().enumerate().filter(|t| t.1.due <= now).min_by(|a, b| a.1.due.total_cmp(&b.1.due)).map(|t| t.0) else { break };
            let id = self.vm.web.timers[i].id;
            match self.vm.web.timers[i].every {
                Some(ms) => self.vm.web.timers[i].due = now + ms,
                None => drop(self.vm.web.timers.swap_remove(i)),
            }
            let _ = call(&mut self.vm, "timer", &[Val::Num(f64::from(id))], None);
            self.settle();
        }
        if self.refresh.as_ref().is_some_and(|r| r.0 <= now) {
            if let Some((_, url)) = self.refresh.take() {
                self.vm.web.asks.push(Ask::Go { url, method: "GET".into(), body: Vec::new(), kind: String::new(), replace: true, new_tab: false });
            }
        }
        self.vm.start(LIMIT);
        if draw {
            let stale = !self.vm.page.is_fresh();
            if self.vm.web.frames || stale {
                self.vm.web.frames = false;
                let _ = call(&mut self.vm, "frame", &[Val::Num(now)], None);
                self.settle();
            }
            self.layout();
            self.motion();
        }
        self.dirty |= std::mem::take(&mut self.vm.page.touched);
        self.images();
        self.vm.gc();
    }

    /// Übergänge und Animationen weiterbewegen und ihr Ende melden
    fn motion(&mut self) {
        let now = self.vm.web.now();
        if self.vm.page.animate(now) {
            self.dirty = true;
            if !self.vm.page.is_fresh() {
                flush(&mut self.vm);
            }
        }
        for (id, part, kind, name, secs) in std::mem::take(&mut self.vm.page.motion.told) {
            if !self.dom().connected(id) || name.starts_with('%') {
                continue;
            }
            let part = ["", "::before", "::after"][usize::from(part)];
            let _ = call(&mut self.vm, "motion", &[kind.into(), name.as_str().into(), Val::Num(f64::from(secs)), part.into()], Some(id));
            self.settle();
        }
    }

    pub fn layout(&mut self) {
        flush(&mut self.vm);
        if std::mem::take(&mut self.vm.web.renewed) {
            self.mark = None;
            self.vm.web.selection.clear();
            self.reveal();
            self.dirty = true;
            let t = self.vm.page.title();
            self.title = if t.is_empty() { self.vm.web.url.place() } else { t };
        }
        if std::mem::take(&mut self.vm.web.moved) {
            self.dirty = true;
        }
        for n in std::mem::take(&mut self.vm.web.needs) {
            match n {
                Need::Sheet(u) => {
                    self.vm.page.sheets.insert(u.clone(), None);
                    self.fetch(&u, "stylesheet", Job::Sheet(u.clone()), true);
                }
                Need::Image(u) => {
                    if !u.starts_with("blob:") && !self.vm.page.images.contains_key(&u) {
                        self.fetch(&u, "image", Job::Image(u.clone()), true);
                    }
                }
                Need::Font { url, family, weight, italic } => self.fetch(&url, "font", Job::Font { family, weight, italic }, false),
            }
        }
        if self.vm.web.ready == "interactive" && self.load.hold.is_empty() && self.load.any.is_empty() && self.load.defer.is_empty() && self.load.told.contains(&(ROOT, String::new())) {
            self.images();
            self.state("complete", "complete");
        }
    }

    /// Meldet fertige Bilder an ihre Elemente.
    fn images(&mut self) {
        let mut later = Vec::new();
        for n in std::mem::take(&mut self.load.waiting) {
            let Some(u) = self.dom().picture(n).map(str::to_string) else { continue };
            match self.vm.page.images.get(&u) {
                Some(p) => {
                    let ok = p.is_some();
                    if self.load.told.insert((n, u)) {
                        let _ = call(&mut self.vm, "loaded", &[Val::Bool(ok)], Some(n));
                        self.vm.run_jobs();
                    }
                }
                None if self.load.jobs.values().any(|j| matches!(j, Job::Image(i) if *i == u)) => later.push(n),
                None => {}
            }
        }
        let new = std::mem::take(&mut self.load.waiting);
        // Was noch lädt, meldet `finish`, sobald es da ist; nur lose Bilder merken wir uns.
        self.load.waiting = new;
        let loose: Vec<Id> = later.into_iter().filter(|n| !self.dom().connected(*n)).collect();
        if !loose.is_empty() {
            self.vm.web.images.extend(loose);
        }
    }

    // --- Eingaben ----------------------------------------------------------------------------

    fn full(&self, id: Id) -> Vec<char> {
        let v = self.dom().value(id);
        let hide = self.dom().attr(id, "type").is_some_and(|t| t.eq_ignore_ascii_case("password"));
        std::iter::once('\u{200b}').chain(v.chars().map(|c| if hide { '•' } else { c })).collect()
    }

    /// 16-Bit-Einheiten, wie Skripte sie zählen, in Zeichen und zurück
    fn chars(&self, id: Id, units: usize) -> usize {
        let mut n = 0;
        self.dom().value(id).chars().take_while(|c| {
            n += c.len_utf16();
            n <= units
        }).count() + 1
    }

    fn units(&self, id: Id, chars: usize) -> usize {
        self.dom().value(id).chars().take(chars.saturating_sub(1)).map(char::len_utf16).sum()
    }

    /// Schiebt den Inhalt eines Feldes, bis die Schreibmarke zu sehen ist.
    fn reveal(&mut self) {
        let Some(c) = self.vm.web.caret else { return };
        let at = if self.field.is_some_and(|f| f.0 == c.node && f.1 == c.to) { c.from } else { c.to };
        let (full, at) = (self.full(c.node), self.chars(c.node, at));
        let k = self.vm.page.scale;
        let Some((r, _)) = paint::caret(&self.vm.page.cmds, c.node, &full, at) else { return };
        let Some(a) = self.vm.page.area(c.node).cloned() else { return };
        let b = a.all();
        let old = self.vm.page.scroll.inner.get(&c.node).copied().unwrap_or_default();
        let (x, y) = (r.x0 / k, r.y0 / k);
        let (l, rr) = (b.x0 + a.border[3] + a.padding[3], b.x1 - a.border[1] - a.padding[1] - 1.5);
        let (t, bb) = (b.y0 + a.border[0], b.y1 - a.border[2]);
        let mut new = old;
        if x < l {
            new.0 += x - l;
        } else if x > rr {
            new.0 += x - rr;
        }
        if self.dom().tag(c.node) == "textarea" {
            if y < t {
                new.1 += y - t;
            } else if r.y1 / k > bb {
                new.1 += r.y1 / k - bb;
            }
        }
        if self.dom().value(c.node).is_empty() {
            new = (0.0, 0.0);
        }
        new = (new.0.max(0.0), new.1.max(0.0));
        if new != old {
            self.vm.page.scroll.inner.insert(c.node, new);
            self.vm.page.replan();
        }
    }

    fn element(&self, mut id: Id) -> Id {
        while !self.dom().is_element(id) {
            match self.dom().node(id).parent {
                Some(p) => id = p,
                None => break,
            }
        }
        id
    }

    /// Zeiger in Bildpunkten des Fensters. `kind`: move, down, up, menu, leave
    pub fn mouse(&mut self, kind: &str, x: f32, y: f32, button: u8, mods: u8) -> bool {
        self.vm.start(LIMIT);
        flush(&mut self.vm);
        let k = self.vm.page.scale;
        let hit = if kind == "leave" { None } else { self.vm.page.hit(x, y) };
        let node = hit.as_ref().map(|h| self.element(h.node));
        let text = node.is_some_and(|n| matches!(self.dom().tag(n), "input" | "textarea")) && hit.is_some();
        self.cursor = hit.as_ref().map_or("default".into(), |h| match &*h.cursor {
            "auto" if h.char.is_some() => "text".into(),
            "auto" => "default".into(),
            _ => h.cursor.clone(),
        });
        if self.vm.page.env.hover != node {
            self.vm.page.env.hover = node;
            if self.vm.page.uses_hover {
                self.vm.page.nudge();
            }
        }
        if matches!(kind, "down" | "up") {
            self.vm.web.touched = Some(std::time::Instant::now());
            self.vm.page.env.active = node.filter(|_| kind == "down");
            if self.vm.page.uses_hover {
                self.vm.page.nudge();
            }
        }
        if kind == "down" && button == 0 {
            self.mark = None;
            self.field = None;
            self.vm.web.selection.clear();
            self.dirty = true;
        }
        let args = [kind.into(), Val::Num(f64::from(x / k)), Val::Num(f64::from(y / k)), Val::Num(f64::from(button)), Val::Num(f64::from(mods)), Val::Undef];
        let stop = call(&mut self.vm, "mouse", &args, node).is_ok_and(|v| Vm::truthy(&v));
        self.settle();
        match kind {
            "down" if button == 0 && !stop => {
                flush(&mut self.vm);
                let node = node.unwrap_or(ROOT);
                if text && self.vm.page.env.focus == Some(node) {
                    let full = self.full(node);
                    let at = if self.dom().value(node).is_empty() { 1 } else { paint::offset(&self.vm.page.cmds, node, &full, x, y).unwrap_or(1).max(1) };
                    let u = self.units(node, at);
                    self.field = Some((node, u));
                    self.vm.web.caret = Some(web::Caret { node, from: u, to: u });
                    self.vm.page.nudge();
                } else if !text && hit.is_some_and(|h| h.char.is_some()) {
                    self.mark = paint::nearest(&self.vm.page.cmds, x, y, None).map(|p| (p, p));
                    self.marking = self.mark.is_some();
                }
            }
            "move" if self.field.is_some() => {
                let (node, from) = self.field.unwrap_or_default();
                let full = self.full(node);
                if let Some(at) = paint::offset(&self.vm.page.cmds, node, &full, x, y) {
                    let to = self.units(node, at.max(1));
                    self.vm.web.caret = Some(web::Caret { node, from: from.min(to), to: from.max(to) });
                    self.dirty = true;
                }
            }
            "move" if self.marking => {
                if let (Some(m), Some(p)) = (&mut self.mark, paint::nearest(&self.vm.page.cmds, x, y, None)) {
                    if m.1 != p {
                        m.1 = p;
                        self.dirty = true;
                    }
                }
            }
            "up" => {
                self.marking = false;
                self.field = None;
                if let Some((a, b)) = self.mark.filter(|m| m.0 != m.1) {
                    self.vm.web.selection = paint::selected(&self.vm.page.cmds, a, b).1;
                }
            }
            _ => {}
        }
        stop
    }

    /// Wählt das Wort oder den Absatz unter dem Zeiger aus.
    pub fn pick(&mut self, x: f32, y: f32, all: bool) {
        let Some((i, at)) = paint::nearest(&self.vm.page.cmds, x, y, None) else { return };
        if self.vm.web.caret.is_some() {
            return;
        }
        let full = paint::selected(&self.vm.page.cmds, (i, 0), (i, usize::MAX >> 1)).1;
        let c: Vec<char> = full.chars().collect();
        let word = |c: char| c.is_alphanumeric() || c == '_';
        let (mut a, mut b) = (at.min(c.len()), at.min(c.len()));
        if all {
            (a, b) = (0, c.len());
        } else {
            while a > 0 && word(c[a - 1]) {
                a -= 1;
            }
            while b < c.len() && word(c[b]) {
                b += 1;
            }
        }
        if a < b {
            self.mark = Some(((i, a), (i, b)));
            self.vm.web.selection = c[a..b].iter().collect();
            self.dirty = true;
        }
    }

    pub fn selection(&self) -> String {
        match self.vm.web.caret.filter(|c| c.from != c.to) {
            Some(c) => String::from_utf16_lossy(&self.dom().value(c.node).encode_utf16().skip(c.from).take(c.to - c.from).collect::<Vec<_>>()),
            None => self.vm.web.selection.clone(),
        }
    }

    /// Alles auf der Seite auswählen
    pub fn select_all(&mut self) {
        let n = self.vm.page.cmds.len();
        if n > 0 {
            self.mark = Some(((0, 0), (n - 1, usize::MAX >> 1)));
            let (a, b) = ((0, 0), (n - 1, usize::MAX >> 1));
            self.vm.web.selection = paint::selected(&self.vm.page.cmds, a, b).1;
            self.dirty = true;
        }
    }

    /// Sucht Text, markiert die nächste Stelle und rollt hin. Liefert Nummer und Anzahl der Treffer.
    pub fn search(&mut self, text: &str, back: bool) -> (usize, usize) {
        flush(&mut self.vm);
        let low = |c: char| c.to_lowercase().next().unwrap_or(c);
        let want: Vec<char> = text.chars().map(low).collect();
        let mut hits = Vec::new();
        if !want.is_empty() {
            for (i, _, t) in paint::texts(&self.vm.page.cmds) {
                let l: Vec<char> = t.chars().map(low).collect();
                let mut at = 0;
                while at + want.len() <= l.len() {
                    if l[at..].starts_with(&want) {
                        hits.push(((i, at), (i, at + want.len())));
                        at += want.len();
                    } else {
                        at += 1;
                    }
                }
            }
        }
        self.dirty = true;
        let old = self.mark.take();
        if hits.is_empty() {
            return (0, 0);
        }
        // Beim Weitertippen bleibt die Marke auf derselben Stelle, wenn sie noch passt.
        let same = |o: &((usize, usize), (usize, usize))| o.1 .1 - o.0 .1 == want.len();
        let n = hits.len();
        let i = match old {
            None => 0,
            Some(o) if back => hits.iter().rposition(|h| h.0 < o.0).unwrap_or(n - 1),
            Some(o) => hits.iter().position(|h| if same(&o) { h.0 > o.0 } else { h.0 >= o.0 }).unwrap_or(0),
        };
        self.mark = Some(hits[i]);
        self.vm.web.selection = text.into();
        if let Some(r) = paint::char_rect(&self.vm.page.cmds[hits[i].0 .0], hits[i].0 .1, hits[i].1 .1) {
            let (k, h) = (self.vm.page.scale, self.vm.page.env.height);
            let y = r.y0 / k;
            if y < 60.0 || y > h - 80.0 {
                let s = self.vm.page.scroll.page;
                web::scroll_to(&mut self.vm, ROOT, s.0, s.1 + y - h * 0.4);
                self.settle();
            }
        }
        (i + 1, n)
    }

    /// Fragt die Seite, ob sie das Rollen selbst übernimmt.
    pub fn wheel_event(&mut self, x: f32, y: f32, dx: f32, dy: f32, mods: u8) -> bool {
        flush(&mut self.vm);
        let k = self.vm.page.scale;
        let node = self.vm.page.hit(x, y).map(|h| self.element(h.node));
        self.vm.start(LIMIT);
        let d = self.vm.array(vec![Val::Num(f64::from(dx)), Val::Num(f64::from(dy))]);
        let args = ["wheel".into(), Val::Num(f64::from(x / k)), Val::Num(f64::from(y / k)), Val::Num(0.0), Val::Num(f64::from(mods)), d];
        let stop = call(&mut self.vm, "mouse", &args, node).is_ok_and(|v| Vm::truthy(&v));
        self.settle();
        stop
    }

    /// Rollt den Bereich unter dem Zeiger, sonst die Seite. Liefert, ob sich etwas bewegt hat.
    pub fn wheel(&mut self, x: f32, y: f32, dx: f32, dy: f32, mods: u8, ask: bool) -> bool {
        if ask && self.wheel_event(x, y, dx, dy, mods) {
            return true;
        }
        flush(&mut self.vm);
        let node = self.vm.page.hit(x, y).map(|h| self.element(h.node));
        let mut n = node;
        while let Some(id) = n {
            n = self.dom().node(id).parent;
            let Some(s) = self.vm.page.styles.get(&id).cloned() else { continue };
            if (s.overflow_y != Overflow::Scroll && s.overflow_x != Overflow::Scroll) || matches!(self.dom().tag(id), "html" | "body" | "input") {
                continue;
            }
            let old = self.vm.page.scroll.inner.get(&id).copied().unwrap_or_default();
            web::scroll_to(&mut self.vm, id, old.0 + dx, old.1 + dy);
            if self.vm.page.scroll.inner.get(&id).copied().unwrap_or_default() != old {
                self.settle();
                self.dirty = true;
                return true;
            }
        }
        let old = self.vm.page.scroll.page;
        web::scroll_to(&mut self.vm, ROOT, old.0 + dx, old.1 + dy);
        let moved = self.vm.page.scroll.page != old;
        if moved {
            self.settle();
            self.dirty = true;
        }
        moved
    }

    /// Taste gedrückt oder losgelassen; `true`, wenn die Seite sie verbraucht hat.
    pub fn key(&mut self, down: bool, key: &str, code: &str, mods: u8, repeat: bool) -> bool {
        self.vm.start(LIMIT);
        self.vm.web.touched = Some(std::time::Instant::now());
        let args = [if down { "down" } else { "up" }.into(), key.into(), code.into(), Val::Num(f64::from(mods)), Val::Bool(repeat)];
        let used = call(&mut self.vm, "key", &args, None).is_ok_and(|v| Vm::truthy(&v));
        self.settle();
        self.field = None;
        if down && self.vm.web.caret.is_some() {
            flush(&mut self.vm);
            self.reveal();
            self.dirty = true;
            self.blink = true;
        }
        used
    }

    /// Eingefügter Text aus der Zwischenablage
    pub fn paste(&mut self, text: &str) -> bool {
        self.vm.start(LIMIT);
        let used = call(&mut self.vm, "typed", &[text.into()], None).is_ok_and(|v| Vm::truthy(&v));
        self.settle();
        used
    }

    pub fn fill(&mut self, user: &str, password: &str) -> bool {
        self.vm.start(LIMIT);
        let used = call(&mut self.vm, "fill", &[user.into(), password.into()], None).is_ok_and(|v| Vm::truthy(&v));
        self.settle();
        used
    }

    /// Auswahl in einer Liste
    pub fn choose(&mut self, select: Id, index: usize) {
        self.vm.start(LIMIT);
        let _ = call(&mut self.vm, "choose", &[index.into()], Some(select));
        self.settle();
    }

    /// Liste unter dem Zeiger: Lage und Einträge, damit die Oberfläche sie zeigen kann
    pub fn list_at(&mut self, x: f32, y: f32) -> Option<(Id, Rect, Vec<(String, bool)>)> {
        let n = self.vm.page.hit(x, y).map(|h| self.element(h.node))?;
        let s = up(self.dom(), n, |i| self.dom().tag(i) == "select").filter(|s| self.dom().attr(*s, "disabled").is_none())?;
        let r = self.vm.page.bounds(s)?;
        let on = self.dom().chosen(s);
        let l = self.dom().options(s).into_iter().map(|o| (self.dom().attr(o, "label").map_or_else(|| self.dom().text(o).split_whitespace().collect::<Vec<_>>().join(" "), str::to_string), Some(o) == on)).collect();
        Some((s, r, l))
    }

    /// Link oder Bild unter dem Zeiger, mit vollständiger Adresse
    pub fn link_at(&self, x: f32, y: f32) -> Option<String> {
        let h = self.vm.page.hit(x, y)?;
        self.vm.page.link_at(h.node).and_then(|l| self.base().resolve(l)).map(|u| u.to_string())
    }

    pub fn resize(&mut self, w: f32, h: f32, scale: f32) {
        let e = &mut self.vm.page.env;
        if (e.width, e.height, self.vm.page.scale) == (w, h, scale) {
            return;
        }
        (e.width, e.height) = (w, h);
        self.vm.page.scale = scale;
        self.vm.page.change += 1;
        self.vm.start(LIMIT);
        let _ = call(&mut self.vm, "resized", &[], None);
        self.settle();
    }

    /// Zurück oder vor innerhalb derselben Seite
    pub fn popped(&mut self, state: &str, url: &str, scroll: f32) {
        self.vm.start(LIMIT);
        let state = if state.is_empty() { "null" } else { state };
        let _ = call(&mut self.vm, "popped", &[state.into(), url.into()], None);
        self.settle();
        flush(&mut self.vm);
        web::scroll_to(&mut self.vm, ROOT, 0.0, scroll);
        self.dirty = true;
    }

    pub fn leave(&mut self) {
        self.vm.start(Duration::from_millis(500));
        let _ = call(&mut self.vm, "leave", &[], None);
        self.vm.run_jobs();
    }

    /// Führt fremdes Skript im Namen des Browsers aus, etwa vom Werbeblocker.
    pub fn eval(&mut self, src: &str) -> Option<String> {
        self.vm.start(LIMIT);
        let r = self.vm.eval(src);
        let r = match r {
            Ok(v) => self.vm.string(&v).ok(),
            Err(e) => {
                self.vm.report(&e);
                None
            }
        };
        self.settle();
        r
    }

    pub fn paint(&mut self, out: &mut Pixmap) {
        let fonts = self.vm.web.fonts.clone();
        let p = &self.vm.page;
        let blue = Color(110, 140, 255, 90);
        let mut marks = Vec::new();
        if let Some((a, b)) = self.mark.filter(|m| m.0 != m.1) {
            marks.extend(paint::selected(&p.cmds, a, b).0.into_iter().map(|r| (r, blue)));
        }
        if let Some(c) = self.vm.web.caret {
            let full = self.full(c.node);
            if c.from != c.to {
                marks.extend(paint::marked(&p.cmds, c.node, &full, self.chars(c.node, c.from), self.chars(c.node, c.to)).into_iter().map(|r| (r, blue)));
            } else if self.blink {
                if let Some((r, color)) = paint::caret(&p.cmds, c.node, &full, self.chars(c.node, c.to)) {
                    let color = if full.len() == 1 { p.styles.get(&c.node).map_or(color, |s| s.color) } else { color };
                    marks.push((Rect { x0: r.x0.round(), x1: r.x0.round() + (p.scale * 1.2).round().max(1.0), ..r }, color));
                }
            }
        }
        self.vm.page.show(&fonts, marks, out);
        self.dirty = false;
    }

    /// Ein Objekt der Seite ist ein Knoten?
    pub fn node_of(&self, v: &Val) -> Option<Id> {
        if let Kind::Node(n) = self.vm.o(v.obj()?).kind { Some(n) } else { None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::NoHost;

    fn on_stack(f: impl FnOnce() + Send + 'static) {
        std::thread::Builder::new().stack_size(512 << 20).spawn(f).unwrap().join().unwrap();
    }

    /// Lädt die Seite und beantwortet Anfragen aus der Liste.
    fn open(html: &str, files: &[(&str, &str, &str)]) -> Tab {
        let mut t = Tab::new(Url::parse("https://a.test/p/x.html").unwrap(), html, "", (400.0, 300.0), 1.0, false, Rc::new(Fonts::default()), Box::new(NoHost));
        for _ in 0..12 {
            t.tick(true);
            serve(&mut t, files);
        }
        t
    }

    fn serve(t: &mut Tab, files: &[(&str, &str, &str)]) -> Vec<Ask> {
        let mut rest = Vec::new();
        for a in t.asks() {
            match a {
                Ask::Fetch(r) => {
                    let f = files.iter().find(|f| f.0 == r.url);
                    let mut headers = vec![("content-type".to_string(), "text/plain".to_string())];
                    headers.extend(f.filter(|f| !f.2.is_empty()).map(|f| ("access-control-allow-origin".to_string(), f.2.to_string())));
                    t.feed(r.id, Response { status: if f.is_some() { 200 } else { 404 }, url: r.url, headers, body: f.map_or(Vec::new(), |f| f.1.into()), error: None });
                }
                a => rest.push(a),
            }
        }
        rest
    }

    fn js(t: &mut Tab, s: &str) -> String {
        t.eval(s).unwrap_or_else(|| t.vm.errors.join("\n"))
    }

    #[test]
    fn scripts_run_in_order() {
        on_stack(|| {
            let files = [("https://a.test/p/1.js", "o.push('1')", ""), ("https://a.test/2.js", "o.push('2'); document.write('<i id=w>w</i>')", ""), ("https://a.test/p/m.js", "export default 'm'", "")];
            let mut t = open("<title> A  b </title><script>var o=[document.readyState];onload=()=>o.push('load');document.addEventListener('DOMContentLoaded',()=>o.push('dcl'))</script><script defer src=1.js></script><script type=module>import m from './m.js'; o.push(m)</script><script src=/2.js></script><script>o.push(w.id, typeof fehlt); fehlt()</script>", &files);
            assert_eq!(js(&mut t, "o.join()"), "loading,2,w,undefined,1,m,dcl,load");
            assert!(t.vm.errors[0].starts_with("ReferenceError: fehlt"), "{:?}", t.vm.errors);
            assert_eq!(t.title, "A b");
        });
    }

    #[test]
    fn strangers_stay_private() {
        on_stack(|| {
            let files = [("https://b.test/zu", "geheim", ""), ("https://b.test/auf", "offen", "*"), ("https://b.test/fein", "ja", "https://a.test"), ("https://a.test/eigen", "eigen", "")];
            let mut t = open("<script>var o=[];for(const u of ['https://b.test/zu','https://b.test/auf','https://b.test/fein','/eigen'])fetch(u).then(r=>r.text()).then(x=>o.push(x),e=>o.push(e.name));fetch('https://b.test/auf',{credentials:'include'}).catch(()=>o.push('nein'))</script>", &files);
            assert_eq!(js(&mut t, "o.sort().join()"), "TypeError,eigen,ja,nein,offen");
            assert_eq!(js(&mut t, "(()=>{try{return window.oxide.call('x')}catch(e){return 'kein Zugriff'}})()"), "kein Zugriff");
        });
    }

    #[test]
    fn typing_and_clicking() {
        on_stack(|| {
            let html = "<body style='margin:0'><form action=/s><input id=q name=q style='width:200px;height:30px;display:block'><input type=checkbox id=c name=c style='margin:0;display:block'><a id=l href='y.html?a=1' style='display:block;height:20px'>Link</a><textarea id=t></textarea></form>";
            let mut t = open(html, &[]);
            let click = |t: &mut Tab, x, y| {
                for k in ["move", "down", "up"] {
                    t.mouse(k, x, y, 0, 0);
                }
            };
            click(&mut t, 50.0, 15.0);
            for k in ["H", "a", "x", "Backspace", "l", "ArrowLeft", "ö", "End", "ü"] {
                assert!(t.key(true, k, "", 0, false), "{k}");
            }
            assert_eq!(js(&mut t, "q.value+document.activeElement.id+q.selectionStart"), "Haölüq5");
            assert!(t.key(true, "a", "KeyA", 1, false));
            assert_eq!(t.selection(), "Haölü");
            t.paste("neu\nzwei");
            assert_eq!(js(&mut t, "q.value"), "neu zwei");
            click(&mut t, 5.0, 36.0);
            assert_eq!(js(&mut t, "String(c.checked)"), "true");
            click(&mut t, 5.0, 55.0);
            let asks = serve(&mut t, &[]);
            assert!(matches!(&asks[..], [Ask::Go { url, .. }] if url == "https://a.test/p/y.html?a=1"), "{asks:?}");
            js(&mut t, "q.focus()");
            t.key(true, "Enter", "Enter", 0, false);
            let asks = serve(&mut t, &[]);
            assert!(matches!(&asks[..], [Ask::Go { url, .. }] if url == "https://a.test/s?q=neu+zwei&c=on"), "{asks:?}");
            t.tick(true);
            let mut out = Pixmap::new(400, 300);
            t.paint(&mut out);
        });
    }

    /// Ein Skript des Werbeblockers darf die Skripte der Seite nicht verdrängen.
    #[test]
    fn filter_script_runs_before_the_page() {
        on_stack(|| {
            let html = "<script>var o=[typeof vorher,document.readyState]</script><script>o.push('zwei')</script>";
            let mut t = Tab::with(Url::parse("https://a.test/").unwrap(), html, "", (400.0, 300.0), 1.0, false, Rc::new(Fonts::default()), Box::new(NoHost), "", "window.vorher=1;Promise.resolve().then(()=>{})");
            assert_eq!(t.eval("o.join()").as_deref(), Some("number,loading,zwei"));
        });
    }

    #[test]
    fn small_helpers() {
        let b = Url::parse("https://a.de/css/x.css").unwrap();
        assert_eq!(absolute("@import 'y.css';a{b:url( ../i.png )}c{d:url(\"data:x,(\")}", &b), "@import 'https://a.de/css/y.css';a{b:url(\"https://a.de/i.png\")}c{d:url(\"data:x,(\")}");
        assert_eq!(data("data:text/plain;base64,SGFsbG8=").unwrap().body, b"Hallo");
        assert_eq!(data("data:,a%20b").unwrap().body, b"a b");
    }

    /// Ein Übergang braucht Zeit, meldet sein Ende und landet genau auf dem Ziel.
    #[test]
    fn transitions_and_animations_run() {
        on_stack(|| {
        let mut t = open("<style>#a{opacity:1;width:10px;transition:opacity 80ms linear,width .08s linear}#a.x{opacity:0;width:110px}@keyframes k{from{transform:translateX(0)}to{transform:translateX(100px)}}#b{animation:k 60ms linear both}</style><div id=a>A</div><div id=b>B</div><script>var l=[];for(const e of ['transitionend','animationstart','animationend'])addEventListener(e,v=>l.push(e+':'+(v.propertyName||v.animationName)))</script>", &[]);
        t.tick(true);
        js(&mut t, "a.offsetWidth;a.className='x';a.offsetWidth");
        std::thread::sleep(std::time::Duration::from_millis(40));
        t.tick(true);
        let part: f32 = js(&mut t, "getComputedStyle(a).opacity").parse().unwrap();
        assert!(part > 0.05 && part < 0.8, "{part}");
        assert!(t.vm.page.motion.active() && t.due() == Some(0.0));
        std::thread::sleep(std::time::Duration::from_millis(70));
        t.tick(true);
        t.tick(true);
        assert!(t.vm.errors.is_empty(), "{:?}", t.vm.errors);
        assert_eq!(js(&mut t, "[getComputedStyle(a).opacity,a.offsetWidth,b.getBoundingClientRect().left-a.getBoundingClientRect().left,l.sort().join()].join('|')"), "0|110|100|animationend:k,animationstart:k,transitionend:opacity,transitionend:width");
        assert!(!t.vm.page.motion.active());
        js(&mut t, "a.animate([{opacity:1},{opacity:.5}],{duration:30}).finished.then(()=>l.push('fertig'))");
        t.tick(true);
        assert!(js(&mut t, "getComputedStyle(a).opacity").parse::<f32>().unwrap() > 0.4);
        std::thread::sleep(std::time::Duration::from_millis(40));
        t.tick(true);
        t.tick(true);
        assert_eq!(js(&mut t, "getComputedStyle(a).opacity+l.at(-1)"), "0fertig");
        });
    }

    /// Schattenbäume aus dem HTML gelten sofort, eigene Elemente übernehmen sie, und geteilte Stylesheets wirken in allen.
    #[test]
    fn shadow_trees_from_html_and_shared_sheets() {
        on_stack(|| {
            let mut t = open("<x-a id=a><template shadowrootmode=open><style>:host{display:block;width:50px}b{display:block;height:7px}</style><b></b><slot></slot><x-b></x-b></template><i id=i>x</i></x-a><x-c id=c></x-c><x-c id=d></x-c>", &[]);
            assert_eq!(js(&mut t, "[a.offsetWidth,a.shadowRoot.querySelector('b').offsetHeight,a.shadowRoot.host===a,a.querySelector('template'),a.shadowRoot.mode].join()"), "50,7,true,,open");
            js(&mut t, "var s=new CSSStyleSheet;s.replaceSync(':host{display:block;width:30px}p{margin:0;height:9px}');customElements.define('x-c',class extends HTMLElement{constructor(){super();this.attachShadow({mode:'open'}).adoptedStyleSheets=[s];this.shadowRoot.innerHTML='<p></p>'}});customElements.define('x-b',class extends HTMLElement{connectedCallback(){this.textContent='da'}})");
            t.tick(true);
            assert_eq!(js(&mut t, "[c.offsetWidth,d.offsetWidth,d.offsetHeight,a.shadowRoot.querySelector('x-b').textContent,a.offsetWidth].join()"), "30,30,9,da,50");
            js(&mut t, "s.replaceSync(':host{display:block;width:40px}p{margin:0;height:4px}')");
            assert_eq!(js(&mut t, "[c.offsetWidth,d.offsetHeight,document.adoptedStyleSheets.length].join()"), "40,4,0");
            js(&mut t, "c.shadowRoot.adoptedStyleSheets=[]");
            assert_eq!(js(&mut t, "[c.shadowRoot.querySelector('p').offsetHeight,d.offsetWidth,a.attachShadow({mode:'open'}).childNodes.length].join()"), "0,40,0");
        });
    }

    /// Regeln der Seite färben auch die Teile eines SVG, und Änderungen daran werden gezeichnet.
    #[test]
    fn page_rules_paint_svg_parts() {
        on_stack(|| {
            let mut t = open("<style>:root{--k:#00f}body{margin:0}.l .t{fill:var(--k)}.l.x .t{fill:#0f0}.w{display:none}</style><svg id=v class=l width=20 height=20 viewBox='0 0 20 20' style='display:block'><g><path class=t fill=red d='M0 0h20v20H0z'/><path class=w d='M0 0h20v20H0z'/></g></svg>", &[]);
            let mut p = Pixmap::new(400, 300);
            t.paint(&mut p);
            assert_eq!(p.data[10 * 400 + 10], [0, 0, 255, 255]);
            js(&mut t, "v.classList.add('x')");
            t.tick(true);
            t.paint(&mut p);
            assert_eq!(p.data[10 * 400 + 10], [0, 255, 0, 255]);
        });
    }

    /// Auch was laufen darf, sobald es da ist, kommt nicht vor den Skripten darüber dran.
    #[test]
    fn async_scripts_wait_for_those_above() {
        on_stack(|| {
            let mut t = Tab::new(Url::parse("https://a.test/p/x.html").unwrap(), "<script src=a.js></script><script>l.push(2)</script><script async src=c.js onload='l.push(4)'></script>", "", (400.0, 300.0), 1.0, false, Rc::new(Fonts::default()), Box::new(NoHost));
            let mut asks: Vec<Request> = t.asks().into_iter().filter_map(|a| if let Ask::Fetch(r) = a { Some(r) } else { None }).collect();
            asks.sort_by_key(|r| r.url.ends_with("a.js"));
            for r in asks {
                let body = if r.url.ends_with("a.js") { "var l=[1]" } else { "l.push(3)" };
                t.feed(r.id, Response { status: 200, url: r.url, headers: Vec::new(), body: body.into(), error: None });
            }
            assert_eq!(js(&mut t, "l.join()"), "1,2,3,4");
        });
    }

    /// Misst ein Skript nach einer Änderung etwas aus, ist das Layout schon neu; gezeichnet werden muss trotzdem.
    #[test]
    fn measured_changes_are_drawn_too() {
        on_stack(|| {
            let mut t = open("<div id=a>A</div>", &[]);
            t.tick(true);
            t.paint(&mut Pixmap::new(100, 100));
            assert!(!t.dirty);
            js(&mut t, "a.style.width='30px';a.offsetWidth");
            assert_eq!(t.due(), Some(0.0));
            t.tick(true);
            assert!(t.dirty);
        });
    }

    /// Nur Geändertes zu zeichnen muss dasselbe Bild ergeben wie alles neu zu zeichnen.
    #[test]
    fn partial_painting_matches_full_painting() {
        on_stack(|| {
            let mut t = open("<style>body{margin:0;background:#eef;font:14px serif}.k{margin:10px;padding:8px;border-radius:9px;background:#fff;box-shadow:0 4px 12px rgba(0,0,0,.4);transition:none}.k.an{background:linear-gradient(red,blue);transform:rotate(3deg)}#kopf{position:fixed;top:0;left:0;right:0;height:30px;background:rgba(0,80,0,.5)}#o{opacity:.5}#s{height:80px;overflow:auto;border-radius:12px;background:#dde}.t{height:50px;margin:5px;background:#a52}</style><div id=kopf>Kopf</div><div id=l></div><div id=s><div class=t></div><div class=t></div><div class=t></div></div><div id=o class=k><div class=k>innen</div></div><svg id=v width=40 height=40><circle id=c cx=20 cy=20 r=10 fill=red /></svg><div style='height:900px'></div><p>Ende</p><script>for(let i=0;i<9;i++)l.innerHTML+='<div class=k id=k'+i+'>Kasten '+i+'</div>'</script>", &[]);
            let (mut a, mut b) = (Pixmap::new(400, 300), Pixmap::new(400, 300));
            let steps = ["scrollTo(0,37)", "k1.className='k an'", "scrollTo(0,200)", "k3.textContent='neu'", "k4.remove()", "scrollTo(0,420)", "s.scrollTop=33", "o.style.opacity=.8", "o.firstChild.className='k an'", "c.setAttribute('fill','blue')", "scrollTo(0,380)", "o.insertAdjacentHTML('beforebegin','<div class=k>dazu</div>')", "o.style.opacity=1", "scrollTo(0,1200)", "scrollTo(0,0)", "kopf.style.height='60px'", "s.style.display='none'", "document.body.style.background='#fed'"];
            for s in steps {
                js(&mut t, s);
                t.tick(true);
                t.paint(&mut a);
                let fonts = t.vm.web.fonts.clone();
                t.vm.page.paint(&fonts, &mut b);
                let n = a.data.iter().zip(&b.data).filter(|(x, y)| (0..4).any(|i| x[i].abs_diff(y[i]) > 1)).count();
                let at = a.data.iter().zip(&b.data).position(|(x, y)| x != y).map(|i| (i % 400, i / 400));
                assert_eq!(n, 0, "nach {s}, zuerst bei {at:?}");
            }
        });
    }
}
