//! Die Oberfläche: Tabs, Adressleiste, schwebende Leiste, Karten und Menüs. Alles wird je Bild neu gezeichnet;
//! was unter dem Zeiger liegt, steht danach in `zones`.

use crate::draw::{alpha, mix, Canvas, Kit, Spring};
use crate::field::Field;
use crate::jar::site;
use crate::release::Release;
use crate::worker::{self, News, Remote, To, World, ALT, CTRL, SHIFT};
use oxide_engine::dom::Id;
use oxide_engine::raster::{premultiply, Pixmap, Rect};
use oxide_engine::url::Url;
use oxide_engine::value::Color;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub mod icon {
    pub const BACK: &str = "M15 5l-7 7 7 7";
    pub const NEXT: &str = "M9 5l7 7-7 7";
    pub const RELOAD: &str = "M20 12a8 8 0 1 1-2.5-5.8M20 3v5h-5";
    pub const X: &str = "M6 6l12 12M18 6L6 18";
    pub const PLUS: &str = "M12 5v14M5 12h14";
    pub const MIN: &str = "M4 12h16";
    pub const MAX: &str = "M5 5h14v14H5z";
    pub const UNMAX: &str = "M4 8h12v12H4zM8 8V4h12v12h-4";
    pub const SHIELD: &str = "M12 3l7.5 3v5.5c0 4.6-3.1 8-7.5 9.5-4.4-1.5-7.5-4.9-7.5-9.5V6z";
    pub const STAR: &str = "M12 3.5l2.6 5.4 5.9.8-4.3 4.1 1 5.9L12 16.900l-5.2 2.8 1-5.9L3.5 9.7l5.9-.8z";
    pub const DOWN: &str = "M12 4v11M7 11l5 5 5-5M5 20h14";
    pub const KEY: &str = "M8 11a5 5 0 1 1 0 10 5 5 0 0 1 0-10M11.7 12.3L20.5 3.5M16 8l3 3M18.5 5.5l2 2";
    pub const MENU: &str = "M4 7h16M4 12h16M4 17h10";
    pub const SEARCH: &str = "M11 4a7 7 0 1 1 0 14 7 7 0 0 1 0-14M20 20l-4-4";
    pub const GLOBE: &str = "M12 3a9 9 0 1 1 0 18 9 9 0 0 1 0-18M3 12h18M12 3c5 5 5 13 0 18M12 3c-5 5-5 13 0 18";
    pub const CLOCK: &str = "M12 3a9 9 0 1 1 0 18 9 9 0 0 1 0-18M12 7v5l3.5 2";
    pub const HOME: &str = "M4 11l8-7 8 7v8.5h-5.5V14h-5v5.5H4z";
    pub const GEAR: &str = "M12 9a3 3 0 1 1 0 6 3 3 0 0 1 0-6M12 3v2.5M12 18.5V21M3 12h2.5M18.5 12H21M5.6 5.6l1.800 1.800M16.600 16.600l1.800 1.800M5.600 18.400l1.800-1.800M16.600 7.400l1.800-1.800";
    pub const COPY: &str = "M9 9h11v11H9zM5 15H4V4h11v1";
    pub const LOCK: &str = "M6 11h12v9H6zM8.5 11V8a3.5 3.5 0 0 1 7 0v3";
    pub const BOOK: &str = "M6 4h12v16.5l-6-4-6 4z";
    pub const FULL: &str = "M4 9V4h5M15 4h5v5M20 15v5h-5M9 20H4v-5";
    pub const IMPORT: &str = "M12 3v10M8 9.5l4 4 4-4M4 14v4.5A2.5 2.5 0 0 0 6.500 21h11a2.5 2.5 0 0 0 2.5-2.500V14";
    pub const CHECK: &str = "M5 12.5l4.500 4.500L19 7.500";
}
use icon as ic;

/// Was die Oberfläche vom Fenster braucht
#[derive(Debug)]
pub enum Wish {
    Minimize,
    Maximize,
    Close,
    Full(bool),
    Cursor(String),
    Copy(String),
    /// Zwischenablage lesen und an `paste` geben
    Paste,
    Open(PathBuf),
    Folder(PathBuf),
    /// Datei zum Importieren wählen und an `picked` geben
    Pick(u32, u64),
    Install(Vec<u8>),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Hot {
    None,
    Drag,
    Page,
    Tab(u32),
    Shut(u32),
    NewTab,
    Min,
    Max,
    Close,
    Back,
    Next,
    Reload,
    Shield,
    Address,
    Star,
    Down,
    Key,
    Menu,
    Dock(usize),
    DockBar,
    Row(usize),
    /// Fläche einer Karte oder Liste, die nur Klicks schluckt
    Panel,
    Yes,
    No,
    Card(usize),
    CardField,
    FindField,
    FindUp,
    FindDown,
    FindShut,
    Toast,
}

#[derive(Clone, Debug)]
enum Act {
    Nothing,
    Url(String),
    NewTab(String),
    Command(&'static str),
    Choose(u32, Id, usize),
}

#[derive(Clone, Debug)]
struct Row {
    icon: &'static str,
    title: String,
    side: String,
    act: Act,
    on: bool,
}

impl Row {
    fn new(icon: &'static str, title: &str, side: &str, act: Act) -> Row {
        Row { icon, title: title.into(), side: side.into(), act, on: false }
    }
}

enum Then {
    Fill,
    Save(Box<Card>),
}

enum Card {
    /// Tresor öffnen, danach weiter mit dem, was anlag
    Unlock { field: Field, error: String, busy: bool, then: Then },
    Logins { tab: u32, list: Vec<(String, String, String)> },
    Save { url: String, user: String, pass: String, update: bool },
    Shield { on: bool },
    Update { release: Release, percent: Option<u64> },
}

struct Popup {
    rows: Vec<Row>,
    /// Lage der linken oberen Ecke und Breite
    at: (f32, f32, f32),
    scroll: f32,
    sel: Option<usize>,
}

struct TabUi {
    id: u32,
    remote: Option<Remote>,
    url: String,
    title: String,
    loading: bool,
    back: bool,
    next: bool,
    icon: Option<Pixmap>,
    blocked: u32,
    form: bool,
    /// Karte zum Anmelden wurde weggeklickt oder ausgefüllt.
    quiet: bool,
    marked: bool,
    zoom: f32,
    x: Spring,
    w: Spring,
    size: (usize, usize, f32),
    hover: String,
    cursor: String,
    crashed: bool,
}

pub struct Load {
    pub name: String,
    pub path: Option<PathBuf>,
    pub done: u64,
    pub size: u64,
    pub error: String,
}

struct Colors {
    fg: Color,
    dim: Color,
    faint: Color,
    glass: Color,
    glass2: Color,
    line: Color,
    bg: Color,
    sheet: Color,
    ok: Color,
    bad: Color,
    one: Color,
    two: Color,
}

const PINK: Color = Color(230, 79, 138, 255);
const DARK: Colors = Colors {
    fg: Color(243, 241, 250, 255), dim: Color(243, 241, 250, 160), faint: Color(243, 241, 250, 95), glass: Color(255, 255, 255, 20), glass2: Color(255, 255, 255, 34), line: Color(255, 255, 255, 34),
    bg: Color(18, 15, 28, 255), sheet: Color(30, 25, 46, 205), ok: Color(79, 227, 165, 255), bad: Color(255, 138, 154, 255), one: Color(255, 122, 92, 255), two: Color(165, 91, 255, 255),
};
const LIGHT: Colors = Colors {
    fg: Color(28, 24, 40, 255), dim: Color(28, 24, 40, 165), faint: Color(28, 24, 40, 105), glass: Color(255, 255, 255, 125), glass2: Color(255, 255, 255, 205), line: Color(255, 255, 255, 190),
    bg: Color(236, 232, 246, 255), sheet: Color(250, 247, 255, 205), ok: Color(15, 158, 104, 255), bad: Color(212, 42, 72, 255), one: Color(255, 122, 92, 255), two: Color(165, 91, 255, 255),
};

const ROW1: f32 = 44.0;
const ROW2: f32 = 48.0;
const HEAD: f32 = ROW1 + ROW2;
const DOCK: [(&str, &str, &str); 7] = [
    (ic::HOME, "Start", "oxide://start/"),
    (ic::SEARCH, "Suchen", ""),
    (ic::KEY, "Passwörter", "oxide://tresor/"),
    (ic::CLOCK, "Verlauf", "oxide://verlauf/"),
    (ic::BOOK, "Lesezeichen", "oxide://lesezeichen/"),
    (ic::DOWN, "Downloads", "oxide://downloads/"),
    (ic::GEAR, "Einstellungen", "oxide://einstellungen/"),
];
const START: &str = "oxide://start/";

pub struct Shell {
    world: Arc<World>,
    news: Receiver<(u32, News)>,
    pub wishes: Vec<Wish>,
    kit: Kit,
    w: f32,
    h: f32,
    s: f32,
    pub max: bool,
    pub full: bool,
    dark: bool,
    /// Farbe des Systems, wenn „System“ gewählt ist
    pub system_dark: bool,
    settings: serde_json::Map<String, Value>,
    tabs: Vec<TabUi>,
    active: u32,
    next: u32,
    shut: Vec<String>,
    zones: Vec<(Rect, Hot)>,
    hot: Hot,
    down: Hot,
    glow: HashMap<Hot, f32>,
    mouse: (f32, f32),
    edit: Option<Field>,
    sugg: Option<Popup>,
    query: u32,
    asked: Option<(u32, Instant, String)>,
    menu: Option<Popup>,
    card: Option<Card>,
    card_in: Spring,
    find: Option<Field>,
    found: (usize, usize),
    toasts: Vec<(String, Instant)>,
    dock: (Spring, Spring),
    dock_open: Spring,
    dock_glow: (Spring, Spring),
    dock_size: (f32, f32),
    drag: Option<(f32, f32, f32, f32)>,
    slide: Spring,
    spin: f32,
    pub dirty: bool,
    last: Instant,
    head: Option<(usize, bool, Pixmap)>,
    pub loads: Vec<Load>,
    blocked_total: u64,
    acted: Instant,
    looked: Option<Instant>,
    started: Instant,
    saved: Instant,
    page_down: bool,
    clear: bool,
}

fn host(url: &str) -> String {
    Url::parse(url).map_or(String::new(), |u| u.host.trim_start_matches("www.").to_string())
}

pub fn say(e: &str) -> String {
    match e {
        "wrong_password" => "Falsches Master-Passwort",
        "password_too_short" => "Mindestens 8 Zeichen verwenden",
        "password_weak" => "Dieses Master-Passwort ist zu leicht zu erraten",
        "file_too_large" => "Die Datei ist zu groß",
        "corrupt" => "Dieser Eintrag ist beschädigt",
        "too_many_attempts" => "Zu viele Versuche, bitte kurz warten",
        "vault_locked" => "Der Tresor ist gesperrt",
        "vault_missing" => "Lege zuerst einen Tresor an",
        "unknown_format" => "Dieses Dateiformat kenne ich nicht",
        "nothing_found" => "In der Datei war nichts zum Importieren",
        "wrong_site" => "Dieses Login gehört zu einer anderen Seite",
        e => return e.into(),
    }
    .into()
}

/// Farbe für Seiten ohne Symbol, immer dieselbe je Name
fn tone(name: &str) -> (Color, Color) {
    let h = name.bytes().fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(u32::from(b)));
    let all = [(Color(255, 138, 92, 255), Color(230, 79, 138, 255)), (Color(165, 91, 255, 255), Color(98, 92, 255, 255)), (Color(64, 190, 170, 255), Color(40, 130, 220, 255)), (Color(255, 180, 80, 255), Color(255, 110, 90, 255)), (Color(110, 150, 255, 255), Color(150, 90, 240, 255))];
    all[(h % 5) as usize]
}

impl Shell {
    pub fn new(world: Arc<World>, news: Receiver<(u32, News)>, open: Option<String>) -> Shell {
        let settings = world.net.core.call("settings", &Value::Null).ok().and_then(|v| v.as_object().cloned()).unwrap_or_default();
        let now = Instant::now();
        let at = |i: usize, d: f64| settings.get("pur_dock").and_then(|v| v[i].as_f64()).unwrap_or(d) as f32;
        let mut s = Shell {
            dock: (Spring::soft(at(0, 0.5)), Spring::soft(at(1, 1.0))),
            blocked_total: settings.get("blocked_total").and_then(Value::as_u64).unwrap_or(0),
            world, news, wishes: Vec::new(), kit: Kit::new(), w: 0.0, h: 0.0, s: 1.0, max: false, full: false, dark: true, system_dark: true, settings, tabs: Vec::new(), active: 0, next: 1, shut: Vec::new(), zones: Vec::new(), hot: Hot::None, down: Hot::None, glow: HashMap::new(),
            mouse: (-1.0, -1.0), edit: None, sugg: None, query: 0, asked: None, menu: None, card: None, card_in: Spring::new(0.0), find: None, found: (0, 0), toasts: Vec::new(), dock_open: Spring::new(1.0), dock_glow: (Spring::new(0.0), Spring::new(46.0)), dock_size: (0.0, 0.0), drag: None,
            slide: Spring::soft(0.0), spin: 0.0, dirty: true, last: now, head: None, loads: Vec::new(), acted: now, looked: None, started: now, saved: now, page_down: false, clear: false,
        };
        s.theme();
        if s.flag("restore", true) {
            let old = s.settings.get("pur_session").cloned().unwrap_or_default();
            for t in old["tabs"].as_array().into_iter().flatten().take(100) {
                let i = s.add(t["url"].as_str().unwrap_or(START), s.tabs.len());
                s.tabs[i].title = t["title"].as_str().unwrap_or("").into();
            }
            let i = old["active"].as_u64().unwrap_or(0) as usize;
            s.active = s.tabs.get(i).or(s.tabs.first()).map_or(0, |t| t.id);
        }
        if let Some(u) = open {
            s.open(&u, true);
        }
        if s.tabs.is_empty() {
            s.open(START, true);
        }
        s
    }

