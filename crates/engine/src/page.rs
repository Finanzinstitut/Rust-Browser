//! Eine Seite: Dokument, Regeln, Bilder, Layout und Bild in einem.

use crate::boxes::{background_urls, Builder};
use crate::css::{self, Env, Sheet};
use crate::dom::{Dom, Id, ROOT};
use crate::font::Fonts;
use crate::image;
use crate::layout::{Frag, Layout};
use crate::motion::{self, Motion, Swap};
use crate::renew::{State, BOX};
use crate::paint::{self, Area, Cache, Cmd, Hit, Painter, Scroll};
use crate::raster::{Pixmap, Rect};
use crate::style::{Style, Styler};
use crate::svg;
use crate::value::Color;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// Ein geladenes Bild; bei SVG bleibt die Vorlage für jede Größe scharf.
#[derive(Clone)]
pub struct Picture {
    pub pixels: Rc<Pixmap>,
    pub size: (f32, f32),
}

impl Picture {
    pub fn read(data: &[u8]) -> Option<Picture> {
        if let Some(p) = image::decode(data) {
            let size = (p.width as f32, p.height as f32);
            return Some(Picture { pixels: Rc::new(p), size });
        }
        let text = std::str::from_utf8(data).ok()?;
        if !text.contains("<svg") {
            return None;
        }
        let dom = crate::html::fragment(text);
        let (w, h) = svg::size(&dom)?;
        // Kleine Zeichen doppelt so groß, damit sie auch vergrößert klar bleiben
        let k = (512.0 / w.max(h)).clamp(1.0, 4.0);
        let p = svg::render(&dom, dom.find("svg")?, (w * k).ceil().min(4096.0) as usize, (h * k).ceil().min(4096.0) as usize, Color::BLACK);
        Some(Picture { pixels: Rc::new(p), size: (w, h) })
    }
}

/// Was die Seite noch laden möchte; Adressen so, wie sie in der Seite stehen.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Need {
    Sheet(String),
    Image(String),
    Font { url: String, family: String, weight: u16, italic: bool },
}

/// Das zuletzt gezeichnete Bild und woraus es entstand
struct Last {
    image: Pixmap,
    cmds: Vec<Cmd>,
    scroll: (f32, f32),
    scale: f32,
    marks: Vec<(Rect, Color)>,
    svgs: HashMap<Id, u64>,
}

pub struct Page {
    pub dom: Dom,
    pub env: Env,
    pub scale: f32,
    pub scroll: Scroll,
    pub images: HashMap<String, Option<Picture>>,
    /// Verlinkte Stylesheets nach Adresse
    pub sheets: HashMap<String, Option<Rc<Sheet>>>,
    pub extra: Vec<Rc<Sheet>>,
    pub styles: HashMap<Id, Rc<Style>>,
    pub frag: Option<Frag>,
    pub cmds: Vec<Cmd>,
    pub uses_hover: bool,
    /// Stand des Dokuments, zu dem das Layout gehört
    laid: Option<(u64, u64)>,
    /// Steigt, wenn sich Bilder, Regeln oder Fenster ändern.
    pub change: u64,
    /// Wie viele davon nur einzelne Elemente betreffen
    soft: u64,
    hard: Option<(u64, (f32, f32, bool))>,
    state: State,
    /// Bilder, deren Größe seit dem letzten Layout bekannt wurde
    arrived: HashSet<String>,
    parsed: HashMap<Id, (String, Rc<Sheet>)>,
    styler: Option<(Vec<Rc<Sheet>>, (f32, f32, bool), Rc<Styler>)>,
    /// Fertige Regeln je Schattenbaum: Stylesheets, Fenster, Ergebnis
    #[allow(clippy::type_complexity)]
    shades: HashMap<Id, (Vec<Rc<Sheet>>, (f32, f32, bool), Rc<Styler>)>,
    /// Regeln mit `:host` je `<style>`, mit dem Stylesheet, aus dem sie stammen
    /// Regeln aus Schattenbäumen und ihr Teil für `:host`; `texts` findet sie nach ihrem Text, `interned` nach dem `<style>`
    slips: Vec<(Rc<Sheet>, Option<Rc<Sheet>>)>,
    texts: HashMap<String, usize>,
    interned: HashMap<Id, usize>,
    /// Vom Skript gebaute Stylesheets und die Schattenbäume, die sie benutzen
    given: HashMap<u32, usize>,
    adopted: HashMap<Id, Vec<u32>>,
    areas: Option<HashMap<Id, Area>>,
    asked: HashSet<Need>,
    pub motion: Motion,
    last: Option<Last>,
    /// Bilder, die seit dem letzten Zeichnen neu sind
    pub renewed: HashSet<String>,
    /// Eine Zeichenfläche hat sich geändert; das Layout bleibt gültig.
    pub touched: bool,
    cache: Cache,
}

