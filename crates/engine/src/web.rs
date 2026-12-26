//! Die Brücke zwischen Skripten und Seite: wenige Grundbefehle, aus denen `web.js` die üblichen Schnittstellen baut.

use crate::css::Selector;
use crate::dom::{Dom, Id, Kind as Knot, ROOT};
use crate::font::Fonts;
use crate::html;
use crate::js::vm::{Kind, Ref, Res, Slot, Val, Vm};
use crate::page::Need;
use crate::style::{Align, Display, Line, LineHeight, Move, Overflow, Position, Style};
use crate::url::Url;
use crate::value::{Color, Len};
use std::collections::HashSet;
use std::rc::Rc;
use std::time::Instant;

#[derive(Clone, Debug, Default)]
pub struct Request {
    pub id: u32,
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// `document`, `script`, `stylesheet`, `image`, `font` oder `xhr`
    pub kind: &'static str,
    pub referrer: String,
    /// `cors`, `no-cors` oder `same-origin`
    pub mode: String,
    /// `omit`, `same-origin` oder `include`
    pub credentials: String,
    /// Vorabfrage, ob der andere Rechner die Anfrage erlaubt
    pub ask_first: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Response {
    pub status: u16,
    /// Endgültige Adresse nach allen Weiterleitungen
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub error: Option<String>,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|h| h.0.eq_ignore_ascii_case(name)).map(|h| h.1.as_str())
    }

    /// Der Text in der Zeichenkodierung, die der Server oder die Seite nennt
    pub fn text(&self) -> String {
        text(&self.body, self.header("content-type").unwrap_or(""))
    }
}

/// Entschlüsselt Bytes zu Text. Ohne Angabe gilt UTF-8, bei Fehlern Latin-1.
pub fn text(body: &[u8], kind: &str) -> String {
    if let Some(b) = body.strip_prefix(&[0xef, 0xbb, 0xbf]) {
        return String::from_utf8_lossy(b).into_owned();
    }
    if body.starts_with(&[0xff, 0xfe]) || body.starts_with(&[0xfe, 0xff]) {
        let big = body[0] == 0xfe;
        let u: Vec<u16> = body[2..].chunks_exact(2).map(|c| if big { u16::from_be_bytes([c[0], c[1]]) } else { u16::from_le_bytes([c[0], c[1]]) }).collect();
        return String::from_utf16_lossy(&u);
    }
    let named = |s: &str| s.to_ascii_lowercase().split("charset=").nth(1).map(|c| c.trim_matches(['"', '\'', ' ']).chars().take_while(|c| c.is_ascii_alphanumeric() || "-_".contains(*c)).collect::<String>());
    let set = named(kind).or_else(|| if kind.contains("html") { named(&String::from_utf8_lossy(&body[..body.len().min(2048)])) } else { None });
    let latin = matches!(set.as_deref(), Some("iso-8859-1" | "windows-1252" | "latin1" | "iso-8859-15" | "us-ascii"));
    match std::str::from_utf8(body) {
        Ok(s) if !latin || body.is_ascii() => s.into(),
        Err(_) if set.as_deref() == Some("utf-8") => String::from_utf8_lossy(body).into_owned(),
        _ => {
            const HIGH: &str = "€\u{81}‚ƒ„…†‡ˆ‰Š‹Œ\u{8d}Ž\u{8f}\u{90}‘’“”•–—˜™š›œ\u{9d}žŸ";
            let high: Vec<char> = HIGH.chars().collect();
            body.iter().map(|b| if (0x80..0xa0).contains(b) { high[*b as usize - 0x80] } else { char::from(*b) }).collect()
        }
    }
}

/// Wünsche der Seite an den Browser
#[derive(Clone, Debug)]
pub enum Ask {
    Fetch(Request),
    Abort(u32),
    Go { url: String, method: String, body: Vec<u8>, kind: String, replace: bool, new_tab: bool },
    /// Neue Adresse ohne Laden (`history.pushState`)
    Address { url: String, state: String, replace: bool },
    Move(i32),
    Reload,
    Close,
    Copy(String),
    Download { url: String, name: String },
    /// Meldung an den Menschen
    Say(String),
    /// Nachricht einer eingebauten Seite an die Oberfläche
    Call { id: u32, method: String, args: String },
}

/// Was der Browser sofort beantworten kann
pub trait Host {
    fn cookies(&mut self, _url: &str) -> String {
        String::new()
    }
    fn set_cookie(&mut self, _url: &str, _line: &str) {}
    /// Speicher, der mit dem Tab endet
    fn session(&mut self, _origin: &str, _change: Option<(Option<&str>, Option<&str>)>) -> Vec<(String, String)> {
        Vec::new()
    }
    /// Dauerhafter Speicher einer Seite
    fn load(&mut self, _origin: &str) -> Vec<(String, String)> {
        Vec::new()
    }
    fn save(&mut self, _origin: &str, _key: Option<&str>, _value: Option<&str>) {}
    fn random(&mut self, out: &mut [u8]) {
        out.fill(4);
    }
    fn agent(&self) -> String {
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36 Oxide/1.0".into()
    }
}

pub struct NoHost;
impl Host for NoHost {}

pub struct Timer {
    pub id: u32,
    pub due: f64,
    pub every: Option<f64>,
}

/// Einfügemarke und Auswahl in einem Feld, in 16-Bit-Einheiten
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Caret {
    pub node: Id,
    pub from: usize,
    pub to: usize,
}

pub struct Web {
    pub url: Url,
    pub fonts: Rc<Fonts>,
    pub host: Box<dyn Host>,
    pub asks: Vec<Ask>,
    pub needs: Vec<Need>,
    pub timers: Vec<Timer>,
    pub frames: bool,
    /// Neu eingefügte Skripte, die noch laufen müssen
    pub scripts: Vec<Id>,
    pub started: HashSet<Id>,
    /// Bilder, deren Adresse ein Skript gesetzt hat
    pub images: Vec<Id>,
    /// Offene `import()`: Name, Ausgangsadresse, Versprechen
    pub imports: Vec<(String, String, Ref)>,
    pub caret: Option<Caret>,
    pub ready: &'static str,
    pub referrer: String,
    /// Aktuell laufendes Skript, für `document.currentScript` und `document.write`
    pub script: Option<Id>,
    pub selection: String,
    pub next: u32,
    pub born: Instant,
    /// Scrollen, das Skripte verlangt haben
    pub moved: bool,
    /// Wann zuletzt geklickt oder getippt wurde; ohne das darf nichts aufspringen.
    pub touched: Option<Instant>,
    /// Neu gerechnet, aber noch nicht gezeichnet; auch ein Skript kann das auslösen, indem es etwas ausmisst.
    pub renewed: bool,
    /// Länge des Verlaufs
    pub depth: usize,
}

