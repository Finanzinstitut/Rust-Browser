//! Jeder Tab läuft auf einem eigenen Faden: Er lädt, rechnet und zeichnet, ohne die Oberfläche aufzuhalten.

use crate::jar::From;
use crate::net::{explain, Net, Page as Place};
use crate::pages;
use crate::store::Store;
use oxide_core::adblock::Verdict;
use oxide_engine::dom::{Id, ROOT};
use oxide_engine::font::{self, Face, Fonts};
use oxide_engine::raster::{Pixmap, Rect};
use oxide_engine::tab::{wrap, Tab};
use oxide_engine::url::Url;
use oxide_engine::web::{Ask, Host, Request, Response};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const CTRL: u8 = 1;
pub const SHIFT: u8 = 2;
pub const ALT: u8 = 4;

/// Was alle Tabs teilen
pub struct World {
    pub net: Net,
    pub store: Store,
    pub news: Mutex<Sender<(u32, News)>>,
    /// Weckt die Oberfläche.
    pub wake: Box<dyn Fn() + Send + Sync>,
}

impl World {
    pub fn tell(&self, tab: u32, n: News) {
        if let Ok(s) = self.news.lock() {
            let _ = s.send((tab, n));
        }
        (self.wake)();
    }
}

/// Vom Tab an die Oberfläche
#[derive(Debug)]
pub enum News {
    /// Ein neues Bild liegt bereit.
    Frame,
    Page { url: String, title: String, loading: bool, back: bool, forward: bool },
    Cursor(String),
    /// Ziel des Links unter dem Zeiger
    Hover(String),
    Icon(Pixmap),
    Copy(String),
    NewTab { url: String, front: bool },
    Close,
    Say(String),
    Download { url: String, name: String, referrer: String },
    List { rect: Rect, node: Id, items: Vec<(String, bool)> },
    Menu { x: f32, y: f32, link: String, selection: String, edit: bool },
    Blocked(u32),
    /// Ein Anmeldeformular ist da (oder wieder weg).
    Form(bool),
    /// Gerade abgeschickte Zugangsdaten
    Login { url: String, user: String, pass: String },
    /// Aufruf einer eigenen Seite; `id` enthält auch die Nummer des Dokuments.
    Call { id: u64, method: String, args: Value },
    /// Suche auf der Seite: Nummer und Anzahl der Treffer
    Found(usize, usize),
    /// Fortschritt eines Downloads: geladen und Größe
    Progress(u64, u64),
    Loaded(Result<std::path::PathBuf, String>),
    /// Ergebnis einer Hintergrundarbeit der Oberfläche
    Done(&'static str, Result<Value, String>),
    Update(Option<crate::release::Release>),
    Ready(Result<Vec<u8>, String>),
    /// Taste, die die Seite nicht brauchte
    Key { key: String, mods: u8 },
    Crash,
}

/// Von der Oberfläche an den Tab
pub enum To {
    Go(String),
    Reload(bool),
    Stop,
    Move(i32),
    Size(usize, usize, f32),
    Show(bool),
    Dark(bool),
    Mouse { kind: &'static str, x: f32, y: f32, button: u8, mods: u8, clicks: u8 },
    Wheel { x: f32, y: f32, dx: f32, dy: f32, mods: u8 },
    Key { down: bool, key: String, code: String, mods: u8, repeat: bool },
    Paste(String),
    Copy { cut: bool },
    SelectAll,
    /// Nur zur Fehlersuche
    Eval(String),
    Fill { user: String, pass: String },
    Choose(Id, usize),
    Answer(u64, Result<Value, String>),
    Find(String, bool),
    /// Intern: Antworten aus dem Netz
    Page(u32, Box<Response>),
    File(u32, u32, Box<Response>),
    Icon(u32, Box<Response>),
    Quit,
}

/// Das zuletzt fertige Bild; Tab und Oberfläche tauschen es nur aus.
pub type Front = Arc<Mutex<Pixmap>>;

pub struct Remote {
    to: Sender<To>,
    pub front: Front,
}

impl Remote {
    pub fn send(&self, t: To) {
        let _ = self.to.send(t);
    }
}

impl Drop for Remote {
    fn drop(&mut self) {
        self.send(To::Quit);
    }
}

pub fn faces() -> Vec<Face> {
    static ALL: OnceLock<Vec<Face>> = OnceLock::new();
    ALL.get_or_init(font::installed).clone()
}

pub fn start(world: Arc<World>, id: u32, size: (usize, usize, f32), dark: bool, back: Vec<(String, String)>, first: To) -> Remote {
    let (to, from) = channel();
    let front: Front = Arc::new(Mutex::new(Pixmap::new(0, 0)));
    let (f, t, w) = (front.clone(), to.clone(), world.clone());
    let run = move || {
        let work = std::panic::AssertUnwindSafe(|| {
            let mut w = Worker::new(w, id, t, f, size, dark);
            w.past = back.into_iter().map(|(url, title)| Step { url, title, ..Step::default() }).collect();
            w.at = w.past.len().saturating_sub(1);
            w.take(first);
            w.run(&from);
        });
        if std::panic::catch_unwind(work).is_err() {
            world.tell(id, News::Crash);
        }
    };
    // Viel Stapel für tief verschachtelte Seiten; belegt wird nur, was gebraucht wird.
    let _ = std::thread::Builder::new().name(format!("tab-{id}")).stack_size(256 << 20).spawn(run);
    Remote { to, front }
}

struct Side {
    world: Arc<World>,
    session: Rc<std::cell::RefCell<HashMap<String, Vec<(String, String)>>>>,
}

impl Host for Side {
    fn cookies(&mut self, url: &str) -> String {
        Url::parse(url).map_or_else(String::new, |u| self.world.net.jar.get(&u, From::Same, true))
    }
    fn set_cookie(&mut self, url: &str, line: &str) {
        if let Some(u) = Url::parse(url) {
            self.world.net.jar.set(&u, line, true);
        }
    }
    fn session(&mut self, origin: &str, change: Option<(Option<&str>, Option<&str>)>) -> Vec<(String, String)> {
        let mut all = self.session.borrow_mut();
        let l = all.entry(origin.into()).or_default();
        match change {
            None => return l.clone(),
            Some((None, _)) => l.clear(),
            Some((Some(k), v)) => {
                match (l.iter().position(|e| e.0 == k), v) {
                    (Some(i), Some(v)) => l[i].1 = v.into(),
                    (Some(i), None) => drop(l.remove(i)),
                    (None, Some(v)) => l.push((k.into(), v.into())),
                    (None, None) => {}
                }
            }
        }
        Vec::new()
    }
    fn load(&mut self, origin: &str) -> Vec<(String, String)> {
        self.world.store.load(origin)
    }
    fn save(&mut self, origin: &str, key: Option<&str>, value: Option<&str>) {
        self.world.store.save(origin, key, value);
    }
    fn random(&mut self, out: &mut [u8]) {
        rand::RngCore::fill_bytes(&mut rand::rngs::OsRng, out);
    }
    fn agent(&self) -> String {
        crate::net::AGENT.into()
    }
}

#[derive(Clone, Default)]
struct Step {
    url: String,
    title: String,
    state: String,
    scroll: f32,
    /// Gleiche Nummer heißt: dieselbe geladene Seite
    doc: u32,
}

#[derive(Clone, Copy, PartialEq)]
enum Push {
    New,
    Replace,
    /// Zu einem Eintrag, den es im Verlauf schon gibt
    To(usize),
}

struct Worker {
    world: Arc<World>,
    id: u32,
    me: Sender<To>,
    front: Front,
    spare: Pixmap,
    size: (usize, usize, f32),
    dark: bool,
    shown: bool,
    tab: Option<Tab>,
    fonts: Rc<Fonts>,
    session: Rc<std::cell::RefCell<HashMap<String, Vec<(String, String)>>>>,
    past: Vec<Step>,
    at: usize,
    doc: u32,
    /// Zählt Ladevorgänge; Antworten zu alten werden verworfen.
    serial: u32,
    coming: Option<(Push, String)>,
    place: Arc<Place>,
    /// Bis dahin darf die alte Seite stehen bleiben, solange der neuen Stylesheets fehlen.
    hold: Option<Instant>,
    glide: (f32, f32, f32, f32),
    last: Instant,
    drawn: Instant,
    touched: Option<Instant>,
    told: (String, String, bool, bool, bool),
    cursor: String,
    hover: String,
    form: bool,
    creds: Option<(String, String)>,
    blocked: u32,
    /// Klassen und Kennungen, die der Werbeblocker schon kennt
    known: HashSet<String>,
    exceptions: Option<HashSet<String>>,
    checked: (u64, Instant),
    blink: Instant,
    icon: Option<String>,
    aborted: HashSet<u32>,
}

const FRAME: Duration = Duration::from_micros(15_500);

impl Worker {
    fn new(world: Arc<World>, id: u32, me: Sender<To>, front: Front, size: (usize, usize, f32), dark: bool) -> Worker {
        let now = Instant::now();
        Worker {
            world, id, me, front, spare: Pixmap::new(0, 0), size, dark, shown: true, tab: None, fonts: Rc::new(Fonts::new(faces())), session: Rc::default(), past: Vec::new(), at: 0, doc: 0, serial: 0, coming: None,
            place: Arc::new(Place { url: String::new(), blocked: AtomicU32::new(0) }), hold: None, glide: (0.0, 0.0, 0.0, 0.0), last: now, drawn: now, touched: None, told: Default::default(), cursor: "default".into(), hover: String::new(), form: false, creds: None, blocked: 0,
            known: HashSet::new(), exceptions: None, checked: (0, now), blink: now, icon: None, aborted: HashSet::new(),
        }
    }