impl Page {
    pub fn new(html: &str, width: f32, height: f32) -> Page {
        let env = Env { width, height, ..Env::default() };
        Page { dom: crate::html::parse(html), env, scale: 1.0, scroll: Scroll::default(), images: HashMap::new(), sheets: HashMap::new(), extra: Vec::new(), styles: HashMap::new(), frag: None, cmds: Vec::new(), uses_hover: false, laid: None, change: 0, soft: 0, hard: None, state: State::default(), arrived: HashSet::new(), shades: HashMap::new(), slips: Vec::new(), texts: HashMap::new(), interned: HashMap::new(), given: HashMap::new(), adopted: HashMap::new(), parsed: HashMap::new(), styler: None, areas: None, asked: HashSet::new(), motion: Motion::default(), last: None, renewed: HashSet::new(), touched: false, cache: Cache::default() }
    }

    /// Alle Stylesheets in der Reihenfolge des Dokuments; Importe stehen vor dem Rest.
    fn collect_sheets(&mut self) -> Vec<Rc<Sheet>> {
        // Eingebettete Regeln nur neu lesen, wenn sich ihr Text geändert hat
        let inline: Vec<Id> = self.dom.descendants(ROOT).filter(|n| self.dom.tag(*n) == "style").collect();
        for n in inline {
            let text = self.dom.text(n) + self.dom.attr(n, "%css").unwrap_or("");
            if self.parsed.get(&n).is_none_or(|p| p.0 != text) {
                let s = Rc::new(css::parse(&text));
                self.parsed.insert(n, (text, s));
            }
        }
        let mut out = Vec::new();
        fn add(p: &Page, s: &Rc<Sheet>, out: &mut Vec<Rc<Sheet>>, depth: usize) {
            for i in &s.imports {
                if let (Some(Some(s)), true) = (p.sheets.get(i), depth < 5) {
                    add(p, s, out, depth + 1);
                }
            }
            out.push(s.clone());
        }
        for n in self.dom.descendants(ROOT) {
            match self.dom.tag(n) {
                "style" if self.dom.attr(n, "disabled").is_none() && self.dom.attr(n, "media").is_none_or(|m| css::media(&m.to_ascii_lowercase(), &self.env)) => {
                    if let Some(s) = self.parsed.get(&n) {
                        add(self, &s.1, &mut out, 0);
                    }
                }
                "link" => {
                    if let Some(Some(s)) = self.link(n).and_then(|h| self.sheets.get(h)) {
                        add(self, s, &mut out, 0);
                    }
                }
                _ => {}
            }
        }
        out.extend(self.extra.iter().cloned());
        out
    }

    fn link(&self, n: Id) -> Option<&str> {
        let rel = self.dom.attr(n, "rel")?.to_ascii_lowercase();
        let on = rel.split_ascii_whitespace().any(|r| r == "stylesheet") && !rel.contains("alternate") && self.dom.attr(n, "disabled").is_none();
        let fits = self.dom.attr(n, "media").is_none_or(|m| css::media(&m.to_ascii_lowercase(), &self.env));
        self.dom.attr(n, "href").filter(|_| on && fits)
    }