impl Web {
    pub fn new(url: Url, fonts: Rc<Fonts>, host: Box<dyn Host>) -> Web {
        Web { url, fonts, host, asks: Vec::new(), needs: Vec::new(), timers: Vec::new(), frames: false, scripts: Vec::new(), started: HashSet::new(), images: Vec::new(), imports: Vec::new(), caret: None, ready: "loading", referrer: String::new(), script: None, selection: String::new(), next: 1, born: Instant::now(), moved: false, touched: None, renewed: false, depth: 1 }
    }

    pub fn now(&self) -> f64 {
        self.born.elapsed().as_secs_f64() * 1000.0
    }

    pub fn id(&mut self) -> u32 {
        self.next += 1;
        self.next
    }
}

pub fn node(vm: &Vm, v: &Val) -> Option<Id> {
    if let Kind::Node(id) = vm.o(v.obj()?).kind { Some(id) } else { None }
}

fn need(vm: &mut Vm, v: &Val) -> Res<Id> {
    match node(vm, v) {
        Some(id) => Ok(id),
        None => vm.type_error("parameter is not of type 'Node'"),
    }
}

fn list(vm: &mut Vm, ids: Vec<Id>) -> Res {
    let l = ids.into_iter().map(|i| vm.wrap(i)).collect::<Res<Vec<_>>>()?;
    Ok(vm.array(l))
}

fn maybe(vm: &mut Vm, id: Option<Id>) -> Res {
    id.map_or(Ok(Val::Null), |i| vm.wrap(i))
}

fn numbers(vm: &mut Vm, l: &[f32]) -> Val {
    vm.array(l.iter().map(|n| Val::Num(f64::from(*n))).collect())
}

fn strings(vm: &mut Vm, l: Vec<String>) -> Val {
    let l = l.into_iter().map(Val::from).collect();
    vm.array(l)
}

/// Sorgt dafür, dass Maße zum jetzigen Stand der Seite passen.
pub fn flush(vm: &mut Vm) {
    if !vm.page.is_fresh() {
        vm.page.motion.now = vm.web.now();
        let fonts = vm.web.fonts.clone();
        let more = vm.page.update(&fonts);
        vm.web.needs.extend(more);
        vm.web.renewed = true;
    }
}

fn selectors(vm: &mut Vm, s: &str) -> Res<Vec<Selector>> {
    if let Some(l) = vm.selectors.get(s) {
        return Ok(l.clone());
    }
    let l = Selector::list(s);
    if l.is_empty() || l.iter().any(Selector::is_unknown) {
        return Err(vm.error("SyntaxError", &format!("'{s}' is not a valid selector")));
    }
    if vm.selectors.len() > 2000 {
        vm.selectors.clear();
    }
    vm.selectors.insert(s.into(), l.clone());
    Ok(l)
}

/// Neu ins Dokument geratene Skripte vormerken
fn inserted(vm: &mut Vm, id: Id) {
    if !vm.page.dom.connected(id) {
        return;
    }
    let dom = &vm.page.dom;
    let new: Vec<Id> = std::iter::once(id).chain(dom.descendants(id)).filter(|n| dom.tag(*n) == "script" && !vm.web.started.contains(n) && (dom.attr(*n, "src").is_some() || !dom.text(*n).is_empty())).collect();
    for n in new {
        vm.web.started.insert(n);
        vm.web.scripts.push(n);
    }
}

/// Eingebettete Skripte laufen sofort beim Einfügen, noch bevor es weitergeht.
fn run_inline(vm: &mut Vm) {
    let dom = &vm.page.dom;
    let l: Vec<Id> = vm.web.scripts.iter().copied().filter(|s| dom.attr(*s, "src").is_none() && script_kind(dom, *s) == Some(false)).collect();
    vm.web.scripts.retain(|s| !l.contains(s));
    for s in l {
        let text = vm.page.dom.text(s);
        run(vm, Some(s), &text);
    }
}

/// `Some(true)` für Module, `Some(false)` für gewöhnliche Skripte, `None` für alles andere
pub fn script_kind(dom: &Dom, id: Id) -> Option<bool> {
    let t = dom.attr(id, "type").unwrap_or("").trim().to_ascii_lowercase();
    match t.as_str() {
        "module" => Some(true),
        "" | "text/javascript" | "application/javascript" | "text/ecmascript" | "application/ecmascript" | "application/x-javascript" | "text/x-javascript" | "text/jscript" => (dom.attr(id, "nomodule").is_none()).then_some(false),
        _ => None,
    }
}

/// Führt ein Skript der Seite aus und hält seine Fehler fest.
pub fn run(vm: &mut Vm, id: Option<Id>, text: &str) {
    let old = std::mem::replace(&mut vm.web.script, id);
    if let Err(e) = vm.eval(text) {
        fault(vm, &e);
    }
    vm.web.script = old;
}

pub fn fault(vm: &mut Vm, e: &Val) {
    match vm.roots.get("fault").cloned() {
        Some(f) => drop(vm.call(&f, &Val::Undef, &[e.clone()])),
        None => vm.report(e),
    }
}

fn parsed(vm: &mut Vm, html: &str, into: Id) {
    let f = html::fragment(html);
    let first = vm.page.dom.len();
    vm.page.dom.adopt(&f, ROOT, into);
    // Skripte aus eingesetztem Text laufen nicht.
    for n in first..vm.page.dom.len() {
        if vm.page.dom.tag(n) == "script" {
            vm.web.started.insert(n);
        }
    }
    vm.page.dom.seal(into);
}

fn len(l: &Len) -> String {
    match l {
        Len::Auto => "auto".into(),
        Len::Of(px, 0.0) => format!("{}px", short(*px)),
        Len::Of(0.0, p) => format!("{}%", short(p * 100.0)),
        l => format!("{l:?}"),
    }
}

fn short(n: f32) -> String {
    let n = (n * 1000.0).round() / 1000.0;
    format!("{}", if n == 0.0 { 0.0 } else { n })
}

pub fn color(c: Color) -> String {
    if c.3 == 255 { format!("rgb({}, {}, {})", c.0, c.1, c.2) } else { format!("rgba({}, {}, {}, {})", c.0, c.1, c.2, short(f32::from(c.3) / 255.0)) }
}

fn align(a: Align) -> &'static str {
    match a {
        Align::Start => "start",
        Align::End => "end",
        Align::Center => "center",
        Align::Stretch => "stretch",
        Align::Baseline => "baseline",
        Align::Between => "space-between",
        Align::Around => "space-around",
        Align::Evenly => "space-evenly",
        _ => "normal",
    }
}

