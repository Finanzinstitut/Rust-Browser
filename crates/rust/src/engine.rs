//! Bindet Servo ein: ein Fenster, darin die Oberfläche und die Seiten als eigene Webviews, hier zu
//! einem Bild zusammengesetzt. Gegenstück zu wry und `win.rs` der WebView2-Ausgabe.

use crate::app::Event;
use crate::cookies::Keeper;
use crate::keys;
use base64::prelude::{Engine as _, BASE64_STANDARD};
use dpi::PhysicalSize;
use euclid::{Point2D, Scale};
use glow::HasContext;
use oxide_core::adblock::Verdict;
use oxide_core::Core;
use serde_json::{json, Value};
use servo::*;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tao::event::{ElementState, MouseScrollDelta, WindowEvent};
use tao::event_loop::EventLoopProxy;
use tao::keyboard::ModifiersState;
use tao::window::Window;
use url::Url;

type Proxy = EventLoopProxy<Event>;
/// So lange braucht ein Fokuswechsel höchstens bis in die Seite.
const SETTLE: Duration = Duration::from_millis(40);
/// Servo 0.9 schließt eine Auswahlliste, sobald ihr Feld den Fokus bekommt, also beim ersten Klick
/// sofort wieder. Der Fokus muss deshalb vor dem Öffnen da sein.
const SELECT_FIX: &str = "addEventListener('mousedown',e=>{const s=e.target?.closest?.('select');if(s&&document.activeElement!==s)s.focus()},true);";
const UI: &str = "http://oxide.localhost/";
/// Endungen, die heruntergeladen statt angezeigt werden; Servo kennt noch keine Downloads.
const FILES: &[&str] = &[
    "zip", "exe", "msi", "7z", "rar", "gz", "xz", "zst", "tar", "tgz", "iso", "apk", "dmg", "deb", "rpm", "jar", "pdf", "doc", "docx",
    "xls", "xlsx", "ppt", "pptx", "odt", "epub", "mrpack", "mcpack", "mcaddon", "torrent",
];

fn err(e: impl std::fmt::Debug) -> String {
    format!("{e:?}")
}

/// Diagnose auf der Fehlerausgabe, nur mit gesetztem `OXIDE_LOG`.
fn log(text: impl FnOnce() -> String) {
    if std::env::var_os("OXIDE_LOG").is_some() {
        eprintln!("{}", text());
    }
}

#[derive(Clone)]
struct Waker(Proxy, Arc<AtomicBool>);
impl EventLoopWaker for Waker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }
    fn wake(&self) {
        // Ein Weckruf genügt; ein voller Briefkasten ließe Maus und Tastatur verhungern.
        if !self.1.swap(true, Ordering::AcqRel) {
            let _ = self.0.send_event(Event::Wake);
        }
    }
}

/// Was die Rückrufe von Servo für den Moment nach `spin_event_loop` hinterlassen.
enum Task {
    Popup { opener: u32, request: CreateNewWebViewRequest },
    Download { url: Url, referrer: Option<Url> },
}

struct Shared {
    proxy: Proxy,
    core: Arc<Core>,
    /// Kennzeichen eigener Nachrichten in der Konsole einer Seite.
    key: String,
    redraw: Cell<bool>,
    tasks: RefCell<Vec<Task>>,
    controls: RefCell<Vec<(u64, EmbedderControlId, EmbedderControl)>>,
    next: Cell<u64>,
    /// Letzter Klick oder Tastendruck: Nur kurz danach gilt ein neues Fenster als gewollt.
    /// Letzter Klick oder Tastendruck und die Seite, der er galt; nur sie darf danach ein Fenster öffnen.
    touched: Cell<Option<(u32, Instant)>>,
    cursor: Cell<Cursor>,
    cookies: Keeper,
}

impl Shared {
    fn send(&self, e: Event) {
        let _ = self.proxy.send_event(e);
    }
    fn emit(&self, kind: &'static str, data: Value) {
        self.send(Event::Emit(kind, data));
    }
}

/// Eine Webview samt der Fläche, in die sie zeichnet.
struct View {
    web: servo::WebView,
    ctx: Rc<OffscreenRenderingContext>,
    fbo: Cell<Option<glow::NativeFramebuffer>>,
    visible: Cell<bool>,
    focused: Cell<bool>,
    dirty: Rc<Cell<bool>>,
    delegate: Rc<Delegate>,
}

#[derive(Clone)]
pub struct WebView(Rc<View>);

struct Delegate {
    /// 0 = Oberfläche von Oxide.
    id: Cell<u32>,
    shared: Rc<Shared>,
    dirty: Rc<Cell<bool>>,
    page: RefCell<String>,
    scripts: RefCell<Vec<(String, Rc<UserScript>)>>,
    content: Rc<UserContentManager>,
    /// Aus einem Klick entstandenes Fenster, dessen erste Adresse noch auf Werbung zu prüfen ist.
    popup_of: RefCell<Option<String>>,
    page_zoomed: Cell<f64>,
}

impl Delegate {
    fn is_ui(&self) -> bool {
        self.id.get() == 0
    }

    /// Registriert das Filterskript für den Host von `url`, bevor das Dokument entsteht.
    fn prepare(&self, url: &str) {
        let Some(host) = oxide_core::vault::host(url).filter(|_| url.starts_with("http")) else { return };
        if self.is_ui() || self.scripts.borrow().iter().any(|(h, _)| *h == host) {
            return;
        }
        let script = self.shared.core.shield.page_script(url);
        if script.is_empty() {
            return;
        }
        let (name, key) = (json!(host), json!(self.shared.key));
        let guarded = format!(
            r#"if(location.hostname==={name}){{(()=>{{
const say=console.debug.bind(console),str=JSON.stringify;let cb;
const k="ox"+crypto.getRandomValues(new Uint32Array(2)).join("");
if(window===top)Object.defineProperty(window,k,{{value:css=>cb?.(css),enumerable:false}});
const __oxq=window===top?(c,i,x,f)=>{{cb=f;say({key}+str({{t:"css",c,i,x,k}}));}}:undefined;
{script}
}})();}}"#
        );
        let script = Rc::new(UserScript::new(guarded, None));
        self.content.add_script(script.clone());
        self.scripts.borrow_mut().push((host, script));
    }

    fn answer(load: WebResourceLoad, code: u16, headers: &[(&'static str, String)], body: Vec<u8>) {
        let mut map = http::HeaderMap::new();
        for (k, v) in headers {
            if let Ok(v) = v.parse() {
                map.insert(*k, v);
            }
        }
        let url = load.request().url.as_url().clone();
        let status = http::StatusCode::from_u16(code).unwrap_or_default();
        let mut out = load.intercept(WebResourceResponse::new(url).headers(map).status_code(status));
        if !body.is_empty() {
            out.send_body_data(body);
        }
        out.finish();
    }
}

/// Servo gibt den Typ des Ziels nicht weiter, seinen Namen aber schon.
fn kind_of(destination: &str) -> &'static str {
    match destination {
        "Document" => "document",
        "IFrame" | "Frame" | "Embed" | "Object" => "subdocument",
        "Style" => "stylesheet",
        "Image" => "image",
        "Audio" | "Video" | "Track" => "media",
        "Font" => "font",
        "Script" | "Worker" | "SharedWorker" | "ServiceWorker" => "script",
        "Report" => "ping",
        // fetch() und XMLHttpRequest haben kein Ziel.
        "None" | "Json" | "Text" => "xmlhttprequest",
        _ => "other",
    }
}