    /// Regeln, die nur in einem Schattenbaum gelten; `:host` trifft den Wirt und kommt zu den allgemeinen Regeln.
    fn shadow_sheets(&mut self) -> (HashMap<Id, Rc<Styler>>, Vec<Rc<Sheet>>) {
        let (mut inner, mut used) = (HashMap::new(), std::collections::BTreeSet::<usize>::new());
        for (h, r) in self.dom.hosts() {
            if !self.dom.connected(h) {
                continue;
            }
            let (mut list, mut keys) = (Vec::new(), Vec::new());
            for n in self.dom.descendants(r).collect::<Vec<_>>() {
                match self.dom.tag(n) {
                    "style" => {
                        let text = self.dom.text(n) + self.dom.attr(n, "%css").unwrap_or("");
                        if self.parsed.get(&n).is_none_or(|p| p.0 != text) {
                            let key = self.intern(&text);
                            self.interned.insert(n, key);
                            self.parsed.insert(n, (text, self.slips[key].0.clone()));
                        }
                        keys.push(self.interned[&n]);
                        list.push(self.parsed[&n].1.clone());
                    }
                    "link" => list.extend(self.link(n).and_then(|u| self.sheets.get(u)).and_then(|s| s.clone())),
                    _ => {}
                }
            }
            for k in self.adopted.get(&r).into_iter().flatten().filter_map(|n| self.given.get(n)) {
                keys.push(*k);
                list.push(self.slips[*k].0.clone());
            }
            used.extend(&keys);
            self.dom.set_rules(h, r, keys);
            let view = (self.env.width, self.env.height, self.env.dark);
            let same = |s: &(Vec<Rc<Sheet>>, _, _)| s.1 == view && s.0.len() == list.len() && s.0.iter().zip(&list).all(|(a, b)| Rc::ptr_eq(a, b));
            if !self.shades.get(&r).is_some_and(same) {
                // Viele Wirte derselben Sorte teilen sich dieselben Regeln.
                let twin = self.shades.values().find(|s| same(s)).map(|s| s.2.clone());
                let styler = twin.unwrap_or_else(|| Rc::new(Styler::new(&list, &self.env)));
                self.shades.insert(r, (list, view, styler));
            }
            inner.insert(r, self.shades[&r].2.clone());
        }
        (inner, used.iter().filter_map(|k| self.slips[*k].1.clone()).collect())
    }

    /// Gleicher Text ergibt dieselben Regeln, egal wie oft er in Schattenbäumen vorkommt.
    fn intern(&mut self, text: &str) -> usize {
        if let Some(k) = self.texts.get(text) {
            return *k;
        }
        let key = self.slips.len();
        let host = text.contains(":host").then(|| {
            let mark = format!("[%host=\"{key}\"]");
            let mut s = css::parse(&text.replace(":host-context(", ":not(*):is(").replace(":host(", &format!("{mark}:is(")).replace(":host", &mark));
            s.rules.retain(|r| r.selector.is_host());
            Rc::new(s)
        });
        self.slips.push((Rc::new(css::parse(text)), host));
        self.texts.insert(text.into(), key);
        key
    }

    /// Ein vom Skript gebautes Stylesheet hat einen neuen Text.
    pub fn give(&mut self, sheet: u32, text: &str) {
        let key = self.intern(text);
        if self.given.insert(sheet, key) != Some(key) && self.adopted.values().any(|l| l.contains(&sheet)) {
            self.nudge();
        }
    }

    /// `adoptedStyleSheets` eines Schattenbaums
    pub fn adopt(&mut self, root: Id, sheets: Vec<u32>) {
        self.adopted.insert(root, sheets);
        self.nudge();
    }

