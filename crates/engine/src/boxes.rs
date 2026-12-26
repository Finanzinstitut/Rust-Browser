//! Macht aus Dokument und Regeln den Baum der Kästen, die das Layout anordnet.

use crate::css::{Env, Sieve};
use crate::dom::{self, Dom, Id};
use crate::layout::Cached;
use crate::motion::Motion;
use crate::renew::{Built, State, BOX, SELF, SUB};
use crate::style::{hints, Content, Display, Fast, Image, Overflow, Position, Side, Style, Styler};
use crate::value::{Color, Len};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    Image(String),
    /// Mit den Farben, die die Regeln der Seite den Teilen darin geben
    Svg(Id, Rc<Vec<(Id, String)>>),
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
    /// Regeln je Schattenbaum und der, in dem wir gerade sind
    pub shadows: HashMap<Id, Rc<Styler>>,
    scope: Option<Id>,
    pub motion: Motion,
    /// Was vom letzten Mal noch gilt
    pub state: State,
    /// Was über dem Element steht, an dem wir gerade sind
    above: Sieve,
    /// Gleiche Regeln unter demselben Elternteil ergeben gleiche Werte: Regeln, Elternteil, passende Einträge.
    /// Das Elternteil liegt dabei, damit seine Adresse es eindeutig benennt.
    #[allow(clippy::type_complexity)]
    share: Fast<(u64, usize, Vec<u32>), (Rc<Style>, Rc<Style>)>,
}

