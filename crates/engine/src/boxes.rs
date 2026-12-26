//! Macht aus Dokument und Regeln den Baum der Kästen, die das Layout anordnet.

use crate::css::Env;
use crate::dom::{self, Dom, Id};
use crate::layout::Cached;
use crate::motion::Motion;
use crate::style::{Content, Display, Image, Overflow, Position, Side, Style, Styler};
use crate::value::{Color, Len};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    Image(String),
    Svg(Id),
    /// Kästchen oder Punkt, angekreuzt oder nicht
    Check { round: bool, on: bool },
    Range(f32),
    Blank,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Box,
    Text(Rc<str>),
    Break,
    /// Inhalt mit eigener Größe: Breite, Höhe, Verhältnis
    Replaced { size: (Option<f32>, Option<f32>), ratio: Option<f32>, what: What },
}

#[derive(Debug)]
pub struct Node {
    pub id: Option<Id>,
    pub style: Rc<Style>,
    pub kind: Kind,
    pub children: Vec<Rc<Node>>,
    pub marker: Option<String>,
    /// Wie viele Spalten und Zeilen eine Tabellenzelle belegt
    pub span: (usize, usize),
    pub widths: Cell<Option<(f32, f32)>>,
    pub cache: RefCell<Vec<Cached>>,
}

impl Node {
    pub fn new(id: Option<Id>, style: Rc<Style>, kind: Kind, children: Vec<Rc<Node>>) -> Node {
        Node { id, style, kind, children, marker: None, span: (1, 1), widths: Cell::new(None), cache: RefCell::default() }
    }

    pub fn is_inline(&self) -> bool {
        match self.kind {
            Kind::Text(_) | Kind::Break => true,
            _ => matches!(self.style.display, Display::Inline | Display::InlineBlock | Display::InlineFlex | Display::InlineGrid | Display::InlineTable),
        }
    }

    /// Fließt sein Inhalt in den Zeilen der Umgebung mit?
    pub fn is_open_inline(&self) -> bool {
        self.kind == Kind::Box && self.style.display == Display::Inline
    }

    pub fn is_blank_text(&self) -> bool {
        matches!(&self.kind, Kind::Text(t) if !self.style.keep_space && !(self.style.keep_lines && t.contains('\n')) && t.chars().all(|c| c.is_ascii_whitespace()))
    }

    pub fn in_flow(&self) -> bool {
        !self.style.is_out_of_flow() && self.style.float == Side::None
    }

    /// Schließt Ränder und schwebende Elemente seines Inhalts bei sich ein.
    pub fn is_island(&self) -> bool {
        let s = &self.style;
        !self.in_flow() || s.overflow_x != Overflow::Visible || !matches!(s.display, Display::Block | Display::ListItem | Display::Inline)
    }
}

pub struct Builder<'a> {
    pub dom: &'a Dom,
    pub styler: &'a Styler,
    pub env: &'a Env,
    pub sizes: &'a dyn Fn(&str) -> Option<(f32, f32)>,
    /// Fertige Werte je Element, auch für Skripte und fürs Zeichnen
    pub styles: HashMap<Id, Rc<Style>>,
    root: f32,
    /// Regeln je Schattenbaum und der, in dem wir gerade sind
    pub shadows: HashMap<Id, Rc<Styler>>,
    scope: Option<Id>,
    pub motion: Motion,
    /// Werte vom letzten Mal, für Übergänge
    pub old: HashMap<Id, Rc<Style>>,
}