    fn flag(&self, key: &str, default: bool) -> bool {
        self.settings.get(key).and_then(Value::as_bool).unwrap_or(default)
    }

    pub fn theme(&mut self) {
        let t = self.settings.get("theme").and_then(Value::as_str).unwrap_or("dark");
        let dark = if t == "auto" { self.system_dark } else { t != "light" };
        if dark != self.dark {
            self.dark = dark;
            for t in &self.tabs {
                if let Some(r) = &t.remote {
                    r.send(To::Dark(dark));
                }
            }
        }
        self.dirty = true;
    }

    fn c(&self) -> &'static Colors {
        if self.dark { &DARK } else { &LIGHT }
    }

    fn core(&self, m: &str, a: Value) -> Result<Value, String> {
        let mut out = self.world.net.core.call(m, &a);
        // Die schlichte Fassung von DuckDuckGo kommt mit weniger Skripten aus und ist hier sofort da.
        if let (true, Ok(Value::String(u))) = (m == "resolve", &mut out) {
            if let Some(q) = u.strip_prefix("https://duckduckgo.com/?q=") {
                *u = format!("https://html.duckduckgo.com/html/?q={q}");
            }
        }
        out
    }

    /// Rechnet im Hintergrund und meldet sich mit `News::Done`.
    fn later(&self, name: &'static str, f: impl FnOnce(&World) -> Result<Value, String> + Send + 'static) {
        let w = self.world.clone();
        let _ = std::thread::Builder::new().stack_size(4 << 20).spawn(move || {
            let r = f(&w);
            w.tell(0, News::Done(name, r));
        });
    }

    fn toast(&mut self, s: impl Into<String>) {
        self.toasts.push((s.into(), Instant::now()));
        if self.toasts.len() > 3 {
            self.toasts.remove(0);
        }
        self.dirty = true;
    }

    // --- Tabs --------------------------------------------------------------------------------

    fn add(&mut self, url: &str, at: usize) -> usize {
        let id = self.next;
        self.next += 1;
        let x = self.tabs.get(at.wrapping_sub(1)).map_or(44.0, |t| t.x.x + t.w.x);
        let t = TabUi { id, remote: None, url: url.into(), title: String::new(), loading: false, back: false, next: false, icon: None, blocked: 0, form: false, quiet: false, marked: false, zoom: 1.0, x: Spring::new(x), w: Spring::new(20.0), size: (0, 0, 0.0), hover: String::new(), cursor: "default".into(), crashed: false };
        let at = at.min(self.tabs.len());
        self.tabs.insert(at, t);
        self.dirty = true;
        at
    }

    pub fn open(&mut self, url: &str, front: bool) {
        let at = self.tabs.iter().position(|t| t.id == self.active).map_or(self.tabs.len(), |i| i + 1);
        let i = self.add(url, at);
        let id = self.tabs[i].id;
        if front {
            self.switch(id);
        } else {
            self.wake(i);
            if let Some(r) = &self.tabs[i].remote {
                r.send(To::Show(false));
            }
        }
    }

    /// Startet den Faden eines Tabs, sobald er gebraucht wird.
    fn wake(&mut self, i: usize) {
        let size = self.page_size(self.tabs[i].zoom);
        let t = &mut self.tabs[i];
        if t.remote.is_none() && !t.crashed && size.0 > 0 {
            t.size = size;
            t.remote = Some(worker::start(self.world.clone(), t.id, size, self.dark, Vec::new(), To::Go(t.url.clone())));
        }
    }

    fn switch(&mut self, id: u32) {
        let old = self.tabs.iter().position(|t| t.id == self.active);
        let Some(new) = self.tabs.iter().position(|t| t.id == id) else { return };
        if self.active != id {
            if let Some(r) = old.and_then(|o| self.tabs[o].remote.as_ref()) {
                r.send(To::Show(false));
            }
            self.slide.jump(if old.is_some_and(|o| o > new) { -46.0 } else { 46.0 });
            self.slide.to = 0.0;
        }
        self.active = id;
        self.wake(new);
        if let Some(r) = &self.tabs[new].remote {
            r.send(To::Show(true));
        }
        self.edit = None;
        self.sugg = None;
        self.menu = None;
        self.find = None;
        if !matches!(self.card, Some(Card::Save { .. } | Card::Update { .. })) {
            self.close_card();
        }
        self.mark();
        self.offer(false);
        self.dirty = true;
    }

    fn close(&mut self, id: u32) {
        let Some(i) = self.tabs.iter().position(|t| t.id == id) else { return };
        let t = self.tabs.remove(i);
        if t.url.starts_with("http") {
            self.shut.push(t.url.clone());
        }
        drop(t);
        if self.tabs.is_empty() {
            self.open(START, true);
        } else if self.active == id {
            let n = self.tabs[i.min(self.tabs.len() - 1)].id;
            self.switch(n);
        }
        self.dirty = true;
    }

    fn tab(&self) -> Option<&TabUi> {
        self.tabs.iter().find(|t| t.id == self.active)
    }

    fn tab_mut(&mut self) -> Option<&mut TabUi> {
        let id = self.active;
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    fn send(&self, m: To) {
        if let Some(r) = self.tab().and_then(|t| t.remote.as_ref()) {
            r.send(m);
        }
    }

    pub fn go(&mut self, url: &str) {
        let url = url.to_string();
        self.edit = None;
        self.sugg = None;
        if let Some(t) = self.tab_mut() {
            t.crashed = false;
            t.url.clone_from(&url);
        }
        let i = self.tabs.iter().position(|t| t.id == self.active);
        if self.tab().is_some_and(|t| t.remote.is_some()) {
            self.send(To::Go(url));
        } else if let Some(i) = i {
            self.wake(i);
        }
        self.dirty = true;
    }

    /// Ist die Adresse der Seite ein Lesezeichen?
    fn mark(&mut self) {
        let url = self.tab().map_or(String::new(), |t| t.url.clone());
        let on = url.starts_with("http") && self.core("bookmarked", json!({"url": url})).is_ok_and(|v| v == true);
        if let Some(t) = self.tab_mut() {
            t.marked = on;
        }
    }

    fn save_session(&mut self) {
        if !self.clear {
            let tabs: Vec<Value> = self.tabs.iter().filter(|t| t.url.starts_with("http") || t.url.starts_with("oxide:")).map(|t| json!({"url": t.url, "title": t.title})).collect();
            let at = self.tabs.iter().position(|t| t.id == self.active).unwrap_or(0);
            let _ = self.core("set", json!({"key": "pur_session", "value": {"tabs": tabs, "active": at}}));
        }
        let _ = self.core("set", json!({"key": "blocked_total", "value": self.blocked_total}));
        self.world.net.jar.save();
        self.saved = Instant::now();
    }

    /// Letzte Arbeiten vor dem Ende
    pub fn finish(&mut self) {
        self.save_session();
        self.tabs.clear();
    }

    pub fn set(&mut self, key: &str, value: Value) {
        let _ = self.core("set", json!({"key": key, "value": value}));
        self.settings.insert(key.into(), value);
        self.theme();
    }

    pub fn setting(&self, key: &str) -> Value {
        self.settings.get(key).cloned().unwrap_or_default()
    }

    // --- Maße --------------------------------------------------------------------------------

    fn head_height(&self) -> f32 {
        if self.full { 0.0 } else { HEAD }
    }

    fn stage(&self) -> Rect {
        if self.full {
            return Rect::new(0.0, 0.0, self.w, self.h);
        }
        let m = if self.max { 0.0 } else { 6.0 };
        Rect { x0: m, y0: HEAD, x1: self.w - m, y1: self.h - m }
    }

    fn page_size(&self, zoom: f32) -> (usize, usize, f32) {
        let r = self.stage();
        (((r.x1 * self.s).round() - (r.x0 * self.s).round()).max(0.0) as usize, ((r.y1 * self.s).round() - (r.y0 * self.s).round()).max(0.0) as usize, self.s * zoom)
    }

    pub fn resize(&mut self, w: usize, h: usize, s: f32) {
        (self.w, self.h, self.s) = (w as f32 / s, h as f32 / s, s);
        self.layout();
    }

    fn layout(&mut self) {
        for i in 0..self.tabs.len() {
            let size = self.page_size(self.tabs[i].zoom);
            let t = &mut self.tabs[i];
            if t.size != size && size.0 > 0 {
                t.size = size;
                if let Some(r) = &t.remote {
                    r.send(To::Size(size.0, size.1, size.2));
                }
            }
        }
        if let Some(i) = self.tabs.iter().position(|t| t.id == self.active) {
            self.wake(i);
        }
        self.dirty = true;
    }

    fn to_page(&self, x: f32, y: f32) -> (f32, f32) {
        let r = self.stage();
        ((x - (r.x0 * self.s).round()), (y - (r.y0 * self.s).round()))
    }

    /// Gehört die Stelle zur Titelleiste, an der man das Fenster zieht?
    pub fn is_drag(&self, x: f32, y: f32) -> bool {
        self.at(x / self.s, y / self.s) == Hot::Drag
    }

    pub fn is_max(&self, x: f32, y: f32) -> bool {
        self.at(x / self.s, y / self.s) == Hot::Max
    }

    fn at(&self, x: f32, y: f32) -> Hot {
        self.zones.iter().rev().find(|z| z.0.has(x, y)).map_or(Hot::None, |z| z.1)
    }

    // --- Nachrichten -------------------------------------------------------------------------

    pub fn pump(&mut self) {
        while let Ok((id, n)) = self.news.try_recv() {
            self.hear(id, n);
        }
    }

    fn hear(&mut self, id: u32, n: News) {
        let front = id == self.active;
        let i = self.tabs.iter().position(|t| t.id == id);
        match n {
            News::Frame => self.dirty |= front,
            News::Page { url, title, loading, back, forward } => {
                let Some(t) = i.map(|i| &mut self.tabs[i]) else { return };
                let moved = t.url != url;
                if moved && site(&host(&t.url)) != site(&host(&url)) {
                    t.icon = None;
                }
                let title = if title.is_empty() && !url.starts_with("oxide:") { host(&url) } else { title };
                (t.url, t.title, t.loading, t.back, t.next) = (url, title, loading, back, forward);
                if moved {
                    t.hover.clear();
                }
                if moved && front {
                    self.mark();
                    if self.card.as_ref().is_some_and(|c| matches!(c, Card::Shield { .. } | Card::Logins { .. })) {
                        self.close_card();
                    }
                }
                self.dirty = true;
            }
            News::Cursor(c) => {
                if let Some(i) = i {
                    self.tabs[i].cursor = c;
                }
                self.pointer();
            }
            News::Hover(u) => {
                if let Some(i) = i {
                    self.tabs[i].hover = u;
                }
                self.dirty |= front;
            }
            News::Icon(p) => {
                if let Some(i) = i {
                    self.tabs[i].icon = Some(if p.width > 64 { p.shrink(64, 64) } else { p });
                }
                self.dirty = true;
            }
            News::Copy(s) => self.wishes.push(Wish::Copy(s)),
            News::NewTab { url, front } => self.open(&url, front),
            News::Close => self.close(id),
            News::Say(s) => self.toast(s),
            News::Download { url, name, referrer } => self.download(url, name, referrer),
            News::List { rect, node, items } if front => {
                let r = self.stage();
                let (x, y) = (r.x0 + rect.x0 / self.s, r.y0 + rect.y1 / self.s + 4.0);
                let rows: Vec<Row> = items.into_iter().enumerate().map(|(i, (t, on))| Row { on, ..Row::new(if on { ic::CHECK } else { "" }, &t, "", Act::Choose(id, node, i)) }).collect();
                let wide = rows.iter().map(|r| self.kit.line(&r.title, 14.0, 400).1).fold(rect.w() / self.s, |a, b| a.max(b + 80.0)).min(420.0);
                let sel = rows.iter().position(|r| r.on);
                self.menu = Some(Popup { rows, at: (x, y, wide), scroll: sel.map_or(0.0, |s| (s as f32 - 4.0).max(0.0) * 34.0), sel });
                self.dirty = true;
            }
            News::List { .. } => {}
            News::Menu { x, y, link, selection, edit } if front => {
                let r = self.stage();
                self.context(r.x0 + x / self.s, r.y0 + y / self.s, &link, &selection, edit);
            }
            News::Menu { .. } => {}
            News::Blocked(n) => {
                if let Some(i) = i {
                    self.blocked_total += u64::from(n.saturating_sub(self.tabs[i].blocked));
                    self.tabs[i].blocked = n;
                }
                self.dirty = true;
            }
            News::Form(on) => {
                if let Some(i) = i {
                    self.tabs[i].form = on;
                    self.tabs[i].quiet = false;
                }
                if front {
                    if on {
                        self.offer(false);
                    } else if matches!(self.card, Some(Card::Logins { .. } | Card::Unlock { then: Then::Fill, .. })) {
                        self.close_card();
                    }
                }
            }
            News::Login { url, user, pass } => {
                let kind = self.core("vault_should_save", json!({"url": url, "username": user, "password": pass})).unwrap_or_default();
                let save = Card::Save { url, user, pass, update: kind == "update" };
                match kind.as_str() {
                    Some("new" | "update") => self.show(save),
                    Some("locked") => self.show(Card::Unlock { field: Field::secret(), error: String::new(), busy: false, then: Then::Save(Box::new(save)) }),
                    _ => {}
                }
            }
            News::Found(a, b) if front => {
                self.found = (a, b);
                self.dirty = true;
            }
            News::Found(..) => {}
            News::Key { key, mods } if front => self.unused(&key, mods),
            News::Key { .. } => {}
            News::Crash => {
                if let Some(i) = i {
                    self.tabs[i].crashed = true;
                    self.tabs[i].remote = None;
                }
                self.dirty = true;
            }
            News::Call { id: call, method, args } => {
                let r = self.called(id, call, &method, &args);
                if let (Some(r), Some(t)) = (r, i.and_then(|i| self.tabs[i].remote.as_ref())) {
                    t.send(To::Answer(call, r));
                }
            }
            News::Progress(done, size) => {
                if let Some(l) = self.loads.get_mut(id as usize) {
                    (l.done, l.size) = (done, size);
                }
                self.dirty = true;
            }
            News::Loaded(r) => {
                if let Some(l) = self.loads.get_mut(id as usize) {
                    match r {
                        Ok(p) => {
                            l.name = p.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned());
                            l.size = l.done;
                            l.path = Some(p);
                            let s = format!("„{}“ ist fertig geladen", l.name);
                            self.toast(s);
                        }
                        Err(e) => {
                            l.error = crate::net::explain(&e).into();
                            let s = format!("Download fehlgeschlagen: {}", l.error);
                            self.toast(s);
                        }
                    }
                }
            }
            News::Done(name, r) => self.done(name, r),
            News::Update(Some(release)) => self.show(Card::Update { release, percent: None }),
            News::Update(None) => {}
            News::Ready(r) => match r {
                Ok(b) => self.wishes.push(Wish::Install(b)),
                Err(e) => {
                    self.close_card();
                    self.toast(e);
                }
            },
        }
    }