fn is_file(url: &Url) -> bool {
    let name = url.path_segments().and_then(|mut s| s.next_back()).unwrap_or("");
    name.rsplit_once('.').is_some_and(|(_, ext)| FILES.contains(&ext.to_ascii_lowercase().as_str()))
}

impl WebViewDelegate for Delegate {
    fn notify_new_frame_ready(&self, _: servo::WebView) {
        self.dirty.set(true);
        self.shared.redraw.set(true);
    }

    fn notify_url_changed(&self, _: servo::WebView, url: Url) {
        if !self.is_ui() {
            *self.page.borrow_mut() = url.to_string();
            self.shared.send(Event::Url(self.id.get(), url.to_string()));
        }
    }

    fn notify_page_title_changed(&self, _: servo::WebView, title: Option<String>) {
        if let Some(title) = title.filter(|_| !self.is_ui()) {
            self.shared.send(Event::Title(self.id.get(), title));
        }
    }

    fn notify_load_status_changed(&self, web: servo::WebView, status: LoadStatus) {
        let (id, url) = (self.id.get(), web.url().map(String::from).unwrap_or_default());
        match status {
            _ if self.is_ui() => {}
            LoadStatus::Started => {
                self.shared.send(Event::Url(id, url));
                self.shared.send(Event::Loading(id, true));
            }
            LoadStatus::HeadParsed => {}
            LoadStatus::Complete => self.shared.send(Event::Loaded(id, url)),
            LoadStatus::Stopped => self.shared.send(Event::Loading(id, false)),
        }
    }

    fn notify_cursor_changed(&self, _: servo::WebView, cursor: Cursor) {
        self.shared.cursor.set(cursor);
    }

    fn notify_favicon_changed(&self, web: servo::WebView) {
        let Some(icon) = web.favicon() else { return };
        if let Some(png) = png(&icon) {
            self.shared.send(Event::Icon(self.id.get(), format!("data:image/png;base64,{}", BASE64_STANDARD.encode(png))));
        }
    }

    fn notify_history_changed(&self, _: servo::WebView, entries: Vec<Url>, current: usize) {
        if !self.is_ui() {
            self.shared.send(Event::History(self.id.get(), current > 0, current + 1 < entries.len()));
        }
    }

    /// Zurück und Vorwärts holen Seiten aus dem Speicher; sie melden Adresse und Titel nicht noch einmal.
    fn notify_traversal_complete(&self, web: servo::WebView, _: TraversalId) {
        let (id, Some(url)) = (self.id.get(), web.url()) else { return };
        *self.page.borrow_mut() = url.to_string();
        self.shared.send(Event::Url(id, url.into()));
        self.shared.send(Event::History(id, web.can_go_back(), web.can_go_forward()));
        self.shared.send(Event::Loading(id, false));
        let proxy = self.shared.proxy.clone();
        web.evaluate_javascript("document.title", move |title| {
            if let Ok(JSValue::String(title)) = title {
                let _ = proxy.send_event(Event::Title(id, title));
            }
        });
    }

    fn notify_closed(&self, _: servo::WebView) {
        if !self.is_ui() {
            self.shared.send(Event::CloseTab(self.id.get()));
        }
    }

    fn notify_crashed(&self, _: servo::WebView, reason: String, backtrace: Option<String>) {
        eprintln!("Seite abgestürzt: {reason}\n{}", backtrace.unwrap_or_default());
        self.shared.emit("toast", json!("Diese Seite ist abgestürzt. Lade sie neu."));
    }

    fn notify_fullscreen_state_changed(&self, _: servo::WebView, on: bool) {
        self.shared.send(Event::Fullscreen(on));
    }

    fn request_navigation(&self, web: servo::WebView, request: NavigationRequest) {
        let url = request.url.clone();
        if self.is_ui() {
            return if url.as_str().starts_with(UI) { request.allow() } else { request.deny() };
        }
        // Die Oberfläche gehört allein Oxide.
        if url.host_str() == Some("oxide.localhost") {
            return request.deny();
        }
        if matches!(url.scheme(), "http" | "https") && is_file(&url) {
            request.deny();
            self.shared.tasks.borrow_mut().push(Task::Download { url, referrer: web.url() });
            return;
        }
        // Der Klick, der wegführt, gilt nicht mehr für die nächste Seite.
        if self.shared.touched.get().is_some_and(|t| t.0 == self.id.get()) {
            self.shared.touched.set(None);
        }
        log(|| format!("Wechsel zu {url}"));
        self.prepare(url.as_str());
        request.allow();
    }

    fn request_create_new(&self, _: servo::WebView, request: CreateNewWebViewRequest) {
        let guard = self.shared.core.call("settings", &json!({})).ok().and_then(|s| s["popups"].as_bool()).unwrap_or(true);
        if self.is_ui() || (guard && !self.shared.touched.get().is_some_and(|(id, at)| id == self.id.get() && at.elapsed() < Duration::from_millis(1200))) {
            self.shared.send(Event::Blocked(self.id.get()));
            return;
        }
        self.shared.tasks.borrow_mut().push(Task::Popup { opener: self.id.get(), request });
    }

    fn request_permission(&self, _: servo::WebView, request: PermissionRequest) {
        request.deny();
    }