    fn tell(&self, n: News) {
        self.world.tell(self.id, n);
    }

    fn run(&mut self, from: &Receiver<To>) {
        loop {
            let wait = self.wait();
            let first = match from.recv_timeout(wait) {
                Ok(m) => Some(m),
                Err(RecvTimeoutError::Timeout) => None,
                Err(_) => return,
            };
            let mut list: Vec<To> = first.into_iter().chain(from.try_iter().take(400)).collect();
            // Von mehreren Bewegungen des Zeigers hintereinander zählt nur die letzte.
            let mut i = 0;
            while i + 1 < list.len() {
                if matches!((&list[i], &list[i + 1]), (To::Mouse { kind: "move", .. }, To::Mouse { kind: "move", .. })) {
                    list.remove(i);
                } else {
                    i += 1;
                }
            }
            for m in list {
                if matches!(m, To::Quit) {
                    if let Some(t) = &mut self.tab {
                        t.leave();
                    }
                    return;
                }
                self.take(m);
                self.serve();
            }
            self.beat();
        }
    }

    fn wait(&self) -> Duration {
        let long = Duration::from_secs(5);
        let Some(t) = &self.tab else { return long };
        let next = FRAME.saturating_sub(self.drawn.elapsed());
        if self.shown && (t.dirty || self.glide.2 != 0.0 || self.glide.3 != 0.0) {
            return next;
        }
        let due = t.due().map_or(long, |ms| Duration::from_secs_f64((ms / 1000.0).min(5.0)));
        let due = if self.shown { if due < next { next } else { due } } else { due.max(Duration::from_millis(500)) };
        let due = if t.vm.web.caret.is_some() && self.shown { due.min(Duration::from_millis(530).saturating_sub(self.blink.elapsed())) } else { due };
        // Nachzügler für den Werbeblocker und Anmeldefelder
        let due = if self.checked.0 != t.vm.page.dom.version { due.min(Duration::from_millis(300)) } else { due };
        self.hold.map_or(due, |h| due.min(h.saturating_duration_since(Instant::now())))
    }

