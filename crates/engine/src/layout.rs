//! Ordnet Kästen an: Blöcke, Zeilen, schwebende und verankerte Elemente, Flexbox, Grid und Tabellen.

use crate::boxes::{Kind, Node, What};
use crate::dom::Id;
use crate::font::{Fonts, Glyph};
use crate::style::{Align, Display, LineHeight, Overflow, Position, Side, Style, Track, VAlign};
use crate::value::Len;
use std::rc::Rc;

/// Ein fertig platzierter Kasten. Lage relativ zur Außenkante des Elternkastens.
#[derive(Clone, Debug)]
pub struct Frag {
    pub node: Option<Id>,
    pub style: Rc<Style>,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub border: [f32; 4],
    pub padding: [f32; 4],
    pub what: Out,
    pub children: Vec<Frag>,
    /// Wie weit der Inhalt reicht, fürs Scrollen
    pub reach: (f32, f32),
    /// Grundlinie der ersten und letzten Zeile ab Oberkante
    pub first: Option<f32>,
    pub last: Option<f32>,
}

#[derive(Clone)]
pub enum Out {
    Box,
    /// Text samt Zeichen und Grundlinie ab Oberkante
    Text { text: Rc<str>, glyphs: Rc<Vec<Glyph>>, base: f32 },
    Replaced(What),
    /// Hier stünde ein verankertes Element im Fluss.
    Later(Rc<Node>),
}

impl std::fmt::Debug for Out {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Out::Box => f.write_str("Box"),
            Out::Text { text, .. } => write!(f, "{text:?}"),
            Out::Replaced(w) => write!(f, "{w:?}"),
            Out::Later(_) => f.write_str("Later"),
        }
    }
}

type Key = (u32, Option<u32>, Option<u32>, Option<u32>, bool);

#[derive(Debug)]
pub struct Cached(Key, Frag);

/// Vorgaben von außen: Platz ringsum und erzwungene Außenmaße.
#[derive(Clone, Copy, Debug, Default)]
pub struct Space {
    pub width: f32,
    pub height: Option<f32>,
    pub set_w: Option<f32>,
    pub set_h: Option<f32>,
    pub shrink: bool,
}

/// Abstände, die ineinanderfallen: größter positiver und kleinster negativer.
#[derive(Clone, Copy, Debug, Default)]
struct Gap(f32, f32);

impl Gap {
    fn of(v: f32) -> Gap {
        Gap(v.max(0.0), v.min(0.0))
    }
    fn join(self, o: Gap) -> Gap {
        Gap(self.0.max(o.0), self.1.min(o.1))
    }
    fn value(self) -> f32 {
        self.0 + self.1
    }
}

/// Schwebende Elemente eines Bereichs: links?, x, y, Breite, Höhe.
#[derive(Default)]
struct Floats(Vec<(bool, f32, f32, f32, f32)>);

impl Floats {
    /// Freier Raum zwischen den schwebenden Elementen in einem Streifen.
    fn free(&self, y: f32, h: f32, x0: f32, x1: f32) -> (f32, f32) {
        let (mut l, mut r) = (x0, x1);
        for f in self.0.iter().filter(|f| f.2 < y + h.max(1.0) && f.2 + f.4 > y) {
            if f.0 { l = l.max(f.1 + f.3) } else { r = r.min(f.1) }
        }
        (l, r)
    }
    /// Die nächste Unterkante unter `y`.
    fn next(&self, y: f32) -> Option<f32> {
        self.0.iter().map(|f| f.2 + f.4).filter(|b| *b > y + 0.01).min_by(f32::total_cmp)
    }
    fn below(&self, side: Side) -> f32 {
        let hit = |l: bool| side == Side::Both || (side == Side::Left) == l;
        self.0.iter().filter(|f| side != Side::None && hit(f.0)).map(|f| f.2 + f.4).fold(0.0, f32::max)
    }
    fn place(&mut self, left: bool, w: f32, h: f32, mut y: f32, x0: f32, x1: f32) -> (f32, f32) {
        // Nie höher als ein früheres schwebendes Element
        y = self.0.iter().map(|f| f.2).fold(y, f32::max);
        loop {
            let (l, r) = self.free(y, h.min(1.0), x0, x1);
            if r - l + 0.01 >= w || (l <= x0 && r >= x1) {
                let x = if left { l } else { r - w };
                self.0.push((left, x, y, w, h));
                return (x, y);
            }
            match self.next(y) {
                Some(n) => y = n,
                None => return (x0, y),
            }
        }
    }
}

struct Block {
    frag: Frag,
    bottom: Gap,
    /// Leer und ohne Höhe: Die Abstände darüber und darunter fallen zusammen.
    through: bool,
}

#[derive(Default)]
struct Flow {
    kids: Vec<Frag>,
    h: f32,
    bottom: Gap,
    empty: bool,
    first: Option<f32>,
    last: Option<f32>,
}

pub struct Layout<'a> {
    pub fonts: &'a Fonts,
    pub view: (f32, f32),
}

fn four(l: &[Len; 4], base: f32) -> [f32; 4] {
    std::array::from_fn(|i| l[i].resolve(base).max(0.0))
}

fn borders(s: &Style) -> [f32; 4] {
    std::array::from_fn(|i| s.border(i))
}

pub fn line_height(s: &Style, fonts: &Fonts) -> f32 {
    match s.line_height {
        LineHeight::Px(p) => p,
        LineHeight::Times(t) => t * s.font_size,
        LineHeight::Normal => fonts.pick(&s.font_family, s.font_weight, s.italic).first().map_or(1.2 * s.font_size, |p| (p.font.ascent * s.font_size).round() + (p.font.descent * s.font_size).round() + p.font.gap * s.font_size),
    }
}

/// Ober- und Unterlänge der Zeile inklusive Zeilenabstand, dazu die reine Oberlänge.
fn metrics(s: &Style, fonts: &Fonts) -> (f32, f32, f32, f32) {
    let (a, d) = fonts.pick(&s.font_family, s.font_weight, s.italic).first().map_or((0.8, 0.2), |p| (p.font.ascent, p.font.descent));
    let (a, d) = ((a * s.font_size).round(), (d * s.font_size).round());
    let half = (line_height(s, fonts) - a - d) / 2.0;
    (a + half, d + half, a, d)
}

fn transform_text(t: &str, how: &str) -> String {
    match how {
        "uppercase" => t.to_uppercase(),
        "lowercase" => t.to_lowercase(),
        "capitalize" => {
            let mut new = true;
            let up = t.chars().flat_map(|c| {
                let v: Vec<char> = if new { c.to_uppercase().collect() } else { vec![c] };
                new = !(c.is_alphanumeric() || c == '\'');
                v
            });
            up.collect()
        }
        _ => t.to_string(),
    }
}

