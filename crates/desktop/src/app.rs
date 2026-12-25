use base64::prelude::{Engine as _, BASE64_STANDARD};
use oxide_core::Core;
use serde::Deserialize;
use serde_json::{json, Value};
#[cfg(not(servo))]
use std::borrow::Cow;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Weak;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tao::dpi::{LogicalPosition, LogicalSize};
use tao::event_loop::{EventLoop, EventLoopProxy};
use tao::window::{Fullscreen, ResizeDirection, Window, WindowBuilder};
#[cfg(servo)]
use crate::engine::{Engine, Handle, WebView};
#[cfg(not(servo))]
use wry::http::{Request, Response};
#[cfg(not(servo))]
use wry::{NewWindowResponse, PageLoadEvent, Rect, WebContext, WebView, WebViewBuilder};

#[cfg(not(servo))]
const START: &str = if cfg!(windows) { "http://oxide.localhost/" } else { "oxide://localhost/" };
const FRAME: f64 = 6.0;
/// Hinter der Oberfläche; deckend, damit keine Reste anderer Fenster durchscheinen.
const BACK: (u8, u8, u8, u8) = (18, 15, 28, 255);

pub enum Event {
    /// Nachricht der eigenen Oberfläche (privilegiert).
    Ui(String),
    /// Nachricht einer Webseite (nicht vertrauenswürdig).
    Page { tab: u32, source: String, body: String },
    Reply { id: u64, result: Result<Value, String> },
    Url(u32, String),
    Title(u32, String),
    Icon(u32, String),
    Loading(u32, bool),
    Loaded(u32, String),
    History(u32, bool, bool),
    Blocked(u32),
    OpenTab(String),
    CloseTab(u32),
    Fullscreen(bool),
    Snapshot(Option<Vec<u8>>),
    Key(&'static str),
    Progress(u64),
    DownloadStart(String, PathBuf),
    DownloadEnd(String, bool),
    /// Servo hat etwas zu tun.
    #[cfg(servo)]
    Wake,
    /// Direkt an die Oberfläche weiterreichen.
    #[cfg(servo)]
    Emit(&'static str, Value),
    /// Auswahlliste, Menü oder Dialog einer Webview; `rect` in Gerätepunkten der Seite.
    #[cfg(servo)]
    Control { tab: u32, key: u64, kind: &'static str, rect: [i32; 4], data: Value },
    /// Vom Nutzer gewählte Dateien für ein Eingabefeld.
    #[cfg(servo)]
    Files(u64, Vec<PathBuf>),
    /// Von einer Seite geöffnetes Fenster: wird ein Tab hinter dem öffnenden.
    #[cfg(servo)]
    Adopt(u32, Handle),
}

#[derive(Default)]
struct Tab {
    id: u32,
    view: Option<WebView>,
    #[cfg(edge)]
    hooks: Option<crate::win::Hooks>,
    url: String,
    title: String,
    icon: String,
    loading: bool,
    back: bool,
    fwd: bool,
    blocked: u32,
    zoom: f64,
}

struct Download {
    url: String,
    name: String,
    state: &'static str,
}

pub struct App {
    pub me: Weak<RefCell<App>>,
    pub quit: bool,
    // Reihenfolge ist wichtig: Webviews müssen vor dem Fenster verworfen werden.
    tabs: Vec<Tab>,
    ui: WebView,
    #[cfg(not(servo))]
    context: WebContext,
    #[cfg(servo)]
    pub engine: Engine,
    window: Window,
    core: Arc<Core>,
    proxy: EventLoopProxy<Event>,
    active: u32,
    next_id: u32,
    top: f64,
    overlay: bool,
    /// Flächen der Oberfläche, die über der Seite schweben (x, y, Breite, Höhe).
    floats: Vec<[f64; 4]>,
    fullscreen: bool,
    ready: bool,
    dirty: bool,
    sent: Instant,
    closed: Vec<String>,
    downloads: Vec<Download>,
    blocked_total: u64,
    import: Arc<Mutex<Option<PathBuf>>>,
    update: Arc<Mutex<Option<crate::release::Release>>>,
}

#[derive(Deserialize)]
struct Call {
    id: u64,
    method: String,
    #[serde(default)]
    args: Value,
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Die Dateien der Oberfläche.
pub fn ui_file(path: &str) -> Option<(&'static str, &'static [u8])> {
    // Beim Entwickeln direkt aus dem Ordner, ohne neu zu bauen.
    #[cfg(all(debug_assertions, servo))]
    if let Some(dir) = std::env::var_os("OXIDE_UI") {
        let mime = if path.ends_with("css") { "text/css" } else if path.ends_with("js") { "text/javascript" } else { "text/html" };
        let body = std::fs::read(PathBuf::from(dir).join(if path.is_empty() { "index.html" } else { path })).ok()?;
        return Some((mime, body.leak()));
    }
    Some(match path {
        "" => ("text/html", include_bytes!("../ui/index.html")),
        "style.css" => ("text/css", include_bytes!("../ui/style.css")),
        "app.js" => ("text/javascript", include_bytes!("../ui/app.js")),
        _ => return None,
    })
}

#[cfg(not(servo))]
fn ui_asset(request: Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    let Some((mime, body)) = ui_file(request.uri().path().trim_start_matches('/')) else {
        return Response::builder().status(404).body(Cow::Borrowed(&b""[..])).expect("response");
    };
    Response::builder()
        .header("content-type", format!("{mime}; charset=utf-8"))
        .header("content-security-policy", "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data: https: http:")
        .body(Cow::Borrowed(body))
        .expect("response")
}

impl App {
    pub fn new(event_loop: &EventLoop<Event>, proxy: EventLoopProxy<Event>) -> Result<App, String> {
        let dir = std::env::var_os("OXIDE_DATA")
            .map(PathBuf::from)
            .or_else(|| dirs::data_local_dir().map(|d| d.join("Oxide")))
            .ok_or("Kein Datenordner gefunden")?;
        let core = Arc::new(Core::open(&dir)?);
        let settings = core.call("settings", &json!({}))?;
        // Nie größer als der Bildschirm; die Taskleiste bleibt frei.
        let screen = event_loop.primary_monitor().map(|m| m.size().to_logical::<f64>(m.scale_factor()));
        let screen = screen.unwrap_or(LogicalSize::new(1920.0, 1080.0));
        let room = LogicalSize::new((screen.width - 48.0).max(640.0), (screen.height - 96.0).max(420.0));
        let w = settings["window"]["w"].as_f64().unwrap_or(1280.0).min(room.width);
        let h = settings["window"]["h"].as_f64().unwrap_or(820.0).min(room.height);

        let mut builder = WindowBuilder::new()
            .with_title("Oxide")
            .with_decorations(false)
            .with_background_color(BACK)
            .with_inner_size(LogicalSize::new(w, h))
            .with_position(LogicalPosition::new((screen.width - w) / 2.0, ((screen.height - 48.0 - h) / 2.0).max(0.0)))
            .with_min_inner_size(LogicalSize::new(640.0, 420.0))
            .with_maximized(settings["window"]["max"].as_bool().unwrap_or(false));
        #[cfg(windows)]
        {
            use tao::platform::windows::WindowBuilderExtWindows;
            builder = builder.with_undecorated_shadow(true);
        }
        #[cfg(all(servo, target_os = "linux"))]
        {
            use tao::platform::unix::WindowBuilderExtUnix;
            builder = builder.with_default_vbox(false).with_double_buffered(false).with_app_paintable(true);
        }
        builder = builder.with_visible(true);
        let window = builder.build(event_loop).map_err(err)?;
        #[cfg(windows)]
        crate::win::round_window(&window);

        #[cfg(servo)]
        let mut engine = Engine::new(&window, dir.join("rust"), core.clone(), proxy.clone())?;
        #[cfg(servo)]
        let ui = engine.ui();
        #[cfg(not(servo))]
        let mut context = WebContext::new(Some(dir.join("web")));
        #[cfg(not(servo))]
        let ipc = proxy.clone();
        #[cfg(not(servo))]
        let ui = WebViewBuilder::new_with_web_context(&mut context)
            .with_custom_protocol("oxide".into(), |_, r| ui_asset(r))
            .with_url("oxide://localhost/")
            .with_background_color(BACK)
            .with_devtools(cfg!(debug_assertions))
            .with_navigation_handler(|url| url.starts_with(START) || url.starts_with("oxide://localhost"))
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
            .with_ipc_handler(move |r| {
                let _ = ipc.send_event(Event::Ui(r.into_body()));
            })
            .with_bounds(placeholder());
        #[cfg(not(servo))]
        let ui = child(shared_options(ui), &window)?;

        let mut app = App {
            me: Weak::new(),
            quit: false,
            tabs: Vec::new(),
            ui,
            #[cfg(not(servo))]
            context,
            #[cfg(servo)]
            engine,
            window,
            blocked_total: settings["blocked_total"].as_u64().unwrap_or(0),
            core,
            proxy,
            active: 0,
            next_id: 1,
            top: 92.0,
            overlay: false,
            floats: Vec::new(),
            fullscreen: false,
            ready: false,
            dirty: true,
            sent: Instant::now(),
            closed: Vec::new(),
            downloads: Vec::new(),
            import: Arc::default(),
            update: Arc::default(),
        };
        app.restore(&settings);
        app.relayout();
        Ok(app)
    }

    fn restore(&mut self, settings: &Value) {
        if settings["restore"].as_bool().unwrap_or(true) {
            for t in settings["session"]["tabs"].as_array().into_iter().flatten() {
                let id = self.push_tab(t["url"].as_str().unwrap_or(""), None);
                self.tab(id).expect("neu").title = t["title"].as_str().unwrap_or("").into();
            }
        }
        let index = settings["session"]["active"].as_u64().unwrap_or(0) as usize;
        self.active = self.tabs.get(index).or(self.tabs.first()).map_or(0, |t| t.id);
        if let Some(url) = std::env::args().nth(1).filter(|u| u.starts_with("http")) {
            self.active = self.push_tab(&url, None);
        }
        if self.tabs.is_empty() {
            self.active = self.push_tab("", None);
        }
    }

    pub fn save_session(&self) {
        let tabs: Vec<_> = self.tabs.iter().map(|t| json!({"url": t.url, "title": t.title})).collect();
        let active = self.tabs.iter().position(|t| t.id == self.active).unwrap_or(0);
        let mut window = json!({"max": self.window.is_maximized()});
        if !self.window.is_maximized() && !self.fullscreen {
            let s = self.window.inner_size().to_logical::<f64>(self.window.scale_factor());
            window["w"] = json!(s.width);
            window["h"] = json!(s.height);
        }
        for (key, value) in [
            ("session", json!({"tabs": tabs, "active": active})),
            ("window", window),
            ("blocked_total", json!(self.blocked_total)),
        ] {
            let _ = self.core.call("set", &json!({"key": key, "value": value}));
        }
    }

    // --- Oberfläche ----------------------------------------------------------------------------

    fn emit(&self, kind: &str, data: Value) {
        let _ = self.ui.evaluate_script(&format!("window.__event?.({}, {data})", json!(kind)));
    }

    fn reply(&self, id: u64, result: Result<Value, String>) {
        let (ok, value) = match result {
            Ok(v) => (true, v),
            Err(e) => (false, json!(e)),
        };
        let _ = self.ui.evaluate_script(&format!("window.__reply({id}, {ok}, {value})"));
    }

    /// Schickt geänderten Zustand höchstens alle 60 ms; liefert sonst die Restwartezeit.
    pub fn flush(&mut self) -> Option<Duration> {
        const EVERY: Duration = Duration::from_millis(60);
        if !self.dirty || !self.ready {
            return None;
        }
        let since = self.sent.elapsed();
        if since < EVERY {
            return Some(EVERY - since);
        }
        self.dirty = false;
        self.sent = Instant::now();
        let url = self.tabs.iter().find(|t| t.id == self.active).map(|t| t.url.clone()).unwrap_or_default();
        let ask = |m: &str| self.core.call(m, &json!({"url": url})).unwrap_or(Value::Null);
        let tabs: Vec<_> = self
            .tabs
            .iter()
            .map(|t| {
                json!({"id": t.id, "url": t.url, "title": t.title, "icon": t.icon, "loading": t.loading,
                       "back": t.back, "fwd": t.fwd, "blocked": t.blocked})
            })
            .collect();
        self.emit(
            "state",
            json!({"tabs": tabs, "active": self.active, "maximized": self.window.is_maximized(),
                   "bookmarked": ask("bookmarked"), "shield": ask("shield_site"), "blocked_total": self.blocked_total}),
        );
        None
    }

    #[cfg(servo)]
    pub fn relayout(&mut self) {
        let (pixels, scale) = (self.window.inner_size(), self.window.scale_factor());
        let size = pixels.to_logical::<f64>(scale);
        let frame = if self.window.is_maximized() { 0.0 } else { FRAME };
        let area = match self.fullscreen {
            true => [0.0, 0.0, size.width, size.height],
            false => [frame, self.top, (size.width - 2.0 * frame).max(1.0), (size.height - self.top - frame).max(1.0)],
        };
        let radius = if self.fullscreen || frame == 0.0 { 0 } else { (12.0 * scale) as i32 };
        let mut page = None;
        for t in &self.tabs {
            if let Some(v) = &t.view {
                let shown = t.id == self.active && !self.overlay && !t.url.is_empty();
                v.set_visible(shown);
                if shown {
                    page = Some(v.clone());
                }
            }
        }
        let floats: &[[f64; 4]] = if self.fullscreen { &[] } else { &self.floats };
        self.engine.layout(page, area, radius, floats, (pixels.width, pixels.height), scale);
        self.dirty = true;
    }

    #[cfg(not(servo))]
    pub fn relayout(&mut self) {
        let size = self.window.inner_size().to_logical::<f64>(self.window.scale_factor());
        let full = Rect { position: LogicalPosition::new(0.0, 0.0).into(), size: LogicalSize::new(size.width, size.height).into() };
        let _ = self.ui.set_bounds(full);
        let frame = if self.window.is_maximized() { 0.0 } else { FRAME };
        let page = Rect {
            position: LogicalPosition::new(frame, self.top).into(),
            size: LogicalSize::new((size.width - 2.0 * frame).max(1.0), (size.height - self.top - frame).max(1.0)).into(),
        };
        let bounds = if self.fullscreen { full } else { page };
        #[cfg(edge)]
        let radius = if self.fullscreen || frame == 0.0 { 0 } else { (12.0 * self.window.scale_factor()) as i32 };
        #[cfg(edge)]
        let mut covered = false;
        for t in &self.tabs {
            if let Some(v) = &t.view {
                let shown = t.id == self.active && !self.overlay && !t.url.is_empty();
                if shown {
                    let _ = v.set_bounds(bounds);
                    #[cfg(edge)]
                    {
                        crate::win::round(v, radius);
                        covered = !self.fullscreen;
                    }
                }
                let _ = v.set_visible(shown);
            }
        }
        #[cfg(edge)]
        crate::win::float(&self.ui, bounds, radius, if covered { &self.floats } else { &[] }, self.window.scale_factor());
        self.dirty = true;
    }

    // --- Tabs ----------------------------------------------------------------------------------

    fn tab(&mut self, id: u32) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    fn current(&mut self) -> Option<&mut Tab> {
        self.tab(self.active)
    }

    /// Legt einen Tab an, direkt hinter `after` oder am Ende. Die Webview entsteht erst bei Bedarf.
    fn push_tab(&mut self, url: &str, after: Option<u32>) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        let at = after.and_then(|a| self.tabs.iter().position(|t| t.id == a)).map_or(self.tabs.len(), |i| i + 1);
        self.tabs.insert(at, Tab { id, url: url.into(), zoom: 1.0, ..Default::default() });
        id
    }

    fn select(&mut self, id: u32) {
        self.active = id;
        let load = self.tab(id).filter(|t| t.view.is_none() && !t.url.is_empty()).map(|t| t.url.clone());
        if let Some(url) = load {
            self.load(id, &url);
        }
        self.relayout();
        self.focus_page();
    }

    fn focus_page(&mut self) {
        if self.overlay {
            return;
        }
        #[cfg(servo)]
        self.engine.focus(false);
        #[cfg(not(servo))]
        if let Some(v) = self.current().and_then(|t| t.view.as_ref()) {
            let _ = v.focus();
        }
    }

    fn focus_ui(&mut self) {
        #[cfg(servo)]
        self.engine.focus(true);
        #[cfg(not(servo))]
        let _ = self.ui.focus();
    }

    fn load(&mut self, id: u32, url: &str) {
        if self.tab(id).is_some_and(|t| t.view.is_none()) {
            #[cfg(servo)]
            {
                let view = self.engine.page(id, url);
                let t = self.tab(id).expect("geprüft");
                (t.view, t.url, t.loading) = (Some(view), url.into(), true);
                self.dirty = true;
                return;
            }
            #[cfg(not(servo))]
            if let Err(e) = self.create_view(id) {
                return self.emit("toast", json!(e));
            }
        }
        let Some(t) = self.tab(id) else { return };
        t.url = url.into();
        t.loading = true;
        #[cfg(edge)]
        if let Some(h) = &t.hooks {
            h.prepare(url);
        }
        if let Some(v) = &t.view {
            let _ = v.load_url(url);
        }
        self.dirty = true;
    }

    #[cfg(not(servo))]
    fn create_view(&mut self, id: u32) -> Result<(), String> {
        let send = {
            let proxy = self.proxy.clone();
            move |e: Event| {
                let _ = proxy.send_event(e);
            }
        };
        let (ipc, title, page, start, end) = (send.clone(), send.clone(), send.clone(), send.clone(), send.clone());
        #[cfg(edge)]
        let gesture = std::rc::Rc::new(std::cell::Cell::new(false));
        #[cfg(edge)]
        let clicked = gesture.clone();
        let (me, core) = (self.me.clone(), self.core.clone());

        let builder = WebViewBuilder::new_with_web_context(&mut self.context)
            .with_visible(false)
            .with_devtools(true)
            .with_general_autofill_enabled(false)
            .with_hotkeys_zoom(true)
            .with_initialization_script(format!(
                "(()=>{{if(window!==top)return;const post=window.ipc.postMessage;const __oxform=m=>post(JSON.stringify(m));{}\n}})();",
                oxide_core::FORMS_JS
            ))
            .with_ipc_handler(move |r| {
                let source = r.uri().to_string();
                ipc(Event::Page { tab: id, source, body: r.into_body() });
            })
            .with_document_title_changed_handler(move |t| title(Event::Title(id, t)))
            .with_on_page_load_handler(move |e, url| match e {
                PageLoadEvent::Started => {
                    page(Event::Url(id, url));
                    page(Event::Loading(id, true));
                }
                PageLoadEvent::Finished => page(Event::Loaded(id, url)),
            })
            .with_navigation_handler(|url| !url.starts_with("oxide:") && !url.starts_with("http://oxide.localhost"))
            .with_download_started_handler(move |url, path| {
                if path.as_os_str().is_empty() || path.parent().is_none_or(|p| p.as_os_str().is_empty()) {
                    let name = url.split(['?', '#']).next().and_then(|u| u.rsplit('/').next()).filter(|n| !n.is_empty()).unwrap_or("download");
                    *path = dirs::download_dir().unwrap_or_else(std::env::temp_dir).join(name);
                }
                start(Event::DownloadStart(url, path.clone()));
                true
            })
            .with_download_completed_handler(move |url, _, ok| end(Event::DownloadEnd(url, ok)))
            .with_new_window_req_handler(move |url, _features| {
                #[cfg(edge)]
                let by_user = clicked.get();
                #[cfg(not(edge))]
                let by_user = true;
                // Fenster ohne Klick verwerfen, und auch angeklickte, wenn ihr Ziel Werbung ist.
                let settings = core.call("settings", &json!({})).unwrap_or_default();
                let guard = settings["popups"].as_bool().unwrap_or(true);
                let opener = me.upgrade();
                let source = opener.as_ref().and_then(|a| a.try_borrow().ok()?.tabs.iter().find(|t| t.id == id).map(|t| t.url.clone())).unwrap_or_default();
                let ad = ["popup", "document"].iter().any(|k| core.shield.check(&url, &source, k, "GET") != oxide_core::adblock::Verdict::Allow);
                if guard && (!by_user || ad) {
                    send(Event::Blocked(id));
                    return NewWindowResponse::Deny;
                }
                #[cfg(edge)]
                if let Some(app) = opener {
                    // Echte Fensterbeziehung erhalten, sonst scheitern Anmeldungen per Pop-up.
                    if let Ok(mut app) = app.try_borrow_mut() {
                        if let Some(webview) = app.adopt_popup(id, &url) {
                            return NewWindowResponse::Create { webview };
                        }
                    }
                }
                if url.starts_with("http") {
                    send(Event::OpenTab(url));
                }
                NewWindowResponse::Deny
            })
            .with_bounds(placeholder());
        let view = child(shared_options(builder), &self.window)?;
        #[cfg(edge)]
        let hooks = crate::win::Hooks::attach(&view, id, self.core.clone(), self.proxy.clone(), gesture).map_err(err)?;
        let t = self.tab(id).ok_or("Tab geschlossen")?;
        t.view = Some(view);
        #[cfg(edge)]
        {
            t.hooks = Some(hooks);
        }
        Ok(())
    }

    #[cfg(edge)]
    fn adopt_popup(&mut self, opener: u32, url: &str) -> Option<webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2> {
        use wry::WebViewExtWindows;
        let id = self.push_tab(url, Some(opener));
        if self.create_view(id).is_err() {
            self.tabs.retain(|t| t.id != id);
            return None;
        }
        self.active = id;
        self.relayout();
        let t = self.tab(id)?;
        t.hooks.as_ref()?.prepare(url);
        Some(t.view.as_ref()?.webview())
    }

    fn close(&mut self, id: u32) {
        let Some(i) = self.tabs.iter().position(|t| t.id == id) else { return };
        let gone = self.tabs.remove(i);
        if !gone.url.is_empty() {
            self.closed.push(gone.url.clone());
        }
        drop(gone);
        if self.tabs.is_empty() {
            self.push_tab("", None);
        }
        if self.active == id {
            let next = self.tabs[i.min(self.tabs.len() - 1)].id;
            self.select(next);
        }
        self.dirty = true;
        self.save_session();
    }

    // --- Ereignisse ----------------------------------------------------------------------------

    pub fn handle(&mut self, event: Event) {
        match event {
            Event::Ui(body) => {
                if let Ok(call) = serde_json::from_str::<Call>(&body) {
                    self.ui_call(call);
                }
            }
            Event::Page { tab, source, body } => self.page_message(tab, &source, &body),
            Event::Reply { id, result } => self.reply(id, result),
            Event::Url(id, url) => {
                if let Some(t) = self.tab(id).filter(|_| url.starts_with("http")) {
                    if oxide_core::vault::host(&t.url) != oxide_core::vault::host(&url) {
                        t.icon.clear();
                    }
                    t.url = url;
                }
            }
            Event::Title(id, title) => {
                if let Some(t) = self.tab(id) {
                    t.title = title.clone();
                    let url = t.url.clone();
                    let _ = self.core.call("title", &json!({"url": url, "title": title}));
                }
            }
            Event::Icon(id, icon) => {
                if let Some(t) = self.tab(id) {
                    t.icon = icon;
                }
            }
            Event::Loading(id, on) => {
                if let Some(t) = self.tab(id) {
                    t.loading = on;
                    if on {
                        t.blocked = 0;
                        self.emit("document", json!({"tab": id}));
                    }
                }
            }
            Event::Loaded(id, url) => {
                // Servo meldet Netzfehler nur als englische Seite mit diesem Titel.
                #[cfg(servo)]
                if let Some(t) = self.tab(id).filter(|t| t.title == "Error loading page") {
                    t.loading = false;
                    t.title = "Nicht erreichbar".into();
                    let page = t.view.as_ref().map(|v| v.evaluate_script(include_str!("../ui/error.js")));
                    self.dirty |= page.is_some();
                    return;
                }
                if let Some(t) = self.tab(id) {
                    t.loading = false;
                    let title = t.title.clone();
                    let _ = self.core.call("visit", &json!({"url": url, "title": title}));
                    self.save_session();
                }
            }
            Event::History(id, back, fwd) => {
                if let Some(t) = self.tab(id) {
                    (t.back, t.fwd) = (back, fwd);
                }
            }
            Event::Blocked(id) => {
                self.blocked_total += 1;
                if let Some(t) = self.tab(id) {
                    t.blocked += 1;
                }
            }
            #[cfg(servo)]
            Event::Wake => return self.engine.spin(),
            #[cfg(servo)]
            Event::Emit(kind, data) => return self.emit(kind, data),
            #[cfg(servo)]
            Event::Control { tab, key, kind, rect, mut data } => {
                // Menüs verborgener Tabs beantwortet niemand.
                if tab != 0 && tab != self.active {
                    return self.engine.answer(key, &Value::Null);
                }
                if kind == "file" {
                    return self.engine.pick_files(key);
                }
                let scale = self.window.scale_factor();
                let [x, y, w, h] = rect.map(|v| v as f64 / scale);
                let frame = if self.window.is_maximized() || self.fullscreen { 0.0 } else { FRAME };
                let (left, top) = if tab == 0 { (0.0, 0.0) } else { (frame, if self.fullscreen { 0.0 } else { self.top }) };
                if !data.is_object() {
                    data = json!({});
                }
                data["key"] = json!(key);
                data["kind"] = json!(kind);
                data["rect"] = json!([x + left, y + top, w, h]);
                return self.emit("control", data);
            }
            #[cfg(servo)]
            Event::Files(key, paths) => return self.engine.files(key, &paths),
            #[cfg(servo)]
            Event::Adopt(opener, Handle(view)) => {
                let id = self.push_tab("about:blank", Some(opener));
                self.engine.adopt(&view, id);
                self.tab(id).expect("neu").view = Some(view);
                self.active = id;
                self.relayout();
                self.focus_page();
            }
            Event::OpenTab(url) => {
                let id = self.push_tab(&url, Some(self.active));
                self.select(id);
            }
            Event::CloseTab(id) => self.close(id),
            Event::Fullscreen(on) => self.set_fullscreen(on),
            Event::Snapshot(jpeg) => {
                let data = jpeg.map(|j| format!("data:image/jpeg;base64,{}", BASE64_STANDARD.encode(j)));
                self.emit("snapshot", json!(data));
                return;
            }
            Event::Key(action) => {
                if matches!(action, "address" | "find" | "history" | "bookmarks" | "downloads" | "new_tab") {
                    self.focus_ui();
                }
                self.emit("key", json!(action));
                return;
            }
            Event::Progress(percent) => return self.emit("update_progress", json!(percent)),
            Event::DownloadStart(url, path) => {
                let name = path.file_name().map_or_else(|| url.clone(), |n| n.to_string_lossy().into_owned());
                self.emit("toast", json!(format!("Download gestartet: {name}")));
                self.downloads.insert(0, Download { url, name, state: "active" });
                self.emit("downloads", Value::Null);
            }
            Event::DownloadEnd(url, ok) => {
                if let Some(d) = self.downloads.iter_mut().find(|d| d.url == url && d.state == "active") {
                    d.state = if ok { "done" } else { "failed" };
                    let text = format!("{}: {}", if ok { "Heruntergeladen" } else { "Download fehlgeschlagen" }, d.name);
                    self.emit("toast", json!(text));
                    self.emit("downloads", Value::Null);
                }
            }
        }
        self.dirty = true;
    }

    #[cfg(servo)]
    pub fn input(&mut self, event: &tao::event::WindowEvent) {
        self.engine.input(event, &self.window);
    }

    fn set_fullscreen(&mut self, on: bool) {
        self.fullscreen = on;
        self.window.set_fullscreen(on.then_some(Fullscreen::Borderless(None)));
        self.relayout();
    }

    /// Nachrichten aus Webseiten. Alles hierin kann von der Seite gefälscht sein; es löst deshalb
    /// nie mehr aus als einen Vorschlag, den der Nutzer bestätigt.
    fn page_message(&mut self, id: u32, source: &str, body: &str) {
        if body.len() > 2_000_000 {
            return;
        }
        let Ok(m) = serde_json::from_str::<Value>(body) else { return };
        let list = |k: &str| -> Vec<String> { serde_json::from_value(m[k].clone()).unwrap_or_default() };
        match m["t"].as_str() {
            Some("css") => {
                let Some(callback) = m["k"].as_str().filter(|k| k.len() < 40 && k.bytes().all(|b| b.is_ascii_alphanumeric())) else { return };
                let css = self.core.shield.generic_css(&list("c"), &list("i"), &list("x").into_iter().collect());
                if let Some(v) = self.tab(id).and_then(|t| t.view.as_ref()).filter(|_| !css.is_empty()) {
                    let _ = v.evaluate_script(&format!("window[{}]?.({})", json!(callback), json!(css)));
                }
            }
            Some("login") => self.emit("login_form", json!({"tab": id, "url": source})),
            Some("field") if id == self.active => self.emit("login_form", json!({"tab": id, "url": source, "field": true})),
            Some("submit") if id == self.active => {
                self.emit("login_submit", json!({"url": source, "username": m["u"], "password": m["p"]}));
            }
            _ => {}
        }
    }

    /// Führt `work` außerhalb des UI-Threads aus und beantwortet damit den Aufruf `id`.
    fn background(&self, id: u64, work: impl FnOnce() -> Result<Value, String> + Send + 'static) {
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let result = work();
            let _ = proxy.send_event(Event::Reply { id, result });
        });
    }

    fn ui_call(&mut self, Call { id, method, args }: Call) {
        let Some(name) = method.strip_prefix("host.") else {
            let core = self.core.clone();
            let refresh = matches!(method.as_str(), "shield_site" | "set" | "filters_update");
            self.background(id, move || core.call(&method, &args));
            #[cfg(edge)]
            if refresh {
                self.tabs.iter().filter_map(|t| t.hooks.as_ref()).for_each(|h| h.reset());
            }
            #[cfg(servo)]
            if refresh {
                self.tabs.iter().filter_map(|t| t.view.as_ref()).for_each(WebView::reset_filters);
            }
            self.dirty |= refresh;
            return;
        };
        match name {
            "import_pick" => {
                let slot = self.import.clone();
                return self.background(id, move || {
                    let file = pick_file();
                    let picked = file.is_some();
                    *slot.lock().unwrap() = file;
                    Ok(json!(picked))
                });
            }
            // Neue Version? Merkt sie sich und nennt der Oberfläche nur Nummer und Neuigkeiten.
            "update_check" => {
                let slot = self.update.clone();
                return self.background(id, move || {
                    let found = crate::release::check()?;
                    let shown = found.as_ref().map(|r| json!({"version": r.version, "notes": r.notes}));
                    *slot.lock().unwrap() = found;
                    Ok(json!(shown))
                });
            }
            "update_install" => {
                let (slot, proxy) = (self.update.clone(), self.proxy.clone());
                return self.background(id, move || {
                    let release = slot.lock().unwrap().clone().ok_or("Keine neue Version gefunden")?;
                    let bytes = crate::release::download(&release, |p| {
                        let _ = proxy.send_event(Event::Progress(p));
                    })?;
                    #[cfg(windows)]
                    crate::update::install(&bytes)?;
                    #[cfg(not(windows))]
                    drop(bytes);
                    Ok(Value::Null)
                });
            }
            "import_run" => {
                let (slot, core) = (self.import.clone(), self.core.clone());
                return self.background(id, move || {
                    let path = slot.lock().unwrap().clone().ok_or("nothing_found")?;
                    core.import_bytes(&std::fs::read(path).map_err(err)?)
                });
            }
            _ => {}
        }
        let result = self.host_call(name, &args);
        self.reply(id, result);
        self.dirty = true;
    }

    fn host_call(&mut self, name: &str, a: &Value) -> Result<Value, String> {
        let id = a["id"].as_u64().map_or(self.active, |i| i as u32);
        match name {
            "ready" => {
                self.ready = true;
                self.select(self.active);
                return Ok(Value::Null);
            }
            "about" => return Ok(json!({"version": env!("CARGO_PKG_VERSION"), "blocked_total": self.blocked_total})),
            "tab_new" => {
                let url = a["url"].as_str().unwrap_or("").to_string();
                let id = self.push_tab(&url, None);
                self.select(id);
                if url.is_empty() {
                    self.focus_ui();
                }
            }
            "tab_close" => self.close(id),
            "tab_select" => self.select(id),
            "tab_reopen" => {
                if let Some(url) = self.closed.pop() {
                    let id = self.push_tab(&url, None);
                    self.select(id);
                }
            }
            "tab_order" => {
                let order: Vec<u32> = serde_json::from_value(a["ids"].clone()).map_err(err)?;
                self.tabs.sort_by_key(|t| order.iter().position(|i| *i == t.id).unwrap_or(usize::MAX));
            }
            "go" => {
                let url = a["url"].as_str().filter(|u| u.starts_with("http")).ok_or("Ungültige Adresse")?.to_string();
                self.load(self.active, &url);
                self.relayout();
            }
            "layout" => {
                self.top = a["top"].as_f64().unwrap_or(92.0);
                self.relayout();
            }
            "float" => {
                self.floats = serde_json::from_value(a["rects"].clone()).map_err(err)?;
                self.relayout();
            }
            "overlay" => {
                if a["on"].as_bool() == Some(true) {
                    let shown = !self.overlay;
                    #[cfg(edge)]
                    let proxy = self.proxy.clone();
                    #[cfg(edge)]
                    if let Some(v) = self.current().and_then(|t| t.view.as_ref()).filter(|_| shown) {
                        if crate::win::snapshot(v, proxy).is_ok() {
                            return Ok(Value::Null);
                        }
                    }
                    #[cfg(servo)]
                    if shown {
                        self.engine.snapshot();
                        return Ok(Value::Null);
                    }
                    #[cfg(not(servo))]
                    if shown {
                        let _ = self.proxy.send_event(Event::Snapshot(None));
                    }
                } else {
                    self.overlay = false;
                    self.relayout();
                    self.focus_page();
                }
            }
            "overlay_ready" => {
                self.overlay = true;
                self.relayout();
                self.focus_ui();
            }
            "focus_ui" => self.focus_ui(),
            "focus_page" => self.focus_page(),
            "win_min" => self.window.set_minimized(true),
            "win_max" => {
                self.window.set_maximized(!self.window.is_maximized());
                self.relayout();
            }
            "win_close" => self.quit = true,
            "win_drag" => {
                self.window.drag_window().map_err(err)?;
                #[cfg(servo)]
                self.engine.release();
            }
            "win_resize" => {
                use ResizeDirection::*;
                let dir = match a["dir"].as_str().unwrap_or("") {
                    "n" => North,
                    "s" => South,
                    "w" => West,
                    "e" => East,
                    "nw" => NorthWest,
                    "ne" => NorthEast,
                    "sw" => SouthWest,
                    "se" => SouthEast,
                    d => return Err(format!("Richtung {d}")),
                };
                self.window.drag_resize_window(dir).map_err(err)?;
                #[cfg(servo)]
                self.engine.release();
            }
            "fullscreen" => self.set_fullscreen(!self.fullscreen),
            "downloads" => {
                return Ok(self.downloads.iter().map(|d| json!({"url": d.url, "name": d.name, "state": d.state})).collect::<Vec<_>>().into())
            }
            "open_downloads" => {
                let dir = dirs::download_dir().ok_or("Kein Download-Ordner")?;
                let program = if cfg!(windows) { "explorer" } else { "xdg-open" };
                std::process::Command::new(program).arg(dir).spawn().map_err(err)?;
            }
            "copy_secret" => {
                let login = self.core.call("vault_get", a)?;
                copy_secret(login["password"].as_str().unwrap_or("").to_string())?;
            }
            #[cfg(not(servo))]
            "clear_data" => self.ui.clear_all_browsing_data().map_err(err)?,
            #[cfg(servo)]
            "clear_data" => self.engine.clear_data(),
            #[cfg(servo)]
            "control" => self.engine.answer(a["key"].as_u64().unwrap_or(0), &a["value"]),
            _ => return self.page_call(name, a),
        }
        Ok(Value::Null)
    }

    /// Aktionen auf der Seite im aktiven Tab.
    fn page_call(&mut self, name: &str, a: &Value) -> Result<Value, String> {
        let core = self.core.clone();
        let Some(t) = self.current() else { return Ok(Value::Null) };
        let Some(v) = &t.view else { return Ok(Value::Null) };
        match name {
            "reload" => v.reload(),
            "stop" => v.evaluate_script("window.stop()"),
            "back" => v.go_back(),
            "forward" => v.go_forward(),
            "print" => v.print(),
            "zoom" => {
                t.zoom = match a["step"].as_i64() {
                    Some(1) => (t.zoom * 1.1).min(5.0),
                    Some(-1) => (t.zoom / 1.1).max(0.25),
                    _ => 1.0,
                };
                v.zoom(t.zoom)
            }
            "find" => {
                #[cfg(servo)]
                let _ = v.evaluate_script(include_str!("../ui/find.js"));
                let fresh = if a["fresh"].as_bool() == Some(true) { "getSelection().removeAllRanges();" } else { "" };
                v.evaluate_script(&format!("{fresh}window.find({}, false, {}, true)", json!(a["text"].as_str().unwrap_or("")), a["back"].as_bool().unwrap_or(false)))
            }
            "fill" => {
                // Tatsächliche Adresse der Webview prüfen, nicht die zuletzt gemeldete.
                let script = core.fill_script(a["id"].as_str().unwrap_or(""), &v.url().map_err(err)?, a["auto"].as_bool() == Some(true))?;
                v.evaluate_script(&script)
            }
            _ => return Err(format!("unknown method: host.{name}")),
        }
        .map_err(err)?;
        Ok(Value::Null)
    }
}

/// Größe bis zum ersten `relayout`; X11 lehnt Fenster der Größe 0 ab.
#[cfg(not(servo))]
fn placeholder() -> Rect {
    Rect { position: LogicalPosition::new(0.0, 0.0).into(), size: LogicalSize::new(100.0, 100.0).into() }
}

/// WebView2 lehnt eine zweite Webview im selben Profil ab, wenn ihre Startoptionen abweichen;
/// Oberfläche und Seiten müssen sie deshalb teilen. Ersetzt außerdem die Vorgabe von wry, die den
/// Phishing-Schutz (SmartScreen) abschaltet und Autoplay erlaubt.
#[cfg(not(servo))]
fn shared_options(builder: WebViewBuilder) -> WebViewBuilder {
    #[cfg(edge)]
    let builder = {
        use wry::WebViewBuilderExtWindows;
        builder.with_additional_browser_args("--disable-features=msWebOOUI,msPdfOOUI --autoplay-policy=user-gesture-required")
    };
    #[cfg(not(windows))]
    let builder = builder.with_autoplay(false);
    builder
}

#[cfg(not(servo))]
fn child(builder: WebViewBuilder, window: &Window) -> Result<WebView, String> {
    builder.build_as_child(window).map_err(err)
}

#[cfg(windows)]
fn pick_file() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title("Datei zum Importieren wählen")
        .add_filter("Browserdaten", &["csv", "html", "htm", "json", "zip", "sqlite"])
        .add_filter("Alle Dateien", &["*"])
        .pick_file()
}

#[cfg(not(windows))]
fn pick_file() -> Option<PathBuf> {
    std::env::var_os("OXIDE_IMPORT_FILE").map(PathBuf::from)
}

/// Kopiert ein Passwort, hält es aus dem Windows-Zwischenablageverlauf heraus und löscht es
/// nach 30 Sekunden, falls inzwischen nichts anderes kopiert wurde.
#[cfg(windows)]
fn copy_secret(secret: String) -> Result<(), String> {
    use arboard::{Clipboard, SetExtWindows};
    let mut clip = Clipboard::new().map_err(err)?;
    clip.set().exclude_from_monitoring().text(secret.clone()).map_err(err)?;
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(30));
        if let Ok(mut clip) = Clipboard::new() {
            if clip.get_text().is_ok_and(|t| t == secret) {
                let _ = clip.clear();
            }
        }
    });
    Ok(())
}

#[cfg(not(windows))]
fn copy_secret(_: String) -> Result<(), String> {
    Err("Nur unter Windows verfügbar".into())
}