impl<'a> Builder<'a> {
    pub fn new(dom: &'a Dom, styler: &'a Styler, env: &'a Env, sizes: &'a dyn Fn(&str) -> Option<(f32, f32)>) -> Builder<'a> {
        Builder { dom, styler, env, sizes, styles: HashMap::new(), shadows: HashMap::new(), scope: None, motion: Motion::default(), state: State::default(), above: Sieve::default(), share: Fast::default() }
    }

    pub fn build(&mut self) -> Option<Rc<Node>> {
        let html = self.dom.node(dom::ROOT).children.iter().copied().find(|c| self.dom.tag(*c) == "html")?;
        thread_local!(static BASE: Rc<Style> = Rc::new(Style::initial()));
        let base = BASE.with(Rc::clone);
        let root = self.styler.style(self.dom, html, None, &base, 16.0, self.env).font_size;
        if root != self.state.root {
            // Alles, was in `rem` misst, ist hinfällig.
            self.state.built.clear();
            self.state.root = root;
        }
        let out = self.element(html, &base, &mut 0, false).into_iter().next();
        self.state.marks.clear();
        out
    }

    fn element(&mut self, id: Id, parent: &Rc<Style>, counter: &mut i32, force: bool) -> Vec<Rc<Node>> {
        let own = self.scope.and_then(|s| self.shadows.get(&s)).cloned();
        let styler = own.as_deref().unwrap_or(self.styler);
        let mark = self.state.marks.get(&id).copied().unwrap_or(0);
        let force = force || mark & SUB != 0;
        // Hat sich ringsum nichts geändert, gilt der alte Kasten samt Inhalt.
        let known = |b: &Built| Rc::ptr_eq(&b.parent, parent) && b.styler == styler.no;
        if let Some(b) = self.state.built.get(&id).filter(|b| !force && mark == 0 && known(b) && b.count.is_none_or(|c| c.0 == *counter)) {
            *counter = b.count.map_or(*counter, |c| c.1);
            return b.out.clone();
        }
        let prev = self.state.built.remove(&id);
        let (list, target, plain) = match prev.as_ref().filter(|b| known(b)) {
            Some(b) if !force && mark & SELF == 0 => (b.list.clone(), b.target.clone(), b.plain),
            same => {
                let list = styler.rules(self.dom, id, None, &self.above, self.env);
                let hints = hints(self.dom, id);
                let inline = self.dom.attr(id, "style");
                self.state.strict |= inline.is_some_and(|s| s.contains("inherit"));
                let plain = hints.is_empty() && inline.is_none() && self.dom.tag(id) != "html";
                match same.filter(|b| plain && b.plain && b.list == list) {
                    Some(b) => (list, b.target.clone(), plain),
                    None => {
                        let s = if plain { self.shared(styler, id, None, parent, &list) } else { Rc::new(styler.finish(self.dom, id, None, &list, &hints, parent, self.state.root, self.env)) };
                        let s = if self.dom.tag(id) == "button" { Rc::new(Style { knob: true, ..(*s).clone() }) } else { s };
                        let s = prev.as_ref().map(|b| &b.target).filter(|t| Rc::ptr_eq(t, &s) || t.same(&s)).cloned().unwrap_or(s);
                        (list, s, plain)
                    }
                }
            }
        };
        let tag = self.dom.tag(id);
        let mut new = Built { parent: parent.clone(), styler: styler.no, list, plain, count: None, target: target.clone(), style: target.clone(), pass: target.clone(), kids: Vec::new(), out: Vec::new(), extra: [None, None] };
        if target.display == Display::None {
            if prev.is_none_or(|b| b.target.display != Display::None) {
                let mut styles = std::mem::take(&mut self.styles);
                self.state.forget(self.dom, id, false, &mut styles);
                self.styles = styles;
            }
            self.styles.insert(id, target);
            self.state.built.insert(id, new);
            return Vec::new();
        }
        if matches!(tag, "br" | "wbr") {
            if tag == "br" {
                new.out = vec![Rc::new(Node::new(Some(id), target, Kind::Break, Vec::new()))];
            }
            return self.done(id, new);
        }
        // Gleiche Werte wie zuletzt, und nichts läuft: Dann bleibt auch das Gezeigte.
        let still = prev.as_ref().filter(|b| Rc::ptr_eq(&b.target, &target) && Rc::ptr_eq(&b.style, &b.target) && mark & BOX == 0).map(|b| b.style.clone());
        if SPECIAL.contains(&tag) {
            let mut s = (*target).clone();
            if let Some((kind, children)) = self.special(id, &mut s) {
                let style = self.turn(id, 0, Rc::new(s), styler, parent);
                self.styles.insert(id, style.clone());
                let mut n = Node::new(Some(id), style, kind, children);
                n.span = self.span(id);
                new.out = vec![Rc::new(n)];
                return self.done(id, new);
            }
        }
        let marker = (target.display == Display::ListItem).then(|| {
            let from = *counter;
            *counter = self.dom.attr(id, "value").and_then(|v| v.parse().ok()).unwrap_or(from + 1);
            new.count = Some((from, *counter));
            marker(&target.list_style, *counter)
        });
        let style = still.unwrap_or_else(|| self.turn(id, 0, target.clone(), styler, parent));
        self.styles.insert(id, style.clone());
        // Hat sich nichts geändert, was die Kinder erben, berufen sie sich weiter auf die alten Werte.
        let pass = prev.as_ref().map(|b| &b.pass).filter(|p| Rc::ptr_eq(p, &style) || (!self.state.strict && styler.passes_same(p, &style))).cloned().unwrap_or_else(|| style.clone());
        let mut extra = prev.as_ref().map_or([None, None], |b| b.extra.clone());
        let mut children = Vec::new();
        children.extend(self.pseudo(id, 0, &pass, mark, &mut extra[0]));
        let mut count = self.dom.attr(id, "start").and_then(|s| s.parse::<i32>().ok()).map_or(0, |n| n - 1);
        // Im Schattenbaum gelten andere Regeln als außerhalb.
        let outside = self.scope;
        if let Some(r) = self.dom.shadow(id) {
            self.scope = Some(r);
        }
        let dom = self.dom;
        let above = self.above;
        self.above.add(dom, id);
        for c in dom.shown(id) {
            match &dom.node(c).kind {
                dom::Kind::Element { .. } => {
                    let here = self.scope;
                    if tag == "slot" && dom.node(c).parent != Some(id) {
                        self.scope = dom.ancestors(c).last().filter(|t| dom.host(*t).is_some());
                    }
                    children.extend(self.element(c, &pass, &mut count, force));
                    self.scope = here;
                }
                dom::Kind::Text(t) if !t.is_empty() => {
                    let old = self.state.texts.get(&c).filter(|o| Rc::ptr_eq(&o.0, &pass) && !self.state.marks.contains_key(&c)).map(|o| o.1.clone());
                    children.push(old.unwrap_or_else(|| {
                        let text = Style { display: Display::Inline, ..pass.child() };
                        let n = Rc::new(Node::new(Some(c), Rc::new(text), Kind::Text(t.as_str().into()), Vec::new()));
                        self.state.texts.insert(c, (pass.clone(), n.clone()));
                        n
                    }));
                }
                _ => {}
            }
        }
        self.scope = outside;
        self.above = above;
        children.extend(self.pseudo(id, 1, &pass, mark, &mut extra[1]));
        (new.style, new.pass, new.extra) = (style.clone(), pass, extra);
        if target.display == Display::Contents {
            new.out = children;
            return self.done(id, new);
        }
        let (marker, span) = (marker.flatten(), self.span(id));
        if let Some(b) = prev.filter(|b| Rc::ptr_eq(&b.style, &style) && b.kids.len() == children.len() && b.kids.iter().zip(&children).all(|(a, b)| Rc::ptr_eq(a, b)) && b.out.len() == 1 && b.out[0].marker == marker && b.out[0].span == span) {
            (new.kids, new.out) = (b.kids, b.out);
            return self.done(id, new);
        }
        new.kids = children.clone();
        let children = tabled(children, &style);
        // Ein Block mitten in einer Textauszeichnung macht sie selbst zum Block.
        let style = if style.display == Display::Inline && children.iter().any(|c| !c.is_inline() && c.in_flow()) { Rc::new(Style { display: Display::Block, ..(*style).clone() }) } else { style };
        let mut n = Node::new(Some(id), style, Kind::Box, children);
        n.marker = marker;
        n.span = span;
        new.out = vec![Rc::new(n)];
        self.done(id, new)
    }

    fn done(&mut self, id: Id, b: Built) -> Vec<Rc<Node>> {
        let out = b.out.clone();
        self.state.built.insert(id, b);
        out
    }

    fn shared(&mut self, styler: &Styler, id: Id, pseudo: Option<&str>, parent: &Rc<Style>, list: &[u32]) -> Rc<Style> {
        let key = (styler.no, Rc::as_ptr(parent) as usize, list.to_vec());
        if let Some(s) = self.share.get(&key) {
            return s.1.clone();
        }
        let s = Rc::new(styler.finish(self.dom, id, pseudo, list, &[], parent, self.state.root, self.env));
        self.share.insert(key, (parent.clone(), s.clone()));
        s
    }

    fn turn(&mut self, id: Id, part: u8, to: Rc<Style>, styler: &Styler, parent: &Style) -> Rc<Style> {
        let old = if part == 0 { self.styles.get(&id) } else { None };
        self.motion.turn((id, part), to, old, styler, parent, self.state.root, self.env)
    }

    /// `::before` (0) und `::after` (1)
    fn pseudo(&mut self, id: Id, which: usize, parent: &Rc<Style>, mark: u8, known: &mut Option<(Vec<u32>, Rc<Style>, Rc<Node>)>) -> Option<Rc<Node>> {
        let part = which as u8 + 1;
        let own = self.scope.and_then(|s| self.shadows.get(&s)).cloned();
        let styler = own.as_deref().unwrap_or(self.styler);
        let list = styler.rules(self.dom, id, Some(["before", "after"][which]), &self.above, self.env);
        if let Some(k) = known.as_ref().filter(|k| mark & BOX == 0 && k.0 == list && Rc::ptr_eq(&k.1, parent)) {
            return Some(k.2.clone());
        }
        *known = None;
        let s = if list.is_empty() { None } else { Some(self.shared(styler, id, Some(["before", "after"][which]), parent, &list)) };
        let Some(s) = s.filter(|s| s.display != Display::None && !matches!(s.content, Content::Normal | Content::None)) else {
            self.motion.drop((id, part));
            return None;
        };
        let s = self.turn(id, part, s, styler, parent);
        let n = match &s.content {
            Content::Normal | Content::None => return None,
            Content::Text(t) => {
                let inner = Style { display: Display::Inline, ..s.child() };
                let t = Node::new(Some(id), Rc::new(inner), Kind::Text(t.as_str().into()), Vec::new());
                let list = if t.kind == Kind::Text("".into()) { Vec::new() } else { vec![Rc::new(t)] };
                Rc::new(Node::new(Some(id), s, Kind::Box, list))
            }
            Content::Url(u) => {
                self.state.pictured = true;
                let size = (self.sizes)(u);
                let kind = Kind::Replaced { size: (size.map(|s| s.0), size.map(|s| s.1)), ratio: size.map(|s| s.0 / s.1.max(1.0)), what: What::Image(u.clone()) };
                Rc::new(Node::new(Some(id), s, kind, Vec::new()))
            }
        };
        *known = Some((list, parent.clone(), n.clone()));
        Some(n)
    }

    /// Was die Regeln der Seite für die Teile eines SVG festlegen, als Angaben für `style`
    fn inks(&mut self, id: Id, style: &Style) -> Vec<(Id, String)> {
        let own = self.scope.and_then(|s| self.shadows.get(&s)).cloned();
        let styler = own.as_deref().unwrap_or(self.styler);
        let base = Style { fill: None, stroke: None, ..style.child() };
        let mut out = Vec::new();
        let mut open: Vec<(Id, Sieve)> = vec![(id, self.above)];
        while let Some((n, mut above)) = open.pop() {
            above.add(self.dom, n);
            for &c in &self.dom.node(n).children {
                if !self.dom.is_element(c) {
                    continue;
                }
                let list = styler.rules(self.dom, c, None, &above, self.env);
                if styler.is_page(&list) || self.dom.attr(c, "style").is_some_and(|s| s.contains("var(")) {
                    let s = styler.finish(self.dom, c, None, &list, &[], &base, self.state.root, self.env);
                    let mut t = String::new();
                    let mut put = |n: &str, v: &str| t.push_str(&format!("{n}:{v};"));
                    s.fill.iter().for_each(|v| put("fill", v));
                    s.stroke.iter().for_each(|v| put("stroke", v));
                    if s.color != base.color {
                        let c = s.color;
                        put("color", &format!("rgba({},{},{},{})", c.0, c.1, c.2, f32::from(c.3) / 255.0));
                    }
                    if s.opacity < 1.0 {
                        put("opacity", &s.opacity.to_string());
                    }
                    if s.display == Display::None || !s.visible {
                        put("display", "none");
                    }
                    if !t.is_empty() {
                        out.push((c, t));
                    }
                }
                open.push((c, above));
            }
        }
        out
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
                Some((Kind::Replaced { size, ratio, what: What::Svg(id, Rc::new(self.inks(id, style))) }, Vec::new()))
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

    fn span(&self, id: Id) -> (usize, usize) {
        let get = |n: &str| self.dom.attr(id, n).and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(1).clamp(1, 1000);
        (get("colspan"), get("rowspan"))
    }
}