    /// Ein Takt: Zeitgeber, Bewegung, Zeichnen
    fn beat(&mut self) {
        let Some(t) = &mut self.tab else { return };
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f32().min(0.05);
        let paint = self.shown && now.duration_since(self.drawn) >= FRAME.saturating_sub(Duration::from_millis(1));
        if paint {
            let (x, y, dx, dy) = self.glide;
            if dx != 0.0 || dy != 0.0 {
                // Weiches Ausrollen: jeden Augenblick einen Teil des Rests
                let k = 1.0 - (-dt * 16.0).exp();
                let s = self.size.2;
                let part = |d: f32| if d.abs() * s <= 1.0 { d } else { let p = (d * k * s).round(); (if p == 0.0 { d.signum() } else { p }) / s };
                let (a, b) = (part(dx), part(dy));
                let moved = t.wheel(x, y, a, b, 0, false);
                self.glide = if moved { (x, y, dx - a, dy - b) } else { (x, y, 0.0, 0.0) };
            }
            self.last = now;
        }
        if t.vm.web.caret.is_some() {
            if self.blink.elapsed() >= Duration::from_millis(530) {
                self.blink = now;
                t.blink = !t.blink;
                t.dirty = true;
            }
        } else {
            self.blink = now;
        }
        t.tick(paint);
        self.serve();
        let Some(t) = &mut self.tab else { return };
        if self.hold.is_some_and(|h| !t.is_bare() || h <= now) {
            self.hold = None;
            t.dirty = true;
        }
        if paint && self.hold.is_none() && t.dirty {
            let (w, h, _) = self.size;
            if (self.spare.width, self.spare.height) != (w, h) {
                self.spare = Pixmap::new(w, h);
            }
            self.drawn = Instant::now();
            if w > 0 && h > 0 {
                t.paint(&mut self.spare);
                if std::env::var_os("OXIDE_LOG").is_some() {
                    eprintln!("gezeichnet in {:.1} ms, Takt {:.1} ms", self.drawn.elapsed().as_secs_f64() * 1000.0, now.elapsed().as_secs_f64() * 1000.0);
                }
                if let Ok(mut f) = self.front.lock() {
                    std::mem::swap(&mut *f, &mut self.spare);
                }
                self.world.tell(self.id, News::Frame);
            }
            t.dirty = false;
        }
        self.look();
        self.report();
    }