    /// Rechnet Regeln und Layout neu und meldet, was noch fehlt.
    pub fn update(&mut self, fonts: &Fonts) -> Vec<Need> {
        let t0 = std::time::Instant::now();
        let (shadows, hosts) = if self.dom.hosts().is_empty() { Default::default() } else { self.shadow_sheets() };
        let mut sheets = hosts;
        sheets.extend(self.collect_sheets());
        let view = (self.env.width, self.env.height, self.env.dark);
        let same = self.styler.as_ref().is_some_and(|s| s.1 == view && s.0.len() == sheets.len() && s.0.iter().zip(&sheets).all(|(a, b)| Rc::ptr_eq(a, b)));
        if !same {
            self.styler = Some((sheets.clone(), view, Rc::new(Styler::new(&sheets, &self.env))));
        }
        let Some((_, _, styler)) = self.styler.clone() else { return Vec::new() };
        let t1 = t0.elapsed();
        self.laid = Some((self.dom.version, self.change));
        self.uses_hover = styler.hover;
        let log = self.dom.log.replace(Vec::new());
        let mut state = std::mem::take(&mut self.state);
        let arrived = std::mem::take(&mut self.arrived);
        // Neue Schriften, andere Fenstergröße, zu viele Änderungen: ganz von vorn
        let hard = (self.change - self.soft, view);
        if log.is_none() || self.hard != Some(hard) || (!arrived.is_empty() && state.pictured) {
            state = State::default();
        }
        self.hard = Some(hard);
        for id in std::mem::take(&mut self.motion.loose) {
            if self.dom.connected(id) {
                state.mark(&self.dom, id, BOX);
            }
        }
        if !arrived.is_empty() {
            let inner = self.dom.hosts().into_iter().flat_map(|h| self.dom.descendants(h.1)).collect::<Vec<_>>();
            for n in self.dom.descendants(ROOT).chain(inner) {
                let u = match self.dom.tag(n) {
                    "img" => self.dom.picture(n),
                    "input" => self.dom.attr(n, "src"),
                    _ => None,
                };
                if u.is_some_and(|u| arrived.contains(u)) {
                    state.mark(&self.dom, n, BOX);
                }
            }
        }
        let of = |n: Id| {
            let top = self.dom.ancestors(n).last().unwrap_or(n);
            shadows.get(&top).unwrap_or(&styler).clone()
        };
        state.renew(&self.dom, &log.unwrap_or_default(), &self.env, &of, &mut self.styles);
        let images = &self.images;
        let sizes = |u: &str| images.get(u).and_then(|i| i.as_ref()).map(|i| i.size);
        let mut b = Builder::new(&self.dom, &styler, &self.env, &sizes);
        let shades = shadows.clone();
        b.shadows = shadows;
        b.motion = std::mem::take(&mut self.motion);
        b.state = state;
        b.styles = std::mem::take(&mut self.styles);
        let root = b.build();
        self.state = std::mem::take(&mut b.state);
        self.styles = std::mem::take(&mut b.styles);
        self.motion = std::mem::take(&mut b.motion);
        self.motion.sweep(&self.styles);
        if cfg!(test) || std::env::var_os("OXIDE_PRUEFE").is_some() {
            let mut b = Builder::new(&self.dom, &styler, &self.env, &sizes);
            b.shadows = shades;
            let wrong = match (&root, &b.build()) {
                (Some(a), Some(b)) => crate::renew::differs(&self.dom, a, b, &self.motion.loose, false, ""),
                (a, b) => (a.is_some() != b.is_some()).then(|| "ganze Seite".into()),
            };
            if let Some(w) = wrong {
                assert!(!cfg!(test), "Falsch weitergeführt: {w}");
                eprintln!("FALSCH {w}");
            }
        }
        let t2 = t0.elapsed();
        self.frag = root.map(|r| Layout { fonts, view: (self.env.width, self.env.height) }.document(&r));
        let t3 = t0.elapsed();
        self.cache.clear();
        self.clamp();
        self.replan();
        // Noch nie angefragte Dateien
        let mut need = Vec::new();
        for n in self.dom.descendants(ROOT).chain(self.dom.hosts().into_iter().flat_map(|h| self.dom.descendants(h.1)).collect::<Vec<_>>()) {
            if let ("link", Some(h)) = (self.dom.tag(n), self.link(n)) {
                need.push(Need::Sheet(h.into()));
            }
            let src = match self.dom.tag(n) {
                "img" => self.dom.picture(n),
                "input" if self.dom.attr(n, "type") == Some("image") => self.dom.attr(n, "src"),
                "video" => self.dom.attr(n, "poster"),
                _ => None,
            };
            need.extend(src.filter(|s| !s.is_empty()).map(|s| Need::Image(s.into())));
        }
        for s in &sheets {
            need.extend(s.imports.iter().map(|i| Need::Sheet(i.clone())));
        }
        need.extend(background_urls(&self.styles).into_iter().map(Need::Image));
        need.extend(self.web_fonts(&sheets));
        need.retain(|n| self.asked.insert(n.clone()));
        if std::env::var_os("OXIDE_ZEIT").is_some() {
            let ms = |d: std::time::Duration| d.as_secs_f64() * 1000.0;
            eprintln!("ZEIT regeln {:.1} stil {:.1} layout {:.1} rest {:.1} knoten {}", ms(t1), ms(t2 - t1), ms(t3 - t2), ms(t0.elapsed() - t3), self.dom.len());
        }
        need
    }