enum Item<'n> {
    Text(&'n Rc<Node>, String),
    Open(&'n Rc<Node>),
    Close(&'n Rc<Node>),
    Atom(&'n Rc<Node>),
    Break(&'n Rc<Node>),
    Out(&'n Rc<Node>),
    Float(&'n Rc<Node>),
}

fn items<'n>(kids: &'n [Rc<Node>], space: &mut bool, out: &mut Vec<Item<'n>>) {
    for k in kids {
        if k.style.is_out_of_flow() {
            out.push(Item::Out(k));
        } else if k.style.float != Side::None {
            out.push(Item::Float(k));
        } else if let Kind::Text(t) = &k.kind {
            let s = &k.style;
            let t = if s.text_transform == "none" { t.to_string() } else { transform_text(t, s.text_transform) };
            if s.keep_space {
                *space = false;
                out.push(Item::Text(k, t.replace('\r', "")));
                continue;
            }
            // Leerraum über Elementgrenzen hinweg zu einem Zeichen zusammenziehen
            let mut r = String::with_capacity(t.len());
            for c in t.chars() {
                if s.keep_lines && c == '\n' {
                    while r.ends_with(' ') {
                        r.pop();
                    }
                    r.push(c);
                    *space = true;
                } else if c.is_ascii_whitespace() {
                    if !*space {
                        r.push(' ');
                    }
                    *space = true;
                } else {
                    r.push(c);
                    *space = false;
                }
            }
            if !r.is_empty() {
                out.push(Item::Text(k, r));
            }
        } else if k.kind == Kind::Break {
            *space = true;
            out.push(Item::Break(k));
        } else if k.is_open_inline() {
            out.push(Item::Open(k));
            items(&k.children, space, out);
            out.push(Item::Close(k));
        } else {
            *space = false;
            out.push(Item::Atom(k));
        }
    }
}

/// Zerlegt Text an den Stellen, an denen eine Zeile enden darf.
fn chunks(t: &str) -> Vec<&str> {
    let wide = |c: char| matches!(c as u32, 0x2e80..=0xa4cf | 0xac00..=0xd7af | 0xf900..=0xfaff | 0xff00..=0xffef | 0x20000..=0x3ffff);
    let (mut out, mut start, mut prev) = (Vec::new(), 0, None::<char>);
    for (i, c) in t.char_indices() {
        if let Some(p) = prev {
            let closing = matches!(c, '、' | '。' | '，' | '．' | '！' | '？' | '」' | '）' | '：');
            let dash = matches!(p, '-' | '–' | '—') && c.is_alphabetic() && i - start > p.len_utf8();
            if (p == ' ' && c != ' ') || p == '\n' || c == '\n' || p == '\t' || p == '\u{200b}' && start > 0 || p == '\u{ad}' || dash || (wide(c) || wide(p)) && !closing && c != ' ' {
                out.push(&t[start..i]);
                start = i;
            }
        }
        prev = Some(c);
    }
    if start < t.len() {
        out.push(&t[start..]);
    }
    out
}

/// Ein Stück einer Zeile.
struct Piece {
    x: f32,
    w: f32,
    /// Höhe über und unter der eigenen Grundlinie
    up: f32,
    down: f32,
    /// Verschiebung der Grundlinie nach unten
    shift: f32,
    edge: Option<VAlign>,
    /// Endet mit einem Leerzeichen dieser Breite
    space: f32,
    frag: Frag,
    text: String,
    glyphs: Vec<Glyph>,
}

struct Open<'n> {
    node: &'n Rc<Node>,
    x: f32,
    shift: f32,
    /// Fortsetzung aus der vorigen Zeile?
    again: bool,
    slot: usize,
    offset: (f32, f32),
}

impl Layout<'_> {
    fn leaf(&self, n: &Node, what: Out, w: f32, h: f32) -> Frag {
        Frag { node: n.id, style: n.style.clone(), x: 0.0, y: 0.0, w, h, border: [0.0; 4], padding: [0.0; 4], what, children: Vec::new(), reach: (w, h), first: None, last: None }
    }

    /// Das ganze Dokument; Breite und Höhe des Fensters stehen in `view`.
    pub fn document(&self, root: &Rc<Node>) -> Frag {
        let s = Space { width: self.view.0, height: Some(self.view.1), ..Space::default() };
        let top = root.style.margin[0].resolve(self.view.0);
        let mut b = self.block(root, s, None);
        b.frag.x = root.style.margin[3].resolve(self.view.0);
        b.frag.y = top;
        let bottom = b.frag.y + b.frag.h + b.bottom.value();
        let mut page = Frag { node: None, style: Rc::new(Style::initial()), x: 0.0, y: 0.0, w: self.view.0, h: bottom.max(self.view.1), border: [0.0; 4], padding: [0.0; 4], what: Out::Box, children: vec![b.frag], reach: (0.0, 0.0), first: None, last: None };
        // Verankerte Elemente brauchen die fertigen Maße ihrer Umgebung.
        self.anchor(&mut page, 0.0, 0.0, (0.0, 0.0, self.view.0, self.view.1), 0);
        measure(&mut page);
        page
    }

    fn anchor(&self, f: &mut Frag, ax: f32, ay: f32, cb: (f32, f32, f32, f32), depth: usize) {
        for c in &mut f.children {
            if let Out::Later(n) = &c.what {
                let n = n.clone();
                let area = if n.style.position == Position::Fixed { (0.0, 0.0, self.view.0, self.view.1) } else { cb };
                let (sx, sy) = (ax + c.x, ay + c.y);
                *c = self.absolute(&n, area, (sx, sy));
                c.x -= ax;
                c.y -= ay;
            }
            let (x, y) = (ax + c.x, ay + c.y);
            let inner = if c.style.is_positioned() || c.style.is_moved() { (x + c.border[3], y + c.border[0], c.w - c.border[1] - c.border[3], c.h - c.border[0] - c.border[2]) } else { cb };
            if depth < 2000 {
                self.anchor(c, x, y, inner, depth + 1);
            }
        }
    }

    fn absolute(&self, n: &Rc<Node>, (cx, cy, cw, ch): (f32, f32, f32, f32), fallback: (f32, f32)) -> Frag {
        let s = &n.style;
        let side = |i: usize| s.inset[i].get(Some(if i % 2 == 0 { ch } else { cw }));
        let [top, right, bottom, left] = std::array::from_fn(side);
        let m: [Option<f32>; 4] = std::array::from_fn(|i| s.margin[i].get(Some(cw)));
        let m0 = |i: usize| m[i].unwrap_or(0.0);
        let mut space = Space { width: cw, height: Some(ch), shrink: true, ..Space::default() };
        let replaced = matches!(n.kind, Kind::Replaced { .. });
        if let (Some(l), Some(r), Len::Auto, false) = (left, right, &s.width, replaced) {
            space.set_w = Some(self.limit_w(s, cw - l - r - m0(1) - m0(3), cw));
        } else {
            // Links und rechts frei: Der Platz endet am Rand des Bezugskastens.
            space.width = cw - left.unwrap_or(0.0) - right.unwrap_or(0.0);
            if s.width.has_percent() || s.max_width.has_percent() || s.min_width.has_percent() {
                space.width = cw;
            }
        }
        if let (Some(t), Some(b), Len::Auto, false, None) = (top, bottom, &s.height, replaced, s.ratio) {
            space.set_h = Some(self.limit_h(s, ch - t - b - m0(0) - m0(2), Some(ch)));
        }
        let mut f = self.block(n, space, None).frag;
        let auto = |a: Option<f32>, b: Option<f32>, free: f32| match (a, b) {
            (None, None) if free > 0.0 => free / 2.0,
            (None, Some(b)) => free - b,
            (a, _) => a.unwrap_or(0.0),
        };
        f.x = match (left, right) {
            (Some(l), Some(r)) => cx + l + auto(m[3], m[1], cw - l - r - f.w),
            (Some(l), None) => cx + l + m0(3),
            (None, Some(r)) => cx + cw - r - m0(1) - f.w,
            _ => fallback.0 + m0(3),
        };
        f.y = match (top, bottom) {
            (Some(t), Some(b)) => cy + t + auto(m[0], m[2], ch - t - b - f.h),
            (Some(t), None) => cy + t + m0(0),
            (None, Some(b)) => cy + ch - b - m0(2) - f.h,
            _ => fallback.1 + m0(0),
        };
        f
    }

    fn chrome(&self, s: &Style, base: f32) -> (f32, f32) {
        let (p, b) = (four(&s.padding, base), borders(s));
        (p[1] + p[3] + b[1] + b[3], p[0] + p[2] + b[0] + b[2])
    }

    fn limit_w(&self, s: &Style, w: f32, base: f32) -> f32 {
        let (cw, _) = self.chrome(s, base);
        let out = |v: f32| if s.border_box { v.max(cw) } else { v + cw };
        let w = s.max_width.get(Some(base)).map_or(w, |m| w.min(out(m)));
        s.min_width.get(Some(base)).map_or(w, |m| w.max(out(m))).max(cw)
    }

    fn limit_h(&self, s: &Style, h: f32, base: Option<f32>) -> f32 {
        let (_, ch) = self.chrome(s, base.unwrap_or(0.0));
        let out = |v: f32| if s.border_box { v.max(ch) } else { v + ch };
        let h = s.max_height.get(base).map_or(h, |m| h.min(out(m)));
        s.min_height.get(base).map_or(h, |m| h.max(out(m))).max(ch)
    }

    /// Abstand nach oben, zusammengefallen mit dem des ersten Kindes.
    fn top_gap(&self, n: &Node, cw: f32) -> Gap {
        let s = &n.style;
        let own = Gap::of(s.margin[0].resolve(cw));
        if n.is_island() || s.border(0) > 0.0 || s.padding[0].resolve(cw) > 0.0 || matches!(n.kind, Kind::Replaced { .. }) {
            return own;
        }
        match n.children.iter().find(|c| c.in_flow() && !c.is_blank_text()) {
            Some(c) if !c.is_inline() && c.style.clear == Side::None => own.join(self.top_gap(c, cw)),
            _ => own,
        }
    }

    /// Ein Kasten mit Rand, Innenabstand und Inhalt; die Lage setzt der Aufrufer.
    fn block(&self, n: &Rc<Node>, sp: Space, fl: Option<(&mut Floats, f32, f32)>) -> Block {
        let s = &n.style;
        let key = (sp.width.to_bits(), sp.height.map(f32::to_bits), sp.set_w.map(f32::to_bits), sp.set_h.map(f32::to_bits), sp.shrink);
        let fresh = fl.is_none();
        if fresh {
            if let Some(c) = n.cache.borrow().iter().find(|c| c.0 == key) {
                return Block { frag: c.1.clone(), bottom: Gap::of(s.margin[2].resolve(sp.width)), through: false };
            }
        }
        let (pad, bor) = (four(&s.padding, sp.width), borders(s));
        let (cw, ch) = (pad[1] + pad[3] + bor[1] + bor[3], pad[0] + pad[2] + bor[0] + bor[2]);
        let out = |v: f32, c: f32| if s.border_box { v.max(c) } else { v + c };
        let mut frag = Frag { node: n.id, style: s.clone(), x: 0.0, y: 0.0, w: 0.0, h: 0.0, border: bor, padding: pad, what: Out::Box, children: Vec::new(), reach: (0.0, 0.0), first: None, last: None };
        let mut bottom = Gap::of(s.margin[2].resolve(sp.width));
        if let Kind::Replaced { size, ratio, what } = &n.kind {
            (frag.w, frag.h) = self.replaced(s, *size, *ratio, sp, (cw, ch));
            frag.what = Out::Replaced(what.clone());
            return Block { frag, bottom, through: false };
        }
        let margins = s.margin[1].resolve(sp.width) + s.margin[3].resolve(sp.width);
        let avail = (sp.width - margins).max(0.0);
        let known_h = sp.set_h.or_else(|| s.height.get(sp.height).map(|h| self.limit_h(s, out(h, ch), sp.height)));
        let table = matches!(s.display, Display::Table | Display::InlineTable);
        let w = sp.set_w.unwrap_or_else(|| {
            let fit = || {
                let (min, max) = self.widths(n);
                max.min(avail.max(min))
            };
            let w = match &s.width {
                Len::MinContent => self.widths(n).0,
                Len::MaxContent => self.widths(n).1,
                Len::FitContent => fit(),
                Len::Auto => match (s.ratio, known_h) {
                    (Some(r), Some(h)) => (h - ch) * r + cw,
                    _ if sp.shrink || table || s.knob => fit(),
                    _ => avail,
                },
                l => out(l.resolve(sp.width), cw),
            };
            self.limit_w(s, w, sp.width)
        });
        frag.w = w;
        let inner = (w - cw).max(0.0);
        let inner_h = known_h.or_else(|| s.ratio.filter(|_| s.height.is_auto()).map(|r| if s.border_box { w / r } else { inner / r + ch })).map(|h| (h - ch).max(0.0));
        let (x0, y0) = (bor[3] + pad[3], bor[0] + pad[0]);
        let mut through = false;
        // Greift `min-height` oder `max-height`, verteilen die Kinder diese Höhe statt der eigenen.
        let within = |lay: &dyn Fn(Option<f32>) -> Flow| {
            let f = lay(inner_h);
            let h = self.limit_h(s, f.h + ch, sp.height) - ch;
            if inner_h.is_none() && (h - f.h).abs() > 0.01 { lay(Some(h)) } else { f }
        };
        let mut flow = match s.display {
            Display::Flex | Display::InlineFlex => within(&|h| self.flex(n, inner, h, s)),
            Display::Grid | Display::InlineGrid => within(&|h| self.grid(n, inner, h, s)),
            Display::Table | Display::InlineTable => {
                let f = self.table(n, inner, inner_h);
                // Eine Tabelle ist nie schmaler als ihr Inhalt.
                let need = f.kids.iter().map(|k| k.x + k.w).fold(0.0, f32::max);
                if need > inner && sp.set_w.is_none() {
                    frag.w = need + cw;
                }
                f
            }
            _ => {
                let mut own = Floats::default();
                let island = fresh || n.is_island();
                let (fl, ox, oy) = match fl {
                    Some((f, x, y)) if !island => (f, x + x0, y + y0),
                    _ => (&mut own, 0.0, 0.0),
                };
                let open_top = !island && bor[0] == 0.0 && pad[0] == 0.0;
                let open_bottom = !island && bor[2] == 0.0 && pad[2] == 0.0 && known_h.is_none() && s.min_height.get(sp.height).unwrap_or(0.0) == 0.0;
                let mut f = self.flow(&n.children, s, inner, inner_h, fl, ox, oy, open_top, open_bottom);
                if island {
                    f.h = f.h.max(own.below(Side::Both));
                }
                through = f.empty && open_top && open_bottom;
                f
            }
        };
        bottom = bottom.join(flow.bottom);
        // `min-height` und `max-height` gelten auch für erzwungene Verhältnisse, nicht für Vorgaben von außen.
        let mut h = match sp.set_h {
            Some(h) => h,
            None => self.limit_h(s, inner_h.filter(|_| known_h.is_some() || flow.h <= inner_h.unwrap_or(0.0)).unwrap_or(flow.h) + ch, sp.height),
        };
        if table {
            h = h.max(flow.h + ch);
        }
        frag.h = h;
        let block = !matches!(s.display, Display::Flex | Display::InlineFlex | Display::Grid | Display::InlineGrid);
        let y0 = if s.knob && block { y0 + ((h - ch - flow.h) / 2.0).max(0.0) } else { y0 };
        for k in &mut flow.kids {
            k.x += x0;
            k.y += y0;
        }
        frag.first = flow.first.map(|b| b + y0);
        frag.last = flow.last.map(|b| b + y0);
        if let Some(m) = &n.marker {
            let base = frag.first.unwrap_or_else(|| y0 + metrics(s, self.fonts).0);
            let picks = self.fonts.pick(&s.font_family, s.font_weight, s.italic);
            let (glyphs, mw) = self.fonts.shape(m, &picks, s.font_size, 0.0, 0.0);
            let (_, _, a, d) = metrics(s, self.fonts);
            let mut t = self.leaf(n, Out::Text { text: m.as_str().into(), glyphs: Rc::new(glyphs), base: a }, mw, a + d);
            t.style = Rc::new(s.child());
            t.x = x0 - mw - s.font_size * 0.45;
            t.y = base - a;
            flow.kids.insert(0, t);
        }
        frag.children = flow.kids;
        if fresh {
            let mut c = n.cache.borrow_mut();
            if c.len() >= 6 {
                c.remove(0);
            }
            c.push(Cached(key, frag.clone()));
        }
        Block { frag, bottom, through }
    }

    fn replaced(&self, s: &Style, size: (Option<f32>, Option<f32>), ratio: Option<f32>, sp: Space, (cw, ch): (f32, f32)) -> (f32, f32) {
        let inner = |v: f32, c: f32| if s.border_box { (v - c).max(0.0) } else { v };
        let ratio = ratio.or(s.ratio);
        let w = sp.set_w.map(|w| w - cw).or_else(|| s.width.get(Some(sp.width)).map(|w| inner(w, cw)));
        let h = sp.set_h.map(|h| h - ch).or_else(|| s.height.get(sp.height).map(|h| inner(h, ch)));
        let max_w = s.max_width.get(Some(sp.width)).map_or(f32::INFINITY, |m| inner(m, cw));
        let min_w = s.min_width.get(Some(sp.width)).map_or(0.0, |m| inner(m, cw));
        let max_h = s.max_height.get(sp.height).map_or(f32::INFINITY, |m| inner(m, ch));
        let min_h = s.min_height.get(sp.height).map_or(0.0, |m| inner(m, ch));
        let (w, h) = match (w, h, ratio) {
            (Some(w), Some(h), _) => (w.min(max_w).max(min_w), h.min(max_h).max(min_h)),
            (Some(w), None, r) => {
                let w = w.min(max_w).max(min_w);
                (w, r.map_or(size.1.unwrap_or(0.0), |r| w / r).min(max_h).max(min_h))
            }
            (None, Some(h), r) => {
                let h = h.min(max_h).max(min_h);
                (r.map_or(size.0.unwrap_or(0.0), |r| h * r).min(max_w).max(min_w), h)
            }
            (None, None, r) => {
                let full = (sp.width - s.margin[1].resolve(sp.width) - s.margin[3].resolve(sp.width) - cw).max(0.0);
                let w = size.0.unwrap_or(if r.is_some() { size.1.map_or(full, |h| h * r.unwrap_or(1.0)) } else { 0.0 });
                let mut w = w.min(max_w).max(min_w);
                let mut h = r.map_or(size.1.unwrap_or(0.0), |r| w / r);
                if let Some(r) = r {
                    if h > max_h {
                        (w, h) = ((max_h * r).max(min_w), max_h);
                    } else if h < min_h {
                        (w, h) = ((min_h * r).min(max_w), min_h);
                    }
                }
                (w, h.min(max_h).max(min_h))
            }
        };
        (w.max(0.0) + cw, h.max(0.0) + ch)
    }

    #[allow(clippy::too_many_arguments)]
    fn flow(&self, kids: &[Rc<Node>], s: &Style, cw: f32, ch: Option<f32>, fl: &mut Floats, ox: f32, oy: f32, open_top: bool, open_bottom: bool) -> Flow {
        let mut out = Flow { empty: true, ..Flow::default() };
        let (mut y, mut gap, mut at_top) = (0.0f32, Gap::default(), open_top);
        let mut i = 0;
        while i < kids.len() {
            let k = &kids[i];
            if k.is_inline() || (!k.in_flow() && kids[i..].iter().find(|k| k.in_flow() && !k.is_blank_text()).is_some_and(|k| k.is_inline())) {
                // Alles bis zum nächsten Block gehört in dieselben Zeilen.
                let end = kids[i..].iter().position(|k| !k.is_inline() && k.in_flow()).map_or(kids.len(), |e| i + e);
                let group = &kids[i..end];
                i = end;
                let real = group.iter().any(|k| k.in_flow() && !k.is_blank_text());
                if real {
                    if !at_top {
                        y += gap.value();
                    }
                    gap = Gap::default();
                }
                let at = if real || at_top { y } else { y + gap.value() };
                let mut lines = self.inline(group, s, cw, ch, fl, ox, oy + at);
                lines.kids.iter_mut().for_each(|k| k.y += at);
                if lines.h > 0.0 {
                    at_top = false;
                    out.empty = false;
                }
                out.first = out.first.or(lines.first.map(|b| b + at));
                out.last = lines.last.map(|b| b + at).or(out.last);
                y += lines.h;
                out.kids.append(&mut lines.kids);
                continue;
            }
            i += 1;
            if k.style.is_out_of_flow() {
                let mut f = self.leaf(k, Out::Later(k.clone()), 0.0, 0.0);
                f.y = if at_top { y } else { y + gap.value() };
                out.kids.push(f);
                continue;
            }
            if k.style.float != Side::None {
                let at = if at_top { y } else { y + gap.value() };
                out.kids.push(self.float(k, cw, ch, fl, ox, oy, at));
                continue;
            }
            let before = (y, gap);
            let t = self.top_gap(k, cw);
            if !at_top {
                gap = gap.join(t);
                y += gap.value();
            }
            if k.style.clear != Side::None {
                let to = fl.below(k.style.clear) - oy;
                if to > y {
                    y = to;
                    at_top = false;
                }
            }
            let mut sp = Space { width: cw, height: ch, ..Space::default() };
            let (mut x, mut shift) = (0.0, 0.0);
            let block = if k.is_island() || matches!(k.kind, Kind::Replaced { .. }) {
                // Weicht schwebenden Elementen als Ganzes aus.
                let mut b;
                loop {
                    let (l, r) = fl.free(oy + y, 1.0, ox, ox + cw);
                    let free = r - l;
                    if free < cw && k.style.width.is_auto() {
                        sp.width = free;
                    }
                    b = self.block(k, sp, None);
                    let fits = b.frag.w <= free + 0.5 || free >= cw;
                    match fl.next(oy + y) {
                        Some(n) if !fits => y = n - oy,
                        _ => {
                            shift = l - ox;
                            x = free;
                            break;
                        }
                    }
                }
                b
            } else {
                self.block(k, sp, Some((fl, ox + k.style.margin[3].resolve(cw), oy + y)))
            };
            let mut f = block.frag;
            let free = if shift > 0.0 || x > 0.0 && x < cw { x } else { cw };
            let (l, r) = (k.style.margin[3].get(Some(cw)), k.style.margin[1].get(Some(cw)));
            f.x = shift
                + match (l, r) {
                    (None, None) => ((free - f.w) / 2.0).max(0.0),
                    (None, Some(r)) => (free - f.w - r).max(0.0),
                    (Some(l), _) => l,
                };
            f.y = y;
            if block.through {
                // Leerer Block: Seine Abstände verschmelzen mit denen drumherum.
                if at_top {
                    gap = gap.join(t).join(block.bottom);
                } else {
                    (y, gap) = (before.0, before.1.join(t).join(block.bottom));
                }
            } else {
                y += f.h;
                gap = block.bottom;
                at_top = false;
                out.empty = false;
                out.first = out.first.or(f.first.map(|b| b + f.y));
                out.last = f.last.map(|b| b + f.y).or(out.last);
            }
            relative(&mut f, cw, ch);
            out.kids.push(f);
        }
        if open_bottom || (at_top && open_top) {
            out.bottom = gap;
        } else {
            y += gap.value().max(-y);
        }
        out.h = y.max(0.0);
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn float(&self, k: &Rc<Node>, cw: f32, ch: Option<f32>, fl: &mut Floats, ox: f32, oy: f32, at: f32) -> Frag {
        let mut f = self.block(k, Space { width: cw, height: ch, shrink: true, ..Space::default() }, None).frag;
        let m: [f32; 4] = std::array::from_fn(|i| k.style.margin[i].resolve(cw));
        let y = (oy + at).max(fl.below(k.style.clear));
        let (x, y) = fl.place(k.style.float == Side::Left, f.w + m[1] + m[3], f.h + m[0] + m[2], y, ox, ox + cw);
        f.x = x - ox + m[3];
        f.y = y - oy + m[0];
        relative(&mut f, cw, ch);
        f
    }

    /// Setzt Text und Kästen in Zeilen.
    #[allow(clippy::too_many_arguments)]
    fn inline(&self, kids: &[Rc<Node>], s: &Style, cw: f32, ch: Option<f32>, fl: &mut Floats, ox: f32, oy: f32) -> Flow {
        let mut list = Vec::new();
        items(kids, &mut true, &mut list);
        let mut l = Lines { lay: self, s, cw, fl, ox, oy, y: 0.0, x: 0.0, free: (0.0, cw), line: Vec::new(), open: Vec::new(), out: Flow { empty: true, ..Flow::default() }, count: 0, indent: s.text_indent.resolve(cw), waiting: Vec::new(), done: false };
        l.start();
        for it in &list {
            if l.done {
                break;
            }
            match it {
                Item::Text(n, t) => l.text(n, t),
                Item::Open(n) => l.enter(n, false),
                Item::Close(_) => l.leave(),
                Item::Break(n) => {
                    if l.line.iter().all(|p| p.text.is_empty() && p.w == 0.0) {
                        let (up, down, ..) = metrics(&n.style, self.fonts);
                        l.line.push(Piece { x: l.x, w: 0.0, up, down, shift: 0.0, edge: None, space: 0.0, frag: self.leaf(n, Out::Box, 0.0, 0.0), text: String::new(), glyphs: Vec::new() });
                    }
                    l.finish(true);
                }
                Item::Out(n) => {
                    let f = self.leaf(n, Out::Later((*n).clone()), 0.0, 0.0);
                    l.line.push(Piece { x: l.x, w: 0.0, up: 0.0, down: 0.0, shift: 0.0, edge: Some(VAlign::Top), space: -1.0, frag: f, text: String::new(), glyphs: Vec::new() });
                }
                Item::Float(n) => {
                    // Passt es nicht mehr neben die angefangene Zeile, kommt es darunter.
                    let f = self.widths(n);
                    let used = l.line.iter().any(|p| p.w > 0.0);
                    if used && l.x + f.0 > l.free.1 {
                        l.waiting.push(n);
                    } else {
                        let f = self.float(n, cw, ch, l.fl, ox, oy, l.y);
                        l.out.kids.push(f);
                        let (a, had) = (l.free.0, l.x - l.free.0);
                        l.measure();
                        let by = l.free.0 - a;
                        l.line.iter_mut().for_each(|p| p.x += by);
                        l.open.iter_mut().for_each(|o| o.x += by);
                        l.x = l.free.0 + had;
                    }
                }
                Item::Atom(n) => {
                    let b = self.block(n, Space { width: cw, height: ch, shrink: true, ..Space::default() }, None).frag;
                    l.atom(n, b, ch);
                }
            }
        }
        while !l.open.is_empty() && !l.done {
            l.leave();
        }
        l.finish(false);
        l.out.h = l.y;
        l.out
    }

    /// Schmalste und breiteste sinnvolle Außenbreite (ohne Außenabstand).
    pub fn widths(&self, n: &Rc<Node>) -> (f32, f32) {
        if let Some(w) = n.widths.get() {
            return w;
        }
        let s = &n.style;
        let (cw, ch) = self.chrome(s, 0.0);
        let out = |v: f32| if s.border_box { v.max(cw) } else { v + cw };
        let fixed = |l: &Len| l.get(None).map(out);
        let mut w = if let Kind::Replaced { size, ratio, .. } = &n.kind {
            let w = self.replaced(s, *size, *ratio, Space::default(), (cw, ch)).0;
            (if s.width.has_percent() || s.max_width.has_percent() { cw } else { w }, w)
        } else if let Some(w) = fixed(&s.width) {
            (w, w)
        } else {
            let (min, max) = self.inner_widths(n);
            (min + cw, max + cw)
        };
        if let Some(m) = fixed(&s.max_width) {
            w = (w.0.min(m), w.1.min(m));
        }
        if let Some(m) = fixed(&s.min_width) {
            w = (w.0.max(m), w.1.max(m));
        }
        n.widths.set(Some(w));
        w
    }

    /// Wie `widths`, aber mit Außenabstand.
    fn outer_widths(&self, n: &Rc<Node>) -> (f32, f32) {
        let m = n.style.margin[1].get(None).unwrap_or(0.0) + n.style.margin[3].get(None).unwrap_or(0.0);
        let w = self.widths(n);
        (w.0 + m, w.1 + m)
    }

    fn inner_widths(&self, n: &Rc<Node>) -> (f32, f32) {
        let s = &n.style;
        let kids = || n.children.iter().filter(|c| !c.style.is_out_of_flow() && !c.is_blank_text());
        match s.display {
            Display::Flex | Display::InlineFlex => {
                let gap = s.column_gap.get(None).unwrap_or(0.0) * (kids().count().saturating_sub(1)) as f32;
                let w = kids().map(|k| if matches!(k.kind, Kind::Text(_)) { self.text_widths(std::slice::from_ref(k)) } else { self.outer_widths(k) });
                if s.column {
                    w.fold((0.0, 0.0), |a, b| (a.0.max(b.0), a.1.max(b.1)))
                } else {
                    let (sum, most) = w.fold(((0.0, 0.0), 0.0f32), |(a, m), b| ((a.0 + b.0, a.1 + b.1), m.max(b.0)));
                    (if s.flex_wrap { most } else { sum.0 + gap }, sum.1 + gap)
                }
            }
            Display::Grid | Display::InlineGrid => {
                let gap = s.column_gap.get(None).unwrap_or(0.0);
                let size = |w: f32| self.grid_columns(n, w, true);
                let sum = |t: Vec<f32>| t.iter().sum::<f32>() + gap * t.len().saturating_sub(1) as f32;
                (sum(size(0.0)), sum(size(f32::INFINITY)))
            }
            Display::Table | Display::InlineTable => {
                let t = Table::new(n);
                let sp = t.spacing(s) * (t.cols + 1) as f32;
                let c = self.columns(&t);
                (c.iter().map(|c| c.0).sum::<f32>() + sp, c.iter().map(|c| c.1).sum::<f32>() + sp)
            }
            _ => {
                let mut w = (0.0f32, 0.0f32);
                let mut i = 0;
                let mut floats = 0.0;
                while i < n.children.len() {
                    let k = &n.children[i];
                    if k.is_inline() {
                        let end = n.children[i..].iter().position(|k| !k.is_inline()).map_or(n.children.len(), |e| i + e);
                        let t = self.text_widths(&n.children[i..end]);
                        w = (w.0.max(t.0), w.1.max(t.1 + floats));
                        i = end;
                        continue;
                    }
                    i += 1;
                    if k.style.is_out_of_flow() {
                        continue;
                    }
                    let o = self.outer_widths(k);
                    if k.style.float != Side::None {
                        floats += o.1;
                        w = (w.0.max(o.0), w.1.max(floats));
                    } else {
                        w = (w.0.max(o.0), w.1.max(o.1));
                    }
                }
                w
            }
        }
    }

    fn text_widths(&self, kids: &[Rc<Node>]) -> (f32, f32) {
        let mut list = Vec::new();
        items(kids, &mut true, &mut list);
        let (mut min, mut max, mut line, mut word, mut tail) = (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
        for it in &list {
            match it {
                Item::Text(n, t) => {
                    let s = &n.style;
                    let picks = self.fonts.pick(&s.font_family, s.font_weight, s.italic);
                    for c in chunks(t) {
                        if c.starts_with('\n') {
                            max = max.max(line - tail);
                            (line, word, tail) = (0.0, 0.0, 0.0);
                            continue;
                        }
                        let w = self.fonts.shape(c, &picks, s.font_size, s.letter_spacing, s.word_spacing).1;
                        tail = if c.ends_with(' ') && !s.keep_space { self.fonts.shape(" ", &picks, s.font_size, s.letter_spacing, s.word_spacing).1 } else { 0.0 };
                        line += w;
                        word += w;
                        min = min.max(word - tail);
                        if s.wrap && !c.ends_with(|x: char| x.is_alphanumeric()) {
                            word = 0.0;
                        }
                    }
                }
                Item::Break(_) => {
                    max = max.max(line - tail);
                    (line, word, tail) = (0.0, 0.0, 0.0);
                }
                Item::Open(n) | Item::Close(n) => {
                    let i = if matches!(it, Item::Open(_)) { 3 } else { 1 };
                    let s = &n.style;
                    let w = s.margin[i].get(None).unwrap_or(0.0) + s.padding[i].get(None).unwrap_or(0.0) + s.border(i);
                    line += w;
                    word += w;
                    min = min.max(word - tail);
                }
                Item::Atom(n) | Item::Float(n) => {
                    let w = self.outer_widths(n);
                    line += w.1;
                    if n.style.wrap || matches!(it, Item::Float(_)) {
                        min = min.max(w.0);
                        word = 0.0;
                    } else {
                        word += w.0;
                        min = min.max(word);
                    }
                    tail = 0.0;
                }
                Item::Out(_) => {}
            }
        }
        (min, max.max(line - tail))
    }

    // ---------- Flexbox ----------

    /// Kinder als eigenständige Kästen; loser Text bekommt einen Kasten ohne Namen.
    fn boxed(&self, n: &Rc<Node>) -> Vec<Rc<Node>> {
        let mut out: Vec<Rc<Node>> = Vec::new();
        for k in n.children.iter().filter(|k| !k.is_blank_text()) {
            if matches!(k.kind, Kind::Text(_) | Kind::Break) {
                let s = Style { display: Display::Block, ..n.style.child() };
                out.push(Rc::new(Node::new(None, Rc::new(s), Kind::Box, vec![k.clone()])));
            } else if k.style.display == Display::Inline && k.kind == Kind::Box {
                let s = Style { display: Display::Block, ..(*k.style).clone() };
                out.push(Rc::new(Node::new(k.id, Rc::new(s), Kind::Box, k.children.clone())));
            } else {
                out.push(k.clone());
            }
        }
        out.sort_by_key(|k| k.style.order);
        out
    }

    fn flex(&self, n: &Rc<Node>, cw: f32, ch: Option<f32>, s: &Style) -> Flow {
        struct It {
            n: Rc<Node>,
            m: [Option<f32>; 4],
            base: f32,
            size: f32,
            min: f32,
            max: f32,
            f: Option<Frag>,
        }
        let mut out = Flow::default();
        let row = !s.column;
        let (gap, cross_gap) = if row { (s.column_gap.resolve(cw), s.row_gap.resolve(ch.unwrap_or(0.0))) } else { (s.row_gap.resolve(ch.unwrap_or(0.0)), s.column_gap.resolve(cw)) };
        let main = if row { Some(cw) } else { ch };
        let mut list = Vec::new();
        for k in self.boxed(n) {
            if k.style.is_out_of_flow() {
                out.kids.push(self.leaf(&k, Out::Later(k.clone()), 0.0, 0.0));
                continue;
            }
            let ks = &k.style;
            let m: [Option<f32>; 4] = std::array::from_fn(|i| ks.margin[i].get(Some(cw)));
            let (pw, ph) = self.chrome(ks, cw);
            let c = if row { pw } else { ph };
            let border = |v: f32| if ks.border_box { v.max(c) } else { v + c };
            let (size, min, max) = if row { (&ks.width, &ks.min_width, &ks.max_width) } else { (&ks.height, &ks.min_height, &ks.max_height) };
            let known = if ks.basis.is_auto() { size.get(main) } else { ks.basis.get(main) }.map(border);
            // Bei Bildern bestimmt oft die andere Richtung die Größe.
            let natural = |lay: &Self| -> f32 {
                if row {
                    if matches!(k.kind, Kind::Replaced { .. }) || (ks.ratio.is_some() && !ks.height.is_auto()) {
                        return lay.block(&k, Space { width: cw, height: ch, shrink: true, ..Space::default() }, None).frag.w;
                    }
                    lay.widths(&k).1
                } else {
                    let w = if ks.width.is_auto() && self.aligned(s, ks) == Align::Stretch && m[1].is_some() && m[3].is_some() { Some(lay.limit_w(ks, cw - m[1].unwrap_or(0.0) - m[3].unwrap_or(0.0), cw)) } else { None };
                    let free = Rc::new(Node::new(k.id, Rc::new(Style { height: if ks.height.has_percent() { Len::Auto } else { ks.height.clone() }, ..(**ks).clone() }), k.kind.clone(), k.children.clone()));
                    let target = if ks.height.has_percent() { &free } else { &k };
                    lay.block(target, Space { width: cw, height: None, set_w: w.filter(|_| !matches!(k.kind, Kind::Replaced { .. })), set_h: None, shrink: true }, None).frag.h
                }
            };
            let base = known.unwrap_or_else(|| natural(self));
            let max = max.get(main).map_or(f32::INFINITY, border);
            let min = match min.get(main) {
                Some(v) => border(v),
                None if (if row { ks.overflow_x } else { ks.overflow_y }) != Overflow::Visible => c,
                None => {
                    // Die eigene Breite zählt hier nicht, nur was der Inhalt mindestens braucht.
                    let content = match (row, &k.kind) {
                        (true, Kind::Replaced { .. }) => self.widths(&k).0,
                        (true, _) => self.inner_widths(&k).0 + pw,
                        _ => natural(self),
                    };
                    size.get(main).map_or(content, |v| content.min(border(v))).min(max)
                }
            };
            list.push(It { m, base, size: base.min(max).max(min), min, max, f: None, n: k });
        }
        let outer = |i: &It| if row { i.m[1].unwrap_or(0.0) + i.m[3].unwrap_or(0.0) } else { i.m[0].unwrap_or(0.0) + i.m[2].unwrap_or(0.0) };
        // Zeilen bilden
        let mut lines: Vec<Vec<It>> = vec![Vec::new()];
        let mut used = 0.0;
        for i in list {
            let w = i.size + outer(&i);
            let last = lines.last_mut().expect("nie leer");
            if s.flex_wrap && !last.is_empty() && main.is_some_and(|m| used + gap + w > m + 0.01) {
                lines.push(vec![i]);
                used = w;
            } else {
                used += w + if last.is_empty() { 0.0 } else { gap };
                last.push(i);
            }
        }
        // Größen in Hauptrichtung verteilen
        for line in &mut lines {
            let gaps = gap * line.len().saturating_sub(1) as f32;
            if let Some(m) = main {
                let fixed: f32 = line.iter().map(&outer).sum::<f32>() + gaps;
                let grow = line.iter().map(|i| i.size).sum::<f32>() + fixed < m;
                let mut frozen = vec![false; line.len()];
                for _ in 0..line.len() + 1 {
                    let room = m - fixed - line.iter().zip(&frozen).map(|(i, f)| if *f { i.size } else { i.base }).sum::<f32>();
                    let weight = |i: &It| if grow { i.n.style.grow } else { i.n.style.shrink * i.base };
                    let total: f32 = line.iter().zip(&frozen).filter(|x| !x.1).map(|x| weight(x.0)).sum();
                    if total <= 0.0 {
                        break;
                    }
                    let room = if grow { room.max(0.0) * total.min(1.0) } else { room.min(0.0) };
                    let mut off = 0.0;
                    let mut want = Vec::new();
                    for (i, f) in line.iter().zip(&frozen) {
                        let t = if *f { i.size } else { i.base + room * weight(i) / total };
                        let c = t.min(i.max).max(i.min);
                        off += c - t;
                        want.push((t, c));
                    }
                    let mut done = true;
                    for ((i, f), (t, c)) in line.iter_mut().zip(&mut frozen).zip(want) {
                        i.size = c;
                        if !*f && ((off.abs() < 0.01) || (off > 0.0 && c > t) || (off < 0.0 && c < t)) {
                            *f = true;
                            done &= off.abs() < 0.01;
                        }
                    }
                    if done && off.abs() < 0.01 {
                        break;
                    }
                }
            }
            for i in line.iter_mut() {
                let mut sp = Space { width: cw, height: ch, shrink: true, ..Space::default() };
                if row {
                    sp.set_w = Some(i.size);
                } else {
                    sp.set_h = Some(i.size);
                    let ks = &i.n.style;
                    if ks.width.is_auto() && self.aligned(s, ks) == Align::Stretch && i.m[1].is_some() && i.m[3].is_some() && !matches!(i.n.kind, Kind::Replaced { .. }) && !s.flex_wrap {
                        sp.set_w = Some(self.limit_w(ks, cw - i.m[1].unwrap_or(0.0) - i.m[3].unwrap_or(0.0), cw));
                    }
                }
                i.f = Some(self.block(&i.n, sp, None).frag);
            }
        }
        // Quer dazu: Höhe jeder Zeile
        let cross = if row { ch } else { Some(cw) };
        let base_of = |i: &It| i.f.as_ref().map_or(0.0, |f| f.first.unwrap_or(f.h)) + i.m[0].unwrap_or(0.0);
        let thick = |i: &It| i.f.as_ref().map_or(0.0, |f| if row { f.h + i.m[0].unwrap_or(0.0) + i.m[2].unwrap_or(0.0) } else { f.w + i.m[1].unwrap_or(0.0) + i.m[3].unwrap_or(0.0) });
        let mut sizes: Vec<f32> = lines
            .iter()
            .map(|l| {
                let based = l.iter().filter(|i| row && self.aligned(s, &i.n.style) == Align::Baseline);
                let (up, down) = based.fold((0.0f32, 0.0f32), |a, i| (a.0.max(base_of(i)), a.1.max(thick(i) - base_of(i))));
                l.iter().map(&thick).fold(up + down, f32::max)
            })
            .collect();
        let count = lines.len();
        let mut lead = 0.0;
        let mut between = cross_gap;
        if let Some(c) = cross {
            if !s.flex_wrap {
                sizes[0] = c;
            } else {
                let room = c - sizes.iter().sum::<f32>() - cross_gap * (count - 1) as f32;
                if s.align_content == Align::Stretch && room > 0.0 {
                    sizes.iter_mut().for_each(|z| *z += room / count as f32);
                } else {
                    let (l, b) = spread(s.align_content, room, count);
                    lead = l;
                    between += b;
                }
            }
        }
        // Anordnen
        let total_main = main.unwrap_or_else(|| lines.iter().map(|l| l.iter().map(|i| i.size + outer(i)).sum::<f32>() + gap * l.len().saturating_sub(1) as f32).fold(0.0, f32::max));
        let mut c = lead;
        for (line, thickness) in lines.iter_mut().zip(&sizes) {
            let used: f32 = line.iter().map(|i| i.size + outer(i)).sum::<f32>() + gap * line.len().saturating_sub(1) as f32;
            let mut room = total_main - used;
            let sides = if row { [3, 1] } else { [0, 2] };
            let autos = line.iter().flat_map(|i| sides.map(|s| i.m[s])).filter(Option::is_none).count();
            let auto = if autos > 0 { room.max(0.0) / autos as f32 } else { 0.0 };
            if autos > 0 {
                room = 0.0;
            }
            let just = match (s.justify_content, s.reverse) {
                (Align::Start | Align::Stretch | Align::Left, true) => Align::End,
                (Align::End | Align::Right, true) => Align::Start,
                (a, _) => a,
            };
            let (lead, extra) = spread(just, room, line.len());
            let top = line.iter().filter(|i| row && self.aligned(s, &i.n.style) == Align::Baseline).map(&base_of).fold(0.0, f32::max);
            let mut p = lead;
            if s.reverse {
                line.reverse();
            }
            for i in line.iter_mut() {
                let Some(mut f) = i.f.take() else { continue };
                let ks = &i.n.style;
                let al = self.aligned(s, ks);
                let (a, b) = if row { (i.m[0], i.m[2]) } else { (i.m[3], i.m[1]) };
                let free_size = if row { ks.height.is_auto() } else { ks.width.is_auto() } && !matches!(i.n.kind, Kind::Replaced { .. });
                if al == Align::Stretch && free_size && a.is_some() && b.is_some() {
                    let want = thickness - a.unwrap_or(0.0) - b.unwrap_or(0.0);
                    let (w, h) = if row { (i.size, self.limit_h(ks, want, ch)) } else { (self.limit_w(ks, want, cw), i.size) };
                    if (f.w - w).abs() > 0.01 || (f.h - h).abs() > 0.01 {
                        f = self.block(&i.n, Space { width: cw, height: ch, set_w: Some(w), set_h: Some(h), shrink: true }, None).frag;
                    }
                }
                let room = thickness - if row { f.h } else { f.w } - a.unwrap_or(0.0) - b.unwrap_or(0.0);
                let off = match (a, b) {
                    (None, None) => room.max(0.0) / 2.0,
                    (None, _) => room.max(0.0),
                    (Some(a), None) => a,
                    (Some(a), _) => {
                        a + match al {
                            Align::Center => room / 2.0,
                            Align::End | Align::Right => room,
                            Align::Baseline if row => top - f.first.unwrap_or(f.h) - a,
                            _ => 0.0,
                        }
                    }
                };
                let (start, end) = if row { (i.m[3], i.m[1]) } else { (i.m[0], i.m[2]) };
                p += start.unwrap_or(auto);
                (f.x, f.y) = if row { (p, c + off) } else { (c + off, p) };
                p += i.size + end.unwrap_or(auto) + gap + extra;
                out.first = out.first.or(f.first.map(|b| b + f.y));
                out.last = f.last.map(|b| b + f.y).or(out.last);
                relative(&mut f, cw, ch);
                out.kids.push(f);
            }
            c += thickness + between;
        }
        // Verankerte Kinder sitzen dort, wo sie als einziges Kind säßen.
        let across = sizes.iter().sum::<f32>() + cross_gap * (count - 1) as f32;
        out.h = if row { across } else { total_main };
        for k in out.kids.iter_mut().filter(|k| matches!(k.what, Out::Later(_))) {
            if let Out::Later(n) = &k.what {
                let w = if n.style.width.is_auto() { self.widths(n).1 } else { n.style.width.resolve(cw) };
                let (mx, cy) = (s.justify_content, self.aligned(s, &n.style));
                let pos = |a: Align, room: f32| match a {
                    Align::Center => room / 2.0,
                    Align::End | Align::Right => room,
                    _ => 0.0,
                };
                let h = n.style.height.get(None).unwrap_or(0.0);
                (k.x, k.y) = if row { (pos(mx, cw - w), pos(cy, out.h - h)) } else { (pos(cy, cw - w), pos(mx, out.h - h)) };
            }
        }
        out
    }

    fn aligned(&self, parent: &Style, own: &Style) -> Align {
        if own.align_self == Align::Auto { parent.align_items } else { own.align_self }
    }

    // ---------- Grid ----------

    /// Wer steht wo: Spalte, Zeile, Breite, Höhe in Feldern.
    fn places(&self, kids: &[Rc<Node>], s: &Style, cols: usize) -> (Vec<(usize, usize, usize, usize)>, usize, usize) {
        let mut cols = cols.max(1);
        let rows = s.rows.len().max(s.areas.len());
        let area = |name: &str| -> Option<(usize, usize, usize, usize)> {
            let hit: Vec<(usize, usize)> = s.areas.iter().enumerate().flat_map(|(r, row)| row.iter().enumerate().filter(|c| c.1 == name).map(move |c| (c.0, r))).collect();
            let (x0, x1) = (hit.iter().map(|h| h.0).min()?, hit.iter().map(|h| h.0).max()?);
            let (y0, y1) = (hit.iter().map(|h| h.1).min()?, hit.iter().map(|h| h.1).max()?);
            Some((x0, y0, x1 - x0 + 1, y1 - y0 + 1))
        };
        let fix = |sp: &crate::style::Span, n: usize| -> (Option<usize>, usize) {
            let line = |v: i32| if v > 0 { v as usize - 1 } else { (n as i32 + 1 + v).max(0) as usize };
            let span = sp.span.max(1) as usize;
            match (sp.start, sp.end) {
                (0, 0) => (None, span),
                (a, 0) => (Some(line(a)), span),
                (0, b) => (Some(line(b).saturating_sub(span)), span),
                (a, b) => {
                    let (a, b) = (line(a), line(b));
                    (Some(a.min(b)), a.abs_diff(b).max(1))
                }
            }
        };
        let want: Vec<_> = kids
            .iter()
            .map(|k| match k.style.area.as_deref().and_then(area) {
                Some((x, y, w, h)) => ((Some(x), w), (Some(y), h)),
                None => (fix(&k.style.grid_column, cols), fix(&k.style.grid_row, rows.max(1))),
            })
            .collect();
        for ((x, w), _) in &want {
            cols = cols.max(x.unwrap_or(0) + w).min(1000);
        }
        let mut taken: Vec<Vec<bool>> = Vec::new();
        let free = |t: &Vec<Vec<bool>>, x: usize, y: usize, w: usize, h: usize| (y..y + h).all(|r| (x..x + w).all(|c| !t.get(r).and_then(|r| r.get(c)).copied().unwrap_or(false)));
        let mut out = vec![(0, 0, 1, 1); kids.len()];
        let mut order: Vec<usize> = (0..kids.len()).collect();
        // Erst alles mit fester Stelle, dann der Rest der Reihe nach
        order.sort_by_key(|i| match want[*i] {
            ((Some(_), _), (Some(_), _)) => 0,
            (_, (Some(_), _)) => 1,
            _ => 2,
        });
        let (mut cx, mut cy) = (0usize, 0usize);
        for i in order {
            let ((x, w), (y, h)) = want[i];
            let w = w.min(cols);
            let h = h.min(1000);
            let spot = match (x, y) {
                (Some(x), Some(y)) => (x, y),
                (None, Some(y)) => ((0..=cols - w).find(|x| free(&taken, *x, y, w, h)).unwrap_or(0), y),
                (Some(x), None) => {
                    if x < cx {
                        cy += 1;
                    }
                    cx = x;
                    while !free(&taken, x, cy, w, h) {
                        cy += 1;
                    }
                    (x, cy)
                }
                (None, None) if s.flow_column && rows > 0 => {
                    let mut p = (0, 0);
                    while !free(&taken, p.0, p.1, w, h) || p.1 + h > rows.max(h) {
                        p.1 += 1;
                        if p.1 >= rows {
                            p = (p.0 + 1, 0);
                        }
                    }
                    cols = cols.max(p.0 + w);
                    p
                }
                (None, None) if s.flow_column => {
                    let mut x = 0;
                    while !free(&taken, x, 0, w, h) {
                        x += 1;
                    }
                    cols = cols.max(x + w);
                    (x, 0)
                }
                (None, None) => {
                    loop {
                        if cx + w > cols {
                            cx = 0;
                            cy += 1;
                        }
                        if free(&taken, cx, cy, w, h) {
                            break;
                        }
                        cx += 1;
                    }
                    (cx, cy)
                }
            };
            for r in spot.1..(spot.1 + h).min(20_000) {
                if taken.len() <= r {
                    taken.resize(r + 1, Vec::new());
                }
                if taken[r].len() < cols {
                    taken[r].resize(cols, false);
                }
                taken[r][spot.0..(spot.0 + w).min(cols)].fill(true);
            }
            out[i] = (spot.0, spot.1, w, h);
        }
        let used = out.iter().map(|p| p.1 + p.3).max().unwrap_or(0);
        (out, cols, used.max(rows))
    }

    fn unfold(list: &[Track], size: f32, gap: f32, kids: usize) -> Vec<Track> {
        let mut out = Vec::new();
        for t in list {
            let Track::Auto(fit, inner) = t else {
                out.push(t.clone());
                continue;
            };
            let min = |t: &Track| match t {
                Track::Len(l) => l.get(Some(size)).unwrap_or(0.0),
                Track::MinMax(a, b) => match (&**a, &**b) {
                    (Track::Len(l), _) if !l.is_auto() => l.resolve(size),
                    (_, Track::Len(l)) => l.get(Some(size)).unwrap_or(0.0),
                    _ => 0.0,
                },
                _ => 0.0,
            };
            let one: f32 = inner.iter().map(min).sum::<f32>() + gap * inner.len() as f32;
            let mut n = if one > gap && size.is_finite() { (((size + gap) / one) + 0.001).floor().max(1.0) as usize } else { 1 };
            if *fit || !size.is_finite() {
                n = n.min(kids.max(1));
            }
            (0..n.min(1000)).for_each(|_| out.extend(inner.iter().cloned()));
        }
        out
    }

    fn grid_columns(&self, n: &Rc<Node>, cw: f32, content: bool) -> Vec<f32> {
        let s = &n.style;
        let kids: Vec<Rc<Node>> = self.boxed(n).into_iter().filter(|k| !k.style.is_out_of_flow()).collect();
        let gap = s.column_gap.get(Some(if cw.is_finite() { cw } else { 0.0 })).unwrap_or(0.0);
        let mut tracks = Self::unfold(&s.columns, cw, gap, kids.len());
        let (places, cols, _) = self.places(&kids, s, tracks.len().max(s.areas.first().map_or(0, Vec::len)));
        tracks.resize(cols, s.auto_columns.clone());
        let w: Vec<(usize, usize, f32, f32)> = kids.iter().zip(&places).map(|(k, p)| {
            let (least, most) = self.outer_widths(k);
            let small = !content && k.style.width.is_auto() && slack(&k.style, &tracks, p.0, p.2);
            (p.0, p.2, if small { k.style.min_width.get(Some(cw)).unwrap_or(0.0).min(least) } else { least }, most)
        }).collect();
        // Für die eigene Mindest- und Höchstbreite zählt nur der Inhalt.
        let free = if content { if cw.is_finite() { Some(0.0) } else { None } } else { Some(cw) };
        solve(&tracks, free, gap, &w, if s.justify_content == Align::Start || s.justify_content == Align::Stretch { !content } else { false }, content)
    }

    fn grid(&self, n: &Rc<Node>, cw: f32, ch: Option<f32>, s: &Style) -> Flow {
        let mut out = Flow::default();
        let (later, kids): (Vec<_>, Vec<_>) = self.boxed(n).into_iter().partition(|k| k.style.is_out_of_flow());
        out.kids.extend(later.iter().map(|k| self.leaf(k, Out::Later(k.clone()), 0.0, 0.0)));
        let (gx, gy) = (s.column_gap.resolve(cw), s.row_gap.resolve(ch.unwrap_or(0.0)));
        let cols = self.grid_columns(n, cw, false);
        let (places, _, count) = self.places(&kids, s, cols.len());
        let line = |v: &[f32], gap: f32, from: usize, n: usize| -> (f32, f32) {
            let upto = |i: usize| v[..i.min(v.len())].iter().sum::<f32>() + gap * i as f32;
            (upto(from), upto(from + n) - upto(from) - gap)
        };
        let just = |k: &Style| if k.justify_self == Align::Auto { s.justify_items } else { k.justify_self };
        let lay = |i: usize, area: (f32, Option<f32>), h: Option<f32>| -> Frag {
            let k = &kids[i];
            let ks = &k.style;
            let m = ks.margin[1].resolve(area.0) + ks.margin[3].resolve(area.0);
            let auto = ks.margin[1].is_auto() || ks.margin[3].is_auto();
            let fill = ks.width.is_auto() && just(ks) == Align::Stretch && !auto && !matches!(k.kind, Kind::Replaced { .. }) && !(ks.ratio.is_some() && !ks.height.is_auto());
            let sp = Space { width: area.0, height: area.1, set_w: fill.then(|| self.limit_w(ks, area.0 - m, area.0)), set_h: h, shrink: true };
            self.block(k, sp, None).frag
        };
        let mut tracks = Self::unfold(&s.rows, ch.unwrap_or(f32::INFINITY), gy, count);
        tracks.resize(count.max(tracks.len()), s.auto_rows.clone());
        let mut needs = Vec::new();
        for (i, p) in places.iter().enumerate() {
            let w = line(&cols, gx, p.0, p.2).1;
            let f = lay(i, (w, None), None);
            let h = f.h + kids[i].style.margin[0].resolve(w) + kids[i].style.margin[2].resolve(w);
            let ks = &kids[i].style;
            let least = if ks.height.is_auto() && slack(ks, &tracks, p.1, p.3) { ks.min_height.get(ch).unwrap_or(0.0) } else { h };
            needs.push((p.1, p.3, least.min(h), h));
        }
        let rows = solve(&tracks, ch, gy, &needs, matches!(s.align_content, Align::Stretch | Align::Start), false);
        let total = |v: &[f32], g: f32| v.iter().sum::<f32>() + g * v.len().saturating_sub(1) as f32;
        let (lx, ex) = spread(s.justify_content, cw - total(&cols, gx), cols.len());
        let used = total(&rows, gy);
        let (ly, ey) = spread(s.align_content, ch.unwrap_or(used) - used, rows.len());
        for (i, p) in places.iter().enumerate() {
            let k = &kids[i];
            let ks = &k.style;
            let ((x, w), (y, h)) = (line(&cols, gx + ex, p.0, p.2), line(&rows, gy + ey, p.1, p.3));
            let m: [Option<f32>; 4] = std::array::from_fn(|j| ks.margin[j].get(Some(w)));
            let al = self.aligned(s, ks);
            let fill = al == Align::Stretch && ks.height.is_auto() && m[0].is_some() && m[2].is_some() && ks.ratio.is_none() && !matches!(k.kind, Kind::Replaced { .. });
            let mut f = lay(i, (w, Some(h)), fill.then(|| self.limit_h(ks, h - m[0].unwrap_or(0.0) - m[2].unwrap_or(0.0), Some(h))));
            let put = |a: Align, s: Option<f32>, e: Option<f32>, room: f32| match (s, e) {
                (None, None) => room / 2.0,
                (None, Some(e)) => room - e,
                (Some(s), None) => s,
                (Some(s), Some(e)) => match a {
                    Align::Center => s + (room - s - e) / 2.0,
                    Align::End | Align::Right => room - e,
                    _ => s,
                },
            };
            f.x = lx + x + put(just(ks), m[3], m[1], w - f.w);
            f.y = ly + y + put(al, m[0], m[2], h - f.h);
            out.first = out.first.or(f.first.map(|b| b + f.y));
            out.last = f.last.map(|b| b + f.y).or(out.last);
            relative(&mut f, w, Some(h));
            out.kids.push(f);
        }
        out.h = used;
        out
    }

    // ---------- Tabellen ----------

    /// Je Spalte: Mindest- und Wunschbreite, Anteil in Prozent, feste Breite?
    fn columns(&self, t: &Table) -> Vec<(f32, f32, Option<f32>, bool)> {
        let mut c = vec![(0.0f32, 0.0f32, None::<f32>, false); t.cols];
        for cell in t.cells.iter().filter(|c| c.w == 1) {
            let w = self.widths(&cell.n);
            let s = &c[cell.x];
            let pct = if let Len::Of(_, p) = cell.n.style.width { (p > 0.0).then_some(p) } else { None };
            c[cell.x] = (s.0.max(w.0), s.1.max(w.1), match (s.2, pct) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (a, b) => a.or(b),
            }, s.3 || cell.n.style.width.get(None).is_some());
        }
        for cell in t.cells.iter().filter(|c| c.w > 1) {
            let w = self.widths(&cell.n);
            let r = cell.x..(cell.x + cell.w).min(t.cols);
            let have = c[r.clone()].iter().fold((0.0, 0.0), |a, b| (a.0 + b.0, a.1 + b.1));
            let n = r.len() as f32;
            for i in r {
                // Der Überschuss verteilt sich nach Bedarf.
                let share = if have.1 > 0.0 { c[i].1 / have.1 } else { 1.0 / n };
                c[i].0 += (w.0 - have.0).max(0.0) * share;
                c[i].1 = (c[i].1 + (w.1 - have.1).max(0.0) * share).max(c[i].0);
            }
        }
        c
    }

    fn table(&self, n: &Rc<Node>, cw: f32, ch: Option<f32>) -> Flow {
        let s = &n.style;
        let t = Table::new(n);
        let gap = t.spacing(s);
        let gap_y = if s.border_collapse { 0.0 } else { s.border_spacing.1 };
        let c = self.columns(&t);
        let room = cw - gap * (t.cols + 1) as f32;
        // Prozentspalten zuerst, der Rest nach Wunschbreite
        let mut w: Vec<f32> = c.iter().map(|c| c.2.map_or(c.0, |p| (p * room).max(c.0))).collect();
        let free: Vec<usize> = (0..t.cols).filter(|i| c[*i].2.is_none()).collect();
        let left = room - w.iter().sum::<f32>();
        if left > 0.0 {
            let grow: f32 = free.iter().map(|i| c[*i].1 - c[*i].0).sum();
            if grow > left {
                free.iter().for_each(|i| w[*i] += left * (c[*i].1 - c[*i].0) / grow);
            } else {
                free.iter().for_each(|i| w[*i] = c[*i].1);
                let left = left - grow;
                let open: Vec<usize> = free.iter().copied().filter(|i| !c[*i].3).collect();
                let all: Vec<usize> = [open, free].into_iter().find(|l| !l.is_empty()).unwrap_or_else(|| (0..t.cols).collect());
                let sum: f32 = all.iter().map(|i| w[*i]).sum();
                let n = all.len() as f32;
                all.iter().for_each(|i| w[*i] += left * if sum > 0.0 { w[*i] / sum } else { 1.0 / n });
            }
        } else if left < 0.0 {
            // Prozentspalten geben nach, bis alles passt.
            let give: f32 = (0..t.cols).map(|i| w[i] - c[i].0).sum();
            if give > 0.0 {
                let f = (-left / give).min(1.0);
                (0..t.cols).for_each(|i| w[i] -= (w[i] - c[i].0) * f);
            }
        }
        let x_of = |i: usize| gap + w[..i].iter().sum::<f32>() + gap * i as f32;
        let wide = |c: &Cell| w[c.x..(c.x + c.w).min(t.cols)].iter().sum::<f32>() + gap * (c.w - 1) as f32;
        let mut heights = vec![0.0f32; t.rows.len()];
        for (r, row) in t.rows.iter().enumerate() {
            heights[r] = row.style.height.get(ch).unwrap_or(0.0);
        }
        let mut frags: Vec<Frag> = Vec::new();
        for cell in &t.cells {
            let f = self.block(&cell.n, Space { width: wide(cell), height: None, set_w: Some(wide(cell)), set_h: None, shrink: false }, None).frag;
            if cell.h == 1 {
                heights[cell.y] = heights[cell.y].max(f.h);
            }
            frags.push(f);
        }
        for (cell, f) in t.cells.iter().zip(&frags).filter(|c| c.0.h > 1) {
            let r = cell.y..(cell.y + cell.h).min(heights.len());
            let missing = f.h - heights[r.clone()].iter().sum::<f32>() - gap_y * (r.len() - 1) as f32;
            if missing > 0.0 {
                heights[r.end - 1] += missing;
            }
        }
        let mut out = Flow::default();
        let mut top = 0.0;
        for cap in &t.captions {
            let mut f = self.block(cap, Space { width: cw, ..Space::default() }, None).frag;
            f.y = top;
            top += f.h;
            out.kids.push(f);
        }
        let used = heights.iter().sum::<f32>() + gap_y * (heights.len() + 1) as f32;
        if let Some(extra) = ch.map(|h| h - used - top).filter(|e| *e > 0.0 && !heights.is_empty()) {
            let n = heights.len() as f32;
            heights.iter_mut().for_each(|h| *h += extra / n);
        }
        let y_of = |r: usize| top + gap_y + heights[..r].iter().sum::<f32>() + gap_y * r as f32;
        // Zeilen und Gruppen sind nur Hintergrund und Klickfläche.
        let full = w.iter().sum::<f32>() + gap * (t.cols.max(1) - 1) as f32;
        for (g, from, to) in &t.groups {
            let mut f = self.leaf(g, Out::Box, full, y_of(*to) - gap_y - y_of(*from));
            (f.x, f.y) = (gap, y_of(*from));
            out.kids.push(f);
        }
        for (r, row) in t.rows.iter().enumerate() {
            let mut f = self.leaf(row, Out::Box, full, heights[r]);
            (f.x, f.y) = (gap, y_of(r));
            out.kids.push(f);
        }
        for (cell, f) in t.cells.iter().zip(frags) {
            let r = cell.y..(cell.y + cell.h).min(heights.len());
            let h = heights[r.clone()].iter().sum::<f32>() + gap_y * (r.len().max(1) - 1) as f32;
            let content = f.h;
            let mut f = if (f.h - h).abs() > 0.01 || cell.n.children.iter().any(|c| c.style.height.has_percent()) {
                self.block(&cell.n, Space { width: wide(cell), height: None, set_w: Some(wide(cell)), set_h: Some(h), shrink: false }, None).frag
            } else {
                f
            };
            let by = match cell.n.style.vertical_align {
                VAlign::Middle => (h - content) / 2.0,
                VAlign::Bottom => h - content,
                _ => 0.0,
            };
            if by > 0.0 {
                f.children.iter_mut().for_each(|c| c.y += by);
                f.first = f.first.map(|b| b + by);
            }
            (f.x, f.y) = (x_of(cell.x), y_of(cell.y));
            out.first = out.first.or(f.first.map(|b| b + f.y));
            relative(&mut f, cw, ch);
            out.kids.push(f);
        }
        out.h = top + if heights.is_empty() { 0.0 } else { heights.iter().sum::<f32>() + gap_y * (heights.len() + 1) as f32 };
        out
    }
}

struct Cell {
    n: Rc<Node>,
    x: usize,
    y: usize,
    w: usize,
    h: usize,
}

struct Table {
    cols: usize,
    rows: Vec<Rc<Node>>,
    groups: Vec<(Rc<Node>, usize, usize)>,
    cells: Vec<Cell>,
    captions: Vec<Rc<Node>>,
}

impl Table {
    fn new(n: &Rc<Node>) -> Table {
        let mut t = Table { cols: 0, rows: Vec::new(), groups: Vec::new(), cells: Vec::new(), captions: Vec::new() };
        let mut taken: Vec<Vec<bool>> = Vec::new();
        let anon = |d: Display, kids: Vec<Rc<Node>>| Rc::new(Node::new(None, Rc::new(Style { display: d, ..n.style.child() }), Kind::Box, kids));
        let proper = |k: &Node| matches!(k.style.display, Display::Rows | Display::Row | Display::Caption);
        // Was ohne Zeile dasteht, teilt sich mit seinen Nachbarn eine.
        let lines = |kids: &[Rc<Node>]| -> Vec<Rc<Node>> {
            let kids: Vec<Rc<Node>> = kids.iter().filter(|k| !k.is_blank_text() && !k.style.is_out_of_flow()).cloned().collect();
            kids.chunk_by(|a, b| !proper(a) && !proper(b)).map(|l| if proper(&l[0]) { l[0].clone() } else { anon(Display::Row, l.to_vec()) }).collect()
        };
        for k in lines(&n.children) {
            match k.style.display {
                Display::Rows => {
                    let from = t.rows.len();
                    for r in lines(&k.children) {
                        t.row(&r, &mut taken);
                    }
                    t.groups.push((k.clone(), from, t.rows.len()));
                }
                Display::Caption => t.captions.push(k),
                _ => t.row(&k, &mut taken),
            }
        }
        t.groups.retain(|g| g.2 > g.1);
        t
    }

    fn row(&mut self, r: &Rc<Node>, taken: &mut Vec<Vec<bool>>) {
        let y = self.rows.len();
        self.rows.push(r.clone());
        let mut x = 0;
        for c in r.children.iter().filter(|c| !c.is_blank_text() && !c.style.is_out_of_flow()) {
            while taken.get(y).and_then(|r| r.get(x)).copied().unwrap_or(false) {
                x += 1;
            }
            let n = if c.style.display == Display::Cell { c.clone() } else { Rc::new(Node::new(None, Rc::new(Style { display: Display::Cell, ..r.style.child() }), Kind::Box, vec![c.clone()])) };
            let (w, h) = c.span;
            // Gemeinsame Linien gehören der Zelle darüber und links davon.
            let cs = &n.style;
            let n = if r.style.border_collapse && (x > 0 && cs.border(1) > 0.0 || y > 0 && cs.border(2) > 0.0) {
                let mut s = (**cs).clone();
                if x > 0 && cs.border(1) > 0.0 {
                    s.border_width[3] = 0.0;
                }
                if y > 0 && cs.border(2) > 0.0 {
                    s.border_width[0] = 0.0;
                }
                let mut new = Node::new(n.id, Rc::new(s), n.kind.clone(), n.children.clone());
                new.span = n.span;
                Rc::new(new)
            } else {
                n
            };
            for row in y..y + h {
                if taken.len() <= row {
                    taken.resize(row + 1, Vec::new());
                }
                if taken[row].len() < x + w {
                    taken[row].resize(x + w, false);
                }
                taken[row][x..x + w].fill(true);
            }
            self.cells.push(Cell { n, x, y, w, h });
            x += w;
            self.cols = self.cols.max(x);
        }
    }

    fn spacing(&self, s: &Style) -> f32 {
        if s.border_collapse { 0.0 } else { s.border_spacing.0 }
    }
}

/// Darf ein Feld im Grid kleiner werden als sein Inhalt? Ja, wenn er abgeschnitten wird oder sich über Anteile (`fr`) erstreckt.
fn slack(s: &Style, tracks: &[Track], at: usize, n: usize) -> bool {
    let flexible = |t: &Track| matches!(t, Track::Fr(_)) || matches!(t, Track::MinMax(_, b) if matches!(**b, Track::Fr(_)));
    s.overflow_x != Overflow::Visible || (n > 1 && tracks[at.min(tracks.len())..(at + n).min(tracks.len())].iter().any(flexible))
}

/// Größen der Spalten oder Zeilen eines Grids. `items`: Beginn, Anzahl, Mindest- und Wunschmaß.
fn solve(tracks: &[Track], size: Option<f32>, gap: f32, items: &[(usize, usize, f32, f32)], stretch: bool, content: bool) -> Vec<f32> {
    #[derive(Clone, Copy, PartialEq)]
    enum Max {
        Px(f32),
        Fr(f32),
        Auto,
        Min,
    }
    let base = size.filter(|s| s.is_finite() && !content);
    let part = |t: &Track| -> (Option<f32>, Max, bool) {
        // Mindestmaß (sonst nach Inhalt), Höchstmaß, Mindestmaß nach kleinstem Inhalt
        let one = |t: &Track| match t {
            Track::Fr(f) => (None, Max::Fr(*f)),
            Track::Len(Len::MinContent) => (None, Max::Min),
            Track::Len(l) => l.get(base).map_or((None, Max::Auto), |v| (Some(v), Max::Px(v))),
            _ => (None, Max::Auto),
        };
        match t {
            Track::MinMax(a, b) => (one(a).0, one(b).1, true),
            t => (one(t).0, one(t).1, true),
        }
    };
    let parts: Vec<_> = tracks.iter().map(part).collect();
    let mut lo: Vec<f32> = parts.iter().map(|p| p.0.unwrap_or(0.0)).collect();
    let mut hi: Vec<f32> = parts.iter().zip(&lo).map(|(p, l)| if let Max::Px(v) = p.1 { v.max(*l) } else { *l }).collect();
    let mut sorted: Vec<_> = items.to_vec();
    sorted.sort_by_key(|i| i.1);
    for (at, n, min, max) in sorted {
        let r = at..(at + n).min(tracks.len());
        if r.is_empty() {
            continue;
        }
        let gaps = gap * (r.len() - 1) as f32;
        let flexible = r.clone().any(|i| matches!(parts[i].1, Max::Fr(_)));
        let open: Vec<usize> = r.clone().filter(|i| parts[*i].0.is_none() && (r.len() == 1 || !flexible || matches!(parts[*i].1, Max::Fr(_)))).collect();
        let miss = min - gaps - lo[r.clone()].iter().sum::<f32>();
        if miss > 0.0 && !open.is_empty() {
            open.iter().for_each(|i| lo[*i] += miss / open.len() as f32);
        }
        let grow: Vec<usize> = r.clone().filter(|i| parts[*i].1 == Max::Auto || (matches!(parts[*i].1, Max::Fr(_)) && (content || size.is_none()))).collect();
        r.clone().for_each(|i| hi[i] = hi[i].max(lo[i]));
        let miss = max - gaps - hi[r].iter().sum::<f32>();
        if miss > 0.0 && !grow.is_empty() {
            grow.iter().for_each(|i| hi[*i] += miss / grow.len() as f32);
        }
    }
    let gaps = gap * tracks.len().saturating_sub(1) as f32;
    let fr: f32 = parts.iter().map(|p| if let Max::Fr(f) = p.1 { f } else { 0.0 }).sum();
    let Some(size) = size.filter(|s| s.is_finite()) else {
        // Ohne feste Größe bestimmt das bedürftigste Feld, was ein Anteil wert ist.
        let unit = parts.iter().zip(&hi).filter_map(|(p, h)| if let Max::Fr(f) = p.1 { Some(h / f.max(1.0)) } else { None }).fold(0.0, f32::max);
        return parts.iter().zip(&hi).map(|(p, h)| if let Max::Fr(f) = p.1 { (unit * f).max(*h) } else { *h }).collect();
    };
    if content {
        return lo;
    }
    let mut w = lo.clone();
    let mut left = size - gaps - w.iter().sum::<f32>();
    // Erst bis zum Wunschmaß wachsen …
    for _ in 0..8 {
        let open: Vec<usize> = (0..w.len()).filter(|i| !matches!(parts[*i].1, Max::Fr(_)) && w[*i] + 0.01 < hi[*i]).collect();
        if left <= 0.01 || open.is_empty() {
            break;
        }
        let share = left / open.len() as f32;
        for i in open {
            let add = share.min(hi[i] - w[i]);
            w[i] += add;
            left -= add;
        }
    }
    // … dann teilen sich die Anteile den Rest, …
    if fr > 0.0 {
        let mut fixed: Vec<bool> = parts.iter().map(|p| !matches!(p.1, Max::Fr(_))).collect();
        loop {
            let room = size - gaps - w.iter().zip(&fixed).map(|(w, f)| if *f { *w } else { 0.0 }).sum::<f32>();
            let sum: f32 = parts.iter().zip(&fixed).map(|(p, f)| if let (Max::Fr(v), false) = (p.1, *f) { v } else { 0.0 }).sum();
            let unit = room.max(0.0) / sum.max(1.0);
            let mut again = false;
            for i in 0..w.len() {
                if let (Max::Fr(f), false) = (parts[i].1, fixed[i]) {
                    if f * unit + 0.01 < lo[i] {
                        w[i] = lo[i];
                        fixed[i] = true;
                        again = true;
                    } else {
                        w[i] = f * unit;
                    }
                }
            }
            if !again {
                break;
            }
        }
    } else if stretch && left > 0.01 {
        // … und ohne Anteile wachsen die freien Felder.
        let auto: Vec<usize> = (0..w.len()).filter(|i| parts[*i].1 == Max::Auto).collect();
        auto.iter().for_each(|i| w[*i] += left / auto.len() as f32);
    }
    w
}

/// Abstand davor und zusätzlich zwischen `n` Elementen.
fn spread(a: Align, room: f32, n: usize) -> (f32, f32) {
    let n = n as f32;
    match a {
        Align::Center => (room / 2.0, 0.0),
        Align::End | Align::Right => (room, 0.0),
        Align::Between if n > 1.0 && room > 0.0 => (0.0, room / (n - 1.0)),
        Align::Around if room > 0.0 => (room / n / 2.0, room / n),
        Align::Evenly if room > 0.0 => (room / (n + 1.0), room / (n + 1.0)),
        _ => (0.0, 0.0),
    }
}

fn relative(f: &mut Frag, cw: f32, ch: Option<f32>) {
    if f.style.position == Position::Relative {
        let i = &f.style.inset;
        let x = i[3].get(Some(cw)).or(i[1].get(Some(cw)).map(|v| -v)).unwrap_or(0.0);
        let y = i[0].get(ch).or(i[2].get(ch).map(|v| -v)).unwrap_or(0.0);
        f.x += x;
        f.y += y;
    }
}

/// Bestimmt von innen nach außen, wie weit der Inhalt reicht. Der zweite Wert gilt für frei gesetzte Kästen, die erst weiter außen verankert sind.
fn measure(f: &mut Frag) -> ((f32, f32), (f32, f32)) {
    let (mut r, mut free) = ((0.0f32, 0.0f32), (0.0f32, 0.0f32));
    let clip = |o: Overflow| o != Overflow::Visible;
    for c in &mut f.children {
        let (own, out) = measure(c);
        if c.style.position == Position::Fixed {
            continue;
        }
        let w = if clip(c.style.overflow_x) { c.w } else { own.0.max(c.w) };
        let h = if clip(c.style.overflow_y) { c.h } else { own.1.max(c.h) };
        let far = (c.x + w, c.y + h);
        if out != (0.0, 0.0) {
            free = (free.0.max(c.x + out.0), free.1.max(c.y + out.1));
        }
        if c.style.position == Position::Absolute {
            free = (free.0.max(far.0), free.1.max(far.1));
        } else {
            r = (r.0.max(far.0), r.1.max(far.1));
        }
    }
    if f.node.is_none() || f.style.is_positioned() || f.style.is_moved() {
        r = (r.0.max(free.0), r.1.max(free.1));
        free = (0.0, 0.0);
    }
    f.reach = (r.0 + f.padding[1], r.1 + f.padding[2]);
    (r, free)
}

struct Lines<'a, 'n> {
    lay: &'a Layout<'a>,
    s: &'a Style,
    cw: f32,
    fl: &'a mut Floats,
    ox: f32,
    oy: f32,
    y: f32,
    x: f32,
    /// Freier Bereich der aktuellen Zeile
    free: (f32, f32),
    line: Vec<Piece>,
    open: Vec<Open<'n>>,
    out: Flow,
    count: u32,
    indent: f32,
    waiting: Vec<&'n Rc<Node>>,
    done: bool,
}

impl<'n> Lines<'_, 'n> {
    fn measure(&mut self) {
        let h = line_height(self.s, self.lay.fonts);
        let (l, r) = self.fl.free(self.oy + self.y, h, self.ox, self.ox + self.cw);
        self.free = (l - self.ox, r - self.ox);
    }

    fn start(&mut self) {
        self.measure();
        self.x = self.free.0 + if self.count == 0 { self.indent } else { 0.0 };
        for o in std::mem::take(&mut self.open) {
            self.enter(o.node, true);
        }
    }

    fn shift(&self) -> f32 {
        self.open.last().map_or(0.0, |o| o.shift)
    }

    fn enter(&mut self, n: &'n Rc<Node>, again: bool) {
        let s = &n.style;
        let up = self.shift();
        let size = self.open.last().map_or(self.s.font_size, |o| o.node.style.font_size);
        let shift = up
            + match s.vertical_align {
                VAlign::Sub => size * 0.2,
                VAlign::Super => -size * 0.34,
                VAlign::By(v) => -v,
                VAlign::Middle => -size * 0.05,
                _ => 0.0,
            };
        let mut offset = self.open.last().map_or((0.0, 0.0), |o| o.offset);
        if s.position == Position::Relative {
            let i = &s.inset;
            offset.0 += i[3].get(Some(self.cw)).or(i[1].get(Some(self.cw)).map(|v| -v)).unwrap_or(0.0);
            offset.1 += i[0].get(None).or(i[2].get(None).map(|v| -v)).unwrap_or(0.0);
        }
        if !again {
            self.x += s.margin[3].resolve(self.cw);
        }
        let slot = self.line.len();
        // Platzhalter: Der Hintergrund liegt vor dem Text der Auszeichnung.
        let (a, d, ..) = metrics(s, self.lay.fonts);
        self.line.push(Piece { x: self.x, w: 0.0, up: a, down: d, shift, edge: None, space: -1.0, frag: self.lay.leaf(n, Out::Box, 0.0, 0.0), text: String::new(), glyphs: Vec::new() });
        self.open.push(Open { node: n, x: self.x, shift, again, slot, offset });
        if !again {
            self.x += s.padding[3].resolve(self.cw) + s.border(3);
        }
    }

    fn leave(&mut self) {
        let Some(o) = self.open.pop() else { return };
        let s = &o.node.style;
        self.x += s.padding[1].resolve(self.cw) + s.border(1);
        self.cover(&o, true);
        self.x += s.margin[1].resolve(self.cw);
    }

    /// Zieht den Kasten einer Auszeichnung über ihren Teil der Zeile.
    fn cover(&mut self, o: &Open, end: bool) {
        let s = &o.node.style;
        let (_, _, a, d) = metrics(s, self.lay.fonts);
        let (pt, pb) = (s.padding[0].resolve(self.cw) + s.border(0), s.padding[2].resolve(self.cw) + s.border(2));
        // Ein Leerzeichen am Zeilenende zählt nicht mit.
        let trail = if end { 0.0 } else { self.line.last().map_or(0.0, |p| p.space.max(0.0)) };
        // Nach der letzten erlaubten Zeile (`line-clamp`) gibt es keinen Platzhalter mehr.
        let Some(p) = self.line.get_mut(o.slot) else { return };
        p.w = (self.x - trail - o.x).max(0.0);
        p.frag.w = p.w;
        p.frag.h = a + d + pt + pb;
        p.frag.border = borders(s);
        p.frag.padding = four(&s.padding, self.cw);
        if o.again {
            (p.frag.border[3], p.frag.padding[3]) = (0.0, 0.0);
        }
        if !end {
            (p.frag.border[1], p.frag.padding[1]) = (0.0, 0.0);
        }
        p.frag.first = Some(a + pt);
        p.frag.x = o.offset.0;
        p.frag.y = o.offset.1;
    }

    fn text(&mut self, n: &'n Rc<Node>, t: &str) {
        let s = &n.style;
        let fonts = self.lay.fonts;
        let picks = fonts.pick(&s.font_family, s.font_weight, s.italic);
        let (up, down, a, d) = metrics(s, fonts);
        let mut fresh = true;
        let parts = if s.wrap { chunks(t) } else { t.split_inclusive('\n').flat_map(|l| l.strip_suffix('\n').map_or(vec![l], |x| vec![x, "\n"])).filter(|l| !l.is_empty()).collect() };
        for mut c in parts {
            if self.done {
                return;
            }
            if c == "\n" {
                if self.line.iter().all(|p| p.text.is_empty()) {
                    self.line.push(self.piece(n, up, down, a, d));
                }
                self.finish(true);
                fresh = true;
                continue;
            }
            if !s.keep_space && self.line.iter().all(|p| p.space < 0.0 || p.text.is_empty() && p.w == 0.0) {
                c = c.trim_start_matches(' ');
                if c.is_empty() {
                    continue;
                }
            }
            loop {
                let (mut g, w) = fonts.shape(c, &picks, s.font_size, s.letter_spacing, s.word_spacing);
                let space = if c.ends_with(' ') { fonts.shape(" ", &picks, s.font_size, s.letter_spacing, s.word_spacing).1 * (c.len() - c.trim_end_matches(' ').len()) as f32 } else { 0.0 };
                let begun = self.line.iter().any(|p| p.w > 0.0 && p.space >= 0.0);
                let over = self.x + w - space > self.free.1 + 0.01;
                // Vor einem Stück, das selbst nicht umbricht, darf die Zeile trotzdem enden.
                let before = !s.wrap && fresh && self.line.iter().rev().find(|p| p.space >= 0.0).is_some_and(|p| p.frag.style.wrap);
                if over && (s.wrap || before) {
                    if begun && self.may_break() {
                        self.finish(false);
                        if self.done {
                            return;
                        }
                        fresh = true;
                        if !s.keep_space {
                            c = c.trim_start_matches(' ');
                        }
                        if c.is_empty() {
                            break;
                        }
                        continue;
                    }
                    if !begun && self.narrowed() {
                        // Neben einem schwebenden Element ist kein Platz: tiefer versuchen
                        if let Some(y) = self.fl.next(self.oy + self.y) {
                            self.y = y - self.oy;
                            let open = std::mem::take(&mut self.open);
                            self.line.clear();
                            self.open = open;
                            self.start();
                            fresh = true;
                            continue;
                        }
                    }
                    if s.wrap && s.break_word && c.chars().count() > 1 {
                        // Mitten im Wort trennen
                        let mut at = c.chars().next().map_or(0, char::len_utf8);
                        for (i, _) in c.char_indices().skip(1) {
                            if self.x + fonts.shape(&c[..i], &picks, s.font_size, s.letter_spacing, s.word_spacing).1 > self.free.1 {
                                break;
                            }
                            at = i;
                        }
                        let (head, tail) = c.split_at(at);
                        let (g, w) = fonts.shape(head, &picks, s.font_size, s.letter_spacing, s.word_spacing);
                        let mut p = self.piece(n, up, down, a, d);
                        (p.w, p.text, p.glyphs) = (w, head.into(), g);
                        self.x += w;
                        self.line.push(p);
                        self.finish(false);
                        if self.done {
                            return;
                        }
                        fresh = true;
                        c = tail;
                        continue;
                    }
                }
                if !fresh {
                    let from = self.x;
                    let p = self.line.last_mut().expect("eben angelegt");
                    let by = from - p.x;
                    g.iter_mut().for_each(|g| g.x += by);
                    p.glyphs.append(&mut g);
                    p.text.push_str(c);
                    p.w += w;
                    p.space = space;
                } else {
                    let mut p = self.piece(n, up, down, a, d);
                    (p.w, p.text, p.glyphs, p.space) = (w, c.into(), g, space);
                    self.line.push(p);
                    fresh = false;
                }
                self.x += w;
                break;
            }
        }
    }

    /// Vor dem nächsten Stück darf nur umbrochen werden, wenn das letzte Wort zu Ende ist.
    fn may_break(&self) -> bool {
        match self.line.iter().rev().find(|p| p.space >= 0.0) {
            Some(p) if !p.text.is_empty() => p.text.ends_with(|c: char| c == ' ' || c == '-' || c == '\t' || c == '\u{ad}' || c == '\u{200b}' || c == '–' || c == '—' || c as u32 >= 0x2e80),
            _ => true,
        }
    }

    fn narrowed(&self) -> bool {
        self.free.0 > 0.01 || self.free.1 + 0.01 < self.cw
    }

    fn piece(&self, n: &Rc<Node>, up: f32, down: f32, a: f32, d: f32) -> Piece {
        let mut f = self.lay.leaf(n, Out::Box, 0.0, a + d);
        f.first = Some(a);
        if let Some(o) = self.open.last() {
            (f.x, f.y) = o.offset;
        }
        if let Some(o) = self.open.iter().rev().find(|o| o.node.style.bg_text && !o.node.style.images.is_empty()) {
            // Der Verlauf einer Auszeichnung füllt ihre Buchstaben.
            let b = &o.node.style;
            f.style = Rc::new(Style { bg_text: true, images: b.images.clone(), bg_size: b.bg_size.clone(), ..(*n.style).clone() });
        }
        Piece { x: self.x, w: 0.0, up, down, shift: self.shift(), edge: None, space: 0.0, frag: f, text: String::new(), glyphs: Vec::new() }
    }

    fn atom(&mut self, n: &'n Rc<Node>, mut f: Frag, ch: Option<f32>) {
        let s = &n.style;
        let m: [f32; 4] = std::array::from_fn(|i| s.margin[i].resolve(self.cw));
        let w = f.w + m[1] + m[3];
        loop {
            let begun = self.line.iter().any(|p| p.w > 0.0 && p.space >= 0.0);
            if self.x + w <= self.free.1 + 0.01 || !self.s.wrap {
                break;
            }
            if begun {
                self.finish(false);
                if self.done {
                    return;
                }
            } else if let Some(y) = self.fl.next(self.oy + self.y).filter(|_| self.narrowed()) {
                self.y = y - self.oy;
                self.line.clear();
                self.start();
            } else {
                break;
            }
        }
        let h = f.h + m[0] + m[2];
        // Text im Kasten sitzt auf der Grundlinie der Zeile, Bilder stehen mit der Unterkante darauf.
        let clipped = s.overflow_y != Overflow::Visible && !matches!(s.display, Display::InlineFlex);
        let base = f.last.filter(|_| !clipped).map_or(h, |b| b + m[0]);
        let (up, down, edge) = match s.vertical_align {
            VAlign::Middle => {
                let x = self.lay.fonts.pick(&self.s.font_family, self.s.font_weight, self.s.italic).first().map_or(0.5, |p| p.font.x_height) * self.s.font_size / 2.0;
                (h / 2.0 + x, h / 2.0 - x, None)
            }
            VAlign::Top | VAlign::Bottom => (h, 0.0, Some(s.vertical_align)),
            VAlign::By(v) => (base + v, h - base - v, None),
            VAlign::Sub => (base - s.font_size * 0.2, h - base + s.font_size * 0.2, None),
            VAlign::Super => (base + s.font_size * 0.34, h - base - s.font_size * 0.34, None),
            VAlign::Baseline => (base, h - base, None),
        };
        (f.x, f.y) = (m[3], m[0]);
        relative(&mut f, self.cw, ch);
        let shift = self.shift();
        self.line.push(Piece { x: self.x, w, up, down, shift, edge, space: 0.0, frag: f, text: String::new(), glyphs: Vec::new() });
        self.x += w;
    }

    /// Schließt die Zeile ab: Höhe, Grundlinie und Ausrichtung stehen jetzt fest.
    fn finish(&mut self, forced: bool) {
        for i in (0..self.open.len()).rev() {
            let o = Open { node: self.open[i].node, slot: self.open[i].slot, ..self.open[i] };
            self.cover(&o, false);
        }
        let mut line = std::mem::take(&mut self.line);
        let real = |p: &Piece| p.space >= 0.0 || p.frag.border.iter().chain(&p.frag.padding).any(|v| *v > 0.0);
        if !line.iter().any(real) {
            // Nur Platzhalter: keine Zeile, aber die Lage merken
            for p in line.into_iter().filter(|p| matches!(p.frag.what, Out::Later(_))) {
                let mut f = p.frag;
                (f.x, f.y) = (p.x, self.y);
                self.out.kids.push(f);
            }
            if !self.open.is_empty() {
                self.start();
            }
            return self.settle();
        }
        let trail = line.iter().rev().find(|p| p.space >= 0.0).map_or(0.0, |p| if p.frag.style.keep_space { 0.0 } else { p.space });
        let last_line = self.s.line_clamp > 0 && self.count + 1 == self.s.line_clamp && !forced;
        let cut = self.s.ellipsis && self.s.overflow_x != Overflow::Visible && self.x - trail > self.free.1 + 0.5;
        if cut || (last_line && self.x > self.free.1 * 0.6) {
            self.shorten(&mut line);
        }
        let used = self.x - trail - self.free.0;
        let room = (self.free.1 - self.free.0 - used).max(0.0);
        let mut left = match self.s.text_align {
            Align::Center => room / 2.0,
            Align::Right | Align::End => room,
            _ => 0.0,
        };
        if cut {
            left = 0.0;
        }
        // Blocksatz: Der Rest verteilt sich auf die Leerzeichen, außer in der letzten Zeile.
        let spaces: usize = line.iter().map(|p| p.text.matches(' ').count()).sum::<usize>().saturating_sub(usize::from(trail > 0.0));
        let widen = if self.s.text_align == Align::Justify && !forced && spaces > 0 && room < self.cw * 0.35 && self.x > self.free.0 { Some(room / spaces as f32) } else { None };
        let (mut up, mut down, ..) = metrics(self.s, self.lay.fonts);
        for p in line.iter().filter(|p| p.edge.is_none() && (p.space >= 0.0 || p.w > 0.0)) {
            up = up.max(p.up - p.shift);
            down = down.max(p.down + p.shift);
        }
        for p in line.iter().filter(|p| p.space >= 0.0) {
            match p.edge {
                Some(VAlign::Top) => down = down.max(p.up - up),
                Some(_) => up = up.max(p.up - down),
                None => {}
            }
        }
        let base = self.y + up;
        let mut moved = 0.0;
        let last = forced || widen.is_none();
        for p in line {
            let mut f = p.frag;
            f.x += p.x + left + moved;
            if !last {
                if let Some(by) = widen {
                    let n = p.text.matches(' ').count() as f32;
                    moved += n * by;
                }
            }
            match (&f.what, p.edge) {
                (Out::Later(_), _) => f.y = self.y,
                (_, Some(VAlign::Top)) => f.y += self.y,
                (_, Some(_)) => f.y += self.y + up + down - p.up,
                (Out::Box, None) if f.first.is_some() && (!p.text.is_empty() || p.space < 0.0) => f.y += base + p.shift - f.first.unwrap_or(0.0),
                _ => f.y += base + p.shift - p.up,
            }
            if !p.text.is_empty() {
                let mut glyphs = p.glyphs;
                let mut w = p.w;
                if let Some(by) = widen {
                    // Zeichen nach jedem Leerzeichen rücken weiter nach rechts.
                    let visible = p.text.chars().filter(|c| !matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2060}' | '\u{feff}' | '\u{fe00}'..='\u{fe0f}' | '\n' | '\r'));
                    let mut add = 0.0;
                    for (g, c) in glyphs.iter_mut().zip(visible) {
                        g.x += add;
                        if c == ' ' {
                            add += by;
                        }
                    }
                    w += add;
                }
                f.w = w;
                f.what = Out::Text { text: p.text.as_str().into(), glyphs: Rc::new(glyphs), base: f.first.unwrap_or(0.0) };
            } else if p.space < 0.0 && matches!(f.what, Out::Box) && p.w <= 0.0 && f.style.background.3 == 0 {
                continue;
            }
            self.out.kids.push(f);
        }
        self.y += up + down;
        self.count += 1;
        self.out.empty = false;
        self.out.first = self.out.first.or(Some(base));
        self.out.last = Some(base);
        if self.s.line_clamp > 0 && self.count >= self.s.line_clamp {
            self.done = true;
            return;
        }
        self.settle();
        self.start();
    }

    fn settle(&mut self) {
        for n in std::mem::take(&mut self.waiting) {
            let f = self.lay.float(n, self.cw, None, self.fl, self.ox, self.oy, self.y);
            self.out.kids.push(f);
        }
        self.measure();
        self.x = self.free.0;
    }

    fn shorten(&mut self, line: &mut Vec<Piece>) {
        let fonts = self.lay.fonts;
        while let Some(p) = line.iter_mut().rev().find(|p| !p.text.is_empty()) {
            let s = p.frag.style.clone();
            let picks = fonts.pick(&s.font_family, s.font_weight, s.italic);
            let dots = fonts.shape("…", &picks, s.font_size, 0.0, 0.0);
            let room = self.free.1 - p.x - dots.1;
            while !p.text.is_empty() && fonts.shape(&p.text, &picks, s.font_size, s.letter_spacing, s.word_spacing).1 > room {
                p.text.pop();
            }
            if p.text.is_empty() && room < 0.0 {
                p.w = 0.0;
                p.glyphs.clear();
                let at = p.x;
                line.retain(|q| q.x < at || q.space < 0.0);
                if line.iter().all(|p| p.text.is_empty()) {
                    return;
                }
                continue;
            }
            p.text = p.text.trim_end().to_string() + "…";
            (p.glyphs, p.w) = fonts.shape(&p.text, &picks, s.font_size, s.letter_spacing, s.word_spacing);
            p.space = 0.0;
            self.x = p.x + p.w;
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boxes::Builder;
    use crate::css::{self, Env};
    use crate::dom::ROOT;
    use crate::style::Styler;
    use std::collections::HashMap;

    /// Lage jedes Elements mit `id` als „x y Breite Höhe“, gerundet; Fenster 800 × 600.
    fn lay(html: &str) -> HashMap<String, String> {
        let dom = crate::html::parse(&format!("<style>body{{margin:0;font:10px/20px sans-serif}}</style>{html}"));
        let env = Env { width: 800.0, height: 600.0, ..Env::default() };
        let sheets: Vec<_> = dom.descendants(ROOT).filter(|n| dom.tag(*n) == "style").map(|n| css::parse(&dom.text(n))).collect();
        let styler = Styler::new(&sheets.iter().cloned().map(Rc::new).collect::<Vec<_>>(), &env);
        let sizes = |u: &str| (u == "b.png").then_some((100.0, 50.0));
        let root = Builder::new(&dom, &styler, &env, &sizes).build().unwrap();
        thread_local!(static FONTS: Fonts = Fonts::default());
        let page = FONTS.with(|fonts| Layout { fonts, view: (800.0, 600.0) }.document(&root));
        let mut out = HashMap::new();
        fn walk(f: &Frag, x: f32, y: f32, dom: &crate::dom::Dom, out: &mut HashMap<String, String>) {
            let (x, y) = (x + f.x, y + f.y);
            if let Some(id) = f.node.and_then(|n| dom.attr(n, "id")).filter(|_| !matches!(f.what, Out::Text { .. })) {
                out.entry(id.into()).or_insert(format!("{} {} {} {}", x.round(), y.round(), f.w.round(), f.h.round()));
            }
            f.children.iter().for_each(|c| walk(c, x, y, dom, out));
        }
        walk(&page, 0.0, 0.0, &dom, &mut out);
        out
    }

    fn check(html: &str, want: &[(&str, &str)]) {
        let got = lay(html);
        for (id, w) in want {
            assert_eq!(got.get(*id).map(String::as_str), Some(*w), "#{id} in {html}");
        }
    }

    #[test]
    fn blocks_stack_and_margins_collapse() {
        check("<div id=a style='height:30px;margin:10px'></div><div id=b style='width:50%;height:10px;margin:25px auto'></div>", &[("a", "10 10 780 30"), ("b", "200 65 400 10")]);
        check("<div id=a><p id=b style='margin:20px 0;height:10px'></p></div><div id=c style='padding:5px;border:1px solid;box-sizing:border-box;width:100px;height:40px'></div>", &[("a", "0 20 800 10"), ("b", "0 20 800 10"), ("c", "0 50 100 40")]);
        check("<div id=a style='padding-top:1px'><p style='margin:20px 0;height:10px'></p></div><div id=b>x</div>", &[("a", "0 0 800 31"), ("b", "0 51 800 20")]);
        check("<div style='height:100px'><div id=a style='height:50%;max-width:300px;min-width:90%'></div></div><img id=b src=b.png style='max-width:50px'><img id=c src=b.png height=100>", &[("a", "0 0 720 50"), ("c", "50 100 200 100")]);
    }

    #[test]
    fn floats_and_anchored_boxes() {
        check("<div id=a style='float:left;width:100px;height:50px'></div><div id=b style='float:right;width:60px;height:30px'></div><div id=c style='overflow:hidden;height:10px'></div><div id=d style='clear:both;height:5px'></div>", &[("a", "0 0 100 50"), ("b", "740 0 60 30"), ("c", "100 0 640 10"), ("d", "0 50 800 5")]);
        check("<div id=o style='position:relative;margin:10px;height:100px;border:2px solid'><div id=a style='position:absolute;right:0;bottom:5px;width:20px;height:10px'></div><div id=b style='position:absolute;inset:10px 20px'></div><div id=c style='position:absolute;left:0;right:0;margin:auto;width:76px;top:0;height:1px'></div></div><div id=f style='position:fixed;bottom:0;left:0;right:0;height:40px'></div>", &[("a", "768 97 20 10"), ("b", "32 22 736 80"), ("c", "362 12 76 1"), ("f", "0 560 800 40")]);
        check("<div style='overflow:hidden' id=a><div style='float:left;height:33px;width:1px'></div></div><p id=b style='position:relative;top:5px;left:3px;margin:0;height:9px'></p>", &[("a", "0 0 800 33"), ("b", "3 38 800 9")]);
    }

    #[test]
    fn flex_shares_the_room() {
        check("<div style='display:flex;gap:10px'><i id=a style='flex:1;height:10px'></i><i id=b style='flex:2'></i><i id=c style='width:90px'></i></div>", &[("a", "0 0 230 10"), ("b", "240 0 460 10"), ("c", "710 0 90 10")]);
        check("<div style='display:flex;justify-content:space-between;align-items:center;height:100px'><i id=a style='width:50px;height:20px'></i><i id=b style='width:50px;height:40px;margin-left:auto'></i></div>", &[("a", "0 40 50 20"), ("b", "750 30 50 40")]);
        check("<div style='display:flex;flex-direction:column;height:200px'><i id=a style='height:20px'></i><i id=b style='flex:1'></i><i id=c style='height:30px;align-self:flex-end;width:10px'></i></div>", &[("a", "0 0 800 20"), ("b", "0 20 800 150"), ("c", "790 170 10 30")]);
        check("<div style='display:flex;flex-wrap:wrap;width:250px'><i id=a style='width:100px;height:10px'></i><i id=b style='width:100px;height:10px'></i><i id=c style='width:100px;height:10px'></i></div>", &[("b", "100 0 100 10"), ("c", "0 10 100 10")]);
        check("<div style='display:flex;width:100px'><i id=a style='width:100px;height:1px'></i><i id=b style='width:100px;flex-shrink:0'></i></div><div style='display:flex;justify-content:center'><i id=c style='width:10px;height:1px'></i></div>", &[("a", "0 0 0 1"), ("b", "0 0 100 1"), ("c", "395 1 10 1")]);
        check("<div style='display:flex;align-items:center;min-height:44px'><i id=a style='width:9px;height:20px'></i></div><div style='display:flex;flex-direction:column;justify-content:flex-end;min-height:50px'><i id=b style='height:20px'></i></div><div style='display:grid;align-items:center;min-height:30px'><i id=c style='height:10px'></i></div>", &[("a", "0 12 9 20"), ("b", "0 74 800 20"), ("c", "0 104 800 10")]);
    }

    #[test]
    fn grid_places_and_sizes_fields() {
        check("<div style='display:grid;grid-template-columns:100px 1fr 2fr;gap:10px'><i id=a style='height:20px'></i><i id=b></i><i id=c></i><i id=d style='grid-column:2/4;height:5px'></i></div>", &[("a", "0 0 100 20"), ("b", "110 0 227 20"), ("c", "347 0 453 20"), ("d", "110 30 690 5")]);
        check("<div style='display:grid;grid-template-columns:repeat(auto-fill,minmax(150px,1fr));width:480px'><i id=a style='height:9px'></i><i id=b></i><i></i><i id=d style='height:9px'></i></div>", &[("a", "0 0 160 9"), ("b", "160 0 160 9"), ("d", "0 9 160 9")]);
        check("<div style='display:grid;grid-template:\"k k\" 30px \"n h\" 1fr / 200px 1fr;height:300px'><i id=h style='grid-area:h'></i><i id=k style='grid-area:k'></i><i id=n style='grid-area:n'></i></div>", &[("k", "0 0 800 30"), ("n", "0 30 200 270"), ("h", "200 30 600 270")]);
        // Bilder blähen Zeilen nicht auf, wenn sie abgeschnitten werden oder sich über Anteile erstrecken.
        check("<div style='display:grid;height:100px;grid-template:1fr 1fr / 50px 1fr;gap:10px'><i id=a style='grid-row:1/span 2'><img src=b.png style='height:300px'></i><i id=b style='overflow:hidden'><img src=b.png style='width:2000px;height:90px'></i><i id=c></i></div>", &[("a", "0 0 50 100"), ("b", "60 0 740 45"), ("c", "60 55 740 45")]);
        check("<div style='display:grid;place-items:center;height:100px'><i id=a style='width:10px;height:10px'></i></div>", &[("a", "395 45 10 10")]);
    }

    #[test]
    fn unbroken_parts_start_a_new_line() {
        let l = lay("<div style='width:100px'>eins zwei <span id=a style='white-space:nowrap'>drei vier fünf</span></div><div style='width:60px;white-space:nowrap'>eins zwei <span id=b>drei vier fünf</span></div>");
        assert!(l["a"].starts_with("0 25 ") && !l["b"].starts_with("0 "), "{} {}", l["a"], l["b"]);
    }

    #[test]
    fn tables_and_lines() {
        check("<table cellspacing=0 cellpadding=0 width=400><tr><td id=a width=100>x<td id=b>y<tr><td id=c colspan=2 height=50>z</table>", &[("a", "0 0 100 20"), ("b", "100 0 300 20"), ("c", "0 20 400 50")]);
        check("<table style='border-spacing:0'><tr><td id=a rowspan=2 style='padding:0;height:60px;width:30px'><td id=b style='padding:0;height:10px;width:20px'><tr><td id=c style='padding:0'></table>", &[("a", "0 0 30 60"), ("b", "30 0 20 10"), ("c", "30 10 20 50")]);
        // Ohne Umbruch zählen Bild und Text zusammen.
        check("<div style='display:flex;width:10px'><div id=a style='white-space:nowrap'><img src=b.png style='width:50px;height:10px'><i style='display:inline-block;width:30px'></i></div></div>", &[("a", "0 0 80 20")]);
        // Zellen ohne Tabelle stehen trotzdem nebeneinander.
        check("<div><p>x</p> <div id=a style='display:table-cell;width:50px;height:30px'></div> <div id=b style='display:table-cell;width:20px'></div> <div id=c>y</div></div>", &[("a", "0 40 50 30"), ("b", "50 40 20 30"), ("c", "0 70 800 20")]);
        // Zeilen sind 20 hoch, ein eingebetteter Kasten steht auf der Grundlinie.
        let l = lay("<div id=a style='width:100px'>eins zwei drei vier fünf sechs sieben acht</div><div id=b style='text-align:right'><span id=c>x</span></div><div id=d>a<br>b<br><br>c</div><div id=e style='white-space:nowrap;width:10px'>eins zwei drei</div><div id=f><span style='display:inline-block;width:10px;height:50px'></span>x</div>");
        assert_eq!((l["a"].as_str(), l["e"].as_str()), (format!("0 0 100 {}", l["a"].rsplit(' ').next().unwrap()).as_str(), l["e"].as_str()));
        assert!(["40", "60"].contains(&l["a"].rsplit(' ').next().unwrap()), "{}", l["a"]);
        assert!(l["c"].starts_with("79"), "{}", l["c"]);
        assert!(l["d"].ends_with(" 80") && l["e"].ends_with(" 10 20"), "{} {}", l["d"], l["e"]);
        let h: f32 = l["f"].rsplit(' ').next().unwrap().parse().unwrap();
        assert!((54.0..62.0).contains(&h), "{h}");
    }
}