    fn done(&mut self, name: &str, r: Result<Value, String>) {
        match (name, r) {
            ("suggest", Ok(v)) => {
                if v["n"].as_u64() == Some(u64::from(self.query)) && self.edit.is_some() {
                    self.suggest(v["list"].as_array().map_or(&[][..], |l| l));
                }
            }
            ("unlock", r) => {
                let Some(Card::Unlock { error, busy, field, .. }) = &mut self.card else { return };
                *busy = false;
                self.dirty = true;
                if let Err(e) = r {
                    *error = say(&e);
                    field.all();
                    return;
                }
                let Some(Card::Unlock { then, .. }) = self.card.take() else { return };
                self.card_in.jump(0.0);
                match then {
                    Then::Fill => self.offer(true),
                    Then::Save(c) => {
                        // Vielleicht ist es schon gespeichert.
                        if let Card::Save { url, user, pass, .. } = *c {
                            self.hear(0, News::Login { url, user, pass });
                        }
                    }
                }
            }
            ("import", Ok(v)) => {
                let n = |k: &str| v[k].as_u64().unwrap_or(0);
                self.toast(format!("Übernommen: {} Passwörter, {} Verlaufseinträge, {} Lesezeichen", n("passwords"), n("history"), n("bookmarks")));
            }
            ("percent", Ok(v)) => {
                if let Some(Card::Update { percent, .. }) = &mut self.card {
                    *percent = v.as_u64();
                }
                self.dirty = true;
            }
            ("update", Ok(v)) => {
                if v == true {
                    self.toast("Du hast die neueste Version");
                }
            }
            (_, Err(e)) => self.toast(say(&e)),
            _ => {}
        }
    }

    /// Wünsche der eingebauten Seiten
    fn called(&mut self, tab: u32, call: u64, method: &str, a: &Value) -> Option<Result<Value, String>> {
        let s = |k: &str| a[k].as_str().unwrap_or("").to_string();
        let ok = Some(Ok(Value::Null));
        match method {
            "ui_info" => {
                let set = |k: &str, d: Value| self.settings.get(k).cloned().unwrap_or(d);
                Some(Ok(json!({
                    "version": env!("CARGO_PKG_VERSION"), "blocked": self.blocked_total, "dark": self.dark,
                    "settings": {"theme": set("theme", "dark".into()), "engine": set("engine", "duckduckgo".into()), "restore": set("restore", true.into()), "suggestions": set("suggestions", true.into()), "adblock": set("adblock", true.into()), "pur_dock_on": set("pur_dock_on", true.into())},
                })))
            }
            "ui_set" => {
                self.set(&s("key"), a["value"].clone());
                ok
            }
            "ui_open" => {
                let u = self.core("resolve", json!({"input": s("url")})).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
                let u = if s("url").starts_with("oxide:") { s("url") } else { u };
                if a["new"] == true { self.open(&u, false) } else { self.go(&u) }
                ok
            }
            "ui_focus" => {
                self.command("address");
                ok
            }
            "ui_copy" => {
                self.wishes.push(Wish::Copy(s("text")));
                ok
            }
            "ui_toast" => {
                self.toast(say(&s("text")));
                ok
            }
            "ui_downloads" => Some(Ok(self.loads.iter().rev().map(|l| json!({"name": l.name, "done": l.done, "size": l.size, "ready": l.path.is_some(), "error": l.error})).collect::<Vec<_>>().into())),
            "ui_file" => {
                let n = a["index"].as_u64().unwrap_or(0) as usize;
                let l = self.loads.len().checked_sub(n + 1).and_then(|i| self.loads[i].path.clone());
                if let Some(p) = l {
                    self.wishes.push(if a["folder"] == true { Wish::Folder(p) } else { Wish::Open(p) });
                }
                ok
            }
            "ui_clear" => {
                self.world.net.jar.clear();
                self.world.net.jar.save();
                self.world.net.forget();
                self.world.store.clear();
                ok
            }
            "ui_update" => {
                self.look(true);
                ok
            }
            "ui_pick" => {
                self.wishes.push(Wish::Pick(tab, call));
                None
            }
            m => Some(Err(format!("unbekannt: {m}"))),
        }
    }

    /// Gewählte Datei zum Importieren
    pub fn picked(&mut self, tab: u32, call: u64, data: Option<Result<Vec<u8>, String>>) {
        let to = self.tabs.iter().find(|t| t.id == tab).and_then(|t| t.remote.as_ref());
        let r = match data {
            None => Ok(Value::Null),
            Some(Err(e)) => Err(e),
            Some(Ok(d)) => self.world.net.core.import_bytes(&d),
        };
        if let Some(t) = to {
            t.send(To::Answer(call, r));
        }
    }

    fn look(&mut self, loud: bool) {
        self.looked = Some(Instant::now());
        self.later("update", move |w| {
            let r = crate::release::check()?;
            let none = r.is_none();
            w.tell(0, News::Update(r));
            Ok((none && loud).into())
        });
    }

    fn download(&mut self, url: String, name: String, referrer: String) {
        let n = self.loads.len();
        let shown = if name.is_empty() { Url::parse(&url).map_or(String::new(), |u| oxide_engine::url::unescape(u.path.rsplit('/').next().unwrap_or(""))) } else { name.clone() };
        self.loads.push(Load { name: if shown.is_empty() { host(&url) } else { shown.clone() }, path: None, done: 0, size: 0, error: String::new() });
        self.toast(format!("„{}“ wird geladen", self.loads[n].name));
        let w = self.world.clone();
        let _ = std::thread::Builder::new().stack_size(4 << 20).spawn(move || {
            let dir = std::env::var_os("OXIDE_DOWNLOADS").map(PathBuf::from).or_else(dirs::download_dir).unwrap_or_else(std::env::temp_dir);
            let mut last = Instant::now();
            let r = w.net.download(&url, &name, &dir, &referrer, |d, s| {
                if last.elapsed() > Duration::from_millis(80) {
                    last = Instant::now();
                    w.tell(n as u32, News::Progress(d, s));
                }
            });
            if let Ok(p) = &r {
                let size = std::fs::metadata(p).map_or(0, |m| m.len());
                w.tell(n as u32, News::Progress(size, size));
            }
            w.tell(n as u32, News::Loaded(r));
        });
    }

    // --- Anmelden ----------------------------------------------------------------------------

    fn show(&mut self, c: Card) {
        self.card = Some(c);
        self.card_in.jump(0.0);
        self.card_in.to = 1.0;
        self.dirty = true;
    }

    fn close_card(&mut self) {
        self.card = None;
        self.dirty = true;
    }

    /// Füllt die Anmeldung aus oder bietet an, den Tresor zu öffnen. `asked`: auf Klick
    fn offer(&mut self, asked: bool) {
        let Some(t) = self.tab() else { return };
        let (id, url, form, quiet) = (t.id, t.url.clone(), t.form, t.quiet);
        if !form || (quiet && !asked) || (self.card.is_some() && !asked) {
            return;
        }
        let state = self.core("vault_state", Value::Null).unwrap_or_default();
        if state["exists"] != true {
            return;
        }
        if state["unlocked"] != true {
            return self.show(Card::Unlock { field: Field::secret(), error: String::new(), busy: false, then: Then::Fill });
        }
        let all = self.core("vault_matches", json!({"url": url})).unwrap_or_default();
        let list: Vec<_> = all.as_array().into_iter().flatten().map(|l| { let s = |k: &str| l[k].as_str().unwrap_or("").to_string(); (s("id"), s("username"), host(&s("url"))) }).collect();
        let Some(first) = list.first().cloned() else {
            if asked {
                self.toast("Für diese Seite ist noch nichts gespeichert");
            }
            return;
        };
        self.use_login(id, &first.0, !asked || list.len() > 1);
        if list.len() > 1 {
            self.show(Card::Logins { tab: id, list });
        }
    }

    fn use_login(&mut self, tab: u32, login: &str, auto: bool) {
        let Some(t) = self.tabs.iter_mut().find(|t| t.id == tab) else { return };
        if let Ok(l) = self.world.net.core.login_for(login, &t.url, auto) {
            t.quiet = true;
            if let Some(r) = &t.remote {
                r.send(To::Fill { user: l.username.clone(), pass: l.password.clone() });
            }
        }
    }

    fn unlock(&mut self) {
        let Some(Card::Unlock { field, busy, .. }) = &mut self.card else { return };
        if *busy || field.text.is_empty() {
            return;
        }
        *busy = true;
        let p = field.get();
        self.later("unlock", move |w| w.net.core.call("vault_unlock", &json!({"password": p})));
        self.dirty = true;
    }

    fn accept(&mut self) {
        match &mut self.card {
            Some(Card::Unlock { .. }) => self.unlock(),
            Some(Card::Save { url, user, pass, .. }) => {
                let a = json!({"url": url, "username": user, "password": pass});
                self.close_card();
                match self.core("vault_store", a) {
                    Ok(_) => self.toast("Im Tresor gespeichert"),
                    Err(e) => self.toast(say(&e)),
                }
            }
            Some(Card::Shield { on }) => {
                *on = !*on;
                let (on, url) = (*on, self.tab().map_or(String::new(), |t| t.url.clone()));
                let _ = self.core("shield_site", json!({"url": url, "on": on}));
                self.settings = self.core("settings", Value::Null).ok().and_then(|v| v.as_object().cloned()).unwrap_or_default();
                self.send(To::Reload(false));
                self.dirty = true;
            }
            Some(Card::Update { release, percent }) if percent.is_none() => {
                *percent = Some(0);
                let (r, w) = (release.clone(), self.world.clone());
                std::thread::spawn(move || {
                    let got = crate::release::download(&r, |p| w.tell(u32::MAX, News::Done("percent", Ok(p.into()))));
                    w.tell(0, News::Ready(got));
                });
                self.dirty = true;
            }
            _ => {}
        }
    }

    // --- Adressleiste ------------------------------------------------------------------------

    fn typed(&mut self) {
        self.query += 1;
        let q = self.edit.as_ref().map_or(String::new(), Field::get);
        self.asked = None;
        if q.trim().is_empty() {
            self.sugg = None;
        } else {
            self.suggest(&[]);
            self.asked = Some((self.query, Instant::now() + Duration::from_millis(90), q));
        }
        self.dirty = true;
    }