    /// Schaut nach Änderungen, die Werbeblocker und Tresor angehen.
    fn look(&mut self) {
        let Some(t) = &mut self.tab else { return };
        let v = t.vm.page.dom.version;
        if self.checked.0 == v || self.checked.1.elapsed() < Duration::from_millis(250) {
            return;
        }
        self.checked = (v, Instant::now());
        if let Some(ex) = &self.exceptions {
            let (mut classes, mut ids) = (Vec::new(), Vec::new());
            let dom = &t.vm.page.dom;
            for n in dom.descendants(ROOT) {
                for c in dom.attr(n, "class").into_iter().flat_map(str::split_ascii_whitespace) {
                    if !self.known.contains(c) {
                        self.known.insert(c.into());
                        classes.push(c.to_string());
                    }
                }
                if let Some(i) = dom.attr(n, "id") {
                    let key = format!("#{i}");
                    if !self.known.contains(&key) {
                        self.known.insert(key);
                        ids.push(i.to_string());
                    }
                }
            }
            if !classes.is_empty() || !ids.is_empty() {
                let css = self.world.net.core.shield.generic_css(&classes, &ids, ex);
                t.hide(&css);
            }
        }
        let form = t.login().is_some();
        if form != self.form {
            self.form = form;
            self.world.tell(self.id, News::Form(form));
            if !form {
                self.send_login();
            }
        }
    }

    fn send_login(&mut self) {
        if let Some((user, pass)) = self.creds.take() {
            self.tell(News::Login { url: self.place.url.clone(), user, pass });
        }
    }

    /// Meldet Titel, Adresse und Ladezustand, wenn sich etwas geändert hat.
    fn report(&mut self) {
        let loading = self.coming.is_some() || self.tab.as_ref().is_some_and(Tab::is_loading);
        if let Some(t) = &mut self.tab {
            let title = t.vm.page.title();
            if let Some(s) = self.past.get_mut(self.at) {
                if s.title != title && s.doc == self.doc {
                    s.title.clone_from(&title);
                    if s.url.starts_with("http") && !title.is_empty() {
                        let _ = self.world.net.core.call("title", &json!({"url": s.url, "title": title}));
                    }
                }
            }
            if *t.cursor != *self.cursor {
                self.cursor = t.cursor.to_string();
                self.world.tell(self.id, News::Cursor(self.cursor.clone()));
            }
        }
        let here = self.past.get(self.at).cloned().unwrap_or_default();
        // Beim Laden zeigt die Leiste schon das Ziel.
        let url = self.coming.as_ref().map_or(here.url, |c| c.1.clone());
        let now = (url, here.title, loading, self.at > 0, self.at + 1 < self.past.len());
        if now != self.told {
            self.told = now.clone();
            self.tell(News::Page { url: now.0, title: now.1, loading, back: now.3, forward: now.4 });
        }
        let b = self.place.blocked.load(Ordering::Relaxed);
        if b != self.blocked {
            self.blocked = b;
            self.tell(News::Blocked(b));
        }
        if !loading {
            self.find_icon();
        }
    }

    fn find_icon(&mut self) {
        let Some(t) = &self.tab else { return };
        let base = Url::parse(&self.place.url).unwrap_or_default();
        if !base.is_web() {
            return;
        }
        let dom = &t.vm.page.dom;
        let mut best: Option<(i32, String)> = None;
        for n in dom.descendants(ROOT).filter(|n| dom.tag(*n) == "link") {
            let rel = dom.attr(n, "rel").unwrap_or("").to_ascii_lowercase();
            let Some(h) = dom.attr(n, "href").filter(|_| rel.split_whitespace().any(|r| r == "icon" || r == "apple-touch-icon")) else { continue };
            let size = dom.attr(n, "sizes").and_then(|s| s.split(['x', 'X']).next()).and_then(|s| s.parse::<i32>().ok()).unwrap_or(16);
            let score = if h.contains(".ico") { 1 } else if h.contains(".svg") { 40 } else { 60 - (size - 48).abs() / 8 };
            if best.as_ref().is_none_or(|b| score > b.0) {
                best = Some((score, h.into()));
            }
        }
        let url = best.map_or_else(|| "/favicon.ico".to_string(), |b| b.1);
        let Some(url) = base.resolve(&url).map(|u| u.to_string()) else { return };
        if self.icon.as_ref() == Some(&url) {
            return;
        }
        self.icon = Some(url.clone());
        let (me, serial, world, place) = (self.me.clone(), self.serial, self.world.clone(), self.place.clone());
        spawn(move || {
            let r = if url.starts_with("data:") { data(&url) } else { world.net.fetch(&Request { method: "GET".into(), referrer: place.url.clone(), kind: "image", url, ..Request::default() }, &place) };
            let _ = me.send(To::Icon(serial, Box::new(r)));
        });
    }

    fn mark(&mut self) {
        if let (Some(t), Some(s)) = (&self.tab, self.past.get_mut(self.at)) {
            s.scroll = t.vm.page.scroll.page.1;
        }
    }