    fn load_web_resource(&self, _: servo::WebView, load: WebResourceLoad) {
        let request = load.request();
        let url = request.url.as_str().to_string();
        if self.is_ui() {
            if let Some((mime, body)) = url.strip_prefix(UI).and_then(crate::app::ui_file) {
                let policy = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data: https: http:";
                let headers = [("content-type", format!("{mime}; charset=utf-8")), ("content-security-policy", policy.to_string())];
                Delegate::answer(load, 200, &headers, body.to_vec());
            }
            return;
        }
        if !url.starts_with("http") {
            return;
        }
        self.shared.cookies.visit(request.url.as_url());
        let id = self.id.get();
        let kind = kind_of(&format!("{:?}", request.destination));
        let main = request.is_for_main_frame && kind == "document";
        let shield = &self.shared.core.shield;
        if main {
            if let Some(opener) = self.popup_of.borrow_mut().take() {
                if ["popup", "document"].iter().any(|k| shield.check(&url, &opener, k, "GET") != Verdict::Allow) {
                    self.shared.send(Event::Blocked(id));
                    self.shared.send(Event::CloseTab(id));
                    return Delegate::answer(load, 403, &[], Vec::new());
                }
            }
            self.prepare(&url);
            // Tracking-Parameter (utm_…, fbclid …) schon vor dem Laden entfernen.
            if let (false, "GET", Verdict::Rewrite(clean)) =
                (request.is_redirect, request.method.as_str(), shield.check(&url, &url, "document", "GET"))
            {
                *self.page.borrow_mut() = clean.clone();
                return Delegate::answer(load, 307, &[("location", clean)], Vec::new());
            }
            *self.page.borrow_mut() = url;
            return;
        }
        if kind == "document" || kind == "subdocument" {
            self.prepare(&url);
        }
        let kind = if kind == "document" { "subdocument" } else { kind };
        let page = self.page.borrow().clone();
        let cors = ("access-control-allow-origin", "*".to_string());
        match shield.check(&url, &page, kind, request.method.as_str()) {
            Verdict::Allow => return,
            // Mit CORS-Freigabe, damit `fetch` sauber einen Fehlerstatus statt einer Ausnahme sieht.
            Verdict::Block => load.intercept(WebResourceResponse::new(Url::parse(&url).expect("geprüft"))).cancel(),
            Verdict::Replace { mime, body } => Delegate::answer(load, 200, &[("content-type", mime), cors], body),
            Verdict::Rewrite(to) => Delegate::answer(load, 307, &[("location", to), cors], Vec::new()),
        }
        self.shared.send(Event::Blocked(id));
    }

    fn show_console_message(&self, web: servo::WebView, level: ConsoleLogLevel, message: String) {
        match message.strip_prefix(self.shared.key.as_str()) {
            Some(body) if self.is_ui() => self.shared.send(Event::Ui(body.into())),
            Some(body) => {
                let source = web.url().map(String::from).unwrap_or_default();
                self.shared.send(Event::Page { tab: self.id.get(), source, body: body.into() });
            }
            None => log(|| format!("[{} {level:?}] {message}", self.id.get())),
        }
    }

    fn show_embedder_control(&self, _: servo::WebView, control: EmbedderControl) {
        let (kind, rect, data) = match &control {
            EmbedderControl::SelectElement(s) => {
                let mut items = Vec::new();
                let item = |o: &SelectElementOption| json!({"id": o.id, "label": o.label, "off": o.is_disabled});
                for o in s.options() {
                    match o {
                        SelectElementOptionOrOptgroup::Option(o) => items.push(item(o)),
                        SelectElementOptionOrOptgroup::Optgroup { label, options } => {
                            items.push(json!({"label": label, "group": true}));
                            items.extend(options.iter().map(item));
                        }
                    }
                }
                ("select", s.position(), json!({"items": items, "selected": s.selected_options(), "multiple": s.allow_select_multiple()}))
            }
            EmbedderControl::ContextMenu(m) => {
                let items: Vec<_> = m
                    .items()
                    .iter()
                    .enumerate()
                    .filter_map(|(i, item)| match item {
                        ContextMenuItem::Item { action, enabled, .. } => Some(json!({"id": i, "label": action_name(action), "off": !enabled})),
                        ContextMenuItem::Separator => None,
                    })
                    .collect();
                ("menu", m.position(), json!({"items": items}))
            }
            EmbedderControl::SimpleDialog(d) => {
                let (form, value) = match d {
                    SimpleDialog::Alert(_) => ("alert", String::new()),
                    SimpleDialog::Confirm(_) => ("confirm", String::new()),
                    SimpleDialog::Prompt(p) => ("prompt", p.current_value().to_string()),
                };
                ("dialog", Default::default(), json!({"form": form, "text": d.message(), "value": value, "page": *self.page.borrow()}))
            }
            EmbedderControl::ColorPicker(c) => {
                let now = c.current_color().map(|c| format!("#{:02x}{:02x}{:02x}", c.red, c.green, c.blue));
                ("color", c.position(), json!({"value": now}))
            }
            EmbedderControl::FilePicker(_) => ("file", Default::default(), Value::Null),
            _ => return,
        };
        log(|| format!("Steuerelement {kind} {data}"));
        let key = self.shared.next.get();
        self.shared.next.set(key + 1);
        self.shared.controls.borrow_mut().push((key, control.id(), control));
        let rect: DeviceIntRect = rect;
        let rect = [rect.min.x, rect.min.y, rect.width(), rect.height()];
        self.shared.send(Event::Control { tab: self.id.get(), key, kind, rect, data });
    }

    fn hide_embedder_control(&self, _: servo::WebView, id: EmbedderControlId) {
        log(|| format!("Steuerelement weg {id:?}"));
        let mut controls = self.shared.controls.borrow_mut();
        if let Some(i) = controls.iter().position(|c| c.1 == id) {
            let (key, ..) = controls.remove(i);
            self.shared.emit("control_hide", json!(key));
        }
    }
}

fn action_name(a: &ContextMenuAction) -> &'static str {
    use ContextMenuAction::*;
    match a {
        GoBack => "Zurück",
        GoForward => "Vorwärts",
        Reload => "Neu laden",
        CopyLink => "Link kopieren",
        OpenLinkInNewWebView => "Link in neuem Tab öffnen",
        CopyImageLink => "Bildadresse kopieren",
        OpenImageInNewView => "Bild in neuem Tab öffnen",
        Cut => "Ausschneiden",
        Copy => "Kopieren",
        Paste => "Einfügen",
        SelectAll => "Alles auswählen",
    }
}