    /// Nur Schriften, die auf der Seite auch vorkommen.
    fn web_fonts(&self, sheets: &[Rc<Sheet>]) -> Vec<Need> {
        let used: HashSet<&str> = self.styles.values().flat_map(|s| s.font_family.iter().map(String::as_str)).collect();
        let mut out = Vec::new();
        for f in sheets.iter().flat_map(|s| &s.fonts) {
            let get = |n: &str| f.iter().find(|d| d.name == n).map(|d| d.value.as_str());
            let family = css::unquote(get("font-family").unwrap_or("")).to_lowercase();
            if !used.contains(family.as_str()) {
                continue;
            }
            // Teilschriften ohne lateinische Zeichen auslassen
            if get("unicode-range").is_some_and(|r| !r.to_ascii_lowercase().replace(' ', "").split(',').any(|r| r.starts_with("u+0") || r.starts_with("u+2?") || r.starts_with("u+4"))) {
                continue;
            }
            let src = css::split(get("src").unwrap_or(""), b',');
            // Oxide liest TrueType und WOFF, aber kein WOFF2.
            let best = src.iter().find(|s| {
                let l = s.to_ascii_lowercase();
                l.starts_with("url(") && !l.contains("woff2") && !l.contains(".eot") && !l.contains(".svg") && !l.contains("opentype") && !l.contains(".otf")
            });
            let Some(url) = best.and_then(|s| css::words(s).first().and_then(|u| crate::style::url(u))) else { continue };
            let weight = get("font-weight").map_or(400, |w| match w {
                "bold" => 700,
                w => w.split_whitespace().next().and_then(|w| w.parse().ok()).unwrap_or(400),
            });
            out.push(Need::Font { url, family, weight, italic: get("font-style").is_some_and(|s| s.contains("italic")) });
        }
        out
    }

    pub fn page_size(&self) -> (f32, f32) {
        self.frag.as_ref().map_or((0.0, 0.0), |f| (f.reach.0.max(f.w), f.reach.1.max(f.h)))
    }

    pub fn page_height(&self) -> f32 {
        self.frag.as_ref().map_or(0.0, |f| f.reach.1.max(f.h))
    }