    /// Beginnt zu laden. Die alte Seite bleibt stehen, bis die neue da ist.
    fn go(&mut self, url: &str, method: &str, body: Vec<u8>, kind: &str, referrer: String, push: Push) {
        let Some(u) = Url::parse(url) else { return self.tell(News::Say("Diese Adresse ist ungültig.".into())) };
        match u.scheme.as_str() {
            "http" | "https" | "oxide" | "file" | "data" | "about" => {}
            "javascript" => return,
            s => return self.tell(News::Say(format!("Oxide kann „{s}:“-Adressen nicht öffnen."))),
        }
        if self.creds.is_some() {
            self.send_login();
        }
        self.mark();
        self.serial += 1;
        self.coming = Some((push, u.to_string()));
        if !u.is_web() {
            let r = local(&u);
            return self.arrive(r);
        }
        let place = Arc::new(Place { url: u.base(), blocked: AtomicU32::new(0) });
        let headers = if body.is_empty() || kind.is_empty() { Vec::new() } else { vec![("content-type".to_string(), kind.to_string())] };
        let r = Request { method: method.into(), url: url.into(), headers, body, kind: "document", referrer, credentials: "include".into(), ..Request::default() };
        let (me, serial, world) = (self.me.clone(), self.serial, self.world.clone());
        spawn(move || {
            let r = world.net.fetch(&r, &place);
            let _ = me.send(To::Page(serial, Box::new(r)));
        });
        self.report();
    }

    fn arrive(&mut self, r: Response) {
        let Some((push, wanted)) = self.coming.take() else { return };
        let mut url = Url::parse(if r.url.is_empty() { &wanted } else { &r.url }).unwrap_or_default();
        if url.hash.is_none() {
            url.hash = Url::parse(&wanted).and_then(|u| u.hash);
        }
        if r.status == 204 {
            return self.report();
        }
        let attached = r.header("content-disposition").is_some_and(|d| d.trim_start().to_ascii_lowercase().starts_with("attachment"));
        let html = match &r.error {
            Some(e) => Some(pages::error(&url.to_string(), explain(e))),
            None if attached => None,
            None if r.body.is_empty() && r.status >= 400 => Some(pages::error(&url.to_string(), &format!("Der Server antwortet mit Fehler {}.", r.status))),
            None => wrap(&r),
        };
        let Some(html) = html else {
            self.tell(News::Download { url: url.to_string(), name: String::new(), referrer: self.place.url.clone() });
            if self.tab.is_none() {
                self.tell(News::Close);
            }
            return self.report();
        };
        if let Some(t) = &mut self.tab {
            t.leave();
        }
        self.serve();
        let address = url.to_string();
        let referrer = if push == Push::New { self.past.get(self.at).filter(|p| p.url.starts_with("http")).map_or(String::new(), |p| p.url.clone()) } else { String::new() };
        self.doc += 1;
        let doc = self.doc;
        let mut scroll = 0.0;
        match push {
            Push::To(i) if i < self.past.len() => {
                self.at = i;
                scroll = self.past[i].scroll;
                self.past[i].doc = doc;
                self.past[i].url.clone_from(&address);
            }
            Push::Replace if !self.past.is_empty() => self.past[self.at] = Step { url: address.clone(), doc, ..Step::default() },
            _ => {
                if !self.past.is_empty() {
                    self.past.truncate(self.at + 1);
                }
                self.past.push(Step { url: address.clone(), doc, ..Step::default() });
                if self.past.len() > 60 {
                    self.past.remove(0);
                }
                self.at = self.past.len() - 1;
            }
        }
        let fine = r.error.is_none() && r.status < 400 && url.is_web();
        if fine {
            let _ = self.world.net.core.call("visit", &json!({"url": address, "title": ""}));
        }
        self.place = Arc::new(Place { url: address.clone(), blocked: AtomicU32::new(0) });
        self.blocked = 0;
        self.tell(News::Blocked(0));
        if self.form {
            self.form = false;
            self.tell(News::Form(false));
        }
        self.known.clear();
        self.icon = None;
        self.glide = (0.0, 0.0, 0.0, 0.0);
        self.aborted.clear();
        let c = self.world.net.core.shield.cosmetics(&address);
        self.exceptions = c.generic.then(|| c.exceptions.clone()).filter(|_| self.world.net.core.shield.active_on(&address) && url.is_web());
        let (w, h, s) = self.size;
        // Eigene Schriften einer Seite sollen nicht in der nächsten auftauchen.
        self.fonts = Rc::new(Fonts::new(faces()));
        self.world.net.jar.save();
        let host = Box::new(Side { world: self.world.clone(), session: self.session.clone() });
        self.tab = None;
        let mut t = Tab::with(url, &html, &referrer, (w as f32 / s, h as f32 / s), s, self.dark, self.fonts.clone(), host, &c.css, &c.script);
        if scroll > 0.0 {
            t.layout();
            oxide_engine::web::scroll_to(&mut t.vm, ROOT, 0.0, scroll);
        }
        self.checked = (0, Instant::now() - Duration::from_secs(1));
        self.tab = Some(t);
        self.hover.clear();
        self.hold = Some(Instant::now() + Duration::from_millis(1200));
        self.serve();
        self.report();
    }