/// Ein fertiger Wert als Text, für `getComputedStyle`
fn computed(s: &Style, name: &str, area: Option<(f32, f32)>) -> String {
    let side = |p: &str| ["top", "right", "bottom", "left"].iter().position(|x| name.starts_with(p) && name[p.len()..].starts_with(x));
    let over = |o: Overflow| match o { Overflow::Visible => "visible", Overflow::Hidden => "hidden", Overflow::Scroll => "auto" };
    let line = |l: Line| format!("{l:?}").to_lowercase();
    if name.starts_with("--") {
        return s.vars.get(name).map(|v| v.trim().to_string()).unwrap_or_default();
    }
    match name {
        "display" => match s.display {
            Display::None => "none", Display::Inline => "inline", Display::InlineBlock => "inline-block", Display::Flex => "flex", Display::InlineFlex => "inline-flex", Display::Grid => "grid", Display::InlineGrid => "inline-grid",
            Display::Contents => "contents", Display::ListItem => "list-item", Display::Table => "table", Display::InlineTable => "inline-table", Display::Row => "table-row", Display::Cell => "table-cell", Display::Rows => "table-row-group", Display::Caption => "table-caption", _ => "block",
        }.into(),
        "position" => match s.position { Position::Static => "static", Position::Relative => "relative", Position::Absolute => "absolute", Position::Fixed => "fixed", Position::Sticky => "sticky" }.into(),
        "color" => color(s.color),
        "background-color" => color(s.background),
        "background-image" => if s.images.is_empty() { "none".into() } else { s.images.iter().map(|i| if let crate::style::Image::Url(u) = i { format!("url(\"{u}\")") } else { "linear-gradient()".into() }).collect::<Vec<_>>().join(", ") },
        "font-size" => format!("{}px", short(s.font_size)),
        "font-weight" => s.font_weight.to_string(),
        "font-style" => if s.italic { "italic" } else { "normal" }.into(),
        "font-family" => s.font_family.join(", "),
        "line-height" => match s.line_height { LineHeight::Normal => "normal".into(), LineHeight::Times(t) => format!("{}px", short(t * s.font_size)), LineHeight::Px(p) => format!("{}px", short(p)) },
        "letter-spacing" => if s.letter_spacing == 0.0 { "normal".into() } else { format!("{}px", short(s.letter_spacing)) },
        "text-align" => align(s.text_align).into(),
        "text-transform" => s.text_transform.into(),
        "white-space" => match (s.wrap, s.keep_space, s.keep_lines) { (true, false, false) => "normal", (false, false, _) => "nowrap", (false, true, _) => "pre", (true, true, _) => "pre-wrap", _ => "pre-line" }.into(),
        "visibility" => if s.visible { "visible" } else { "hidden" }.into(),
        "opacity" => short(s.opacity),
        "cursor" => s.cursor.to_string(),
        "pointer-events" => if s.pointer_events { "auto" } else { "none" }.into(),
        "z-index" => s.z_index.map_or("auto".into(), |z| z.to_string()),
        "overflow" | "overflow-x" => over(s.overflow_x).into(),
        "overflow-y" => over(s.overflow_y).into(),
        "box-sizing" => if s.border_box { "border-box" } else { "content-box" }.into(),
        "float" => format!("{:?}", s.float).to_lowercase(),
        "clear" => format!("{:?}", s.clear).to_lowercase(),
        "width" => area.map_or_else(|| len(&s.width), |a| format!("{}px", short(a.0))),
        "height" => area.map_or_else(|| len(&s.height), |a| format!("{}px", short(a.1))),
        "min-width" => len(&s.min_width),
        "min-height" => len(&s.min_height),
        "max-width" => if s.max_width.is_auto() { "none".into() } else { len(&s.max_width) },
        "max-height" => if s.max_height.is_auto() { "none".into() } else { len(&s.max_height) },
        "top" => len(&s.inset[0]),
        "right" => len(&s.inset[1]),
        "bottom" => len(&s.inset[2]),
        "left" => len(&s.inset[3]),
        "flex-direction" => match (s.column, s.reverse) { (false, false) => "row", (false, true) => "row-reverse", (true, false) => "column", _ => "column-reverse" }.into(),
        "flex-wrap" => if s.flex_wrap { "wrap" } else { "nowrap" }.into(),
        "flex-grow" => short(s.grow),
        "flex-shrink" => short(s.shrink),
        "flex-basis" => len(&s.basis),
        "order" => s.order.to_string(),
        "align-items" => align(s.align_items).into(),
        "align-self" => align(s.align_self).into(),
        "justify-content" => align(s.justify_content).into(),
        "row-gap" | "gap" => len(&s.row_gap),
        "column-gap" => len(&s.column_gap),
        "transform" => if !s.is_moved() { "none".into() } else {
            let (w, h) = area.unwrap_or((0.0, 0.0));
            let m = s.moves().fold(crate::raster::Matrix::ID, |m, t| m.then(&match t {
                Move::Translate(x, y) => crate::raster::Matrix::shift(x.resolve(w), y.resolve(h)),
                Move::Scale(x, y) => crate::raster::Matrix::scale(*x, *y),
                Move::Rotate(a) => crate::raster::Matrix::turn(*a),
                Move::Skew(x, y) => crate::raster::Matrix([1.0, y.to_radians().tan(), x.to_radians().tan(), 1.0, 0.0, 0.0]),
                Move::Matrix(m) => crate::raster::Matrix(*m),
            }));
            format!("matrix({})", m.0.iter().map(|n| short(*n)).collect::<Vec<_>>().join(", "))
        },
        "border-top-left-radius" | "border-radius" => len(&s.radius[0]),
        n if n.starts_with("transition-") || n.starts_with("animation-") => {
            let t = if n.starts_with('t') { &s.transition } else { &s.animation };
            let secs = |l: &[f32]| if l.is_empty() { "0s".to_string() } else { l.iter().map(|n| format!("{}s", short(*n))).collect::<Vec<_>>().join(", ") };
            let Some(t) = t else {
                return match n {
                    "transition-property" => "all",
                    "animation-name" | "animation-fill-mode" => "none",
                    "animation-iteration-count" => "1",
                    "animation-direction" => "normal",
                    "animation-play-state" => "running",
                    n if n.ends_with("timing-function") => "ease",
                    _ => "0s",
                }.into();
            };
            match n.split_once('-').map_or("", |n| n.1) {
                "property" | "name" => t.names.join(", "),
                "duration" => secs(&t.dur),
                "delay" => secs(&t.delay),
                "iteration-count" => t.count.first().map_or("1".into(), |n| if n.is_finite() { short(*n) } else { "infinite".into() }),
                "play-state" => if t.paused.first() == Some(&true) { "paused".into() } else { "running".into() },
                "timing-function" => "ease".into(),
                _ => "none".into(),
            }
        }
        "direction" => "ltr".into(),
        "content" => "normal".into(),
        "filter" | "box-shadow" | "text-decoration" | "mask-image" | "backdrop-filter" | "perspective" | "will-change" | "contain" | "list-style-type" => "none".into(),
        _ => {
            if let Some(i) = side("margin-") {
                return len(&s.margin[i]);
            }
            if let Some(i) = side("padding-") {
                return len(&s.padding[i]);
            }
            if let Some(i) = side("border-") {
                return if name.ends_with("width") { format!("{}px", short(s.border(i))) } else if name.ends_with("style") { line(s.border_style[i]) } else { color(s.border_color[i].unwrap_or(s.color)) };
            }
            String::new()
        }
    }
}