    pub fn clamp(&mut self) {
        let (w, h) = self.frag.as_ref().map_or((0.0, 0.0), |f| (f.reach.0.max(f.w), f.reach.1.max(f.h)));
        self.scroll.page = (self.scroll.page.0.clamp(0.0, (w - self.env.width).max(0.0)), self.scroll.page.1.clamp(0.0, (h - self.env.height).max(0.0)));
    }

    /// Etwas hat sich geändert, das sich an einzelnen Elementen festmachen lässt.
    pub fn nudge(&mut self) {
        self.change += 1;
        self.soft += 1;
    }

    /// Ein Bild ist da, oder es kommt keins.
    pub fn picture(&mut self, url: String, p: Option<Picture>) {
        self.renewed.insert(url.clone());
        self.arrived.insert(url.clone());
        self.images.insert(url, p);
        self.nudge();
    }

    /// Nach dem Scrollen reicht eine neue Zeichenliste.
    pub fn replan(&mut self) {
        self.areas = None;
        self.cmds = self.frag.as_ref().map_or_else(Vec::new, |f| paint::plan(f, &self.scroll, (self.env.width, self.env.height), self.scale));
    }

    /// Bewegt laufende Übergänge und Animationen weiter. `true`: Das Bild ist neu.
    pub fn animate(&mut self, now: f64) -> bool {
        if !self.motion.active() {
            self.motion.now = now;
            return false;
        }
        let Ok(list) = self.motion.go(now) else {
            self.nudge();
            return true;
        };
        let mut all: HashMap<Id, Vec<Swap>> = HashMap::new();
        for s in list {
            if s.key.1 == 0 {
                self.styles.insert(s.key.0, s.new.clone());
            }
            all.entry(s.key.0).or_default().push(s);
        }
        if let Some(f) = &mut self.frag {
            motion::swap(f, &all, None);
        }
        self.replan();
        true
    }

    /// Passt das Layout noch zum Dokument?
    pub fn is_fresh(&self) -> bool {
        self.laid == Some((self.dom.version, self.change))
    }

    pub fn area(&mut self, id: Id) -> Option<&Area> {
        if self.areas.is_none() {
            self.areas = self.frag.as_ref().map(|f| paint::areas(f, &self.scroll, (self.env.width, self.env.height)));
        }
        self.areas.as_ref()?.get(&id)
    }

    /// Das ganze Bild von Grund auf
    pub fn paint(&self, fonts: &Fonts, out: &mut Pixmap) {
        out.data.fill([255; 4]);
        let image = |u: &str| self.images.get(u).and_then(|i| i.as_ref()).map(|i| i.pixels.clone());
        let all = out.area();
        Painter { fonts, dom: &self.dom, image: &image, cache: &self.cache }.paint(&self.cmds, out, &all);
    }