    /// Erfüllt, was die Seite sich wünscht.
    fn serve(&mut self) {
        if let Some(t) = self.tab.as_mut().filter(|_| std::env::var_os("OXIDE_LOG").is_some()) {
            t.vm.errors.drain(..).for_each(|e| eprintln!("{}: {e}", self.place.url));
        }
        let Some(t) = &mut self.tab else { return };
        let asks = t.asks();
        let touched = self.touched.is_some_and(|x| x.elapsed() < Duration::from_secs(2));
        for a in asks {
            match a {
                Ask::Fetch(r) => self.fetch(r),
                Ask::Abort(id) => drop(self.aborted.insert(id)),
                Ask::Go { url, method, body, kind, replace, new_tab } => {
                    let own = self.place.url.starts_with("oxide:");
                    let inner = url.starts_with("oxide:") || url.starts_with("file:") || url.starts_with("data:");
                    if inner && !own && !(url.starts_with("file:") && self.place.url.starts_with("file:")) {
                        continue;
                    }
                    if new_tab {
                        // Aufspringende Fenster nur nach einem Klick, und nie zu Werbung
                        let ad = matches!(self.world.net.core.shield.check_any(&url, &self.place.url, &["popup", "document"], "GET"), Verdict::Block);
                        if touched && !ad {
                            self.touched = None;
                            self.tell(News::NewTab { url, front: true });
                        } else {
                            self.place.blocked.fetch_add(1, Ordering::Relaxed);
                        }
                        continue;
                    }
                    let referrer = if self.place.url.starts_with("http") { self.place.url.clone() } else { String::new() };
                    let early = !touched && self.tab.as_ref().is_some_and(Tab::is_loading);
                    self.go(&url, &method, body, &kind, referrer, if replace || early { Push::Replace } else { Push::New });
                }
                Ask::Address { url, state, replace } => {
                    self.mark();
                    let doc = self.doc;
                    let title = self.past.get(self.at).map_or(String::new(), |p| p.title.clone());
                    let step = Step { url: url.clone(), title: title.clone(), state, scroll: 0.0, doc };
                    if replace && !self.past.is_empty() {
                        self.past[self.at] = step;
                    } else {
                        self.past.truncate(self.at + 1);
                        self.past.push(step);
                        self.at = self.past.len() - 1;
                        if url.starts_with("http") {
                            let _ = self.world.net.core.call("visit", &json!({"url": url, "title": title}));
                        }
                    }
                    self.place = Arc::new(Place { url, blocked: AtomicU32::new(self.place.blocked.load(Ordering::Relaxed)) });
                }
                Ask::Move(n) => self.travel(n),
                Ask::Reload => self.take(To::Reload(false)),
                Ask::Close => self.tell(News::Close),
                Ask::Copy(s) if touched => self.tell(News::Copy(s)),
                Ask::Copy(_) => {}
                Ask::Download { url, name } => self.tell(News::Download { url, name, referrer: self.place.url.clone() }),
                Ask::Say(s) => self.tell(News::Say(s.chars().take(400).collect())),
                Ask::Call { id, method, args } if self.place.url.starts_with("oxide:") => self.called(id, method, &args),
                Ask::Call { .. } => {}
            }
        }
    }

    /// Eingebaute Seiten sprechen direkt mit dem Kern; was die Oberfläche angeht, geht an sie.
    fn called(&mut self, id: u32, method: String, args: &str) {
        let args: Value = serde_json::from_str(args).unwrap_or_default();
        // Jedes Dokument zählt neu; ohne seine Nummer bekäme das nächste Antworten auf fremde Fragen.
        let id = u64::from(self.doc) << 32 | u64::from(id);
        if method.starts_with("ui_") {
            return self.tell(News::Call { id, method, args });
        }
        let (me, world) = (self.me.clone(), self.world.clone());
        spawn(move || {
            let _ = me.send(To::Answer(id, world.net.core.call(&method, &args)));
        });
    }

    fn fetch(&mut self, r: Request) {
        let (me, serial, world, place) = (self.me.clone(), self.doc, self.world.clone(), self.place.clone());
        let id = r.id;
        if r.url.starts_with("data:") {
            let _ = me.send(To::File(serial, id, Box::new(data(&r.url))));
            return;
        }
        let local = r.url.starts_with("file:") && place.url.starts_with("file:");
        if local || !r.url.starts_with("http") {
            let a = if local { Url::parse(&r.url).map(|u| self::local(&u)).unwrap_or_default() } else { Response { url: r.url, error: Some("Nicht erlaubt".into()), ..Response::default() } };
            let _ = me.send(To::File(serial, id, Box::new(a)));
            return;
        }
        spawn(move || {
            let a = world.net.fetch(&r, &place);
            let _ = me.send(To::File(serial, id, Box::new(a)));
        });
    }