impl<'a> Builder<'a> {
    pub fn new(dom: &'a Dom, styler: &'a Styler, env: &'a Env, sizes: &'a dyn Fn(&str) -> Option<(f32, f32)>) -> Builder<'a> {
        Builder { dom, styler, env, sizes, styles: HashMap::new(), root: 16.0, shadows: HashMap::new(), scope: None, motion: Motion::default(), old: HashMap::new() }
    }

    pub fn build(&mut self) -> Option<Rc<Node>> {
        let html = self.dom.node(dom::ROOT).children.iter().copied().find(|c| self.dom.tag(*c) == "html")?;
        let base = Style::initial();
        self.root = self.scope.and_then(|s| self.shadows.get(&s)).map_or(self.styler, |s| &**s).style(self.dom, html, None, &base, 16.0, self.env).font_size;
        self.element(html, &base, &mut 0).into_iter().next()
    }

    fn element(&mut self, id: Id, parent: &Style, counter: &mut i32) -> Vec<Rc<Node>> {
        let own = self.scope.and_then(|s| self.shadows.get(&s)).cloned();
        let styler = own.as_deref().unwrap_or(self.styler);
        let mut style = styler.style(self.dom, id, None, parent, self.root, self.env);
        let tag = self.dom.tag(id);
        if style.display == Display::None {
            self.styles.insert(id, Rc::new(style));
            return Vec::new();
        }
        if matches!(tag, "br" | "wbr") {
            return if tag == "br" { vec![Rc::new(Node::new(Some(id), Rc::new(style), Kind::Break, Vec::new()))] } else { Vec::new() };
        }
        if let Some((kind, children)) = self.special(id, &mut style) {
            let style = self.motion.turn((id, 0), style, self.old.get(&id), styler, parent, self.root, self.env);
            self.styles.insert(id, style.clone());
            let mut n = Node::new(Some(id), style, kind, children);
            n.span = self.span(id);
            return vec![Rc::new(n)];
        }
        let marker = (style.display == Display::ListItem).then(|| {
            *counter = self.dom.attr(id, "value").and_then(|v| v.parse().ok()).unwrap_or(*counter + 1);
            marker(&style.list_style, *counter)
        });
        let style = self.motion.turn((id, 0), style, self.old.get(&id), styler, parent, self.root, self.env);
        self.styles.insert(id, style.clone());
        let mut children = Vec::new();
        children.extend(self.pseudo(id, "before", &style));
        let mut count = self.dom.attr(id, "start").and_then(|s| s.parse::<i32>().ok()).map_or(0, |n| n - 1);
        // Im Schattenbaum gelten andere Regeln als außerhalb.
        let outside = self.scope;
        if let Some(r) = self.dom.shadow(id) {
            self.scope = Some(r);
        }
        let dom = self.dom;
        for c in dom.shown(id) {
            match &dom.node(c).kind {
                dom::Kind::Element { .. } => {
                    let here = self.scope;
                    if tag == "slot" && dom.node(c).parent != Some(id) {
                        self.scope = dom.ancestors(c).last().filter(|t| dom.host(*t).is_some());
                    }
                    children.extend(self.element(c, &style, &mut count));
                    self.scope = here;
                }
                dom::Kind::Text(t) if !t.is_empty() => {
                    let text = Style { display: Display::Inline, ..style.child() };
                    children.push(Rc::new(Node::new(Some(c), Rc::new(text), Kind::Text(t.as_str().into()), Vec::new())));
                }
                _ => {}
            }
        }
        self.scope = outside;
        children.extend(self.pseudo(id, "after", &style));
        if style.display == Display::Contents {
            return children;
        }
        // Ein Block mitten in einer Textauszeichnung macht sie selbst zum Block.
        let style = if style.display == Display::Inline && children.iter().any(|c| !c.is_inline() && c.in_flow()) { Rc::new(Style { display: Display::Block, ..(*style).clone() }) } else { style };
        let mut n = Node::new(Some(id), style, Kind::Box, children);
        n.marker = marker.flatten();
        n.span = self.span(id);
        vec![Rc::new(n)]
    }

    fn span(&self, id: Id) -> (usize, usize) {
        let get = |n: &str| self.dom.attr(id, n).and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(1).clamp(1, 1000);
        (get("colspan"), get("rowspan"))
    }

    fn pseudo(&mut self, id: Id, name: &str, parent: &Style) -> Option<Rc<Node>> {
        let own = self.scope.and_then(|s| self.shadows.get(&s)).cloned();
        let styler = own.as_deref().unwrap_or(self.styler);
        let s = styler.style(self.dom, id, Some(name), parent, self.root, self.env);
        if s.display == Display::None || matches!(s.content, Content::Normal | Content::None) {
            return None;
        }
        let s = self.motion.turn((id, if name == "before" { 1 } else { 2 }), s, None, styler, parent, self.root, self.env);
        let kind = match &s.content {
            Content::Normal | Content::None => return None,
            Content::Text(t) => {
                let inner = Style { display: Display::Inline, ..s.child() };
                let t = Node::new(Some(id), Rc::new(inner), Kind::Text(t.as_str().into()), Vec::new());
                let list = if t.kind == Kind::Text("".into()) { Vec::new() } else { vec![Rc::new(t)] };
                return Some(Rc::new(Node::new(Some(id), s, Kind::Box, list)));
            }
            Content::Url(u) => {
                let size = (self.sizes)(u);
                Kind::Replaced { size: (size.map(|s| s.0), size.map(|s| s.1)), ratio: size.map(|s| s.0 / s.1.max(1.0)), what: What::Image(u.clone()) }
            }
        };
        Some(Rc::new(Node::new(Some(id), s, kind, Vec::new())))
    }

    /// Bilder, Formularfelder und alles andere, das nicht einfach seinen Inhalt zeigt.
    fn special(&mut self, id: Id, style: &mut Style) -> Option<(Kind, Vec<Rc<Node>>)> {
        let dom = self.dom;
        let attr = |n: &str| dom.attr(id, n);
        let replaced = |w: Option<f32>, h: Option<f32>, what: What| {
            let ratio = w.zip(h).filter(|s| s.1 > 0.0 && s.0 > 0.0).map(|s| s.0 / s.1);
            Some((Kind::Replaced { size: (w, h), ratio, what }, Vec::new()))
        };
        let text = |t: &str, style: &Style| Rc::new(Node::new(Some(id), Rc::new(Style { display: Display::Inline, ..style.child() }), Kind::Text(t.into()), Vec::new()));
        match dom.tag(id) {
            "button" => {
                style.knob = true;
                None
            }
            "img" => {
                let url = dom.picture(id).unwrap_or("").to_string();
                match (self.sizes)(&url) {
                    Some((w, h)) => replaced(Some(w), Some(h), What::Image(url)),
                    // Ohne Bild bleibt der Ersatztext, sonst nimmt es keinen Platz ein.
                    None => match attr("alt").filter(|a| !a.trim().is_empty() && attr("width").is_none()) {
                        Some(a) => Some((Kind::Box, vec![text(a, style)])),
                        None => replaced(None, None, What::Image(url)),
                    },
                }
            }
            "video" | "canvas" | "iframe" | "embed" | "object" | "audio" => {
                let num = |n: &str| attr(n).and_then(|v| v.parse::<f32>().ok());
                let what = match (dom.tag(id), attr("poster")) {
                    ("canvas", _) => What::Image(format!("canvas:{id}")),
                    ("video", Some(p)) => What::Image(p.into()),
                    _ => What::Blank,
                };
                let (w, h) = if dom.tag(id) == "audio" { (300.0, 40.0) } else { (300.0, 150.0) };
                replaced(num("width").or(Some(w)), num("height").or(Some(h)), what)
            }
            "svg" => {
                let view: Vec<f32> = attr("viewbox").unwrap_or("").split([' ', ',']).filter_map(|n| n.parse().ok()).collect();
                let ratio = (view.len() == 4 && view[3] > 0.0).then(|| view[2] / view[3]);
                let size = if ratio.is_some() { (None, None) } else { (Some(300.0), Some(150.0)) };
                Some((Kind::Replaced { size, ratio, what: What::Svg(id) }, Vec::new()))
            }
            "input" => {
                let kind = attr("type").unwrap_or("text").to_ascii_lowercase();
                let value = dom.value(id);
                let label = match kind.as_str() {
                    "checkbox" | "radio" => {
                        // Selbst gestaltete Kästchen (`appearance: none` mit Hintergrund) bleiben, wie die Seite sie will.
                        return replaced(Some(13.0), Some(13.0), What::Check { round: kind == "radio", on: dom.checked(id) });
                    }
                    "range" => {
                        let num = |n: &str, d: f32| attr(n).and_then(|v| v.parse::<f32>().ok()).unwrap_or(d);
                        let (min, max) = (num("min", 0.0), num("max", 100.0));
                        let at = (value.parse::<f32>().unwrap_or((min + max) / 2.0) - min) / (max - min).max(0.001);
                        return replaced(Some(129.0), Some(16.0), What::Range(at.clamp(0.0, 1.0)));
                    }
                    "image" => {
                        let url = attr("src").unwrap_or("").to_string();
                        let s = (self.sizes)(&url);
                        return replaced(s.map(|s| s.0), s.map(|s| s.1), What::Image(url));
                    }
                    "submit" => attr("value").unwrap_or("Senden").to_string(),
                    "reset" => attr("value").unwrap_or("Zurücksetzen").to_string(),
                    "button" => value,
                    "file" => attr("%files").unwrap_or("Datei auswählen").to_string(),
                    "password" => "•".repeat(value.chars().count()),
                    _ => value,
                };
                let mut inner = style.child();
                if label.is_empty() {
                    inner.color = style.color.mix(Color(128, 128, 128, 255), 0.75);
                }
                let shown = if label.is_empty() { attr("placeholder").unwrap_or("") } else { &label };
                // Ein unsichtbares Zeichen hält auch leere Felder auf Zeilenhöhe.
                let t = text(&format!("\u{200b}{shown}"), &inner);
                style.display = if matches!(style.display, Display::Block | Display::Flex) { Display::Flex } else { Display::InlineFlex };
                style.align_items = crate::style::Align::Center;
                if matches!(kind.as_str(), "submit" | "reset" | "button") {
                    style.justify_content = crate::style::Align::Center;
                }
                let line = Node::new(Some(id), Rc::new(Style { display: Display::Block, min_width: Len::ZERO, ..inner }), Kind::Box, vec![t]);
                Some((Kind::Box, vec![Rc::new(line)]))
            }
            "textarea" => {
                let own = dom.value(id);
                let mut inner = style.child();
                let shown = if own.is_empty() {
                    inner.color = style.color.mix(Color(128, 128, 128, 255), 0.75);
                    attr("placeholder").unwrap_or("")
                } else {
                    &own
                };
                Some((Kind::Box, vec![text(&format!("\u{200b}{shown}"), &inner)]))
            }
            "select" => {
                let all: Vec<Id> = dom.descendants(id).filter(|o| dom.tag(*o) == "option").collect();
                let label = dom.chosen(id).map(|o| dom.attr(o, "label").map_or_else(|| dom.text(o), str::to_string)).unwrap_or_default();
                let label = label.split_whitespace().collect::<Vec<_>>().join(" ");
                // So breit wie der längste Eintrag
                if style.width.is_auto() {
                    let longest = all.iter().map(|o| dom.text(*o).trim().chars().count()).max().unwrap_or(0).min(60);
                    style.min_width = Len::px(longest as f32 * style.font_size * 0.5 + 24.0);
                }
                style.display = if style.display == Display::Block { Display::Flex } else { Display::InlineFlex };
                style.align_items = crate::style::Align::Center;
                let t = text(&format!("\u{200b}{label}"), style);
                // Rechts bleibt Platz für den Pfeil.
                let mut line = Style { display: Display::Block, ..style.child() };
                line.margin[1] = Len::px(18.0);
                let line = Node::new(Some(id), Rc::new(line), Kind::Box, vec![t]);
                Some((Kind::Box, vec![Rc::new(line)]))
            }
            "progress" | "meter" => {
                let num = |n: &str, d: f32| attr(n).and_then(|v| v.parse::<f32>().ok()).unwrap_or(d);
                let mut bar = style.child();
                bar.display = Display::Block;
                bar.width = Len::Of(0.0, (num("value", 0.0) / num("max", 1.0).max(0.001)).clamp(0.0, 1.0));
                bar.height = Len::Of(0.0, 1.0);
                bar.background = Color(47, 110, 235, 255);
                Some((Kind::Box, vec![Rc::new(Node::new(None, Rc::new(bar), Kind::Box, Vec::new()))]))
            }
            _ => None,
        }
    }
}