    fn suggest(&mut self, remote: &[Value]) {
        let q = self.edit.as_ref().map_or(String::new(), Field::get);
        let to = self.core("resolve", json!({"input": q})).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        let direct = host(&to) == host(&format!("https://{}", q.trim().split("://").last().unwrap_or("")));
        let mut rows = vec![if direct { Row::new(ic::GLOBE, q.trim(), "Öffnen", Act::Url(to)) } else { Row::new(ic::SEARCH, q.trim(), "Suchen", Act::Url(to)) }];
        let own = self.core("suggest", json!({"query": q})).unwrap_or_default();
        for p in own.as_array().into_iter().flatten().take(4) {
            let (u, t) = (p["url"].as_str().unwrap_or(""), p["title"].as_str().unwrap_or(""));
            let i = if p["kind"] == "bookmark" { ic::STAR } else { ic::CLOCK };
            rows.push(Row::new(i, if t.is_empty() { u } else { t }, &host(u), Act::Url(u.into())));
        }
        for s in remote.iter().filter_map(Value::as_str).filter(|s| *s != q.trim()).take(6) {
            let u = self.core("resolve", json!({"input": format!("{s} ")})).ok();
            // Vorschläge sind immer Suchen, auch wenn sie wie Adressen aussehen.
            let u = u.and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
            rows.push(Row::new(ic::SEARCH, s, "", Act::Url(u)));
        }
        let sel = self.sugg.as_ref().and_then(|s| s.sel).filter(|s| *s < rows.len());
        self.sugg = Some(Popup { rows, at: (0.0, 0.0, 0.0), scroll: 0.0, sel });
        self.dirty = true;
    }

    fn act(&mut self, a: Act) {
        self.menu = None;
        self.dirty = true;
        match a {
            Act::Nothing => {}
            Act::Url(u) => self.go(&u),
            Act::NewTab(u) => self.open(&u, false),
            Act::Command(c) => self.command(c),
            Act::Choose(tab, node, i) => {
                if let Some(r) = self.tabs.iter().find(|t| t.id == tab).and_then(|t| t.remote.as_ref()) {
                    r.send(To::Choose(node, i));
                }
            }
        }
    }

    pub fn command(&mut self, c: &str) {
        self.menu = None;
        self.dirty = true;
        match c {
            "tab" => {
                self.open(START, true);
                self.command("address");
            }
            "shut" => self.close(self.active),
            "reopen" => {
                if let Some(u) = self.shut.pop() {
                    self.open(&u, true);
                }
            }
            "address" => {
                let url = self.tab().map_or(String::new(), |t| if t.url.starts_with("oxide:") { String::new() } else { t.url.clone() });
                let mut f = Field::new(&url);
                f.all();
                self.edit = Some(f);
            }
            "reload" => {
                if self.tab().is_some_and(|t| t.crashed) {
                    let u = self.tab().map_or(String::new(), |t| t.url.clone());
                    self.go(&u);
                } else {
                    self.send(To::Reload(false));
                }
            }
            "hard" => self.send(To::Reload(true)),
            "stop" => self.send(To::Stop),
            "back" => self.send(To::Move(-1)),
            "next" => self.send(To::Move(1)),
            "find" => {
                let mut f = self.find.take().unwrap_or_default();
                f.all();
                self.find = Some(f);
            }
            "star" => {
                let (url, title) = self.tab().map_or(Default::default(), |t| (t.url.clone(), t.title.clone()));
                if url.starts_with("http") {
                    let on = self.core("bookmark_toggle", json!({"url": url, "title": title})).is_ok_and(|v| v == true);
                    if let Some(t) = self.tab_mut() {
                        t.marked = on;
                    }
                    self.toast(if on { "Lesezeichen gespeichert" } else { "Lesezeichen entfernt" });
                }
            }
            "in" | "out" | "one" => {
                if let Some(t) = self.tab_mut() {
                    t.zoom = match c { "in" => (t.zoom * 1.1).min(4.0), "out" => (t.zoom / 1.1).max(0.3), _ => 1.0 };
                    if (t.zoom - 1.0).abs() < 0.04 {
                        t.zoom = 1.0;
                    }
                    let z = (t.zoom * 100.0).round();
                    self.layout();
                    self.toasts.retain(|t| !t.0.starts_with("Zoom"));
                    self.toast(format!("Zoom {z} %"));
                }
            }
            "full" => {
                self.full = !self.full;
                self.wishes.push(Wish::Full(self.full));
                self.layout();
            }
            "copy" => self.send(To::Copy { cut: false }),
            "cut" => self.send(To::Copy { cut: true }),
            "paste" => self.wishes.push(Wish::Paste),
            "all" => self.send(To::SelectAll),
            "quit" => self.wishes.push(Wish::Close),
            "key" => {
                if self.tab().is_some_and(|t| t.form) && self.core("vault_state", Value::Null).is_ok_and(|v| v["exists"] == true) {
                    self.offer(true);
                } else {
                    self.inner("oxide://tresor/");
                }
            }
            u if u.starts_with("oxide:") => self.inner(u),
            _ => {}
        }
    }

    /// Öffnet eine eingebaute Seite, möglichst ohne die aktuelle zu verdrängen.
    fn inner(&mut self, url: &str) {
        if let Some(id) = self.tabs.iter().find(|t| t.url == url).map(|t| t.id) {
            return self.switch(id);
        }
        if self.tab().is_some_and(|t| t.url.starts_with("oxide:")) { self.go(url) } else { self.open(url, true) }
    }

    fn context(&mut self, x: f32, y: f32, link: &str, selection: &str, edit: bool) {
        let mut l = Vec::new();
        let cmd = |i, t: &str, k: &str, c| Row::new(i, t, k, Act::Command(c));
        if !link.is_empty() {
            l.push(Row::new(ic::PLUS, "Link in neuem Tab öffnen", "", Act::NewTab(link.into())));
        }
        if !selection.is_empty() {
            l.push(cmd(ic::COPY, "Kopieren", "Strg+C", "copy"));
            if edit {
                l.push(cmd(ic::X, "Ausschneiden", "Strg+X", "cut"));
            } else {
                let short: String = selection.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(200).collect();
                let u = self.core("resolve", json!({"input": format!("{short} ")})).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
                l.push(Row::new(ic::SEARCH, "Danach suchen", "", Act::NewTab(u)));
            }
        }
        if edit {
            l.push(cmd(ic::IMPORT, "Einfügen", "Strg+V", "paste"));
        }
        if link.is_empty() && selection.is_empty() && !edit {
            l.push(cmd(ic::BACK, "Zurück", "Alt+←", "back"));
            l.push(cmd(ic::NEXT, "Vorwärts", "Alt+→", "next"));
            l.push(cmd(ic::RELOAD, "Neu laden", "Strg+R", "reload"));
            l.push(cmd(ic::STAR, "Lesezeichen", "Strg+D", "star"));
            l.push(cmd(ic::SEARCH, "Auf der Seite suchen", "Strg+F", "find"));
        }
        l.push(cmd(ic::CHECK, "Alles auswählen", "Strg+A", "all"));
        self.menu = Some(Popup { rows: l, at: (x, y, 270.0), scroll: 0.0, sel: None });
        self.dirty = true;
    }

    fn main_menu(&mut self) {
        let cmd = |i, t: &str, k: &str, c| Row::new(i, t, k, Act::Command(c));
        let rows = vec![
            cmd(ic::PLUS, "Neuer Tab", "Strg+T", "tab"),
            cmd(ic::SEARCH, "Auf der Seite suchen", "Strg+F", "find"),
            cmd(ic::KEY, "Passwörter", "", "oxide://tresor/"),
            cmd(ic::CLOCK, "Verlauf", "Strg+H", "oxide://verlauf/"),
            cmd(ic::BOOK, "Lesezeichen", "", "oxide://lesezeichen/"),
            cmd(ic::DOWN, "Downloads", "Strg+J", "oxide://downloads/"),
            cmd(ic::IMPORT, "Aus anderem Browser übernehmen", "", "oxide://import/"),
            cmd(ic::PLUS, "Vergrößern", "Strg++", "in"),
            cmd(ic::MIN, "Verkleinern", "Strg+-", "out"),
            cmd(ic::FULL, "Vollbild", "F11", "full"),
            cmd(ic::GEAR, "Einstellungen", "", "oxide://einstellungen/"),
        ];
        self.menu = Some(Popup { rows, at: (self.w - 346.0, HEAD - 4.0, 330.0), scroll: 0.0, sel: None });
        self.dirty = true;
    }

    // --- Eingaben ----------------------------------------------------------------------------