pub fn bytes(vm: &Vm, v: &Val) -> Option<Vec<u8>> {
    match &vm.o(v.obj()?).kind {
        Kind::Buffer(b) => Some(b.clone()),
        Kind::Typed { buf, sort, at, len } => match &vm.o(*buf).kind {
            Kind::Buffer(b) => b.get(*at..at + len * sort.size()).map(<[u8]>::to_vec),
            _ => None,
        },
        _ => None,
    }
}

fn body(vm: &mut Vm, v: &Val) -> Res<Vec<u8>> {
    match bytes(vm, v) {
        Some(b) => Ok(b),
        None if v.is_nullish() => Ok(Vec::new()),
        None => Ok(vm.string(v)?.into_bytes()),
    }
}

pub fn buffer(vm: &mut Vm, b: Vec<u8>) -> Val {
    vm.alloc(vm.protos.buffer, Kind::Buffer(b)).into()
}

fn link(vm: &Vm, id: Id, back: bool) -> Option<Id> {
    let list = &vm.page.dom.node(vm.page.dom.node(id).parent?).children;
    let i = list.iter().position(|c| *c == id)?;
    if back { i.checked_sub(1).map(|i| list[i]) } else { list.get(i + 1).copied() }
}

/// Richtet alle Webschnittstellen ein.
#[allow(clippy::too_many_lines)]
pub fn setup(vm: &mut Vm) {
    let d = vm.object();
    macro_rules! def {
        ($name:literal, $f:expr) => {
            vm.method(d, $name, 0, $f)
        };
    }
    // --- Baum ---
    def!("type", |vm, a| Ok(node(vm, &a[0]).map_or(0usize, |id| match vm.page.dom.node(id).kind {
        Knot::Element { .. } => 1,
        Knot::Text(_) => 3,
        Knot::Comment(_) => 8,
        Knot::Document if id == ROOT => 9,
        Knot::Document => 11,
    }).into()));
    def!("root", |vm, _| vm.wrap(ROOT));
    def!("tag", |vm, a| Ok(node(vm, &a[0]).map_or("", |id| vm.page.dom.tag(id)).into()));
    def!("data", |vm, a| Ok(node(vm, &a[0]).map_or(Val::Null, |id| match &vm.page.dom.node(id).kind {
        Knot::Text(t) | Knot::Comment(t) => t.as_str().into(),
        _ => Val::Null,
    })));
    def!("setData", |vm, a| {
        let (id, t) = (need(vm, &a[0])?, vm.string(&a[1])?);
        vm.page.dom.set_text(id, &t);
        Ok(Val::Undef)
    });
    def!("parent", |vm, a| { let p = node(vm, &a[0]).and_then(|id| vm.page.dom.node(id).parent); maybe(vm, p) });
    def!("kids", |vm, a| { let l = node(vm, &a[0]).map_or(Vec::new(), |id| vm.page.dom.node(id).children.clone()); list(vm, l) });
    def!("elements", |vm, a| {
        let l = node(vm, &a[0]).map_or(Vec::new(), |id| vm.page.dom.node(id).children.iter().copied().filter(|c| vm.page.dom.is_element(*c)).collect());
        list(vm, l)
    });
    def!("first", |vm, a| { let n = node(vm, &a[0]).and_then(|id| vm.page.dom.node(id).children.first().copied()); maybe(vm, n) });
    def!("last", |vm, a| { let n = node(vm, &a[0]).and_then(|id| vm.page.dom.node(id).children.last().copied()); maybe(vm, n) });
    def!("next", |vm, a| { let n = node(vm, &a[0]).and_then(|id| link(vm, id, false)); maybe(vm, n) });
    def!("prev", |vm, a| { let n = node(vm, &a[0]).and_then(|id| link(vm, id, true)); maybe(vm, n) });
    def!("nextEl", |vm, a| {
        let mut n = node(vm, &a[0]);
        while let Some(x) = n.and_then(|id| link(vm, id, Vm::truthy(&a[1]))) {
            if vm.page.dom.is_element(x) {
                return vm.wrap(x);
            }
            n = Some(x);
        }
        Ok(Val::Null)
    });
    def!("contains", |vm, a| Ok(match (node(vm, &a[0]), node(vm, &a[1])) {
        (Some(x), Some(y)) => x == y || vm.page.dom.ancestors(y).any(|n| n == x),
        _ => false,
    }.into()));
    def!("connected", |vm, a| Ok(node(vm, &a[0]).is_some_and(|id| vm.page.dom.connected(id)).into()));
    // Reihenfolge zweier Knoten im Dokument: -1, 0, 1
    def!("order", |vm, a| {
        let (x, y) = (need(vm, &a[0])?, need(vm, &a[1])?);
        let dom = &vm.page.dom;
        let path = |n: Id| {
            let mut p: Vec<Id> = std::iter::once(n).chain(dom.ancestors(n)).collect();
            p.reverse();
            p
        };
        let (p, q) = (path(x), path(y));
        let i = p.iter().zip(&q).take_while(|(a, b)| a == b).count();
        Ok(Val::Num(match (p.get(i), q.get(i)) {
            _ if i == 0 => -1.0,
            (None, None) => 0.0,
            (None, _) => -1.0,
            (_, None) => 1.0,
            (Some(a), Some(b)) => {
                let kids = &dom.node(p[i - 1]).children;
                if kids.iter().position(|c| c == a) < kids.iter().position(|c| c == b) { -1.0 } else { 1.0 }
            }
        }))
    });
    def!("insert", |vm, a| {
        let (p, c) = (need(vm, &a[0])?, need(vm, &a[1])?);
        let before = node(vm, &a[2]);
        if p == c || vm.page.dom.ancestors(p).any(|x| x == c) {
            return Err(vm.error("HierarchyRequestError", "The new child element contains the parent."));
        }
        vm.page.dom.insert(p, c, before);
        inserted(vm, c);
        run_inline(vm);
        Ok(Val::Undef)
    });
    def!("remove", |vm, a| {
        let id = need(vm, &a[0])?;
        vm.page.dom.detach(id);
        Ok(Val::Undef)
    });
    def!("create", |vm, a| { let t = vm.string(&a[0])?; let id = vm.page.dom.element(&t); if t == "template" { vm.page.dom.seal(id) } vm.wrap(id) });
    def!("text", |vm, a| { let t = vm.string(&a[0])?; let id = vm.page.dom.text_node(&t); vm.wrap(id) });
    def!("comment", |vm, a| { let t = vm.string(&a[0])?; let id = vm.page.dom.create(Knot::Comment(t)); vm.wrap(id) });
    def!("fragment", |vm, _| { let id = vm.page.dom.create(Knot::Document); vm.wrap(id) });
    def!("content", |vm, a| {
        let id = need(vm, &a[0])?;
        vm.page.dom.seal(id);
        let c = vm.page.dom.content(id);
        maybe(vm, c)
    });
    def!("copy", |vm, a| {
        let id = need(vm, &a[0])?;
        let c = vm.page.dom.copy(id, Vm::truthy(&a[1]));
        vm.wrap(c)
    });
    def!("attr", |vm, a| {
        let Val::Str(k) = &a[1] else { return Ok(Val::Null) };
        Ok(node(vm, &a[0]).and_then(|id| vm.page.dom.attr(id, k)).map_or(Val::Null, Into::into))
    });
    def!("setAttr", |vm, a| {
        let (id, k, v) = (need(vm, &a[0])?, vm.string(&a[1])?, vm.string(&a[2])?);
        if vm.page.dom.attr(id, &k) != Some(&v) {
            vm.page.dom.set_attr(id, &k, &v);
            // Ein leeres Skript bekommt seine Adresse oft erst nach dem Einfügen.
            match (k.as_str(), vm.page.dom.tag(id)) {
                ("src", "script") => inserted(vm, id),
                ("src" | "srcset", "img") => vm.web.images.push(id),
                _ => {}
            }
        }
        Ok(Val::Undef)
    });
    def!("delAttr", |vm, a| {
        let (id, k) = (need(vm, &a[0])?, vm.string(&a[1])?);
        if vm.page.dom.attr(id, &k).is_some() {
            vm.page.dom.remove_attr(id, &k);
        }
        Ok(Val::Undef)
    });
    def!("attrs", |vm, a| {
        let id = need(vm, &a[0])?;
        let l = match &vm.page.dom.node(id).kind {
            Knot::Element { attrs, .. } => attrs.iter().filter(|a| !a.0.starts_with('%')).map(|a| a.0.clone()).collect(),
            _ => Vec::new(),
        };
        Ok(strings(vm, l))
    });
    def!("content_text", |vm, a| Ok(node(vm, &a[0]).map_or(Val::Null, |id| vm.page.dom.text(id).into())));
    def!("setText", |vm, a| {
        let (id, t) = (need(vm, &a[0])?, vm.string(&a[1])?);
        vm.page.dom.set_text(id, &t);
        inserted(vm, id);
        Ok(Val::Undef)
    });
    def!("html", |vm, a| {
        let id = need(vm, &a[0])?;
        let mut s = String::new();
        if Vm::truthy(&a[1]) { html::outer(&vm.page.dom, id, &mut s) } else { s = html::serialize(&vm.page.dom, id) }
        Ok(s.into())
    });
    def!("setHtml", |vm, a| {
        let (id, t) = (need(vm, &a[0])?, vm.string(&a[1])?);
        let id = vm.page.dom.content(id).unwrap_or(id);
        vm.page.dom.clear(id);
        if matches!(vm.page.dom.tag(id), "style" | "script" | "textarea" | "title") {
            vm.page.dom.set_text(id, &t);
        } else {
            parsed(vm, &t, id);
        }
        Ok(Val::Undef)
    });
    def!("parse", |vm, a| {
        let t = vm.string(&a[0])?;
        let f = vm.page.dom.create(Knot::Document);
        if Vm::truthy(&a[1]) {
            let doc = html::parse(&t);
            let first = vm.page.dom.len();
            vm.page.dom.adopt(&doc, ROOT, f);
            vm.web.started.extend(first..vm.page.dom.len());
            vm.page.dom.seal(f);
        } else {
            parsed(vm, &t, f);
        }
        vm.wrap(f)
    });
    // Mit `document.write` eingefügte Skripte laufen, anders als bei `innerHTML`.
    def!("revive", |vm, a| {
        let id = need(vm, &a[0])?;
        let l: Vec<Id> = vm.page.dom.descendants(id).collect();
        for n in l {
            vm.web.started.remove(&n);
        }
        Ok(Val::Undef)
    });
    def!("shadow", |vm, a| {
        let (h, r) = (need(vm, &a[0])?, need(vm, &a[1])?);
        vm.page.dom.set_shadow(h, r);
        Ok(Val::Undef)
    });
    // Schattenbaum, den die Seite schon mitgebracht hat, und ob er offen ist
    def!("brought", |vm, a| {
        let h = need(vm, &a[0])?;
        match vm.page.dom.shadow(h) { Some(r) => vm.wrap(r), None => Ok(Val::Null) }
    });
    // Elemente dieser Sorte in allen Schattenbäumen der Seite
    def!("inner", |vm, a| {
        let t = vm.string(&a[0])?;
        let dom = &vm.page.dom;
        let l: Vec<Id> = dom.hosts().into_iter().filter(|h| dom.connected(h.0)).flat_map(|h| dom.descendants(h.1).filter(|n| dom.tag(*n) == t).collect::<Vec<_>>()).collect();
        list(vm, l)
    });
    def!("give", |vm, a| {
        let (n, t) = (vm.to_num(&a[0])? as u32, vm.string(&a[1])?);
        vm.page.give(n, &t);
        Ok(Val::Undef)
    });
    def!("adopt", |vm, a| {
        let r = need(vm, &a[0])?;
        let l = vm.string(&a[1])?;
        vm.page.adopt(r, l.split(',').filter_map(|n| n.parse().ok()).collect());
        Ok(Val::Undef)
    });
    def!("version", |vm, _| Ok(Val::Num(vm.page.dom.version as f64)));
    def!("names", |vm, _| Ok(strings(vm, crate::style::KNOWN.iter().map(|s| s.to_string()).collect())));
    def!("sizes", |vm, _| {
        let e = &vm.page.env;
        let l = [e.width, e.height, 0.0, 0.0, 0.0, 0.0, vm.page.scale];
        Ok(numbers(vm, &l))
    });
    def!("active", |vm, _| Ok(vm.web.touched.is_some_and(|t| t.elapsed().as_secs() < 5).into()));
    def!("defined", |vm, a| {
        let n = vm.string(&a[0])?;
        vm.page.env.known.insert(n);
        vm.page.nudge();
        Ok(Val::Undef)
    });
    def!("depth", |vm, _| Ok(vm.web.depth.into()));
    def!("moved", |vm, a| {
        let s = vm.string(&a[0])?;
        if let Some(u) = Url::parse(&s) {
            vm.page.env.target = u.hash.clone().map(|h| crate::url::unescape(&h));
            vm.web.url = u;
            vm.page.nudge();
        }
        Ok(Val::Undef)
    });
    def!("session", |vm, a| {
        let origin = vm.web.url.origin();
        let change = if a.list.is_empty() { None } else { Some((if a[0].is_nullish() { None } else { Some(vm.string(&a[0])?) }, if a[1].is_nullish() { None } else { Some(vm.string(&a[1])?) })) };
        let l = vm.web.host.session(&origin, change.as_ref().map(|c| (c.0.as_deref(), c.1.as_deref())));
        let l = l.into_iter().map(|(k, v)| strings(vm, vec![k, v])).collect();
        Ok(vm.array(l))
    });
    def!("paint", |vm, a| crate::canvas::call(vm, &a.list));
    // Bilder aus `URL.createObjectURL` gehen direkt an die Seite.
    def!("blob", |vm, a| {
        let u = vm.string(&a[0])?;
        if let Some(b) = bytes(vm, &a[1]) {
            if let Some(p) = crate::page::Picture::read(&b) {
                vm.page.picture(u, Some(p));
            }
        }
        Ok(Val::Undef)
    });
    // --- Suchen ---
    def!("query", |vm, a| {
        let Some(id) = node(vm, &a[0]) else { return Ok(Val::Null) };
        let s = vm.string(&a[1])?;
        let all = Vm::truthy(&a[2]);
        let sel = selectors(vm, s.trim())?;
        vm.page.env.scope = Some(id).filter(|i| *i != ROOT);
        let (dom, env) = (&vm.page.dom, &vm.page.env);
        let mut found = dom.descendants(id).filter(|n| dom.is_element(*n) && sel.iter().any(|s| s.pseudo.is_none() && s.matches(dom, *n, env)));
        let l: Vec<Id> = if all { found.collect() } else { found.next().into_iter().collect() };
        vm.page.env.scope = None;
        if all { list(vm, l) } else { maybe(vm, l.first().copied()) }
    });
    def!("matches", |vm, a| {
        let (id, s) = (need(vm, &a[0])?, vm.string(&a[1])?);
        let sel = selectors(vm, s.trim())?;
        Ok(sel.iter().any(|s| s.pseudo.is_none() && s.matches(&vm.page.dom, id, &vm.page.env)).into())
    });
    def!("byId", |vm, a| { let s = vm.string(&a[0])?; let id = vm.page.dom.by_id(&s); maybe(vm, id) });
    // Alle Nachfahren mit Tag oder Klassen
    def!("byTag", |vm, a| {
        let (id, t) = (need(vm, &a[0])?, vm.string(&a[1])?);
        let l = vm.page.dom.descendants(id).filter(|n| vm.page.dom.is_element(*n) && (t == "*" || vm.page.dom.tag(*n) == t)).collect();
        list(vm, l)
    });
    def!("byClass", |vm, a| {
        let (id, t) = (need(vm, &a[0])?, vm.string(&a[1])?);
        let names: Vec<&str> = t.split_ascii_whitespace().collect();
        let l = vm.page.dom.descendants(id).filter(|n| !names.is_empty() && names.iter().all(|c| vm.page.dom.has_class(*n, c))).collect();
        list(vm, l)
    });
    // --- Maße ---
    def!("rects", |vm, a| {
        let id = need(vm, &a[0])?;
        flush(vm);
        let l: Vec<[f32; 4]> = vm.page.area(id).map_or(Vec::new(), |x| x.rects.iter().map(|r| [r.x0, r.y0, r.w(), r.h()]).collect());
        let l = l.iter().map(|r| numbers(vm, r)).collect();
        Ok(vm.array(l))
    });
    // Lage auf der Seite, Maße, Ränder, Innenabstände, Inhalt
    def!("box", |vm, a| {
        let id = need(vm, &a[0])?;
        flush(vm);
        let Some(x) = vm.page.area(id).cloned() else { return Ok(Val::Null) };
        let r = x.all();
        let (b, p) = (x.border, x.padding);
        Ok(numbers(vm, &[r.x0, r.y0, x.size.0, x.size.1, b[0], b[1], b[2], b[3], p[0], p[1], p[2], p[3], x.reach.0, x.reach.1, r.w(), r.h()]))
    });
    def!("view", |vm, _| {
        flush(vm);
        let (e, s, p) = (&vm.page.env, vm.page.scroll.page, vm.page.page_size());
        let l = [e.width, e.height, s.0, s.1, p.0, p.1, vm.page.scale];
        Ok(numbers(vm, &l))
    });
    def!("scroll", |vm, a| {
        flush(vm);
        let id = need(vm, &a[0])?;
        let (x, y) = (vm.to_num(&a[1])? as f32, vm.to_num(&a[2])? as f32);
        let (x, y) = (if x.is_nan() { 0.0 } else { x }, if y.is_nan() { 0.0 } else { y });
        scroll_to(vm, id, x, y);
        Ok(Val::Undef)
    });
    def!("scrolled", |vm, a| {
        let id = need(vm, &a[0])?;
        let s = if id == ROOT { vm.page.scroll.page } else { vm.page.scroll.inner.get(&id).copied().unwrap_or_default() };
        Ok(numbers(vm, &[s.0, s.1]))
    });
    def!("at", |vm, a| {
        flush(vm);
        let k = vm.page.scale;
        let (x, y) = (vm.to_num(&a[0])? as f32 * k, vm.to_num(&a[1])? as f32 * k);
        let mut hit = vm.page.hit(x, y).map(|h| h.node);
        while let Some(h) = hit.filter(|h| !vm.page.dom.is_element(*h)) {
            hit = vm.page.dom.node(h).parent;
        }
        maybe(vm, hit)
    });
    def!("style", |vm, a| {
        let (id, name) = (need(vm, &a[0])?, vm.string(&a[1])?);
        flush(vm);
        let size = vm.page.area(id).map(|x| if name == "transform" { x.size } else { (x.size.0 - x.border[1] - x.border[3] - x.padding[1] - x.padding[3], x.size.1 - x.border[0] - x.border[2] - x.padding[0] - x.padding[2]) });
        let Some(s) = vm.page.styles.get(&id).cloned() else {
            // Elemente in verborgenen Bereichen haben keine eigenen Werte.
            return Ok(if name == "display" && vm.page.dom.connected(id) { "none" } else { "" }.into());
        };
        let size = size.filter(|_| s.display != Display::Inline).map(|z| if s.border_box { vm.page.area(id).map_or(z, |x| x.size) } else { z });
        Ok(computed(&s, &name, size).into())
    });
    def!("media", |vm, a| { let q = vm.string(&a[0])?.to_ascii_lowercase(); Ok(crate::css::media(&q, &vm.page.env).into()) });
    def!("known", |vm, a| { let n = vm.string(&a[0])?; Ok((n.starts_with("--") || crate::style::KNOWN.contains(&n.as_str())).into()) });
    def!("decls", |vm, a| {
        let s = vm.string(&a[0])?;
        let l = crate::css::declarations(&s).into_iter().map(|d| {
            let l = vec![d.name.into(), d.value.into(), d.important.into()];
            vm.array(l)
        }).collect();
        Ok(vm.array(l))
    });
    // --- Felder ---
    def!("value", |vm, a| Ok(node(vm, &a[0]).map_or(Val::Null, |id| vm.page.dom.value(id).into())));
    def!("checked", |vm, a| Ok(node(vm, &a[0]).is_some_and(|id| vm.page.dom.checked(id)).into()));
    def!("chosen", |vm, a| { let o = node(vm, &a[0]).and_then(|id| vm.page.dom.chosen(id)); maybe(vm, o) });
    def!("focus", |vm, a| {
        vm.page.env.focus = node(vm, &a[0]);
        vm.page.nudge();
        if vm.page.env.focus.is_none() {
            vm.web.caret = None;
        }
        Ok(Val::Undef)
    });
    def!("focused", |vm, _| { let f = vm.page.env.focus; maybe(vm, f) });
    def!("caret", |vm, a| {
        let id = node(vm, &a[0]);
        if a.list.len() > 1 {
            let (x, y) = (vm.to_int(&a[1])?.max(0.0) as usize, vm.to_int(&a[2])?.max(0.0) as usize);
            vm.web.caret = id.map(|node| Caret { node, from: x, to: y });
        }
        Ok(match vm.web.caret.filter(|c| Some(c.node) == id) {
            Some(c) => vm.array(vec![c.from.into(), c.to.into()]),
            None => Val::Null,
        })
    });
    // --- Zeit, Netz und Browser ---
    def!("now", |vm, _| Ok(Val::Num((vm.web.now() * 10.0).round() / 10.0)));
    def!("timer", |vm, a| {
        let ms = vm.to_num(&a[0])?;
        let ms = if ms.is_nan() { 0.0 } else { ms.max(0.0) };
        let id = vm.web.id();
        let due = vm.web.now() + ms;
        vm.web.timers.push(Timer { id, due, every: Vm::truthy(&a[1]).then_some(ms.max(4.0)) });
        Ok(Val::Num(f64::from(id)))
    });
    def!("clear", |vm, a| {
        let id = vm.to_num(&a[0])?;
        vm.web.timers.retain(|t| f64::from(t.id) != id);
        Ok(Val::Undef)
    });
    def!("frame", |vm, _| { vm.web.frames = true; Ok(Val::Undef) });
    def!("fetch", |vm, a| {
        let (method, url) = (vm.string(&a[0])?, vm.string(&a[1])?);
        let mut headers = Vec::new();
        for h in vm.elems(&a[2])? {
            let (k, v) = (vm.at(&h, 0)?, vm.at(&h, 1)?);
            headers.push((vm.string(&k)?, vm.string(&v)?));
        }
        let body = body(vm, &a[3])?;
        let id = vm.web.id();
        let referrer = vm.web.url.base();
        let (mode, credentials) = (vm.string(&a[4])?, vm.string(&a[5])?);
        let plain = matches!(method.as_str(), "GET" | "HEAD" | "POST") && headers.iter().all(|(k, v)| matches!(k.as_str(), "accept" | "accept-language" | "content-language") || (k == "content-type" && ["application/x-www-form-urlencoded", "multipart/form-data", "text/plain"].iter().any(|t| v.starts_with(t))));
        let ask_first = !plain && mode == "cors" && Url::parse(&url).is_some_and(|u| u.origin() != vm.web.url.origin());
        vm.web.asks.push(Ask::Fetch(Request { id, method, url, headers, body, kind: "xhr", referrer, mode, credentials, ask_first }));
        Ok(Val::Num(f64::from(id)))
    });
    def!("abort", |vm, a| { let id = vm.to_num(&a[0])? as u32; vm.web.asks.push(Ask::Abort(id)); Ok(Val::Undef) });
    def!("url", |vm, a| {
        let s = vm.string(&a[0])?;
        let base = if matches!(a[1], Val::Undef) { None } else { let b = vm.string(&a[1])?; Url::parse(&b) };
        let Some(u) = Url::join(base.as_ref(), &s) else { return Ok(Val::Null) };
        let l = vec![u.to_string(), format!("{}:", u.scheme), u.user.clone(), u.password.clone(), u.place(), u.host.clone(), u.port.map_or(String::new(), |p| p.to_string()), u.path.clone(), u.query.as_ref().filter(|q| !q.is_empty()).map_or(String::new(), |q| format!("?{q}")), u.hash.as_ref().filter(|q| !q.is_empty()).map_or(String::new(), |q| format!("#{q}")), u.origin()];
        Ok(strings(vm, l))
    });
    def!("here", |vm, _| Ok(vm.web.url.to_string().into()));
    def!("base", |vm, _| {
        let b = vm.page.dom.find("base").and_then(|b| vm.page.dom.attr(b, "href")).and_then(|h| vm.web.url.resolve(h));
        Ok(b.unwrap_or_else(|| vm.web.url.clone()).to_string().into())
    });
    def!("go", |vm, a| {
        let (url, method) = (vm.string(&a[0])?, if a[1].is_nullish() { "GET".into() } else { vm.string(&a[1])? });
        let body = body(vm, &a[2])?;
        let kind = if a[3].is_nullish() { String::new() } else { vm.string(&a[3])? };
        vm.web.asks.push(Ask::Go { url, method, body, kind, replace: Vm::truthy(&a[4]), new_tab: Vm::truthy(&a[5]) });
        Ok(Val::Undef)
    });
    def!("address", |vm, a| {
        let (url, state) = (vm.string(&a[0])?, vm.string(&a[1])?);
        if let Some(u) = Url::parse(&url) {
            vm.web.url = u;
            vm.page.env.target = vm.web.url.hash.clone().map(|h| crate::url::unescape(&h));
            vm.web.asks.push(Ask::Address { url, state, replace: Vm::truthy(&a[2]) });
        }
        Ok(Val::Undef)
    });
    def!("ask", |vm, a| {
        let (what, x, y) = (vm.string(&a[0])?, vm.string(&a[1])?, vm.string(&a[2])?);
        vm.web.asks.push(match what.as_str() {
            "move" => Ask::Move(x.parse().unwrap_or(0)),
            "reload" => Ask::Reload,
            "close" => Ask::Close,
            "copy" => Ask::Copy(x),
            "download" => Ask::Download { url: x, name: y },
            _ => Ask::Say(x),
        });
        Ok(Val::Undef)
    });
    // Nur die eingebauten Seiten dürfen mit der Oberfläche reden.
    def!("call", |vm, a| {
        if vm.web.url.scheme != "oxide" {
            return vm.type_error("not allowed");
        }
        let (method, args) = (vm.string(&a[0])?, vm.string(&a[1])?);
        let id = vm.web.id();
        vm.web.asks.push(Ask::Call { id, method, args });
        Ok(Val::Num(f64::from(id)))
    });
    // `element.animate()`: Name, Schritte wie in `@keyframes`, Zeiten wie in `animation`
    def!("animate", |vm, a| {
        let id = need(vm, &a[0])?;
        let (name, frames, times) = (vm.string(&a[1])?, vm.string(&a[2])?, vm.string(&a[3])?);
        flush(vm);
        let sheet = crate::css::parse(&format!("@keyframes x{{{frames}}}"));
        let mut t = crate::motion::Timing::default();
        t.set("", &format!("x {times}"), false);
        if let (Some(f), Some(s)) = (sheet.keyframes.get("x"), vm.page.styles.get(&id).cloned()) {
            vm.page.motion.now = vm.web.now();
            vm.page.motion.play(id, &name, f.clone(), t, &s);
            vm.page.nudge();
        }
        Ok(Val::Undef)
    });
    def!("still", |vm, a| {
        let (id, name) = (need(vm, &a[0])?, vm.string(&a[1])?);
        vm.page.motion.stop(id, &name);
        vm.page.nudge();
        Ok(Val::Undef)
    });
    def!("cookie", |vm, a| {
        let url = vm.web.url.to_string();
        if a.list.is_empty() {
            return Ok(vm.web.host.cookies(&url).into());
        }
        let line = vm.string(&a[0])?;
        vm.web.host.set_cookie(&url, &line);
        Ok(Val::Undef)
    });
    def!("stored", |vm, _| {
        let origin = vm.web.url.origin();
        let l = vm.web.host.load(&origin).into_iter().map(|(k, v)| strings(vm, vec![k, v])).collect();
        Ok(vm.array(l))
    });
    def!("store", |vm, a| {
        let origin = vm.web.url.origin();
        let k = if a[0].is_nullish() { None } else { Some(vm.string(&a[0])?) };
        let v = if a[1].is_nullish() { None } else { Some(vm.string(&a[1])?) };
        vm.web.host.save(&origin, k.as_deref(), v.as_deref());
        Ok(Val::Undef)
    });
    def!("random", |vm, a| {
        let n = vm.to_int(&a[0])?.clamp(0.0, 65536.0) as usize;
        let mut b = vec![0; n];
        vm.web.host.random(&mut b);
        Ok(buffer(vm, b))
    });
    def!("agent", |vm, _| Ok(vm.web.host.agent().into()));
    def!("ready", |vm, _| Ok(vm.web.ready.into()));
    def!("referrer", |vm, _| Ok(vm.web.referrer.as_str().into()));
    def!("script", |vm, _| { let s = vm.web.script; maybe(vm, s) });
    def!("selection", |vm, _| Ok(vm.web.selection.as_str().into()));
    def!("picture", |vm, a| {
        let id = need(vm, &a[0])?;
        let s = vm.page.dom.picture(id).and_then(|u| vm.page.images.get(u));
        Ok(match s {
            Some(Some(p)) => { let l = [p.size.0, p.size.1]; numbers(vm, &l) }
            Some(None) => Val::Bool(false),
            None => Val::Null,
        })
    });
    def!("utf8", |vm, a| { let s = vm.string(&a[0])?; Ok(buffer(vm, s.into_bytes())) });
    def!("decode", |vm, a| {
        let b = bytes(vm, &a[0]).unwrap_or_default();
        let kind = if a[1].is_nullish() { "charset=utf-8".into() } else { vm.string(&a[1])? };
        Ok(text(&b, &kind).into())
    });
    def!("log", |vm, a| {
        let mut out = Vec::new();
        for v in a.list {
            out.push(match v {
                Val::Obj(r) if matches!(vm.o(*r).kind, Kind::Plain | Kind::Array(_)) => crate::js::lib::json_text(vm, v).ok().flatten().unwrap_or_else(|| "[Object]".into()),
                v => vm.describe(v),
            });
        }
        let s: String = out.join(" ").chars().take(2000).collect();
        if vm.errors.len() < 1000 {
            vm.errors.push(s);
        }
        Ok(Val::Undef)
    });
    def!("report", |vm, a| { let t = vm.describe(&a[0]); if vm.errors.len() < 1000 { vm.errors.push(t) } Ok(Val::Undef) });
    let import = vm.native("import", 2, |vm, a| {
        let p = vm.promise();
        let (spec, base) = (vm.string(&a[0])?, if a[1].is_nullish() { vm.web.url.to_string() } else { vm.string(&a[1])? });
        vm.web.imports.push((spec, base, p));
        Ok(p.into())
    });
    vm.roots.insert("import", import.into());
    let k = vm.names.key("%dom");
    let g = vm.global;
    vm.put_hidden(g, k, d.into());
    for (n, s) in [("baum.js", include_str!("web/baum.js")), ("element.js", include_str!("web/element.js")), ("fenster.js", include_str!("web/fenster.js")), ("flaeche.js", include_str!("web/flaeche.js")), ("rest.js", include_str!("web/rest.js"))] {
        vm.eval_prelude(n, s);
    }
    // `web.js` hat sich alles geholt; Seiten sollen es nicht sehen.
    vm.m(g).props.remove(k);
    for name in ["wrap", "fire", "timer", "frame", "done", "ready", "mouse", "key", "called", "loaded", "scrolled", "popped", "resized", "leave", "typed", "fill", "choose", "fault", "motion"] {
        let k = vm.names.key(&format!("{name}!"));
        if let Some((Slot::Val(v), _)) = vm.own(d, k) {
            vm.roots.insert(name, v);
        }
    }
}