    /// Bringt das Bild auf den neuesten Stand und zeichnet dabei nur, was sich geändert hat. `marks` liegen obenauf.
    pub fn show(&mut self, fonts: &Fonts, marks: Vec<(Rect, Color)>, out: &mut Pixmap) {
        let image = |u: &str| self.images.get(u).and_then(|i| i.as_ref()).map(|i| i.pixels.clone());
        let painter = Painter { fonts, dom: &self.dom, image: &image, cache: &self.cache };
        let view = out.area();
        let svgs = painter.prints(&self.cmds);
        let old = self.last.take().filter(|l| (l.image.width, l.image.height, l.scale) == (out.width, out.height, self.scale));
        let d = |l: &Last| ((l.scroll.0 - self.scroll.page.0) * self.scale, (l.scroll.1 - self.scroll.page.1) * self.scale);
        let whole = |v: f32| (v - v.round()).abs() < 0.01;
        let (mut image, areas) = match old {
            Some(mut l) if whole(d(&l).0) && whole(d(&l).1) && d(&l).0.abs() < view.w() && d(&l).1.abs() < view.h() => {
                let d = (d(&l).0.round(), d(&l).1.round());
                if d != (0.0, 0.0) {
                    l.image.slide(d.0 as i32, d.1 as i32);
                }
                let new = |u: &str| self.renewed.contains(u) || u.strip_prefix("svg:").and_then(|i| i.parse::<Id>().ok()).is_some_and(|i| svgs.get(&i) != l.svgs.get(&i));
                let mut areas = paint::damage(&l.cmds, &self.cmds, d, &view, &new);
                if l.marks != marks || d != (0.0, 0.0) {
                    let edge = |r: &Rect| Rect { x0: r.x0.floor() - 1.0, y0: r.y0.floor() - 1.0, x1: r.x1.ceil() + 1.0, y1: r.y1.ceil() + 1.0 }.cut(&view);
                    areas.extend(l.marks.iter().map(|m| edge(&m.0.shift(d.0, d.1))).chain(marks.iter().map(|m| edge(&m.0))).filter(|r| !r.is_empty()).reduce(|a, b| a.join(&b)));
                }
                (l.image, areas)
            }
            Some(l) => (l.image, vec![view]),
            None => (Pixmap::new(out.width, out.height), vec![view]),
        };
        // Überlappende Bereiche zweimal zu zeichnen kostet mehr als einer für alle.
        let sum: f32 = areas.iter().map(|r| r.w() * r.h()).sum();
        let areas = if sum > view.w() * view.h() * 0.8 { vec![view] } else { areas };
        for r in &areas {
            let clip = crate::raster::Clip { rect: *r, masks: Vec::new() };
            for y in r.y0 as usize..r.y1 as usize {
                image.data[y * out.width + r.x0 as usize..y * out.width + r.x1 as usize].fill([255; 4]);
            }
            painter.paint(&self.cmds, &mut image, r);
            for (m, c) in &marks {
                image.fill_rect(m, &clip, *c);
            }
        }
        if cfg!(test) || std::env::var_os("OXIDE_PRUEFE").is_some() {
            let mut all = Pixmap::new(out.width, out.height);
            all.data.fill([255; 4]);
            painter.paint(&self.cmds, &mut all, &view);
            for (m, c) in &marks {
                all.fill_rect(m, &all.clip(), *c);
            }
            let far = |a: &[u8; 4], b: &[u8; 4]| a.iter().zip(b).any(|(a, b)| a.abs_diff(*b) > 24);
            let bad: Vec<usize> = (0..all.data.len()).filter(|i| far(&all.data[*i], &image.data[*i])).collect();
            if let Some(i) = bad.first().filter(|_| bad.len() > 20) {
                eprintln!("FALSCH gezeichnet: {} Punkte ab {},{}; Bereiche {areas:?}", bad.len(), i % out.width, i / out.width);
                assert!(!cfg!(test), "falsch aufgefrischt");
            }
        }
        out.data.copy_from_slice(&image.data);
        self.renewed.clear();
        self.last = Some(Last { image, cmds: self.cmds.clone(), scroll: self.scroll.page, scale: self.scale, marks, svgs });
    }

    /// Vergisst das letzte Bild, etwa weil eine Schrift dazugekommen ist.
    pub fn forget(&mut self) {
        self.last = None;
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        paint::hit(&self.cmds, x, y)
    }

    pub fn bounds(&self, id: Id) -> Option<Rect> {
        paint::bounds(&self.cmds, id).or_else(|| self.dom.descendants(id).filter_map(|d| paint::bounds(&self.cmds, d)).reduce(|a, b| a.join(&b)))
    }

    pub fn title(&self) -> String {
        self.dom.find("title").map(|t| self.dom.text(t).split_whitespace().collect::<Vec<_>>().join(" ")).unwrap_or_default()
    }

    /// Der nächste Link über einem Knoten.
    pub fn link_at(&self, id: Id) -> Option<&str> {
        std::iter::once(id).chain(self.dom.ancestors(id)).find(|n| self.dom.tag(*n) == "a").and_then(|n| self.dom.attr(n, "href"))
    }
}