    /// Zeiger in Bildpunkten des Fensters
    pub fn pointer_at(&mut self, kind: &'static str, x: f32, y: f32, button: u8, mods: u8, clicks: u8) {
        self.acted = Instant::now();
        self.mouse = (x, y);
        let (lx, ly) = (x / self.s, y / self.s);
        let hot = if kind == "leave" { Hot::None } else { self.at(lx, ly) };
        let (px, py) = self.to_page(x, y);
        if hot != self.hot {
            if self.hot == Hot::Page && !self.page_down {
                self.send(To::Mouse { kind: "leave", x: -1.0, y: -1.0, button: 0, mods, clicks: 0 });
            }
            self.hot = hot;
            self.dirty = true;
        }
        if let (Hot::Row(i), true) = (hot, kind == "move") {
            if let Some(p) = self.menu.as_mut().or(self.sugg.as_mut()) {
                p.sel = Some(i);
            }
        }
        if let Some((sx, sy, dx, dy)) = self.drag.filter(|_| kind == "move") {
            if (lx - sx).hypot(ly - sy) > 4.0 || self.down == Hot::Drag {
                self.down = Hot::Drag;
                let r = self.stage();
                let (w, h) = self.dock_size;
                self.dock.0.to = ((lx - dx - r.x0 - 10.0) / (r.w() - w - 20.0).max(1.0)).clamp(0.0, 1.0);
                self.dock.1.to = ((ly - dy - r.y0 - 10.0) / (r.h() - h - 20.0).max(1.0)).clamp(0.0, 1.0);
                self.dirty = true;
            }
            return;
        }
        if self.page_down || (hot == Hot::Page && self.menu.is_none()) {
            if kind == "down" {
                self.page_down = true;
                self.edit = None;
                self.sugg = None;
                self.dirty = true;
            }
            self.send(To::Mouse { kind, x: px, y: py, button, mods, clicks });
            if kind == "up" {
                self.page_down = false;
                if button == 1 || button == 3 || button == 4 {
                    match button {
                        3 => self.command("back"),
                        4 => self.command("next"),
                        _ => {}
                    }
                }
            }
            return self.pointer();
        }
        self.pointer();
        match kind {
            "down" => self.press(hot, lx, ly, button, clicks),
            "up" => {
                if self.drag.take().is_some() {
                    if self.down == Hot::Drag {
                        self.down = Hot::None;
                        let at = json!([self.dock.0.to, self.dock.1.to]);
                        self.set("pur_dock", at);
                        return;
                    }
                }
                let down = std::mem::replace(&mut self.down, Hot::None);
                self.dirty = true;
                match button {
                    0 if down == hot => self.click(hot),
                    1 => {
                        if let Hot::Tab(id) | Hot::Shut(id) = hot {
                            self.close(id);
                        }
                    }
                    3 => self.command("back"),
                    4 => self.command("next"),
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn press(&mut self, hot: Hot, x: f32, y: f32, button: u8, clicks: u8) {
        self.dirty = true;
        if self.menu.is_some() && !matches!(hot, Hot::Row(_) | Hot::Panel | Hot::Menu) {
            self.menu = None;
            if hot == Hot::Page {
                return;
            }
        }
        if button != 0 {
            return;
        }
        if self.edit.is_some() && !matches!(hot, Hot::Address | Hot::Row(_) | Hot::Panel) {
            self.edit = None;
            self.sugg = None;
        }
        self.down = hot;
        match hot {
            Hot::Dock(_) | Hot::DockBar => {
                let r = self.dock_rect();
                self.drag = Some((x, y, x - r.x0, y - r.y0));
            }
            Hot::Address => {
                if self.edit.is_none() {
                    self.command("address");
                } else {
                    let left = self.address().x0 + 44.0;
                    if let Some(mut f) = self.edit.take() {
                        if clicks > 1 { f.all() } else {
                            f.at = self.place(&f, x - left, 14.0);
                            f.from = f.at;
                        }
                        self.edit = Some(f);
                    }
                }
            }
            Hot::Tab(id) => self.switch(id),
            _ => {}
        }
    }

    /// Stelle im Text unter dem Zeiger
    fn place(&self, f: &Field, x: f32, size: f32) -> usize {
        let (g, w) = self.kit.line(&f.shown(), size * self.s, 400);
        let x = x * self.s;
        (0..g.len()).find(|i| (g[*i].x + g.get(i + 1).map_or(w, |n| n.x)) / 2.0 > x).unwrap_or(f.text.len())
    }

    fn click(&mut self, hot: Hot) {
        match hot {
            Hot::Shut(id) => self.close(id),
            Hot::NewTab => self.command("tab"),
            Hot::Min => self.wishes.push(Wish::Minimize),
            Hot::Max => self.wishes.push(Wish::Maximize),
            Hot::Close => self.wishes.push(Wish::Close),
            Hot::Back => self.command("back"),
            Hot::Next => self.command("next"),
            Hot::Reload => self.command(if self.tab().is_some_and(|t| t.loading) { "stop" } else { "reload" }),
            Hot::Star => self.command("star"),
            Hot::Down => self.command("oxide://downloads/"),
            Hot::Key => {
                if matches!(self.card, Some(Card::Unlock { .. } | Card::Logins { .. })) { self.close_card() } else { self.command("key") }
            }
            Hot::Menu => {
                if self.menu.take().is_none() {
                    self.main_menu();
                }
            }
            Hot::Shield => {
                if matches!(self.card, Some(Card::Shield { .. })) {
                    return self.close_card();
                }
                let url = self.tab().map_or(String::new(), |t| t.url.clone());
                if url.starts_with("http") {
                    let on = self.core("shield_site", json!({"url": url})).is_ok_and(|v| v == true);
                    self.show(Card::Shield { on });
                } else {
                    self.command("oxide://einstellungen/");
                }
            }
            Hot::Dock(i) => {
                if DOCK[i].2.is_empty() { self.command("address") } else if self.tab().is_some_and(|t| t.url.starts_with("oxide:")) { self.go(DOCK[i].2) } else { self.inner(DOCK[i].2) }
            }
            Hot::Row(i) => {
                let a = self.menu.as_ref().or(self.sugg.as_ref()).and_then(|p| p.rows.get(i)).map_or(Act::Nothing, |r| r.act.clone());
                self.act(a);
            }
            Hot::Yes => self.accept(),
            Hot::No => {
                let form = matches!(self.card, Some(Card::Unlock { .. } | Card::Logins { .. }));
                if let Some(t) = self.tab_mut().filter(|_| form) {
                    t.quiet = true;
                }
                self.close_card();
            }
            Hot::Card(i) => {
                if let Some(Card::Logins { tab, list }) = &self.card {
                    let (tab, id) = (*tab, list[i].0.clone());
                    self.use_login(tab, &id, false);
                    self.close_card();
                }
            }
            Hot::FindUp => self.search(true),
            Hot::FindDown => self.search(false),
            Hot::FindShut => self.find = None,
            Hot::Toast => self.toasts.clear(),
            _ => {}
        }
        self.dirty = true;
    }

    fn search(&mut self, back: bool) {
        if let Some(f) = &self.find {
            self.send(To::Find(f.get(), back));
        }
    }

    fn pointer(&mut self) {
        let c = match self.hot {
            Hot::Page => self.tab().map_or("default".into(), |t| t.cursor.clone()),
            Hot::Address if self.edit.is_some() => "text".into(),
            Hot::CardField | Hot::FindField => "text".into(),
            Hot::Address | Hot::None | Hot::Drag | Hot::Panel | Hot::DockBar => "default".into(),
            Hot::Card(_) | Hot::Row(_) | Hot::Yes | Hot::No | Hot::Dock(_) => "pointer".to_string(),
            _ => "default".into(),
        };
        self.wishes.push(Wish::Cursor(c));
    }

    pub fn wheel(&mut self, x: f32, y: f32, dx: f32, dy: f32, mods: u8) {
        self.acted = Instant::now();
        let hot = self.at(x / self.s, y / self.s);
        if mods & CTRL != 0 {
            return self.command(if dy < 0.0 { "in" } else { "out" });
        }
        if let Some(p) = &mut self.menu {
            p.scroll = (p.scroll + dy / self.s).max(0.0);
            self.dirty = true;
            return;
        }
        match hot {
            Hot::Page => {
                let (px, py) = self.to_page(x, y);
                self.send(To::Wheel { x: px, y: py, dx, dy, mods });
            }
            Hot::Tab(_) | Hot::Shut(_) => {
                let i = self.tabs.iter().position(|t| t.id == self.active).unwrap_or(0);
                let n = if dy > 0.0 { (i + 1).min(self.tabs.len() - 1) } else { i.saturating_sub(1) };
                let id = self.tabs[n].id;
                self.switch(id);
            }
            _ => {}
        }
    }

    /// Eingefügter Text
    pub fn paste(&mut self, s: &str) {
        self.dirty = true;
        if let Some(f) = &mut self.edit {
            f.insert(s);
            return self.typed();
        }
        if let Some(f) = &mut self.find {
            f.insert(s);
            return self.search(false);
        }
        if let Some(Card::Unlock { field, .. }) = &mut self.card {
            return field.insert(s);
        }
        self.send(To::Paste(s.into()));
    }

    /// Taste gedrückt oder losgelassen. Zeichen kommen als `key` mit genau einem Buchstaben.
    pub fn key(&mut self, down: bool, key: &str, code: &str, mods: u8, repeat: bool) {
        self.acted = Instant::now();
        let (ctrl, shift, alt) = (mods & CTRL != 0, mods & SHIFT != 0, mods & ALT != 0);
        if down && self.shortcut(key, ctrl, shift, alt) {
            self.dirty = true;
            return;
        }
        let edits = ctrl && matches!(key, "c" | "x" | "v");
        let inside = self.menu.is_some() || self.edit.is_some() || self.find.is_some() || matches!(self.card, Some(Card::Unlock { .. }));
        if !inside {
            if down && edits {
                return self.command(match key { "c" => "copy", "x" => "cut", _ => "paste" });
            }
            if down && key == "Escape" && self.card.is_some() {
                return self.click(Hot::No);
            }
            return self.send(To::Key { down, key: key.into(), code: code.into(), mods, repeat });
        }
        if !down {
            return;
        }
        self.dirty = true;
        if self.menu.is_some() {
            return self.steer(key);
        }
        if edits {
            let f = if let Some(f) = &mut self.edit { f } else if let Some(f) = &mut self.find { f } else if let Some(Card::Unlock { field, .. }) = &mut self.card { field } else { return };
            let s = f.selection();
            match key {
                "v" => return self.wishes.push(Wish::Paste),
                "x" if !s.is_empty() => f.insert(""),
                _ => {}
            }
            if !s.is_empty() {
                self.wishes.push(Wish::Copy(s));
            }
            if key == "x" && self.edit.is_some() {
                self.typed();
            }
            return;
        }
        let char = key.chars().count() == 1 && !ctrl && !alt;
        if let Some(f) = &mut self.edit {
            match key {
                "Escape" => {
                    if self.sugg.take().is_none() {
                        self.edit = None;
                    }
                }
                "Enter" => {
                    let picked = self.sugg.as_ref().and_then(|s| s.rows.get(s.sel?)).map(|r| r.act.clone());
                    let text = f.get();
                    let url = self.core("resolve", json!({"input": text})).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
                    let url = if text.trim().starts_with("oxide:") || text.trim().starts_with("file:") || text.trim().starts_with("data:") { text.trim().to_string() } else { url };
                    if !url.is_empty() {
                        self.act(picked.unwrap_or(Act::Url(url)));
                    }
                }
                "ArrowDown" | "ArrowUp" => self.steer(key),
                _ if char => {
                    f.insert(key);
                    if let Some(s) = &mut self.sugg {
                        s.sel = None;
                    }
                    self.typed();
                }
                _ => {
                    let old = f.text.len();
                    f.key(key, ctrl, shift);
                    if f.text.len() != old {
                        self.typed();
                    }
                }
            }
        } else if let Some(f) = &mut self.find {
            match key {
                "Escape" => {
                    self.send(To::Find(String::new(), false));
                    self.find = None;
                }
                "Enter" => self.search(shift),
                _ if char => {
                    f.insert(key);
                    self.search(false);
                }
                _ => {
                    let old = f.text.len();
                    f.key(key, ctrl, shift);
                    if f.text.len() != old {
                        self.search(false);
                    }
                }
            }
        } else if let Some(Card::Unlock { field, error, .. }) = &mut self.card {
            match key {
                "Escape" => self.click(Hot::No),
                "Enter" => self.unlock(),
                _ if char => {
                    error.clear();
                    field.insert(key);
                }
                _ => drop(field.key(key, ctrl, shift)),
            }
        }
    }

    /// Mit den Pfeiltasten durch eine Liste
    fn steer(&mut self, key: &str) {
        let Some(p) = self.menu.as_mut().or(self.sugg.as_mut()) else { return };
        let n = p.rows.len();
        match key {
            "ArrowDown" => p.sel = Some(p.sel.map_or(0, |s| (s + 1) % n)),
            "ArrowUp" => p.sel = Some(p.sel.map_or(n - 1, |s| (s + n - 1) % n)),
            "Enter" => {
                let a = p.sel.and_then(|s| p.rows.get(s)).map_or(Act::Nothing, |r| r.act.clone());
                return self.act(a);
            }
            _ => {
                self.menu = None;
                return;
            }
        }
        let y = p.sel.unwrap_or(0) as f32 * 34.0;
        p.scroll = p.scroll.clamp((y - 300.0).max(0.0), y);
    }

    fn shortcut(&mut self, key: &str, ctrl: bool, shift: bool, alt: bool) -> bool {
        let low = key.to_lowercase();
        let c = match (&*low, ctrl, shift, alt) {
            ("t", true, false, false) => "tab",
            ("t", true, true, false) => "reopen",
            ("w", true, false, false) => "shut",
            ("l", true, _, false) | ("f6", ..) => "address",
            ("r", true, false, false) | ("f5", false, ..) => "reload",
            ("r", true, true, false) | ("f5", true, ..) => "hard",
            ("d", true, false, false) => "star",
            ("f", true, false, false) | ("f3", ..) => "find",
            ("h", true, false, false) => "oxide://verlauf/",
            ("j", true, false, false) => "oxide://downloads/",
            ("+" | "=", true, _, false) => "in",
            ("-", true, _, false) => "out",
            ("0", true, false, false) => "one",
            ("arrowleft", false, _, true) => "back",
            ("arrowright", false, _, true) => "next",
            ("f11", ..) => "full",
            ("escape", ..) if self.full => "full",
            ("escape", ..) if self.tab().is_some_and(|t| t.loading) && self.edit.is_none() && self.menu.is_none() && self.card.is_none() && self.find.is_none() => "stop",
            ("tab", true, back, false) => {
                let i = self.tabs.iter().position(|t| t.id == self.active).unwrap_or(0);
                let n = self.tabs.len();
                let id = self.tabs[if back { i + n - 1 } else { i + 1 } % n].id;
                self.switch(id);
                return true;
            }
            (d, true, false, false) if matches!(d, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9") => {
                let i = d.parse::<usize>().unwrap_or(1) - 1;
                let i = if i == 8 { self.tabs.len() - 1 } else { i };
                if let Some(id) = self.tabs.get(i).map(|t| t.id) {
                    self.switch(id);
                }
                return true;
            }
            _ => return false,
        };
        self.command(c);
        true
    }

    /// Tasten, mit denen die Seite nichts anfangen konnte
    fn unused(&mut self, key: &str, mods: u8) {
        if mods & CTRL != 0 && key.eq_ignore_ascii_case("a") {
            self.send(To::SelectAll);
        }
    }

    // --- Takt --------------------------------------------------------------------------------

    /// Läuft gerade eine Bewegung?
    pub fn busy(&self) -> bool {
        self.dirty
    }

    /// Wie lange das Fenster ohne Nachricht schlafen darf
    pub fn wait(&self) -> Duration {
        if self.dirty {
            return Duration::ZERO;
        }
        let far = Duration::from_millis(1000);
        self.asked.as_ref().map_or(far, |a| a.1.saturating_duration_since(Instant::now()).min(far))
    }

    fn step(&mut self, dt: f32) -> bool {
        let mut on = false;
        // Tabs teilen sich den Platz.
        let room = (self.w - 44.0 - 46.0 - 138.0 - 40.0).max(80.0);
        let each = (room / self.tabs.len().max(1) as f32).clamp(44.0, 214.0);
        let mut x = 44.0;
        for t in &mut self.tabs {
            t.x.to = x;
            t.w.to = each;
            x += each;
            on |= t.x.step(dt) | t.w.step(dt);
        }
        for h in self.zones.iter().map(|z| z.1).chain(self.glow.keys().copied().collect::<Vec<_>>()).collect::<std::collections::HashSet<_>>() {
            let to = if h == self.hot { 1.0 } else { 0.0 };
            let v = self.glow.entry(h).or_insert(0.0);
            if *v != to {
                *v += (to - *v) * (1.0 - (-dt * 16.0).exp());
                if (*v - to).abs() < 0.01 {
                    *v = to;
                }
                on = true;
            }
        }
        self.glow.retain(|h, v| *v > 0.0 || *h == self.hot);
        let inner = self.tab().is_none_or(|t| t.url.starts_with("oxide:"));
        let near = matches!(self.hot, Hot::Dock(_) | Hot::DockBar) || self.drag.is_some();
        self.dock_open.to = if inner || near { 1.0 } else { 0.0 };
        on |= self.dock_open.step(dt) | self.dock.0.step(dt) | self.dock.1.step(dt) | self.dock_glow.0.step(dt) | self.dock_glow.1.step(dt) | self.slide.step(dt) | self.card_in.step(dt);
        if self.tabs.iter().any(|t| t.loading) || matches!(self.card, Some(Card::Unlock { busy: true, .. })) {
            self.spin = (self.spin + dt * 1.4) % 100.0;
            on = true;
        }
        let n = self.toasts.len();
        self.toasts.retain(|t| t.1.elapsed() < Duration::from_millis(3600));
        on |= n > 0;
        on
    }

    /// Regelmäßige Arbeiten nebenher
    fn chores(&mut self) {
        if let Some((n, at, q)) = self.asked.take() {
            if at <= Instant::now() {
                self.later("suggest", move |w| Ok(json!({"n": n, "list": w.net.core.call("suggest_remote", &json!({"query": q}))?})));
            } else {
                self.asked = Some((n, at, q));
            }
        }
        if self.saved.elapsed() > Duration::from_secs(20) {
            self.save_session();
        }
        // Nach einer Viertelstunde ohne Bedienung schließt sich der Tresor.
        if self.acted.elapsed() > Duration::from_secs(900) {
            self.acted = Instant::now();
            let _ = self.core("vault_lock", Value::Null);
        }
        let test = std::env::var_os("OXIDE_STILL").is_some();
        if !test && self.started.elapsed() > Duration::from_secs(5) && self.looked.is_none_or(|l| l.elapsed() > Duration::from_secs(3 * 3600)) {
            self.look(false);
            self.later("filters", |w| w.net.core.call("filters_update", &json!({"max_age_hours": 24})).or(Ok(Value::Null)));
        }
    }

    // --- Zeichnen ----------------------------------------------------------------------------

    /// Zeichnet das Fenster, falls sich etwas geändert hat.
    pub fn frame(&mut self, out: &mut Pixmap) -> bool {
        self.pump();
        self.chores();
        if !self.dirty {
            self.last = Instant::now();
            return false;
        }
        let dt = self.last.elapsed().as_secs_f32().clamp(0.001, 0.04);
        self.last = Instant::now();
        self.dirty = self.step(dt);
        if self.w < 1.0 || self.h < 1.0 {
            return false;
        }
        self.zones.clear();
        self.back(out);
        self.page(out);
        let kit = std::mem::replace(&mut self.kit, Kit::new_empty());
        {
            let mut c = Canvas::new(out, &kit, self.s);
            self.over_page(&mut c);
            if !self.full {
                self.tab_row(&mut c);
                self.nav_row(&mut c);
            }
            self.popups(&mut c);
            self.draw_toasts(&mut c);
        }
        self.kit = kit;
        // Der Zeiger steht, aber unter ihm hat sich etwas bewegt.
        let hot = self.at(self.mouse.0 / self.s, self.mouse.1 / self.s);
        if hot != self.hot && self.mouse.0 >= 0.0 && self.down == Hot::None && !self.page_down {
            self.hot = hot;
            self.dirty = true;
            self.pointer();
        }
        true
    }

    fn back(&mut self, out: &mut Pixmap) {
        let bg = premultiply(self.c().bg);
        let rows = ((self.head_height() + 14.0) * self.s) as usize;
        if self.head.as_ref().is_none_or(|h| h.0 != out.width || h.1 != self.dark || h.2.height != rows) {
            let mut p = Pixmap::new(out.width, rows);
            let (a, b) = if self.dark { (Color(58, 35, 80, 255), Color(77, 36, 51, 255)) } else { (Color(217, 200, 255, 255), Color(255, 214, 199, 255)) };
            let (w, h) = (out.width as f32, HEAD * self.s);
            for y in 0..rows {
                for x in 0..out.width {
                    let (u, v) = (x as f32 / w, y as f32 / h);
                    let one = 1.0 - ((u - 0.1) / 0.62).hypot((v + 0.4) / 1.5);
                    let two = 1.0 - ((u - 0.95) / 0.5).hypot((v + 0.3) / 1.4);
                    let c = mix(mix(self.c().bg, a, one.max(0.0)), b, two.max(0.0));
                    p.data[y * out.width + x] = [c.0, c.1, c.2, 255];
                }
            }
            self.head = Some((out.width, self.dark, p));
        }
        if let Some((_, _, p)) = &self.head {
            let n = p.data.len().min(out.data.len());
            out.data[..n].copy_from_slice(&p.data[..n]);
        }
        // Rechts, links und unten bleibt nur ein schmaler Rand frei.
        let m = if self.max || self.full { 0 } else { (6.0 * self.s).ceil() as usize + 1 };
        let deep = if m > 0 { (12.0 * self.s) as usize } else { 0 };
        let (w, h) = (out.width, out.height);
        for y in rows.min(h)..h {
            let row = &mut out.data[y * w..(y + 1) * w];
            if y + m + deep >= h || self.slide.x != 0.0 {
                row.fill(bg);
            } else {
                row[..m.min(w)].fill(bg);
                row[w - m.min(w)..].fill(bg);
            }
        }
        self.zones.push((Rect::new(0.0, 0.0, self.w, self.head_height()), Hot::Drag));
    }

    fn page(&mut self, out: &mut Pixmap) {
        let r = self.stage();
        let (x0, y0) = ((r.x0 * self.s).round() as usize, (r.y0 * self.s).round() as usize);
        let (w, h, _) = self.page_size(1.0);
        let empty = if self.dark { [17, 13, 28, 255] } else { [241, 236, 251, 255] };
        let shift = (self.slide.x * self.s).round() as i32;
        let round = if self.max || self.full { 0 } else { (12.0 * self.s) as usize };
        // Die Ecken merken, um sie danach wieder rund auszuschneiden
        let corner: Vec<Vec<[u8; 4]>> = [y0, (y0 + h).saturating_sub(round)].iter().map(|y| (*y..*y + round).flat_map(|y| out.data.get(y * out.width..(y + 1) * out.width).unwrap_or(&[]).to_vec()).collect()).collect();
        let front = self.tab().and_then(|t| t.remote.as_ref()).map(|r| r.front.clone());
        let lock = front.as_ref().and_then(|f| f.lock().ok());
        for y in 0..h.min(out.height.saturating_sub(y0)) {
            let line = &mut out.data[(y0 + y) * out.width + x0..][..w];
            let src = lock.as_ref().filter(|p| y < p.height).map(|p| &p.data[y * p.width..(y + 1) * p.width]);
            match src {
                Some(s) if shift == 0 => {
                    let n = s.len().min(w);
                    line[..n].copy_from_slice(&s[..n]);
                    line[n..].fill(empty);
                }
                Some(s) => {
                    line.fill(empty);
                    let (a, b) = (shift.max(0) as usize, (-shift).max(0) as usize);
                    let n = s.len().saturating_sub(b).min(w.saturating_sub(a));
                    line[a..a + n].copy_from_slice(&s[b..b + n]);
                }
                None => line.fill(empty),
            }
        }
        drop(lock);
        if round > 0 && h > round * 2 && w > round * 2 {
            let shape = oxide_engine::raster::Mask::fill(&oxide_engine::raster::Path::rounded(&Rect::new(x0 as f32, y0 as f32, w as f32, h as f32), &[round as f32; 4]), &out.area(), false);
            for (k, top) in [y0, y0 + h - round].into_iter().enumerate() {
                for y in 0..round {
                    for x in (0..round).chain(w - round..w) {
                        let cover = u32::from(shape.at((x0 + x) as i32, (top + y) as i32));
                        if cover < 255 {
                            let d = &mut out.data[(top + y) * out.width + x0 + x];
                            let b = corner[k][y * out.width + x0 + x];
                            *d = std::array::from_fn(|i| ((u32::from(d[i]) * cover + u32::from(b[i]) * (255 - cover)) / 255) as u8);
                        }
                    }
                }
            }
        }
        self.zones.push((r, Hot::Page));
    }

    fn hover(&self, h: Hot) -> f32 {
        self.glow.get(&h).copied().unwrap_or(0.0)
    }

    /// Runder Knopf mit Symbol; `on` färbt ihn ein.
    fn button(&mut self, c: &mut Canvas, h: Hot, i: &'static str, x: f32, y: f32, able: bool, color: Option<Color>) {
        let k = self.c();
        let g = if able { self.hover(h) } else { 0.0 };
        let press = if self.down == h && able { 0.86 } else { 1.0 };
        let r = Rect::new(x - 17.0 * press, y - 17.0 * press, 34.0 * press, 34.0 * press);
        c.rect(&r, 12.0, alpha(k.glass2, g));
        let col = color.unwrap_or(mix(k.dim, k.fg, g));
        let turn = match h { Hot::NewTab => 90.0 * g, Hot::Reload if i == ic::RELOAD => 60.0 * g, _ => 0.0 };
        let dx = match h { Hot::Back => -2.0 * g, Hot::Next => 2.0 * g, _ => 0.0 };
        c.icon(i, x + dx, y, 18.0 * press, if able { col } else { alpha(col, 0.35) }, turn);
        if able {
            self.zones.push((Rect::new(x - 17.0, y - 17.0, 34.0, 34.0), h));
        }
    }

    fn mark_of(c: &mut Canvas, icon: Option<&Pixmap>, name: &str, r: &Rect) {
        match icon {
            Some(i) => c.image(i, r, r.w() * 0.28),
            None => {
                let (a, b) = tone(name);
                c.sweep(r, r.w() * 0.3, &[a, b]);
                let l: String = name.chars().next().map_or(String::new(), |l| l.to_uppercase().collect());
                c.centered(&l, r.x0 + r.w() / 2.0, r.y0 + r.h() / 2.0, r.w() * 0.6, 700, Color::WHITE, r.w());
            }
        }
    }

    fn tab_row(&mut self, c: &mut Canvas) {
        let k = self.c();
        // Zeichen links: Ring mit Verlauf
        let o = Rect::new(13.0, 13.0, 21.0, 21.0);
        c.sweep(&o, 10.5, &[Color(255, 179, 122, 255), Color(255, 106, 91, 255), Color(165, 91, 255, 255)]);
        c.rect(&o.grow(-6.0), 5.0, self.c().bg);
        let y = 23.0;
        let end = self.w - 138.0;
        for i in 0..self.tabs.len() {
            let t = &self.tabs[i];
            let (id, on) = (t.id, t.id == self.active);
            let g = self.hover(Hot::Tab(id)).max(self.hover(Hot::Shut(id)));
            let r = Rect { x0: t.x.x + 1.5, y0: 6.0, x1: (t.x.x + t.w.x - 1.5).max(t.x.x + 6.0), y1: 40.0 };
            if on {
                c.shadow(&r, 13.0, 16.0, 4.0, Color(0, 0, 0, 70));
                c.rect(&r, 13.0, k.glass2);
                c.ring(&r, 13.0, 1.0, k.line);
            } else {
                c.rect(&r, 13.0, alpha(k.glass, g));
            }
            let wide = r.w();
            let fav = Rect::new(r.x0 + 10.0, y - 8.5, 17.0, 17.0);
            let (loading, icon, title, url) = (t.loading, &t.icon, if t.title.is_empty() { "Neuer Tab" } else { &t.title }, &t.url);
            c.within(&r, |c| {
                if loading {
                    let s = self.spin * 360.0;
                    c.ring(&fav.grow(-1.0), 7.5, 2.0, alpha(k.faint, 0.6));
                    let (sx, sy) = (fav.x0 + 8.5, fav.y0 + 8.5);
                    c.icon_wide("M12 3a9 9 0 0 1 9 9", sx, sy, 18.0, 2.6, k.one, s);
                } else if url.starts_with("oxide:") {
                    let i = DOCK.iter().find(|d| d.2 == url).map_or(ic::GLOBE, |d| d.0);
                    c.icon(i, fav.x0 + 8.5, y, 16.0, if on { k.one } else { k.dim }, 0.0);
                } else {
                    Shell::mark_of(c, icon.as_ref(), &host(url), &fav);
                }
                let left = if wide > 90.0 && (on || g > 0.5) { 30.0 } else { 8.0 };
                if wide > 60.0 {
                    c.text(title, r.x0 + 35.0, y, 13.0, 400, mix(k.dim, k.fg, if on { 1.0 } else { g }), wide - 35.0 - left);
                }
            });
            self.zones.push((r, Hot::Tab(id)));
            if (on && wide > 60.0) || (g > 0.3 && wide > 90.0) {
                let g = self.hover(Hot::Shut(id));
                let b = Rect::new(r.x1 - 28.0, y - 11.0, 22.0, 22.0);
                c.rect(&b, 8.0, alpha(k.glass2, g));
                c.icon_wide(ic::X, b.x0 + 11.0, y, 14.0, 2.2, mix(k.dim, k.fg, g), 90.0 * g);
                self.zones.push((b, Hot::Shut(id)));
            }
        }
        let x = self.tabs.last().map_or(44.0, |t| t.x.x + t.w.x) + 22.0;
        self.button(c, Hot::NewTab, ic::PLUS, x, y, true, None);
        for (i, (h, d)) in [(Hot::Min, ic::MIN), (Hot::Max, if self.max { ic::UNMAX } else { ic::MAX }), (Hot::Close, ic::X)].into_iter().enumerate() {
            let r = Rect::new(end + i as f32 * 46.0, 0.0, 46.0, 34.0);
            let g = self.hover(h);
            c.rect(&r, 0.0, alpha(if h == Hot::Close { Color(232, 54, 79, 255) } else { k.glass2 }, g));
            c.icon_wide(d, r.x0 + 23.0, 17.0, 14.0, 1.7, if h == Hot::Close { mix(k.dim, Color::WHITE, g) } else { mix(k.dim, k.fg, g) }, 0.0);
            self.zones.push((r, h));
        }
    }

    fn address(&self) -> Rect {
        let w = (self.w * 0.56).min(720.0).max(200.0).min(self.w - 300.0);
        Rect::new((self.w - w) / 2.0, ROW1 + 5.0, w, 38.0)
    }

    fn nav_row(&mut self, c: &mut Canvas) {
        let k = self.c();
        let y = ROW1 + 24.0;
        let (back, next, loading, marked, blocked, form, url) = self.tab().map_or((false, false, false, false, 0, false, String::new()), |t| (t.back, t.next, t.loading, t.marked, t.blocked, t.form, t.url.clone()));
        self.button(c, Hot::Back, ic::BACK, 27.0, y, back, None);
        self.button(c, Hot::Next, ic::NEXT, 63.0, y, next, None);
        self.button(c, Hot::Reload, if loading { ic::X } else { ic::RELOAD }, 99.0, y, true, None);
        self.button(c, Hot::Menu, ic::MENU, self.w - 27.0, y, true, None);
        self.button(c, Hot::Key, ic::KEY, self.w - 63.0, y, true, form.then_some(k.one));
        let busy = self.loads.iter().any(|l| l.path.is_none() && l.error.is_empty());
        self.button(c, Hot::Down, ic::DOWN, self.w - 99.0, y, true, busy.then_some(k.ok));
        if let Some(l) = self.loads.iter().rev().find(|l| l.path.is_none() && l.error.is_empty() && l.size > 0) {
            let p = l.done as f32 / l.size as f32;
            c.rect(&Rect::new(self.w - 112.0, y + 15.0, 26.0, 3.0), 1.5, k.glass2);
            c.rect(&Rect::new(self.w - 112.0, y + 15.0, 26.0 * p.clamp(0.05, 1.0), 3.0), 1.5, k.ok);
        }
        let r = self.address();
        let g = self.hover(Hot::Address).max(if self.edit.is_some() { 1.0 } else { 0.0 });
        c.shadow(&r, 19.0, 18.0, 6.0, Color(0, 0, 0, 60));
        c.rect(&r, 19.0, mix(k.glass, k.glass2, g));
        c.ring(&r, 19.0, if self.edit.is_some() { 1.6 } else { 1.0 }, if self.edit.is_some() { k.one } else { k.line });
        self.zones.push((r, Hot::Address));
        let web = url.starts_with("http");
        if let Some(f) = &self.edit {
            c.icon(ic::SEARCH, r.x0 + 22.0, y, 17.0, k.dim, 0.0);
            let inner = Rect { x0: r.x0 + 44.0, x1: r.x1 - 16.0, ..r };
            if f.text.is_empty() {
                c.text("Suchen oder Adresse eingeben", inner.x0, y, 14.0, 400, k.faint, inner.w());
            }
            self.field(c, f, &inner, y, 14.0);
        } else {
            let on = web && self.world.net.core.shield.active_on(&url);
            let n = if blocked > 0 { blocked.to_string() } else { String::new() };
            let w = 32.0 + if n.is_empty() { 0.0 } else { c.width(&n, 12.0, 600) + 6.0 };
            let s = Rect::new(r.x0 + 3.0, r.y0 + 3.0, w, 32.0);
            c.rect(&s, 16.0, alpha(k.glass2, self.hover(Hot::Shield)));
            let col = if on { k.ok } else { k.faint };
            c.icon(ic::SHIELD, s.x0 + 16.0, y, 17.0, col, 0.0);
            c.text(&n, s.x0 + 28.0, y, 12.0, 600, col, 40.0);
            self.zones.push((s, Hot::Shield));
            if web {
                let u = Url::parse(&url).unwrap_or_default();
                let (h, rest) = (u.place().trim_start_matches("www.").to_string(), oxide_engine::url::unescape(&u.target()));
                let rest = if rest == "/" { String::new() } else { rest };
                let (a, b) = (c.width(&h, 14.0, 400), c.width(&rest, 14.0, 400));
                let room = r.w() - 110.0;
                let mut x = r.x0 + r.w() / 2.0 - (a + b).min(room) / 2.0;
                if u.scheme == "http" {
                    c.text("Nicht sicher", r.x0 + 40.0 + w - 32.0, y, 12.0, 600, k.bad, 100.0);
                    x = x.max(r.x0 + 150.0);
                }
                c.text(&h, x, y, 14.0, 400, k.fg, room);
                if a < room {
                    c.text(&rest, x + a, y, 14.0, 400, k.faint, room - a);
                }
                let sr = Rect::new(r.x1 - 35.0, r.y0 + 3.0, 32.0, 32.0);
                let g = self.hover(Hot::Star);
                c.rect(&sr, 16.0, alpha(k.glass2, g));
                if marked {
                    c.solid(ic::STAR, r.x1 - 19.0, y, 18.0, k.one);
                }
                c.icon(ic::STAR, r.x1 - 19.0, y, 18.0, if marked { k.one } else { mix(k.dim, k.fg, g) }, 0.0);
                self.zones.push((sr, Hot::Star));
            } else {
                c.centered("Suchen oder Adresse eingeben", r.x0 + r.w() / 2.0, y, 14.0, 400, k.faint, r.w() - 80.0);
            }
        }
        if loading {
            let p = (self.spin * 0.9) % 1.0;
            let x = r.x0 - 200.0 + (r.w() + 200.0) * p;
            let line = Rect::new(x, r.y1 - 2.5, 200.0, 2.5);
            c.within_round(&r, 19.0, |c| c.sweep(&line, 0.0, &[alpha(k.one, 0.0), k.one, k.two, alpha(k.two, 0.0)]));
        }
    }

    /// Inhalt eines Eingabefelds mit Auswahl und Marke
    fn field(&self, c: &mut Canvas, f: &Field, r: &Rect, y: f32, size: f32) {
        let k = self.c();
        let s = f.shown();
        let (g, w) = c.kit.line(&s, size * self.s, 400);
        let at = |i: usize| g.get(i).map_or(w, |g| g.x) / self.s;
        // Bei langem Text bleibt die Marke sichtbar.
        let off = (at(f.at) - r.w() + 4.0).max(0.0);
        let (a, b) = f.marked();
        c.within(r, |c| {
            if a != b {
                c.rect(&Rect { x0: r.x0 + at(a) - off, x1: r.x0 + at(b) - off, y0: y - size * 0.75, y1: y + size * 0.75 }, 3.0, Color(110, 140, 255, 110));
            }
            c.text(&s, r.x0 - off, y, size, 400, k.fg, 1e6);
            c.rect(&Rect::new(r.x0 + at(f.at) - off, y - size * 0.65, 1.5, size * 1.3), 0.0, k.one);
        });
    }

    fn dock_rect(&self) -> Rect {
        let r = self.stage();
        let (w, h) = self.dock_size;
        Rect::new(r.x0 + 10.0 + (r.w() - w - 20.0).max(0.0) * self.dock.0.x, r.y0 + 10.0 + (r.h() - h - 20.0).max(0.0) * self.dock.1.x, w, h)
    }

    /// Alles, was über der Seite schwebt
    fn over_page(&mut self, c: &mut Canvas) {
        let k = self.c();
        let stage = self.stage();
        if self.tab().is_some_and(|t| t.crashed) {
            let (x, y) = (stage.x0 + stage.w() / 2.0, stage.y0 + stage.h() / 2.0);
            c.centered("Diese Seite war zu viel für Oxide", x, y - 20.0, 22.0, 600, k.fg, stage.w());
            c.centered("Die anderen Tabs laufen weiter. Mit Strg+R lädst du sie neu.", x, y + 14.0, 14.0, 400, k.dim, stage.w());
        }
        let hover = self.tab().filter(|_| self.hot == Hot::Page).map_or(String::new(), |t| t.hover.clone());
        if !hover.is_empty() {
            let shown = oxide_engine::url::unescape(&hover);
            let w = (c.width(&shown, 12.0, 400) + 20.0).min(stage.w() * 0.6);
            let r = Rect::new(stage.x0 + 8.0, stage.y1 - 34.0, w, 26.0);
            c.glass(&r, 9.0, k.sheet, k.line);
            c.text(&shown, r.x0 + 10.0, r.y0 + 13.0, 12.0, 400, k.dim, w - 20.0);
        }
        let inner = self.tab().is_none_or(|t| t.url.starts_with("oxide:"));
        if !self.full && (inner || self.flag("pur_dock_on", true)) {
            self.draw_dock(c);
        }
        if let Some(f) = self.find.take() {
            let r = Rect::new(stage.x1 - 372.0, stage.y0 + 12.0, 360.0, 46.0);
            c.shadow(&r, 17.0, 26.0, 8.0, Color(0, 0, 0, 90));
            c.glass(&r, 17.0, k.sheet, k.line);
            self.zones.push((r, Hot::Panel));
            let y = r.y0 + 23.0;
            c.icon(ic::SEARCH, r.x0 + 22.0, y, 16.0, k.dim, 0.0);
            let n = if f.text.is_empty() { String::new() } else { format!("{} von {}", self.found.0, self.found.1) };
            let i = Rect { x0: r.x0 + 42.0, x1: r.x0 + 180.0, ..r };
            self.field(c, &f, &i, y, 14.0);
            self.zones.push((i, Hot::FindField));
            c.text(&n, r.x0 + 188.0, y, 12.0, 400, if self.found.1 == 0 { k.bad } else { k.dim }, 60.0);
            self.button(c, Hot::FindUp, "M6 15l6-6 6 6", r.x1 - 92.0, y, true, None);
            self.button(c, Hot::FindDown, "M6 9l6 6 6-6", r.x1 - 58.0, y, true, None);
            self.button(c, Hot::FindShut, ic::X, r.x1 - 24.0, y, true, None);
            self.find = Some(f);
        }
    }

    fn draw_dock(&mut self, c: &mut Canvas) {
        let k = self.c();
        let o = self.dock_open.x.clamp(0.0, 1.2);
        let url = self.tab().map_or(String::new(), |t| t.url.clone());
        let on = DOCK.iter().position(|d| d.2 == url);
        let label = on.map_or(0.0, |i| c.width(DOCK[i].1, 13.0, 600) + 10.0);
        let full = (12.0 + DOCK.len() as f32 * 50.0 - 4.0 + label, 58.0);
        // Auf Webseiten zieht sie sich zu einem Griff zusammen.
        self.dock_size = (64.0 + (full.0 - 64.0) * o, 8.0 + 50.0 * o);
        let r = self.dock_rect();
        let t = ((o - 0.5) * 2.0).clamp(0.0, 1.0);
        if o < 0.5 {
            c.fade = 0.55 + o;
        }
        c.shadow(&r, r.h() / 2.0, 30.0, 10.0, Color(0, 0, 0, if o > 0.5 { 100 } else { 40 }));
        c.glass(&r, (r.h() / 2.0).min(26.0), k.sheet, k.line);
        c.fade = 1.0;
        self.zones.push((r.grow(if o < 0.5 { 10.0 } else { 0.0 }), Hot::DockBar));
        if t <= 0.0 {
            return;
        }
        c.fade = t;
        let cy = r.y0 + r.h() / 2.0;
        let mut x = r.x0 + 6.0;
        let from = x;
        let widths: Vec<f32> = (0..DOCK.len()).map(|i| 46.0 + if on == Some(i) { label } else { 0.0 }).collect();
        if let Some(i) = on {
            self.dock_glow.0.to = widths[..i].iter().map(|w| w + 4.0).sum();
            self.dock_glow.1.to = widths[i];
            let (gx, gw) = (self.dock_glow.0.x, self.dock_glow.1.x);
            let p = Rect::new(from + gx, cy - 23.0 * o.min(1.0), gw.max(20.0), 46.0 * o.min(1.0));
            c.shadow(&p, 20.0, 18.0, 5.0, alpha(PINK, 0.55));
            c.sweep(&p, 20.0, &[k.one, PINK, k.two]);
        }
        for (i, d) in DOCK.iter().enumerate() {
            let b = Rect::new(x, cy - 23.0, widths[i], 46.0);
            let h = Hot::Dock(i);
            let g = self.hover(h);
            if on != Some(i) {
                c.rect(&b, 20.0, alpha(k.glass, g));
            }
            let lift = -3.0 * g;
            let size = if self.down == h { 17.0 } else { 20.0 + 1.5 * g };
            let col = if on == Some(i) { Color::WHITE } else { mix(k.dim, k.fg, g) };
            c.icon(d.0, x + 23.0, cy + if on == Some(i) { 0.0 } else { lift }, size, col, 0.0);
            if on == Some(i) {
                c.within(&b, |c| { c.text(d.1, x + 40.0, cy, 13.0, 600, col, 120.0); });
            } else if g > 0.05 && self.drag.is_none() {
                // Name über dem Symbol
                let w = c.width(d.1, 12.0, 600) + 18.0;
                let above = r.y0 - 34.0 > self.stage().y0;
                let tip = Rect::new(x + 23.0 - w / 2.0, if above { r.y0 - 34.0 + 4.0 * (1.0 - g) } else { r.y1 + 8.0 }, w, 26.0);
                c.fade = g * t;
                c.rect(&tip, 9.0, Color(20, 16, 32, 230));
                c.text(d.1, tip.x0 + 9.0, tip.y0 + 13.0, 12.0, 600, Color::WHITE, w);
                c.fade = t;
            }
            self.zones.push((b, h));
            x += widths[i] + 4.0;
        }
        c.fade = 1.0;
    }

    fn popups(&mut self, c: &mut Canvas) {
        if let Some(mut p) = self.sugg.take() {
            if self.edit.is_some() {
                let a = self.address();
                p.at = (a.x0, a.y1 + 8.0, a.w());
                self.draw_list(c, &mut p, 42.0);
            }
            self.sugg = Some(p);
        }
        if let Some(card) = self.card.take() {
            self.draw_card(c, &card);
            self.card = Some(card);
        }
        if let Some(mut p) = self.menu.take() {
            self.draw_list(c, &mut p, 34.0);
            self.menu = Some(p);
        }
    }

    fn draw_list(&mut self, c: &mut Canvas, p: &mut Popup, each: f32) {
        let k = self.c();
        let all = p.rows.len() as f32 * each;
        let room = (self.h - 24.0).min(12.0 * each + 14.0);
        let h = (all + 12.0).min(room);
        let x = p.at.0.min(self.w - p.at.2 - 8.0).max(8.0);
        let y = if p.at.1 + h > self.h - 8.0 { (self.h - h - 8.0).max(8.0) } else { p.at.1 };
        p.scroll = p.scroll.clamp(0.0, (all + 12.0 - h).max(0.0));
        let r = Rect::new(x, y, p.at.2, h);
        c.shadow(&r, 18.0, 36.0, 14.0, Color(0, 0, 0, 120));
        c.glass(&r, 18.0, k.sheet, k.line);
        self.zones.push((r, Hot::Panel));
        let inner = r.grow(-6.0);
        for (i, row) in p.rows.iter().enumerate() {
            let b = Rect::new(inner.x0, inner.y0 + i as f32 * each - p.scroll, inner.w(), each);
            if b.y1 < inner.y0 || b.y0 > inner.y1 {
                continue;
            }
            let on = p.sel == Some(i);
            c.within(&inner.grow(2.0), |c| {
                if on {
                    c.rect(&b, 12.0, k.glass2);
                }
                let cy = b.y0 + each / 2.0;
                if !row.icon.is_empty() {
                    c.icon(row.icon, b.x0 + 20.0, cy, 16.0, if on { k.one } else { k.dim }, 0.0);
                }
                let side = c.width(&row.side, 12.0, 400);
                c.text(&row.title, b.x0 + 40.0, cy, 14.0, 400, k.fg, b.w() - 60.0 - side);
                c.text(&row.side, b.x1 - 12.0 - side, cy, 12.0, 400, k.faint, side + 1.0);
            });
            self.zones.push((b.cut(&inner), Hot::Row(i)));
        }
    }

    fn draw_card(&mut self, c: &mut Canvas, card: &Card) {
        let k = self.c();
        let t = self.card_in.x.clamp(0.0, 1.3);
        let (w, h) = match card {
            Card::Unlock { .. } => (340.0, 178.0),
            Card::Logins { list, .. } => (320.0, 62.0 + list.len().min(6) as f32 * 52.0),
            Card::Save { .. } => (340.0, 166.0),
            Card::Shield { .. } => (320.0, 132.0),
            Card::Update { release, .. } => (380.0, if release.notes.is_empty() { 134.0 } else { 172.0 }),
        };
        let x = if matches!(card, Card::Shield { .. }) { self.address().x0 } else { self.w - w - 16.0 };
        let r = Rect::new(x, self.head_height() + 8.0 - 18.0 * (1.0 - t), w, h);
        c.fade = t.min(1.0);
        c.shadow(&r, 22.0, 40.0, 16.0, Color(0, 0, 0, 130));
        c.glass(&r, 22.0, k.sheet, k.line);
        self.zones.push((r, Hot::Panel));
        let (l, inner) = (r.x0 + 20.0, w - 40.0);
        let title = |c: &mut Canvas, i, s: &str| {
            c.icon(i, l + 9.0, r.y0 + 28.0, 18.0, k.one, 0.0);
            c.text(s, l + 28.0, r.y0 + 28.0, 15.0, 600, k.fg, inner - 28.0);
        };
        let foot = r.y1 - 36.0;
        match card {
            Card::Unlock { field, error, busy, .. } => {
                title(c, ic::LOCK, "Tresor öffnen");
                let (s, col) = if error.is_empty() { ("Dann füllt Oxide die Anmeldung für dich aus.", k.dim) } else { (error.as_str(), k.bad) };
                c.text(s, l, r.y0 + 54.0, 12.5, 400, col, inner);
                let f = Rect::new(l, r.y0 + 72.0, inner, 40.0);
                c.rect(&f, 13.0, k.glass);
                c.ring(&f, 13.0, 1.4, k.one);
                let i = Rect { x0: f.x0 + 14.0, x1: f.x1 - 10.0, ..f };
                if field.text.is_empty() {
                    c.text("Master-Passwort", i.x0 + 4.0, f.y0 + 20.0, 14.0, 400, k.faint, i.w());
                }
                self.field(c, field, &i, f.y0 + 20.0, 14.0);
                self.zones.push((f, Hot::CardField));
                self.pair(c, &r, foot, if *busy { "Öffne …" } else { "Öffnen" }, "Später");
            }
            Card::Logins { list, .. } => {
                title(c, ic::KEY, "Anmelden als");
                for (i, (_, user, site)) in list.iter().take(6).enumerate() {
                    let b = Rect::new(r.x0 + 10.0, r.y0 + 50.0 + i as f32 * 52.0, w - 20.0, 48.0);
                    c.rect(&b, 14.0, alpha(k.glass2, self.hover(Hot::Card(i))));
                    Shell::mark_of(c, None, if user.is_empty() { site } else { user }, &Rect::new(b.x0 + 10.0, b.y0 + 8.0, 32.0, 32.0));
                    c.text(if user.is_empty() { "Ohne Benutzername" } else { user }, b.x0 + 54.0, b.y0 + 16.0, 14.0, 600, k.fg, b.w() - 64.0);
                    c.text(site, b.x0 + 54.0, b.y0 + 34.0, 12.0, 400, k.dim, b.w() - 64.0);
                    self.zones.push((b, Hot::Card(i)));
                }
                self.button(c, Hot::No, ic::X, r.x1 - 28.0, r.y0 + 28.0, true, None);
            }
            Card::Save { url, user, update, .. } => {
                title(c, ic::KEY, if *update { "Passwort aktualisieren?" } else { "Passwort speichern?" });
                c.text(if user.is_empty() { "Ohne Benutzername" } else { user }, l, r.y0 + 62.0, 14.0, 600, k.fg, inner);
                c.text(&host(url), l, r.y0 + 84.0, 12.5, 400, k.dim, inner);
                self.pair(c, &r, foot, if *update { "Aktualisieren" } else { "Speichern" }, "Nicht jetzt");
            }
            Card::Shield { on } => {
                let n = self.tab().map_or(0, |t| t.blocked);
                title(c, ic::SHIELD, "Werbeblocker");
                c.text(&if *on { format!("{n} Anfragen auf dieser Seite blockiert") } else { "Auf dieser Seite ausgeschaltet".into() }, l, r.y0 + 58.0, 13.0, 400, k.dim, inner);
                c.text("Auf dieser Seite schützen", l, r.y0 + 96.0, 14.0, 400, k.fg, inner);
                let s = Rect::new(r.x1 - 66.0, r.y0 + 82.0, 46.0, 28.0);
                if *on { c.sweep(&s, 14.0, &[k.one, PINK, k.two]) } else { c.rect(&s, 14.0, k.glass2) }
                c.rect(&Rect::new(if *on { s.x1 - 25.0 } else { s.x0 + 3.0 }, s.y0 + 3.0, 22.0, 22.0), 11.0, Color::WHITE);
                self.zones.push((s.grow(6.0), Hot::Yes));
                self.button(c, Hot::No, ic::X, r.x1 - 28.0, r.y0 + 28.0, true, None);
            }
            Card::Update { release, percent } => {
                title(c, ic::DOWN, &format!("Oxide Pur {} ist da", release.version));
                c.text("Passwörter, Logins und Tabs bleiben.", l, r.y0 + 56.0, 13.0, 400, k.dim, inner);
                if !release.notes.is_empty() {
                    c.text(release.notes.lines().find(|l| !l.trim().is_empty()).unwrap_or(""), l, r.y0 + 80.0, 13.0, 400, k.fg, inner);
                }
                match percent {
                    None => self.pair(c, &r, foot, "Jetzt aktualisieren", "Später"),
                    Some(p) => {
                        let b = Rect::new(l, foot, inner, 8.0);
                        c.rect(&b, 4.0, k.glass2);
                        c.sweep(&Rect::new(l, foot, inner * (*p as f32 / 100.0).max(0.04), 8.0), 4.0, &[k.one, PINK, k.two]);
                    }
                }
            }
        }
        c.fade = 1.0;
    }

    /// Zwei Knöpfe am Fuß einer Karte
    fn pair(&mut self, c: &mut Canvas, r: &Rect, y: f32, yes: &str, no: &str) {
        let k = self.c();
        let (a, b) = (c.width(yes, 13.5, 600) + 34.0, c.width(no, 13.5, 600) + 30.0);
        let one = Rect::new(r.x1 - 20.0 - a, y - 18.0, a, 36.0);
        let two = Rect::new(one.x0 - 8.0 - b, y - 18.0, b, 36.0);
        c.sweep(&one, 12.0, &[k.one, PINK, k.two]);
        c.rect(&one, 12.0, alpha(Color(255, 255, 255, 40), self.hover(Hot::Yes)));
        c.centered(yes, one.x0 + a / 2.0, y, 13.5, 600, Color::WHITE, a);
        c.rect(&two, 12.0, mix(k.glass, k.glass2, self.hover(Hot::No)));
        c.centered(no, two.x0 + b / 2.0, y, 13.5, 600, k.fg, b);
        self.zones.push((one, Hot::Yes));
        self.zones.push((two, Hot::No));
    }

    fn draw_toasts(&mut self, c: &mut Canvas) {
        let k = self.c();
        // Über der schwebenden Leiste, wenn sie unten steht und offen ist
        let dock = self.dock_rect();
        let low = if self.dock_open.x > 0.5 && dock.y1 > self.h - 110.0 { dock.y0 - 54.0 } else { self.h - 96.0 };
        let mut y = low.min(self.h - 60.0);
        for (s, at) in self.toasts.clone().iter().rev() {
            let t = at.elapsed().as_secs_f32();
            let show = (t / 0.22).min(1.0).min(((3.6 - t) / 0.3).clamp(0.0, 1.0));
            let w = (c.width(s, 13.5, 600) + 40.0).min(self.w - 40.0);
            let r = Rect::new((self.w - w) / 2.0, y + 20.0 * (1.0 - show), w, 42.0);
            c.fade = show;
            c.shadow(&r, 21.0, 26.0, 8.0, Color(0, 0, 0, 100));
            c.glass(&r, 21.0, k.sheet, k.line);
            c.text(s, r.x0 + 20.0, r.y0 + 21.0, 13.5, 600, k.fg, w - 40.0);
            c.fade = 1.0;
            self.zones.push((r, Hot::Toast));
            y -= 52.0;
        }
    }

    /// Nur zur Fehlersuche im Prüfprogramm
    pub fn eval(&self, src: &str) {
        self.send(To::Eval(src.into()));
    }

    // --- Für Prüfungen -----------------------------------------------------------------------

    pub fn state(&self) -> Value {
        json!({
            "tabs": self.tabs.iter().map(|t| json!({"url": t.url, "title": t.title, "loading": t.loading, "blocked": t.blocked, "form": t.form, "crashed": t.crashed})).collect::<Vec<_>>(),
            "active": self.tabs.iter().position(|t| t.id == self.active),
            "card": match &self.card { None => "", Some(Card::Unlock { .. }) => "unlock", Some(Card::Logins { .. }) => "logins", Some(Card::Save { .. }) => "save", Some(Card::Shield { .. }) => "shield", Some(Card::Update { .. }) => "update" },
            "menu": self.menu.is_some(), "edit": self.edit.as_ref().map(Field::get), "toasts": self.toasts.iter().map(|t| t.0.clone()).collect::<Vec<_>>(), "found": [self.found.0, self.found.1],
        })
    }

    /// Fläche nach ihrem Namen, z. B. `Back` oder `Dock(2)`
    pub fn zone_named(&self, name: &str) -> Option<(f32, f32)> {
        self.zones.iter().rev().find(|z| format!("{:?}", z.1) == name).and_then(|z| self.find_zone(z.1))
    }

    /// Mitte einer Fläche in Bildpunkten, damit Prüfungen klicken können
    pub fn find_zone(&self, h: Hot) -> Option<(f32, f32)> {
        self.zones.iter().rev().find(|z| z.1 == h).map(|z| ((z.0.x0 + z.0.w() / 2.0) * self.s, (z.0.y0 + z.0.h() / 2.0) * self.s))
    }
}