fn png(icon: &Image) -> Option<Vec<u8>> {
    let mut data = icon.data().to_vec();
    match icon.format {
        PixelFormat::RGBA8 => {}
        PixelFormat::BGRA8 => data.chunks_exact_mut(4).for_each(|p| p.swap(0, 2)),
        PixelFormat::RGB8 => data = data.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        PixelFormat::K8 => data = data.iter().flat_map(|&v| [v, v, v, 255]).collect(),
        PixelFormat::KA8 => data = data.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
    }
    data.truncate((icon.width * icon.height * 4) as usize);
    let mut out = std::io::Cursor::new(Vec::new());
    RgbaImage::from_raw(icon.width, icon.height, data)?.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

impl WebView {
    pub fn evaluate_script(&self, script: &str) -> Result<(), String> {
        let start: String = script.chars().take(60).collect();
        self.0.web.evaluate_javascript(script, move |result| {
            if let Err(e) = result {
                log(|| format!("Skript {start}: {e:?}"));
            }
        });
        Ok(())
    }
    pub fn load_url(&self, url: &str) -> Result<(), String> {
        let url = Url::parse(url).map_err(err)?;
        self.0.delegate.prepare(url.as_str());
        self.0.web.load(url);
        Ok(())
    }
    pub fn reload(&self) -> Result<(), String> {
        self.0.web.reload();
        Ok(())
    }
    pub fn go_back(&self) -> Result<(), String> {
        if self.0.web.can_go_back() {
            self.0.web.go_back(1);
        }
        Ok(())
    }
    pub fn go_forward(&self) -> Result<(), String> {
        if self.0.web.can_go_forward() {
            self.0.web.go_forward(1);
        }
        Ok(())
    }
    pub fn print(&self) -> Result<(), String> {
        Err("Drucken kann die Rust-Engine noch nicht".into())
    }
    pub fn zoom(&self, zoom: f64) -> Result<(), String> {
        self.0.delegate.page_zoomed.set(zoom);
        self.0.web.set_page_zoom(zoom as f32);
        Ok(())
    }
    pub fn url(&self) -> Result<String, String> {
        Ok(self.0.web.url().map(String::from).unwrap_or_default())
    }
    pub fn set_visible(&self, on: bool) {
        if self.0.visible.replace(on) != on {
            if on {
                self.0.web.show();
            } else {
                self.0.web.hide();
            }
            self.0.dirty.set(true);
            self.0.delegate.shared.redraw.set(true);
        }
    }
    /// Verwirft alle Filterskripte, z. B. nach Umschalten des Schutzes; neue entstehen beim Navigieren.
    pub fn reset_filters(&self) {
        for (_, script) in self.0.delegate.scripts.borrow_mut().drain(..) {
            self.0.delegate.content.remove_script(script);
        }
    }
    fn same(&self, other: &WebView) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
    fn resize(&self, w: i32, h: i32) {
        let size = PhysicalSize::new(w.max(1) as u32, h.max(1) as u32);
        if self.0.ctx.size() != size {
            self.0.web.resize(size);
            self.0.fbo.set(None);
            self.0.dirty.set(true);
            self.0.delegate.shared.redraw.set(true);
        }
    }
    /// Kennung der Zeichenfläche; Servo gibt sie nur über den GL-Zustand preis.
    fn framebuffer(&self) -> Option<glow::NativeFramebuffer> {
        if self.0.fbo.get().is_none() {
            self.0.ctx.prepare_for_rendering();
            let gl = self.0.ctx.glow_gl_api();
            self.0.fbo.set(unsafe { gl.get_parameter_framebuffer(glow::FRAMEBUFFER_BINDING) });
        }
        self.0.fbo.get()
    }
}

type Area = [i32; 4];
fn inside(a: Area, x: f64, y: f64) -> bool {
    x >= a[0] as f64 && y >= a[1] as f64 && x < (a[0] + a[2]) as f64 && y < (a[1] + a[3]) as f64
}

fn inside_any(areas: &[Area], at: (f64, f64)) -> bool {
    areas.iter().any(|a| inside(*a, at.0, at.1))
}

fn is_menu(c: &EmbedderControl) -> bool {
    matches!(c, EmbedderControl::SelectElement(_) | EmbedderControl::ContextMenu(_))
}

pub struct Engine {
    pub dir: PathBuf,
    servo: Servo,
    woken: Arc<AtomicBool>,
    window: Rc<WindowRenderingContext>,
    shared: Rc<Shared>,
    ui: Option<WebView>,
    page: Option<WebView>,
    /// Zuletzt übergebene Anordnung in Gerätepunkten.
    area: Area,
    radius: i32,
    floats: Vec<Area>,
    scale: f32,
    focus_ui: bool,
    pointer: (f64, f64),
    /// Webview, in der eine Maustaste gedrückt wurde: Sie bekommt auch Ziehen und Loslassen.
    held: Option<WebView>,
    hovered: Option<WebView>,
    /// Bis dahin gilt der letzte Fokuswechsel als unterwegs.
    settled: Instant,
    late: Vec<(WebView, InputEvent)>,
    mods: ModifiersState,
    shown_cursor: Cursor,
}

fn preferences() -> Preferences {
    let mut p = Preferences::default();
    // Bei Servo noch als Versuch gekennzeichnet, von heutigen Seiten aber vorausgesetzt.
    for on in [
        &mut p.dom_adoptedstylesheet_enabled,
        &mut p.dom_async_clipboard_enabled,
        &mut p.dom_composition_event_enabled,
        &mut p.dom_exec_command_enabled,
        &mut p.dom_fontface_enabled,
        &mut p.dom_indexeddb_enabled,
        &mut p.dom_intersection_observer_enabled,
        &mut p.dom_navigator_protocol_handlers_enabled,
        &mut p.dom_offscreen_canvas_enabled,
        &mut p.dom_permissions_enabled,
        &mut p.dom_sanitizer_enabled,
        &mut p.dom_storage_manager_api_enabled,
        &mut p.dom_visual_viewport_enabled,
        &mut p.dom_web_animations_enabled,
        &mut p.dom_webgl2_enabled,
        &mut p.largest_contentful_paint_enabled,
        &mut p.layout_css_aspect_ratio_enabled,
        &mut p.layout_css_backdrop_filter_enabled,
        &mut p.layout_css_columns_enabled,
        &mut p.layout_css_container_queries_enabled,
        &mut p.layout_css_font_variations_enabled,
        &mut p.layout_css_webkit_text_fill_color_enabled,
        &mut p.layout_css_writing_mode_enabled,
        &mut p.js_mem_gc_incremental_enabled,
    ] {
        *on = true;
    }
    p.embedder_name = "Oxide".into();
    p
}

impl Engine {
    pub fn new(window: &Window, dir: PathBuf, core: Arc<Core>, proxy: Proxy) -> Result<Engine, String> {
        use tao::rwh_06::{HasDisplayHandle, HasWindowHandle};
        std::fs::create_dir_all(&dir).map_err(err)?;
        let size = window.inner_size();
        let size = PhysicalSize::new(size.width.max(1), size.height.max(1));
        let context = WindowRenderingContext::new(window.display_handle().map_err(err)?, window.window_handle().map_err(err)?, size);
        let context = Rc::new(context.map_err(|e| format!("Grafik konnte nicht gestartet werden: {e:?}"))?);
        context.make_current().map_err(err)?;
        let opts = Opts {
            config_dir: Some(dir.clone()),
            // Nur für Tests hinter einem Proxy mit eigenem Zertifikat.
            certificate_path: std::env::var("OXIDE_CA").ok().filter(|_| cfg!(debug_assertions)),
            ..Default::default()
        };
        let woken = Arc::new(AtomicBool::new(false));
        let servo = ServoBuilder::default().opts(opts).preferences(preferences()).event_loop_waker(Box::new(Waker(proxy.clone(), woken.clone()))).build();
        let mut seed = [0u8; 16];
        rustls::crypto::aws_lc_rs::default_provider().secure_random.fill(&mut seed).map_err(err)?;
        let shared = Rc::new(Shared {
            proxy,
            core,
            key: seed.iter().map(|b| format!("{b:02x}")).collect(),
            redraw: Cell::new(true),
            tasks: RefCell::default(),
            controls: RefCell::default(),
            next: Cell::new(1),
            touched: Cell::new(None),
            cursor: Cell::new(Cursor::Default),
            cookies: Keeper::new(&dir),
        });
        shared.cookies.start(servo.site_data_manager());
        Ok(Engine {
            dir,
            servo,
            woken,
            window: context,
            shared,
            ui: None,
            page: None,
            area: [0, 0, size.width as i32, size.height as i32],
            radius: 0,
            floats: Vec::new(),
            scale: window.scale_factor() as f32,
            focus_ui: true,
            pointer: (-1.0, -1.0),
            held: None,
            hovered: None,
            settled: Instant::now(),
            late: Vec::new(),
            mods: ModifiersState::default(),
            shown_cursor: Cursor::Default,
        })
    }

    /// `url` gehört in den Aufbau: Ein `load` gleich danach verlöre gegen die leere Startseite.
    fn build(&self, id: u32, script: String, url: Option<Url>, popup: Option<(CreateNewWebViewRequest, String)>) -> WebView {
        let size = PhysicalSize::new(self.area[2].max(1) as u32, self.area[3].max(1) as u32);
        let ctx = Rc::new(self.window.offscreen_context(size));
        let content = Rc::new(UserContentManager::new(&self.servo));
        content.add_script(Rc::new(UserScript::new(script, None)));
        let dirty = Rc::new(Cell::new(true));
        let delegate = Rc::new(Delegate {
            id: Cell::new(id),
            shared: self.shared.clone(),
            dirty: dirty.clone(),
            page: RefCell::default(),
            scripts: RefCell::default(),
            content: content.clone(),
            popup_of: RefCell::new(popup.as_ref().map(|p| p.1.clone())),
            page_zoomed: Cell::new(1.0),
        });
        let builder = match popup {
            Some((request, _)) => request.builder(ctx.clone()),
            None => WebViewBuilder::new(&self.servo, ctx.clone()),
        };
        let mut builder = builder.delegate(delegate.clone()).hidpi_scale_factor(Scale::new(self.scale)).user_content_manager(content);
        if let Some(url) = url {
            delegate.prepare(url.as_str());
            builder = builder.url(url);
        }
        let view = WebView(Rc::new(View { web: builder.build(), ctx, fbo: Cell::new(None), visible: Cell::new(id == 0), focused: Cell::new(false), dirty, delegate }));
        if id != 0 {
            view.0.web.hide();
        }
        view
    }

    pub fn ui(&mut self) -> WebView {
        let key = json!(self.shared.key);
        let script = format!("{SELECT_FIX}(()=>{{const say=console.debug.bind(console);window.ipc={{postMessage:m=>say({key}+m)}};}})();");
        let view = self.build(0, script, Url::parse(UI).ok(), None);
        view.0.web.set_focused(true);
        view.0.focused.set(true);
        self.ui = Some(view.clone());
        view
    }

    fn page_script(&self) -> String {
        format!(
            "{SELECT_FIX}(()=>{{if(window!==top)return;const say=console.debug.bind(console),__oxform=m=>say({}+JSON.stringify(m));{}\n}})();",
            json!(self.shared.key),
            oxide_core::FORMS_JS
        )
    }

    pub fn page(&self, id: u32, url: &str) -> WebView {
        self.build(id, self.page_script(), Url::parse(url).ok(), None)
    }

    /// Lässt Servo arbeiten und erledigt danach, was dabei liegen geblieben ist.
    pub fn spin(&mut self) {
        self.woken.store(false, Ordering::Release);
        self.servo.spin_event_loop();
        self.shared.cookies.save(self.servo.site_data_manager());
        let tasks: Vec<_> = self.shared.tasks.borrow_mut().drain(..).collect();
        for task in tasks {
            match task {
                Task::Popup { opener, request } => {
                    let from = self.page.as_ref().map(|p| p.0.delegate.page.borrow().clone()).unwrap_or_default();
                    // Die Nummer vergibt gleich die App; bis dahin läuft hier nichts weiter.
                    let view = self.build(u32::MAX, self.page_script(), None, Some((request, from)));
                    self.shared.send(Event::Adopt(opener, Handle(view)));
                }
                Task::Download { url, referrer } => self.download(url, referrer),
            }
        }
    }

    pub fn adopt(&self, view: &WebView, id: u32) {
        view.0.delegate.id.set(id);
    }

    fn download(&self, url: Url, referrer: Option<Url>) {
        let cookies = self.servo.site_data_manager().cookies_for_url(url.clone(), CookieSource::HTTP);
        let cookies = cookies.iter().map(|c| format!("{}={}", c.name(), c.value())).collect::<Vec<_>>().join("; ");
        let agent = servo::prefs::get().user_agent.clone();
        let proxy = self.shared.proxy.clone();
        std::thread::spawn(move || {
            let send = |e| {
                let _ = proxy.send_event(e);
            };
            let name = url.path_segments().and_then(|mut s| s.next_back()).unwrap_or("download").to_string();
            let name: String = url_decode(&name).chars().map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '_' } else { c }).collect();
            let dir = dirs::download_dir().unwrap_or_else(std::env::temp_dir);
            let (stem, ext) = name.rsplit_once('.').unwrap_or((&name, ""));
            let path = (0..).map(|n| dir.join(if n == 0 { name.clone() } else { format!("{stem} ({n}).{ext}") })).find(|p| !p.exists()).expect("frei");
            send(Event::DownloadStart(url.to_string(), path.clone()));
            let part = path.with_extension(format!("{ext}.teil"));
            let mut request = ureq::get(url.as_str()).header("user-agent", &agent);
            if !cookies.is_empty() {
                request = request.header("cookie", &cookies);
            }
            if let Some(r) = referrer.filter(|r| r.scheme() == url.scheme()) {
                request = request.header("referer", r.origin().ascii_serialization());
            }
            let result = request.call().map_err(err).and_then(|mut r| {
                let mut file = std::fs::File::create(&part).map_err(err)?;
                std::io::copy(&mut r.body_mut().as_reader(), &mut file).map_err(err)?;
                std::fs::rename(&part, &path).map_err(err)
            });
            if let Err(e) = &result {
                log(|| format!("Download {url}: {e}"));
                let _ = std::fs::remove_file(&part);
            }
            send(Event::DownloadEnd(url.to_string(), result.is_ok()));
        });
    }

    // --- Bild ----------------------------------------------------------------------------------

    pub fn layout(&mut self, page: Option<WebView>, area: [f64; 4], radius: i32, floats: &[[f64; 4]], window: (u32, u32), scale: f64) {
        let device = |r: &[f64; 4]| r.map(|v| (v * scale).round() as i32);
        if self.scale != scale as f32 {
            self.scale = scale as f32;
            for v in self.ui.iter().chain(page.iter()) {
                v.0.web.set_hidpi_scale_factor(Scale::new(self.scale));
            }
        }
        let size = PhysicalSize::new(window.0.max(1), window.1.max(1));
        if self.window.size() != size {
            self.window.resize(size);
        }
        if let Some(ui) = &self.ui {
            ui.resize(size.width as i32, size.height as i32);
        }
        self.area = device(&area);
        if let Some(p) = &page {
            p.0.web.set_hidpi_scale_factor(Scale::new(self.scale));
            p.resize(self.area[2], self.area[3]);
        }
        self.radius = radius;
        self.floats = floats.iter().map(device).collect();
        self.page = page;
        self.shared.redraw.set(true);
    }

    /// Zeichnet, falls sich etwas geändert hat.
    pub fn paint(&mut self, force: bool) {
        if !self.shared.redraw.replace(false) && !force {
            return;
        }
        let Some(ui) = &self.ui else { return };
        for v in std::iter::once(ui).chain(&self.page) {
            if v.0.dirty.replace(false) {
                v.0.web.paint();
            }
        }
        let (from_ui, from_page) = (ui.framebuffer(), self.page.as_ref().and_then(|p| p.framebuffer()));
        if self.window.make_current().is_err() {
            return;
        }
        self.window.prepare_for_rendering();
        let gl = self.window.glow_gl_api();
        let size = self.window.size();
        let (w, h) = (size.width as i32, size.height as i32);
        unsafe {
            let target = gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING);
            gl.disable(glow::SCISSOR_TEST);
            let mut source_height = h;
            // Kopiert `a` (Fensterkoordinaten, oben links) aus einer Fläche, deren Ursprung bei `at` liegt.
            let mut copy = |a: Area, at: (i32, i32), sh: i32| {
                source_height = sh;
                let (x, y) = (a[0] - at.0, a[1] - at.1);
                let (sy, dy) = (source_height - y - a[3], h - a[1] - a[3]);
                gl.blit_framebuffer(x, sy, x + a[2], sy + a[3], a[0], dy, a[0] + a[2], dy + a[3], glow::COLOR_BUFFER_BIT, glow::NEAREST);
            };
            let mut rounded = |a: Area, r: i32, at: (i32, i32), sh: i32| {
                let r = r.min(a[2] / 2).min(a[3] / 2).max(0);
                copy([a[0], a[1] + r, a[2], a[3] - 2 * r], at, sh);
                for i in 0..r {
                    let d = r as f32 - i as f32 - 0.5;
                    let inset = r - ((r * r) as f32 - d * d).max(0.0).sqrt().round() as i32;
                    for y in [a[1] + i, a[1] + a[3] - 1 - i] {
                        copy([a[0] + inset, y, a[2] - 2 * inset, 1], at, sh);
                    }
                }
            };
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, target);
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, from_ui);
            rounded([0, 0, w, h], 0, (0, 0), h);
            if from_page.is_some() {
                gl.bind_framebuffer(glow::READ_FRAMEBUFFER, from_page);
                rounded(self.area, self.radius, (self.area[0], self.area[1]), self.area[3]);
                gl.bind_framebuffer(glow::READ_FRAMEBUFFER, from_ui);
                for f in &self.floats {
                    rounded(*f, (18.0 * self.scale) as i32, (0, 0), h);
                }
            }
            gl.bind_framebuffer(glow::FRAMEBUFFER, target);
        }
        self.window.present();
    }

    /// Foto der Seite als Hintergrund für das Milchglas der Oberfläche.
    pub fn snapshot(&self) {
        let shot = self.page.as_ref().and_then(|p| {
            let s = p.0.ctx.size();
            p.0.ctx.read_to_image(DeviceIntRect::from_origin_and_size(Point2D::zero(), euclid::Size2D::new(s.width as i32, s.height as i32)))
        });
        let proxy = self.shared.proxy.clone();
        std::thread::spawn(move || {
            let jpeg = shot.and_then(|s| {
                let small = image::imageops::thumbnail(&s, s.width() / 2 + 1, s.height() / 2 + 1);
                let mut out = std::io::Cursor::new(Vec::new());
                image::DynamicImage::ImageRgba8(small).to_rgb8().write_to(&mut out, image::ImageFormat::Jpeg).ok()?;
                Some(out.into_inner())
            });
            let _ = proxy.send_event(Event::Snapshot(jpeg));
        });
    }

    // --- Eingaben ------------------------------------------------------------------------------

    pub fn focus(&mut self, ui: bool) {
        self.focus_ui = ui || self.page.is_none();
        for (v, on) in [(&self.ui, self.focus_ui), (&self.page, !self.focus_ui)] {
            if let Some(v) = v.as_ref().filter(|v| v.0.focused.replace(on) != on) {
                v.0.web.set_focused(on);
                self.settled = Instant::now() + SETTLE;
            }
        }
    }

    /// Schickt ein Mausereignis ab, nach einem Fokuswechsel kurz verzögert: Käme er erst danach an,
    /// schlösse Servo die eben geöffnete Auswahlliste gleich wieder.
    fn mouse(&mut self, v: &WebView, event: InputEvent) {
        if self.late.is_empty() && Instant::now() >= self.settled {
            v.0.web.notify_input_event(event);
        } else {
            self.late.push((v.clone(), event));
        }
    }

    /// Holt Verzögertes nach; liefert die Restwartezeit.
    pub fn catch_up(&mut self) -> Option<Duration> {
        if self.late.is_empty() {
            return None;
        }
        let rest = self.settled.saturating_duration_since(Instant::now());
        if !rest.is_zero() {
            return Some(rest);
        }
        for (v, event) in std::mem::take(&mut self.late) {
            v.0.web.notify_input_event(event);
        }
        None
    }

    fn at(&self, x: f64, y: f64) -> Option<WebView> {
        let on_page = inside(self.area, x, y) && !inside_any(&self.floats, (x, y));
        self.page.clone().filter(|_| on_page).or_else(|| self.ui.clone())
    }

    fn point(&self, v: &WebView) -> WebViewPoint {
        let origin = if v.0.delegate.is_ui() { (0, 0) } else { (self.area[0], self.area[1]) };
        DevicePoint::new(self.pointer.0 as f32 - origin.0 as f32, self.pointer.1 as f32 - origin.1 as f32).into()
    }

    fn moved(&mut self) {
        let Some(v) = self.held.clone().or_else(|| self.at(self.pointer.0, self.pointer.1)) else { return };
        if let Some(old) = self.hovered.take().filter(|o| !o.same(&v)) {
            old.0.web.notify_input_event(InputEvent::MouseLeftViewport(MouseLeftViewportEvent::default()));
        }
        let event = InputEvent::MouseMove(MouseMoveEvent::new(self.point(&v)));
        self.mouse(&v, event);
        self.hovered = Some(v);
    }

    /// Nach dem Verschieben des Fensters: Das Loslassen hat Windows verschluckt.
    pub fn release(&mut self) {
        if let Some(v) = self.held.take() {
            let up = MouseButtonEvent::new(MouseButtonAction::Up, MouseButton::Primary, self.point(&v));
            self.mouse(&v, InputEvent::MouseButton(up));
        }
    }

    pub fn input(&mut self, event: &WindowEvent, window: &Window) {
        if std::env::var_os("OXIDE_EVENTS").is_some() { eprintln!("{event:?}"); }
        match event {
            WindowEvent::ModifiersChanged(m) => self.mods = *m,
            WindowEvent::CursorMoved { position, .. } => {
                self.pointer = (position.x, position.y);
                self.moved();
            }
            WindowEvent::CursorLeft { .. } if self.held.is_none() => {
                if let Some(old) = self.hovered.take() {
                    old.0.web.notify_input_event(InputEvent::MouseLeftViewport(MouseLeftViewportEvent::default()));
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let down = *state == ElementState::Pressed;
                let button = match button {
                    tao::event::MouseButton::Left => MouseButton::Primary,
                    tao::event::MouseButton::Right => MouseButton::Secondary,
                    tao::event::MouseButton::Middle => MouseButton::Auxiliary,
                    tao::event::MouseButton::Other(4 | 8) | tao::event::MouseButton::Other(1) => {
                        return if down { self.shared.send(Event::Key("back")) };
                    }
                    tao::event::MouseButton::Other(_) => return if down { self.shared.send(Event::Key("forward")) },
                    _ => return,
                };
                let Some(v) = self.held.clone().or_else(|| self.at(self.pointer.0, self.pointer.1)) else { return };
                if down {
                    self.shared.touched.set(Some((v.0.delegate.id.get(), Instant::now())));
                    let ui = v.0.delegate.is_ui();
                    // Ein Klick neben ein offenes Menü schließt es nur.
                    if !ui && self.dismiss() {
                        return;
                    }
                    // Eine Liste der Seite schließt sich, wenn diese den Fokus verliert.
                    let menu = ui && inside_any(&self.floats, self.pointer) && self.shared.controls.borrow().iter().any(|c| is_menu(&c.2));
                    if !menu {
                        self.focus(ui);
                    }
                    self.held = Some(v.clone());
                }
                let action = if down { MouseButtonAction::Down } else { MouseButtonAction::Up };
                let event = InputEvent::MouseButton(MouseButtonEvent::new(action, button, self.point(&v)));
                self.mouse(&v, event);
                if !down {
                    self.held = None;
                    self.moved();
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let Some(v) = self.at(self.pointer.0, self.pointer.1) else { return };
                if !v.0.delegate.is_ui() {
                    self.dismiss();
                    if self.mods.control_key() {
                        let up = matches!(delta, MouseScrollDelta::LineDelta(_, y) if *y > 0.0);
                        return self.shared.send(Event::Key(if up { "zoom_in" } else { "zoom_out" }));
                    }
                }
                let (x, y) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => (*x as f64 * 100.0 * self.scale as f64, *y as f64 * 100.0 * self.scale as f64),
                    MouseScrollDelta::PixelDelta(p) => (p.x, p.y),
                    _ => return,
                };
                let delta = WheelDelta { x, y, z: 0.0, mode: WheelMode::DeltaPixel };
                v.0.web.notify_input_event(InputEvent::Wheel(WheelEvent::new(delta, self.point(&v), keys::modifiers(self.mods))));
            }
            WindowEvent::KeyboardInput { event, .. } => self.key(event),
            WindowEvent::Focused(on) => {
                if *on {
                    self.focus(self.focus_ui);
                } else {
                    self.mods = ModifiersState::default();
                    for v in self.ui.iter().chain(&self.page) {
                        v.0.focused.set(false);
                        v.0.web.set_focused(false);
                    }
                }
            }
            _ => {}
        }
        let cursor = self.shared.cursor.get();
        if cursor != self.shown_cursor {
            self.shown_cursor = cursor;
            window.set_cursor_visible(cursor != Cursor::None);
            window.set_cursor_icon(keys::cursor(cursor));
        }
    }

    fn key(&mut self, event: &tao::event::KeyEvent) {
        let down = event.state == ElementState::Pressed;
        let target = if self.focus_ui { &self.ui } else { &self.page };
        let Some(v) = target.clone() else { return };
        if down {
            self.shared.touched.set(Some((v.0.delegate.id.get(), Instant::now())));
            // Die Oberfläche wertet ihre Kürzel selbst aus (`keymap` in ui/app.js).
            if !self.focus_ui {
                if event.logical_key == tao::keyboard::Key::Escape && self.dismiss() {
                    return;
                }
                if let Some(action) = keys::shortcut(event, self.mods) {
                    return self.shared.send(Event::Key(action));
                }
            }
            if let Some(action) = keys::clipboard(event, self.mods) {
                v.0.web.notify_input_event(InputEvent::EditingAction(action));
                return;
            }
        }
        if let Some(e) = keys::keyboard(event, self.mods) {
            v.0.web.notify_input_event(InputEvent::Keyboard(KeyboardEvent::new(e)));
        }
    }

    // --- Auswahllisten, Menüs, Dialoge ---------------------------------------------------------

    /// Schließt offene Listen und Menüs der Seite; Dialoge verlangen eine Antwort.
    fn dismiss(&self) -> bool {
        let mut controls = self.shared.controls.borrow_mut();
        let before = controls.len();
        let (gone, kept): (Vec<_>, Vec<_>) = controls
            .drain(..)
            .partition(|c| is_menu(&c.2));
        *controls = kept;
        gone.iter().for_each(|c| self.shared.emit("control_hide", json!(c.0)));
        controls.len() != before
    }

    /// Antwort des Nutzers aus der Oberfläche; `Null` bricht ab.
    pub fn answer(&self, key: u64, value: &Value) {
        log(|| format!("Antwort {key} {value}"));
        let mut controls = self.shared.controls.borrow_mut();
        let Some(i) = controls.iter().position(|c| c.0 == key) else { return };
        let (_, _, control) = controls.remove(i);
        drop(controls);
        match control {
            EmbedderControl::SelectElement(mut s) => {
                if let Ok(ids) = serde_json::from_value::<Vec<usize>>(value.clone()) {
                    s.select(ids);
                }
                s.submit();
            }
            EmbedderControl::ContextMenu(m) => {
                let action = value.as_u64().and_then(|i| match m.items().get(i as usize) {
                    Some(ContextMenuItem::Item { action, .. }) => Some(*action),
                    _ => None,
                });
                match (action, m.element_info().link_url.clone(), m.element_info().image_url.clone()) {
                    (Some(ContextMenuAction::OpenLinkInNewWebView), Some(url), _) => {
                        m.dismiss();
                        self.shared.send(Event::OpenTab(url.into()));
                    }
                    (Some(ContextMenuAction::OpenImageInNewView), _, Some(url)) => {
                        m.dismiss();
                        self.shared.send(Event::OpenTab(url.into()));
                    }
                    (Some(action), ..) => m.select(action),
                    _ => m.dismiss(),
                }
            }
            EmbedderControl::SimpleDialog(SimpleDialog::Prompt(mut p)) => match value.as_str() {
                Some(text) => {
                    p.set_current_value(text);
                    p.confirm();
                }
                None => p.dismiss(),
            },
            EmbedderControl::SimpleDialog(d) => {
                if value.is_null() {
                    d.dismiss();
                } else {
                    d.confirm();
                }
            }
            EmbedderControl::ColorPicker(mut c) => {
                let hex = value.as_str().and_then(|v| u32::from_str_radix(v.trim_start_matches('#'), 16).ok());
                if let Some(v) = hex {
                    c.select(Some(RgbColor { red: (v >> 16) as u8, green: (v >> 8) as u8, blue: v as u8 }));
                }
                c.submit();
            }
            _ => {}
        }
    }

    /// Öffnet den Dateidialog neben dem Hauptthread, damit das Fenster weiterläuft.
    pub fn pick_files(&self, key: u64) {
        let controls = self.shared.controls.borrow();
        let Some(EmbedderControl::FilePicker(f)) = controls.iter().find(|c| c.0 == key).map(|c| &c.2) else { return };
        let kinds: Vec<String> = f.filter_patterns().iter().map(|p| p.0.clone()).filter(|p| !p.is_empty()).collect();
        let (folder, many, proxy) = (f.select_directory(), f.allow_select_multiple(), self.shared.proxy.clone());
        std::thread::spawn(move || {
            let _ = proxy.send_event(Event::Files(key, pick_files(&kinds, folder, many)));
        });
    }

    pub fn files(&self, key: u64, paths: &[PathBuf]) {
        let mut controls = self.shared.controls.borrow_mut();
        let Some(i) = controls.iter().position(|c| c.0 == key) else { return };
        let (_, _, control) = controls.remove(i);
        drop(controls);
        if let EmbedderControl::FilePicker(mut f) = control {
            if paths.is_empty() {
                f.dismiss();
            } else {
                f.select(paths);
                f.submit();
            }
        }
    }

    pub fn clear_data(&self) {
        let data = self.servo.site_data_manager();
        data.clear_cookies(None);
        let all = StorageType::all();
        let sites: Vec<_> = data.site_data(all).iter().map(|s| s.name()).collect();
        data.clear_site_data(&sites.iter().map(String::as_str).collect::<Vec<_>>(), all);
        self.servo.network_manager().clear_cache();
    }
}