/// Scrollt die Seite oder einen Bereich darin; Maße müssen frisch sein.
pub fn scroll_to(vm: &mut Vm, id: Id, x: f32, y: f32) {
    let before = vm.page.scroll.clone();
    if id == ROOT || vm.page.dom.tag(id) == "html" || (vm.page.dom.tag(id) == "body" && vm.page.styles.get(&id).is_none_or(|s| s.overflow_y == Overflow::Visible)) {
        vm.page.scroll.page = (x, y);
        vm.page.clamp();
    } else if let Some(a) = vm.page.area(id) {
        let max = (a.reach.0 - (a.size.0 - a.border[1] - a.border[3]) - a.border[3], a.reach.1 - (a.size.1 - a.border[0] - a.border[2]) - a.border[0]);
        vm.page.scroll.inner.insert(id, (x.clamp(0.0, max.0.max(0.0)), y.clamp(0.0, max.1.max(0.0))));
    }
    if before.page != vm.page.scroll.page || before.inner != vm.page.scroll.inner {
        vm.page.replan();
        vm.web.moved = true;
        let _ = call(vm, "scrolled", &[Val::Num(id as f64)], Some(id));
    }
}

/// Ruft einen der Haken aus `web.js` auf. `node` wird als letztes Argument mitgegeben.
pub fn call(vm: &mut Vm, hook: &'static str, args: &[Val], node: Option<Id>) -> Res {
    let Some(f) = vm.roots.get(hook).cloned() else { return Ok(Val::Undef) };
    let mut l = args.to_vec();
    if let Some(n) = node {
        l.push(vm.wrap(n)?);
    }
    let r = vm.call(&f, &Val::Undef, &l);
    if let Err(e) = &r {
        let t = vm.describe(e);
        vm.errors.push(t);
    }
    r
}

/// Findet das nächste Element mit einer Eigenschaft über einem Knoten, ihn eingeschlossen.
pub fn up(dom: &Dom, id: Id, f: impl Fn(Id) -> bool) -> Option<Id> {
    std::iter::once(id).chain(dom.ancestors(id)).find(|n| f(*n))
}

pub fn obj(vm: &mut Vm, l: &[(&str, Val)]) -> Ref {
    let o = vm.object();
    for (k, v) in l {
        vm.put_s(o, k, v.clone());
    }
    o
}