fn marker(kind: &str, n: i32) -> Option<String> {
    let letters = |base: u8| {
        let (mut n, mut s) = (n.max(1), Vec::new());
        while n > 0 {
            s.insert(0, base + ((n - 1) % 26) as u8);
            n = (n - 1) / 26;
        }
        String::from_utf8(s).unwrap_or_default()
    };
    let roman = || {
        let mut n = n.clamp(1, 3999);
        let mut s = String::new();
        for (v, r) in [(1000, "m"), (900, "cm"), (500, "d"), (400, "cd"), (100, "c"), (90, "xc"), (50, "l"), (40, "xl"), (10, "x"), (9, "ix"), (5, "v"), (4, "iv"), (1, "i")] {
            while n >= v {
                s += r;
                n -= v;
            }
        }
        s
    };
    Some(match kind {
        "none" => return None,
        "disc" => "•".into(),
        "circle" => "◦".into(),
        "square" => "▪".into(),
        "decimal" => format!("{n}."),
        "decimal-leading-zero" => format!("{n:02}."),
        "lower-alpha" | "lower-latin" => letters(b'a') + ".",
        "upper-alpha" | "upper-latin" => letters(b'A') + ".",
        "lower-roman" => roman() + ".",
        "upper-roman" => roman().to_uppercase() + ".",
        text => text.into(),
    })
}

/// Alle Bilder aus Hintergründen, damit die Seite sie laden kann.
pub fn background_urls(styles: &HashMap<Id, Rc<Style>>) -> Vec<String> {
    let mut out: Vec<String> = styles.values().filter(|s| s.display != Display::None).flat_map(|s| s.images.iter().chain(s.mask.iter().flat_map(|m| m.images.iter()))).filter_map(|i| if let Image::Url(u) = i { Some(u.clone()) } else { None }).collect();
    out.sort();
    out.dedup();
    out
}

pub fn is_fixed(s: &Style) -> bool {
    s.position == Position::Fixed
}