/// Zellen und Zeilen ohne Tabelle ringsum bekommen eine unsichtbare und stehen so nebeneinander.
fn tabled(kids: Vec<Rc<Node>>, parent: &Style) -> Vec<Rc<Node>> {
    let part = |n: &Node| matches!(n.style.display, Display::Rows | Display::Row | Display::Cell | Display::Caption) && n.in_flow();
    if !matches!(parent.display, Display::Block | Display::Inline | Display::InlineBlock | Display::ListItem | Display::Cell | Display::Caption) || !kids.iter().any(|k| part(k)) {
        return kids;
    }
    let mut out: Vec<Rc<Node>> = Vec::new();
    let mut run: Vec<Rc<Node>> = Vec::new();
    let close = |run: &mut Vec<Rc<Node>>, out: &mut Vec<Rc<Node>>| {
        let at = run.iter().rposition(|n| part(n)).map_or(0, |i| i + 1);
        let rest = run.split_off(at);
        if !run.is_empty() {
            run.retain(|k| !k.is_blank_text());
            let display = if parent.display == Display::Inline { Display::InlineTable } else { Display::Table };
            out.push(Rc::new(Node::new(None, Rc::new(Style { display, ..parent.child() }), Kind::Box, std::mem::take(run))));
        }
        out.extend(rest);
    };
    for k in kids {
        if part(&k) || (!run.is_empty() && (k.is_blank_text() || !k.in_flow())) {
            run.push(k);
        } else {
            close(&mut run, &mut out);
            out.push(k);
        }
    }
    close(&mut run, &mut out);
    out
}

/// Elemente, die sich nicht aus ihrem Inhalt ergeben
const SPECIAL: &[&str] = &["img", "video", "canvas", "iframe", "embed", "object", "audio", "svg", "input", "textarea", "select", "progress", "meter"];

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