fn url_decode(s: &str) -> String {
    let (bytes, mut out, mut i) = (s.as_bytes(), Vec::new(), 0);
    while i < bytes.len() {
        let hex = bytes.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        let (byte, step) = hex.filter(|_| bytes[i] == b'%').map_or((bytes[i], 1), |v| (v, 3));
        out.push(byte);
        i += step;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(windows)]
fn pick_files(kinds: &[String], folder: bool, many: bool) -> Vec<PathBuf> {
    let mut dialog = rfd::FileDialog::new();
    if !kinds.is_empty() {
        dialog = dialog.add_filter("Passende Dateien", kinds).add_filter("Alle Dateien", &["*"]);
    }
    match (folder, many) {
        (true, _) => dialog.pick_folder().into_iter().collect(),
        (_, true) => dialog.pick_files().unwrap_or_default(),
        _ => dialog.pick_file().into_iter().collect(),
    }
}

#[cfg(not(windows))]
fn pick_files(_: &[String], _: bool, _: bool) -> Vec<PathBuf> {
    std::env::var_os("OXIDE_IMPORT_FILE").map(PathBuf::from).into_iter().collect()
}

/// Eine Webview auf dem Weg durch die Ereignisschlange. Sie verlässt dabei nie den Hauptthread.
pub struct Handle(pub WebView);
// SAFETY: Erzeugt in `Engine::spin` und entnommen in `App::handle`, beides auf dem Hauptthread;
// die Schlange von tao leert ebenfalls nur er.
unsafe impl Send for Handle {}