    fn travel(&mut self, n: i32) {
        let to = self.at as i64 + i64::from(n);
        if n == 0 {
            return self.take(To::Reload(false));
        }
        if to < 0 || to >= self.past.len() as i64 {
            return;
        }
        let to = to as usize;
        self.mark();
        let s = self.past[to].clone();
        if s.doc == self.doc && self.doc > 0 && self.coming.is_none() {
            self.at = to;
            self.place = Arc::new(Place { url: s.url.clone(), blocked: AtomicU32::new(self.blocked) });
            if let Some(t) = &mut self.tab {
                t.popped(&s.state, &s.url, s.scroll);
            }
            return self.report();
        }
        self.go(&s.url, "GET", Vec::new(), "", String::new(), Push::To(to));
    }

    /// Merkt sich eingegebene Zugangsdaten, damit der Tresor sie nach dem Anmelden anbieten kann.
    fn note(&mut self) {
        if self.form {
            if let Some(c) = self.tab.as_mut().and_then(Tab::typed) {
                self.creds = Some(c);
            }
        }
    }

    fn take(&mut self, m: To) {
        match m {
            To::Go(url) => self.go(&url, "GET", Vec::new(), "", String::new(), if self.past.is_empty() { Push::New } else if self.past[self.at].url == url || self.past[self.at].url.is_empty() { Push::Replace } else { Push::New }),
            To::Reload(hard) => {
                if hard {
                    self.world.net.forget();
                }
                if let Some(s) = self.past.get(self.at).cloned() {
                    self.mark();
                    self.go(&s.url, "GET", Vec::new(), "", String::new(), Push::To(self.at));
                }
            }
            To::Stop => {
                self.serial += 1;
                self.coming = None;
                self.report();
            }
            To::Move(n) => self.travel(n),
            To::Size(w, h, s) => {
                self.size = (w, h, s);
                if let Some(t) = &mut self.tab {
                    t.resize(w as f32 / s, h as f32 / s, s);
                    t.dirty = true;
                }
            }
            To::Show(on) => {
                self.shown = on;
                if let Some(t) = self.tab.as_mut().filter(|_| on) {
                    t.dirty = true;
                }
            }
            To::Dark(on) => {
                self.dark = on;
                if let Some(t) = &mut self.tab {
                    t.vm.page.env.dark = on;
                    t.vm.page.change += 1;
                    t.dirty = true;
                }
            }
            To::Mouse { kind, x, y, button, mods, clicks } => {
                if matches!(kind, "down" | "up") {
                    self.touched = Some(Instant::now());
                    self.glide = (0.0, 0.0, 0.0, 0.0);
                    if kind == "down" {
                        self.note();
                    }
                }
                let Some(t) = &mut self.tab else { return };
                let link = t.link_at(x, y).unwrap_or_default();
                if kind == "up" && !link.is_empty() && (button == 1 || (button == 0 && mods & CTRL != 0)) && (link.starts_with("http") || self.place.url.starts_with("oxide:")) {
                    return self.tell(News::NewTab { url: link, front: mods & SHIFT != 0 });
                }
                if kind == "down" && button == 0 {
                    if let Some((node, rect, items)) = t.list_at(x, y) {
                        t.mouse(kind, x, y, button, mods);
                        t.mouse("up", x, y, button, mods);
                        return self.tell(News::List { rect, node, items });
                    }
                }
                let stop = t.mouse(kind, x, y, button, mods);
                if kind == "down" && button == 0 && clicks > 1 && !stop {
                    if t.vm.web.caret.is_some() {
                        // In Feldern wählt der Doppelklick alles aus.
                        t.key(true, "a", "KeyA", CTRL, false);
                    } else {
                        t.pick(x, y, clicks > 2);
                    }
                }
                if kind == "menu" && !stop {
                    let (selection, edit) = (t.selection(), t.vm.web.caret.is_some());
                    self.tell(News::Menu { x, y, link: link.clone(), selection, edit });
                }
                if link != self.hover {
                    self.hover.clone_from(&link);
                    self.tell(News::Hover(link));
                }
            }
            To::Wheel { x, y, dx, dy, mods } => {
                let Some(t) = &mut self.tab else { return };
                // Die Seite darf mitreden; gerollt wird dann in kleinen Schritten.
                let k = self.size.2;
                let (dx, dy) = (dx / k, dy / k);
                let stop = t.wheel_event(x, y, dx, dy, mods);
                if !stop {
                    let same = |a: f32, b: f32| if a * b < 0.0 { b } else { a + b };
                    self.glide = (x, y, same(self.glide.2, dx), same(self.glide.3, dy));
                }
            }
            To::Key { down, key, code, mods, repeat } => {
                self.touched = Some(Instant::now());
                if down && key == "Enter" {
                    self.note();
                }
                self.blink = Instant::now();
                let Some(t) = &mut self.tab else { return };
                let used = t.key(down, &key, &code, mods, repeat);
                if !down || used {
                    return;
                }
                let page = self.size.1 as f32 / self.size.2;
                let (w, all) = ((self.size.0 / 2) as f32, 1e7);
                let far = match (&*key, mods & !SHIFT) {
                    ("ArrowDown", 0) => 90.0,
                    ("ArrowUp", 0) => -90.0,
                    ("PageDown", 0) => page * 0.88,
                    ("PageUp", 0) => page * -0.88,
                    (" ", 0) => page * if mods & SHIFT != 0 { -0.88 } else { 0.88 },
                    ("End", 0) => all,
                    ("Home", 0) => -all,
                    _ => return self.tell(News::Key { key, mods }),
                };
                let y = self.size.1 as f32 / 2.0;
                if far.abs() == all {
                    let end = (t.vm.page.page_height() - page).max(0.0);
                    let now = t.vm.page.scroll.page.1;
                    self.glide = (w, y, 0.0, if far > 0.0 { end - now } else { -now });
                } else {
                    self.glide = (w, y, 0.0, self.glide.3 + far);
                }
            }
            To::Paste(s) => {
                if let Some(t) = &mut self.tab {
                    t.paste(&s);
                }
            }
            To::Copy { cut } => {
                let Some(t) = &mut self.tab else { return };
                let s = t.selection();
                if !s.is_empty() {
                    if cut && t.vm.web.caret.is_some() {
                        t.key(true, "Delete", "Delete", 0, false);
                    }
                    self.tell(News::Copy(s));
                }
            }
            To::Eval(src) => {
                if let Some(t) = &mut self.tab {
                    eprintln!("> {}", t.eval(&src).unwrap_or_default());
                }
                self.serve();
            }
            To::SelectAll => {
                if let Some(t) = &mut self.tab {
                    if t.vm.web.caret.is_none() { t.select_all() } else { t.key(true, "a", "KeyA", CTRL, false); }
                }
            }
            To::Fill { user, pass } => {
                if let Some(t) = &mut self.tab {
                    t.fill(&user, &pass);
                }
            }
            To::Choose(node, i) => {
                self.touched = Some(Instant::now());
                if let Some(t) = &mut self.tab {
                    t.choose(node, i);
                }
            }
            To::Answer(id, r) => {
                if let Some(t) = self.tab.as_mut().filter(|_| (id >> 32) as u32 == self.doc) {
                    t.called(id as u32, r.map(|v| v.to_string()));
                }
            }
            To::Find(text, back) => {
                if let Some(t) = &mut self.tab {
                    let (i, n) = t.search(&text, back);
                    self.tell(News::Found(i, n));
                }
            }
            To::Page(serial, r) => {
                if serial == self.serial {
                    self.arrive(*r);
                }
            }
            To::File(doc, id, r) => {
                if doc == self.doc && !self.aborted.remove(&id) {
                    if let Some(t) = &mut self.tab {
                        t.feed(id, *r);
                    }
                }
            }
            To::Icon(serial, r) => {
                if serial == self.serial && r.error.is_none() && r.status < 400 {
                    if let Some(p) = oxide_engine::page::Picture::read(&r.body) {
                        self.tell(News::Icon((*p.pixels).clone()));
                    }
                }
            }
            To::Quit => {}
        }
    }
}

fn spawn(f: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new().stack_size(2 << 20).spawn(f);
}

fn data(url: &str) -> Response {
    oxide_engine::tab::data(url).unwrap_or_else(|| Response { url: url.into(), error: Some("Ungültige Daten".into()), ..Response::default() })
}

/// Eingebaute Seiten und Dateien von diesem Rechner
fn local(u: &Url) -> Response {
    let html = |body: String| Response { status: 200, url: u.to_string(), headers: vec![("content-type".into(), "text/html; charset=utf-8".into())], body: body.into_bytes(), error: None };
    match u.scheme.as_str() {
        "oxide" => match pages::get(&u.host) {
            Some(s) => html(s),
            None => html(pages::error(&u.to_string(), "Diese Seite gibt es in Oxide nicht.")),
        },
        "data" => data(&u.to_string()),
        "file" => {
            let path = oxide_engine::url::unescape(&u.path);
            let path = if cfg!(windows) { path.trim_start_matches('/') } else { &path };
            match std::fs::read(path) {
                Ok(body) => {
                    let kind = match path.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str() {
                        "html" | "htm" => "text/html",
                        "css" => "text/css",
                        "js" | "mjs" => "text/javascript",
                        "png" => "image/png",
                        "jpg" | "jpeg" => "image/jpeg",
                        "gif" => "image/gif",
                        "svg" => "image/svg+xml",
                        "json" => "application/json",
                        "txt" | "md" | "log" => "text/plain",
                        _ => "",
                    };
                    Response { status: 200, url: u.to_string(), headers: vec![("content-type".into(), kind.into())], body, error: None }
                }
                Err(_) => html(pages::error(&u.to_string(), "Diese Datei gibt es nicht.")),
            }
        }
        _ => html("<!DOCTYPE html><title></title>".into()),
    }
}
