//! Bringt das Layout auf den Bildschirm und findet, was unter dem Zeiger liegt.

use crate::boxes::What;
use crate::dom::{Dom, Id};
use crate::font::{outline, Fonts, Glyph};
use crate::layout::{Frag, Out};
use crate::raster::{premultiply, Clip, Mask, Matrix, Path, Pixmap, Rect, Round};
use crate::style::{BgSize, Cut, Display, Fit, Image, Line, Move, Overflow, Position, Shadow, Style};
use crate::svg;
use crate::value::{Color, Len};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// Wie weit einzelne Bereiche gescrollt sind; die ganze Seite steht in `page`.
#[derive(Clone, Debug, Default)]
pub struct Scroll {
    pub page: (f32, f32),
    pub inner: HashMap<Id, (f32, f32)>,
}

#[derive(Clone, Debug)]
struct Bound {
    rect: Rect,
    round: Vec<(Rect, Round, Matrix)>,
    /// Freie Formen; `true`: nach der Gerade-ungerade-Regel
    shape: Vec<(Rc<Path>, bool, Matrix)>,
}

#[derive(Clone)]
enum Draw {
    Box { w: f32, h: f32, border: [f32; 4], padding: [f32; 4], what: Option<What>, canvas: bool },
    Text { w: f32, h: f32, text: Rc<str>, glyphs: Rc<Vec<Glyph>>, base: f32, back: Option<Rc<(Rc<Style>, Matrix, f32, f32)>> },
    Push,
    /// Deckkraft und Maße des Kastens
    Pop(f32, f32, f32),
    Bar { rect: Rect },
}

/// Ein Zeichenschritt; die Liste reicht auch für die Suche unter dem Zeiger.
#[derive(Clone)]
pub struct Cmd {
    pub node: Option<Id>,
    style: Rc<Style>,
    m: Matrix,
    bound: Rc<Bound>,
    draw: Draw,
}

/// Ein Treffer: Element, Lage im Fenster und bei Text die Stelle darin.
#[derive(Clone, Debug)]
pub struct Hit {
    pub node: Id,
    pub rect: Rect,
    pub char: Option<usize>,
    pub cursor: Rc<str>,
}

struct Walk<'a> {
    out: Vec<Cmd>,
    scroll: &'a Scroll,
    view: Rect,
    /// Sein Hintergrund liegt schon auf der ganzen Seite.
    done: Option<Id>,
}

#[derive(Clone)]
struct Place {
    m: Matrix,
    bound: Rc<Bound>,
    /// Grenze für verankerte Elemente: Sie entkommen Bereichen, die selbst nicht verankert sind.
    outer: Rc<Bound>,
    back: Option<Rc<(Rc<Style>, Matrix, f32, f32)>>,
    /// Sichtbarer Bereich zum Anheften: obere und untere Kante
    port: (f32, f32),
    /// Unterkante des Elternkastens
    end: f32,
}

pub fn plan(page: &Frag, scroll: &Scroll, view: (f32, f32), scale: f32) -> Vec<Cmd> {
    let area = Rect::new(0.0, 0.0, view.0 * scale, view.1 * scale);
    let bound = Rc::new(Bound { rect: area, round: Vec::new(), shape: Vec::new() });
    let mut w = Walk { out: Vec::new(), scroll, view: area, done: None };
    let m = Matrix::scale(scale, scale);
    // Der Hintergrund von `html` oder `body` füllt die ganze Seite.
    let mut back = page.children.first();
    if let Some(html) = back.filter(|h| h.style.background.3 == 0 && h.style.images.is_empty()) {
        back = html.children.iter().find(|c| c.style.background.3 > 0 || !c.style.images.is_empty()).or(back);
    }
    if let Some(b) = back {
        w.done = b.node;
        w.out.push(Cmd { node: None, style: b.style.clone(), m, bound: bound.clone(), draw: Draw::Box { w: view.0, h: view.1.max(page.h - scroll.page.1), border: [0.0; 4], padding: [0.0; 4], what: None, canvas: true } });
    }
    let p = Place { m: m.then(&Matrix::shift(-scroll.page.0, -scroll.page.1)), bound: bound.clone(), outer: bound, back: None, port: (0.0, view.1 * scale), end: f32::MAX };
    w.context(page, &p);
    let reach = page.reach.1.max(page.h);
    if reach > view.1 + 1.0 {
        w.bar(view.0 * scale, 0.0, view.1 * scale, scroll.page.1 / reach, view.1 / reach, scale, &p);
    }
    w.out
}

fn local(s: &Style, w: f32, h: f32) -> Matrix {
    let o = Matrix::shift(s.transform_origin.0.resolve(w), s.transform_origin.1.resolve(h));
    let back = Matrix::shift(-s.transform_origin.0.resolve(w), -s.transform_origin.1.resolve(h));
    let mut m = o;
    for t in s.moves() {
        m = m.then(&match t {
            Move::Translate(x, y) => Matrix::shift(x.resolve(w), y.resolve(h)),
            Move::Scale(x, y) => Matrix::scale(*x, *y),
            Move::Rotate(a) => Matrix::turn(*a),
            Move::Skew(x, y) => Matrix([1.0, y.to_radians().tan(), x.to_radians().tan(), 1.0, 0.0, 0.0]),
            Move::Matrix(m) => Matrix(*m),
        });
    }
    m.then(&back)
}

fn radii(s: &Style, w: f32, h: f32) -> Round {
    Round { x: std::array::from_fn(|i| s.radius[i].resolve(w).max(0.0)), y: std::array::from_fn(|i| s.radius[i].resolve(h).max(0.0)) }
}

/// Innere Ecken: um die Dicke der angrenzenden Ränder kleiner.
fn inside(round: &Round, b: &[f32; 4]) -> Round {
    round.grow(|i| (-b[if i == 0 || i == 3 { 3 } else { 1 }], -b[if i < 2 { 0 } else { 2 }]))
}

/// Eigene Ebene: Alles darin bleibt beim Stapeln zusammen.
fn is_context(s: &Style) -> bool {
    s.opacity < 1.0 || s.cut.is_some() || s.is_masked() || s.is_moved() || matches!(s.position, Position::Fixed | Position::Sticky) || (s.is_positioned() && s.z_index.is_some())
}

/// Schneidet ein Element samt Inhalt nach `clip-path` und `clip` aus.
fn clipped(f: &Frag, q: &mut Place) {
    let (w, h) = (f.w, f.h);
    let mut bound = (*q.bound).clone();
    if let (Some(c), true) = (&f.style.clip, f.style.is_out_of_flow()) {
        let r = Rect { x0: c[3].unwrap_or(-1e5), y0: c[0].unwrap_or(-1e5), x1: c[1].unwrap_or(1e5), y1: c[2].unwrap_or(1e5) };
        bound.rect = bound.rect.cut(&q.m.rect(&r));
    }
    let free = |bound: &mut Bound, p: Path, odd: bool| {
        let b = if p.lines.is_empty() { Rect::default() } else { p.bounds() };
        bound.rect = bound.rect.cut(&q.m.rect(&b));
        bound.shape.push((Rc::new(p), odd, q.m));
    };
    match f.style.cut.as_deref() {
        Some(Cut::Inset(d, k)) => {
            let r = Rect { x0: d[3].resolve(w), y0: d[0].resolve(h), x1: w - d[1].resolve(w), y1: h - d[2].resolve(h) };
            let round = Round { x: std::array::from_fn(|i| k[i].resolve(w).max(0.0)), y: std::array::from_fn(|i| k[i].resolve(h).max(0.0)) };
            bound.rect = bound.rect.cut(&q.m.rect(&r));
            if !r.is_empty() && (!round.is_none() || q.m.0[1] != 0.0 || q.m.0[2] != 0.0) {
                bound.round.push((r, round, q.m));
            }
        }
        Some(Cut::Ellipse(circle, r, at)) => {
            let (x, y) = (at.0.resolve(w), at.1.resolve(h));
            let (near_x, near_y) = (x.min(w - x).max(0.0), y.min(h - y).max(0.0));
            let (rx, ry) = match r {
                Some((a, _)) if *circle => { let r = a.resolve((w * w + h * h).sqrt() / std::f32::consts::SQRT_2); (r, r) }
                Some((a, b)) => (a.resolve(w), b.resolve(h)),
                None if *circle => (near_x.min(near_y), near_x.min(near_y)),
                None => (near_x, near_y),
            };
            let r = Rect { x0: x - rx, y0: y - ry, x1: x + rx, y1: y + ry };
            bound.rect = bound.rect.cut(&q.m.rect(&r));
            if !r.is_empty() {
                bound.round.push((r, Round { x: [rx; 4], y: [ry; 4] }, q.m));
            }
        }
        Some(Cut::Polygon(odd, l)) => free(&mut bound, Path::of(vec![l.iter().map(|p| (p.0.resolve(w), p.1.resolve(h))).collect()]), *odd),
        Some(Cut::Path(d)) => free(&mut bound, svg::path_for(d, q.m.zoom()), false),
        None => {}
    }
    q.bound = Rc::new(bound);
    q.outer = q.bound.clone();
}

impl Walk<'_> {
    /// Setzt den Ursprung auf den Kasten, samt Verschiebung und Drehung.
    fn enter(&self, f: &Frag, p: &Place) -> Place {
        let mut q = p.clone();
        let (x, mut y) = (f.x, f.y);
        if f.style.position == Position::Sticky {
            // Klebt am Rand des sichtbaren Bereichs, solange der Elternkasten reicht.
            let k = p.m.0[3].max(1e-6);
            let top = p.m.at(0.0, y).1;
            let (a, b) = (f.style.inset[0].get(Some(0.0)), f.style.inset[2].get(Some(0.0)));
            if let Some(t) = a {
                let want = p.port.0 + t * k;
                if top < want {
                    y += ((want - top) / k).min((p.end - f.y - f.h).max(0.0));
                }
            } else if let Some(b) = b {
                let want = p.port.1 - (b + f.h) * k;
                if top > want {
                    y -= ((top - want) / k).min(f.y.max(0.0));
                }
            }
        }
        if f.style.position == Position::Fixed {
            q.m = p.m.then(&Matrix::shift(self.scroll.page.0, self.scroll.page.1));
            q.bound = Rc::new(Bound { rect: self.view, round: Vec::new(), shape: Vec::new() });
        } else if f.style.position == Position::Absolute {
            q.bound = p.outer.clone();
        }
        q.m = q.m.then(&Matrix::shift(x, y));
        if f.style.is_moved() {
            q.m = q.m.then(&local(&f.style, f.w, f.h));
        }
        if f.style.cut.is_some() || f.style.clip.is_some() && f.style.is_out_of_flow() {
            clipped(f, &mut q);
        }
        q
    }

    /// Alles mit eigener Stapelhöhe unterhalb von `f`, das zu dieser Ebene gehört.
    fn collect<'f>(&self, f: &'f Frag, p: &Place, out: &mut Vec<(i32, &'f Frag, Place)>) {
        let inner = self.inner(f, p);
        for c in &f.children {
            let own = is_context(&c.style);
            if own || c.style.is_positioned() {
                out.push((c.style.z_index.unwrap_or(0), c, inner.clone()));
            }
            if !own {
                self.collect(c, &self.enter(c, &inner), out);
            }
        }
    }

    fn context(&mut self, f: &Frag, p: &Place) {
        let layered = f.style.opacity < 1.0 || f.style.is_masked();
        if layered {
            if f.style.opacity <= 0.0 {
                return;
            }
            self.push(f, p, Draw::Push);
        }
        let mut list = Vec::new();
        self.collect(f, p, &mut list);
        list.sort_by_key(|l| l.0);
        self.own(f, p);
        for (_, c, p) in list.iter().filter(|l| l.0 < 0) {
            self.stacked(c, p);
        }
        self.flow(f, p);
        for (_, c, p) in list.iter().filter(|l| l.0 >= 0) {
            self.stacked(c, p);
        }
        if layered {
            self.push(f, p, Draw::Pop(f.style.opacity, f.w, f.h));
        }
    }

    fn stacked(&mut self, c: &Frag, p: &Place) {
        let q = self.enter(c, p);
        if is_context(&c.style) {
            self.context(c, &q);
        } else {
            self.own(c, &q);
            self.flow(c, &q);
        }
    }

    fn push(&mut self, f: &Frag, p: &Place, draw: Draw) {
        self.out.push(Cmd { node: f.node, style: f.style.clone(), m: p.m, bound: p.bound.clone(), draw });
    }

    /// Hintergrund, Rand und eigener Inhalt.
    fn own(&mut self, f: &Frag, p: &Place) {
        match &f.what {
            Out::Text { text, glyphs, base } => self.push(f, p, Draw::Text { w: f.w, h: f.h, text: text.clone(), glyphs: glyphs.clone(), base: *base, back: if f.style.bg_text { Some(Rc::new((f.style.clone(), p.m, f.w, f.h))) } else { p.back.clone() } }),
            Out::Later(_) => {}
            what => {
                let what = if let Out::Replaced(w) = what { Some(w.clone()) } else { None };
                self.push(f, p, Draw::Box { w: f.w, h: f.h, border: f.border, padding: f.padding, what, canvas: false });
                if f.node.is_some() && f.node == self.done {
                    if let Some(c) = self.out.last_mut() {
                        c.style = Rc::new(Style { background: Color::CLEAR, images: Vec::new(), ..(*f.style).clone() });
                    }
                }
            }
        }
    }

    /// Raum für die Kinder: gescrollt und an den Kanten abgeschnitten.
    fn inner(&self, f: &Frag, p: &Place) -> Place {
        let mut q = p.clone();
        q.end = f.h - f.border[2] - f.padding[2];
        if f.style.bg_text && !f.style.images.is_empty() {
            q.back = Some(Rc::new((f.style.clone(), p.m, f.w, f.h)));
        }
        let s = &f.style;
        // `html` und `body` scrollen mit der ganzen Seite.
        if s.overflow_x == Overflow::Visible || f.node.is_none() || !matches!(f.what, Out::Box) {
            return q;
        }
        let b = &f.border;
        let r = Rect { x0: b[3], y0: b[0], x1: f.w - b[1], y1: f.h - b[2] };
        let mut bound = (*p.bound).clone();
        bound.rect = bound.rect.cut(&p.m.rect(&r));
        let round = radii(s, f.w, f.h);
        if !round.is_none() || !(p.m.0[1] == 0.0 && p.m.0[2] == 0.0) {
            bound.round.push((r, inside(&round, b), p.m));
        }
        q.bound = Rc::new(bound);
        if s.is_positioned() || s.is_moved() {
            q.outer = q.bound.clone();
        }
        if let Some((x, y)) = f.node.and_then(|n| self.scroll.inner.get(&n)) {
            q.m = q.m.then(&Matrix::shift(-x, -y));
        }
        let edge = p.m.rect(&r);
        q.port = (edge.y0, edge.y1);
        q
    }

    fn flow(&mut self, f: &Frag, p: &Place) {
        let q = self.inner(f, p);
        for c in &f.children {
            if c.style.is_positioned() || is_context(&c.style) {
                continue;
            }
            let r = self.enter(c, &q);
            self.own(c, &r);
            self.flow(c, &r);
        }
        if f.style.overflow_y == Overflow::Scroll && !f.style.no_bar && f.node.is_some() && matches!(f.what, Out::Box) {
            let h = f.h - f.border[0] - f.border[2];
            let reach = f.reach.1 - f.border[0];
            if reach > h + 1.0 && h > 20.0 {
                let r = p.m.rect(&Rect::new(f.border[3], f.border[0], f.w - f.border[1] - f.border[3], h));
                let y = f.node.and_then(|n| self.scroll.inner.get(&n)).map_or(0.0, |s| s.1);
                self.bar(r.x1, r.y0, r.h(), y / reach, h / reach, p.m.zoom(), &q);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn bar(&mut self, right: f32, top: f32, h: f32, at: f32, part: f32, k: f32, p: &Place) {
        let size = (h * part).max(28.0 * k);
        let y = top + (h - size) * (at / (1.0 - part).max(1e-4)).clamp(0.0, 1.0);
        let rect = Rect::new(right - 8.0 * k, y + 2.0 * k, 5.0 * k, size - 4.0 * k);
        self.out.push(Cmd { node: None, style: Rc::new(Style::initial()), m: Matrix::ID, bound: p.bound.clone(), draw: Draw::Bar { rect } });
    }
}

/// Was unter dem Punkt liegt (Bildpunkte des Fensters), von oben nach unten.
pub fn hit(cmds: &[Cmd], x: f32, y: f32) -> Option<Hit> {
    cmds.iter().rev().find_map(|c| {
        let node = c.node?;
        let (w, h) = match &c.draw {
            Draw::Box { w, h, .. } | Draw::Text { w, h, .. } => (*w, *h),
            _ => return None,
        };
        if !c.style.visible || !c.style.pointer_events || !c.bound.rect.has(x, y) {
            return None;
        }
        let (lx, ly) = c.m.invert()?.at(x, y);
        if lx < 0.0 || ly < 0.0 || lx >= w || ly >= h {
            return None;
        }
        let char = if let Draw::Text { glyphs, .. } = &c.draw { Some(glyphs.iter().enumerate().take_while(|(i, g)| (g.x + glyphs.get(i + 1).map_or(w, |n| n.x)) / 2.0 < lx).count()) } else { None };
        Some(Hit { node, rect: c.m.rect(&Rect::new(0.0, 0.0, w, h)), char, cursor: c.style.cursor.clone() })
    })
}

/// Lage und Maße eines Elements im Fenster, für Skripte
#[derive(Clone, Debug)]
pub struct Area {
    pub rects: Vec<Rect>,
    pub border: [f32; 4],
    pub padding: [f32; 4],
    /// Maße ohne Drehung und Vergrößerung
    pub size: (f32, f32),
    pub reach: (f32, f32),
}

impl Area {
    pub fn all(&self) -> Rect {
        self.rects.iter().copied().reduce(|a, b| a.join(&b)).unwrap_or_default()
    }
}

/// Die Lage aller Elemente, auch der unsichtbaren.
pub fn areas(page: &Frag, scroll: &Scroll, view: (f32, f32)) -> HashMap<Id, Area> {
    fn go(w: &Walk, f: &Frag, p: &Place, up: Option<Id>, out: &mut HashMap<Id, Area>) {
        let q = w.inner(f, p);
        for c in &f.children {
            let r = w.enter(c, &q);
            if let Some(n) = c.node.filter(|n| Some(*n) != up) {
                let rect = r.m.rect(&Rect::new(0.0, 0.0, c.w, c.h));
                out.entry(n).or_insert_with(|| Area { rects: Vec::new(), border: c.border, padding: c.padding, size: (c.w, c.h), reach: c.reach }).rects.push(rect);
            }
            go(w, c, &r, c.node.or(up), out);
        }
    }
    let area = Rect::new(0.0, 0.0, view.0, view.1);
    let bound = Rc::new(Bound { rect: area, round: Vec::new(), shape: Vec::new() });
    let w = Walk { out: Vec::new(), scroll, view: area, done: None };
    let p = Place { m: Matrix::shift(-scroll.page.0, -scroll.page.1), bound: bound.clone(), outer: bound, back: None, port: (0.0, view.1), end: f32::MAX };
    let mut out = HashMap::new();
    go(&w, page, &p, None, &mut out);
    out
}

/// Ein Stück Text auf dem Bildschirm: Element, Text und Lage der Zeichen
fn line(c: &Cmd) -> Option<(Id, &Rc<str>, &[Glyph], f32, f32)> {
    match (&c.draw, c.node) {
        (Draw::Text { w, h, text, glyphs, .. }, Some(n)) if c.style.visible => Some((n, text, glyphs, *w, *h)),
        _ => None,
    }
}

/// Der nächste Text zu einem Punkt: Nummer in der Liste und Zeichen darin.
pub fn nearest(cmds: &[Cmd], x: f32, y: f32, node: Option<Id>) -> Option<(usize, usize)> {
    let mut best: Option<(f32, usize, usize)> = None;
    for (i, c) in cmds.iter().enumerate() {
        let Some((n, _, glyphs, w, h)) = line(c) else { continue };
        if glyphs.is_empty() || node.is_some_and(|k| k != n) {
            continue;
        }
        let Some((lx, ly)) = c.m.invert().map(|m| m.at(x, y)) else { continue };
        let (dx, dy) = ((-lx).max(lx - w).max(0.0), (-ly).max(ly - h).max(0.0));
        let far = dx + dy * 20.0;
        if best.is_none_or(|b| far < b.0) {
            let at = glyphs.iter().enumerate().take_while(|(i, g)| (g.x + glyphs.get(i + 1).map_or(w, |n| n.x)) / 2.0 < lx).count();
            best = Some((far, i, at));
        }
    }
    best.map(|b| (b.1, b.2))
}

fn part(c: &Cmd, from: usize, to: usize) -> Option<Rect> {
    let (_, _, glyphs, w, h) = line(c)?;
    let at = |i: usize| glyphs.get(i).map_or(w, |g| g.x);
    (to > from).then(|| c.m.rect(&Rect { x0: at(from), y0: 0.0, x1: at(to), y1: h }).cut(&c.bound.rect))
}

/// Kästen und Text zwischen zwei Stellen aus [`nearest`]
pub fn selected(cmds: &[Cmd], a: (usize, usize), b: (usize, usize)) -> (Vec<Rect>, String) {
    let (a, b) = if a <= b { (a, b) } else { (b, a) };
    let (mut rects, mut text, mut bottom) = (Vec::new(), String::new(), None);
    for (i, c) in cmds.iter().enumerate().take(b.0 + 1).skip(a.0) {
        let Some((_, t, glyphs, _, _)) = line(c) else { continue };
        let from = if i == a.0 { a.1 } else { 0 };
        let to = if i == b.0 { b.1 } else { glyphs.len() };
        let Some(r) = part(c, from, to) else { continue };
        if bottom.is_some_and(|b: f32| r.y0 > b - r.h() * 0.3) && !text.ends_with('\n') {
            text.truncate(text.trim_end().len());
            text.push('\n');
        }
        bottom = Some(r.y1);
        text.extend(t.chars().skip(from).take(to - from).filter(|c| *c != '\u{200b}'));
        rects.push(r);
    }
    (rects, text)
}

/// Zeilen eines Feldes: Nummer in der Liste, erstes und letztes Zeichen im Inhalt
fn rows(cmds: &[Cmd], node: Id, full: &[char]) -> Vec<(usize, usize, usize)> {
    let (mut out, mut pos) = (Vec::new(), 0);
    for (i, c) in cmds.iter().enumerate() {
        let Some((n, t, ..)) = line(c) else { continue };
        let t: Vec<char> = t.chars().collect();
        if n != node || t.is_empty() {
            continue;
        }
        while pos < full.len() && !full[pos..].starts_with(&t) {
            pos += 1;
        }
        if pos < full.len() {
            out.push((i, pos, pos + t.len()));
            pos += t.len();
        }
    }
    out
}

/// Senkrechter Strich vor dem Zeichen `at` eines Feldes und dessen Farbe
pub fn caret(cmds: &[Cmd], node: Id, full: &[char], at: usize) -> Option<(Rect, Color)> {
    let rows = rows(cmds, node, full);
    let (i, from, to) = *rows.iter().rev().find(|r| r.1 <= at)?;
    let (_, _, glyphs, w, h) = line(&cmds[i])?;
    // Hinter einem Umbruch ohne Text steht die Marke eine Zeile tiefer.
    let down = full[to.min(at)..at].iter().filter(|c| **c == '\n').count();
    let x = if down > 0 { 0.0 } else { glyphs.get(at.min(to) - from).map_or(w, |g| g.x) };
    let y = down as f32 * h;
    Some((cmds[i].m.rect(&Rect { x0: x, y0: y, x1: x, y1: y + h }), cmds[i].style.color))
}

pub fn marked(cmds: &[Cmd], node: Id, full: &[char], a: usize, b: usize) -> Vec<Rect> {
    rows(cmds, node, full).into_iter().filter_map(|(i, from, to)| part(&cmds[i], a.max(from) - from, b.min(to).max(from) - from)).collect()
}

/// Zeichen im Inhalt eines Feldes unter dem Zeiger
pub fn offset(cmds: &[Cmd], node: Id, full: &[char], x: f32, y: f32) -> Option<usize> {
    let (i, at) = nearest(cmds, x, y, Some(node))?;
    rows(cmds, node, full).into_iter().find(|r| r.0 == i).map(|r| r.1 + at)
}

/// Alle Lagen eines Elements im Fenster, zusammengefasst.
pub fn bounds(cmds: &[Cmd], node: Id) -> Option<Rect> {
    let all = cmds.iter().filter(|c| c.node == Some(node)).filter_map(|c| match &c.draw {
        Draw::Box { w, h, .. } | Draw::Text { w, h, .. } => Some(c.m.rect(&Rect::new(0.0, 0.0, *w, *h))),
        _ => None,
    });
    all.reduce(|a, b| a.join(&b))
}

/// Alle Textstücke mit ihrer Lage, für Suche und Auswahl.
pub fn texts(cmds: &[Cmd]) -> impl Iterator<Item = (usize, Id, &Rc<str>)> {
    cmds.iter().enumerate().filter_map(|(i, c)| match (&c.draw, c.node) {
        (Draw::Text { text, .. }, Some(n)) if c.style.visible => Some((i, n, text)),
        _ => None,
    })
}

/// Fläche der Zeichen `from..to` eines Textstücks.
pub fn char_rect(c: &Cmd, from: usize, to: usize) -> Option<Rect> {
    let Draw::Text { w, h, glyphs, .. } = &c.draw else { return None };
    let x = |i: usize| glyphs.get(i).map_or(*w, |g| g.x);
    Some(c.m.rect(&Rect { x0: x(from), y0: 0.0, x1: x(to), y1: *h }))
}

type ShadowKey = (u32, u32, [[u32; 4]; 2], u32);

pub struct Painter<'a> {
    pub fonts: &'a Fonts,
    pub dom: &'a Dom,
    pub image: &'a dyn Fn(&str) -> Option<Rc<Pixmap>>,
    pub cache: &'a Cache,
}

/// Fertig verkleinerte Bilder, SVGs und weiche Schatten zwischen zwei Bildern.
#[derive(Default)]
pub struct Cache {
    /// Vorlage und Verkleinerung; die Vorlage bleibt hier am Leben, damit ihre Adresse eindeutig ist.
    images: RefCell<HashMap<(usize, usize, usize), (Rc<Pixmap>, Rc<Pixmap>)>>,
    svgs: RefCell<HashMap<(Id, usize, usize, Color, u64), Rc<Pixmap>>>,
    shadows: RefCell<HashMap<ShadowKey, Rc<Mask>>>,
}

impl Cache {
    /// Nach Änderungen am Dokument stimmen Bilder und SVGs vielleicht nicht mehr.
    pub fn clear(&self) {
        let mut i = self.images.borrow_mut();
        if i.len() > 200 {
            i.clear();
        }
        let mut s = self.svgs.borrow_mut();
        if s.len() > 500 {
            s.clear();
        }
    }
}

fn fade(c: Color, o: f32) -> Color {
    Color(c.0, c.1, c.2, (f32::from(c.3) * o) as u8)
}

impl Cmd {
    /// Der Bereich, den dieser Schritt höchstens berührt
    /// Kurz für die Fehlersuche
    pub fn about(&self) -> String {
        format!("{:?} z={:?} Deckkraft {} Bilder {} {:?}", self.style.background, self.style.z_index, self.style.opacity, self.style.images.len(), self.extent())
    }

    pub fn extent(&self) -> Rect {
        let s = &self.style;
        let k = self.m.zoom();
        let r = match &self.draw {
            Draw::Box { canvas: true, .. } => return self.bound.rect,
            Draw::Box { w, h, .. } => {
                let far = s.shadow.iter().filter(|x| !x.inset).map(|x| x.blur * 2.0 + x.spread.abs() + x.x.abs().max(x.y.abs())).fold(s.outline.0 + s.outline.3.max(0.0), f32::max);
                self.m.rect(&Rect::new(0.0, 0.0, *w, *h)).grow(far * k)
            }
            Draw::Text { w, h, .. } => {
                let far = s.text_shadow.iter().map(|x| x.blur * 2.0 + x.x.abs().max(x.y.abs())).fold(0.0, f32::max);
                self.m.rect(&Rect::new(0.0, 0.0, *w, *h)).grow((far + h.max(s.font_size) * 0.6) * k)
            }
            Draw::Bar { rect } => *rect,
            _ => return Rect::default(),
        };
        r.grow(1.5).cut(&self.bound.rect)
    }

    fn uses(&self, new: &dyn Fn(&str) -> bool) -> bool {
        let img = |i: &Image| matches!(i, Image::Url(u) if new(u));
        matches!(&self.draw, Draw::Box { what: Some(What::Image(u)), .. } if new(u)) || matches!(&self.draw, Draw::Box { what: Some(What::Svg(id, _)), .. } if new(&format!("svg:{id}"))) || self.style.images.iter().chain(self.style.mask.iter().flat_map(|m| m.images.iter())).any(img) || matches!(&self.draw, Draw::Text { back: Some(b), .. } if b.0.images.iter().any(img))
    }

    /// Zeichnet dieser Schritt dasselbe wie `o`, das inzwischen um `d` verschoben auf dem Bild liegt?
    fn same(&self, o: &Cmd, d: (f32, f32), view: &Rect) -> bool {
        let near = |a: &Matrix, b: &Matrix| (0..4).all(|i| a.0[i] == b.0[i]) && (a.0[4] - b.0[4] - d.0).abs() < 0.01 && (a.0[5] - b.0[5] - d.1).abs() < 0.01;
        let still = d == (0.0, 0.0);
        let look = Rc::ptr_eq(&self.style, &o.style) || self.style == o.style;
        let place = match (&self.draw, &o.draw) {
            (Draw::Push, Draw::Push) => return true,
            (Draw::Pop(a, w, h), Draw::Pop(b, w2, h2)) => return a == b && self.style.mask == o.style.mask && (!self.style.is_masked() || near(&self.m, &o.m) && w == w2 && h == h2),
            (Draw::Bar { rect: a }, Draw::Bar { rect: b }) => a == b && still,
            (Draw::Box { canvas: true, h: a, .. }, Draw::Box { canvas: true, h: b, .. }) => return look && (self.style.images.is_empty() || still && a == b),
            (Draw::Box { w, h, border, padding, what, .. }, Draw::Box { w: w2, h: h2, border: b2, padding: p2, what: t2, canvas: false }) => w == w2 && h == h2 && border == b2 && padding == p2 && what == t2 && near(&self.m, &o.m),
            (Draw::Text { w, h, text, glyphs, base, back }, Draw::Text { w: w2, h: h2, text: t2, glyphs: g2, base: b2, back: k2 }) => {
                let behind = match (back, k2) {
                    (None, None) => true,
                    (Some(a), Some(b)) => a.0 == b.0 && a.2 == b.2 && a.3 == b.3 && near(&a.1, &b.1),
                    _ => false,
                };
                behind && w == w2 && h == h2 && base == b2 && near(&self.m, &o.m) && (Rc::ptr_eq(glyphs, g2) || text == t2)
            }
            _ => false,
        };
        if !place || !look {
            return false;
        }
        if still && Rc::ptr_eq(&self.bound, &o.bound) {
            return true;
        }
        // Am Fensterrand abgeschnittene Bereiche zählen gleich, solange im sichtbaren Rest nichts anders ist.
        let (a, b) = (self.bound.rect, o.bound.rect.shift(d.0, d.1));
        let edge = |x: f32, y: f32, end: f32, low: bool| (x - y).abs() < 0.01 || if low { x <= end && y <= end + d.0.abs().max(d.1.abs()) } else { x >= end && y >= end - d.0.abs().max(d.1.abs()) };
        edge(a.x0, b.x0, view.x0, true) && edge(a.y0, b.y0, view.y0, true) && edge(a.x1, b.x1, view.x1, false) && edge(a.y1, b.y1, view.y1, false)
            && self.bound.shape.len() == o.bound.shape.len()
            && self.bound.shape.iter().zip(&o.bound.shape).all(|(a, b)| a.0 == b.0 && a.1 == b.1 && near(&a.2, &b.2))
            && self.bound.round.len() == o.bound.round.len()
            && self.bound.round.iter().zip(&o.bound.round).all(|(a, b)| a.0 == b.0 && a.1 == b.1 && near(&a.2, &b.2))
    }
}

/// Welche Bereiche neu gezeichnet werden müssen. Das alte Bild ist schon um `d` verschoben; `new` nennt Bilder, die sich geändert haben.
pub fn damage(old: &[Cmd], cmds: &[Cmd], d: (f32, f32), view: &Rect, new: &dyn Fn(&str) -> bool) -> Vec<Rect> {
    let mut out: Vec<Rect> = Vec::new();
    let mut add = |r: Rect| {
        let r = Rect { x0: r.x0.floor(), y0: r.y0.floor(), x1: r.x1.ceil(), y1: r.y1.ceil() }.cut(view);
        if r.is_empty() {
            return;
        }
        // Nahe Bereiche verschmelzen, damit es wenige bleiben
        let size = |r: &Rect| r.w() * r.h();
        let mut r = r;
        while let Some(i) = out.iter().position(|o| size(&o.join(&r)) <= (size(o) + size(&r)) * 1.3) {
            r = r.join(&out.swap_remove(i));
        }
        out.push(r);
        if out.len() > 8 {
            let all = out.drain(..).reduce(|a, b| a.join(&b));
            out.extend(all);
        }
    };
    if d.0 != 0.0 {
        add(if d.0 > 0.0 { Rect { x1: view.x0 + d.0, ..*view } } else { Rect { x0: view.x1 + d.0, ..*view } });
    }
    if d.1 != 0.0 {
        add(if d.1 > 0.0 { Rect { y1: view.y0 + d.1, ..*view } } else { Rect { y0: view.y1 + d.1, ..*view } });
    }
    let same = |a: &Cmd, b: &Cmd| a.same(b, d, view) && !a.uses(new);
    let (mut from, mut tail) = (0, 0);
    if old.len() != cmds.len() {
        let n = old.len().min(cmds.len());
        while from < n && same(&cmds[from], &old[from]) {
            from += 1;
        }
        while tail < n - from && same(&cmds[cmds.len() - 1 - tail], &old[old.len() - 1 - tail]) {
            tail += 1;
        }
        old[from..old.len() - tail].iter().for_each(|c| add(c.extent().shift(d.0, d.1)));
        cmds[from..cmds.len() - tail].iter().for_each(|c| add(c.extent()));
        // Eine Ebene, die nur zum Teil betroffen ist, ändert womöglich alles in ihr.
        let part = |l: &[Cmd]| l.iter().any(|c| matches!(c.draw, Draw::Push | Draw::Pop(..)));
        if part(&old[from..old.len() - tail]) || part(&cmds[from..cmds.len() - tail]) {
            add(*view);
        }
        return out;
    }
    let mut group: Vec<usize> = Vec::new();
    for (i, (a, b)) in cmds.iter().zip(old).enumerate() {
        match a.draw {
            Draw::Push => group.push(i),
            Draw::Pop(..) => {
                let start = group.pop().unwrap_or(0);
                if !same(a, b) {
                    for k in start..=i {
                        add(cmds[k].extent());
                        add(old[k].extent().shift(d.0, d.1));
                    }
                }
                continue;
            }
            _ => {}
        }
        if !same(a, b) {
            if matches!(a.draw, Draw::Push) || matches!(b.draw, Draw::Push | Draw::Pop(..)) {
                add(*view);
                return out;
            }
            add(a.extent());
            add(b.extent().shift(d.0, d.1));
        }
    }
    out
}

impl Painter<'_> {
    /// Zeichnet, was in `area` liegt.
    pub fn paint(&self, cmds: &[Cmd], out: &mut Pixmap, area: &Rect) {
        let area = area.cut(&out.area());
        let mut below: Vec<(Pixmap, Rect)> = Vec::new();
        let mut clips: HashMap<*const Bound, Clip> = HashMap::new();
        for c in cmds {
            let clip = clips.entry(Rc::as_ptr(&c.bound)).or_insert_with(|| {
                let rect = c.bound.rect.cut(&area);
                let round = c.bound.round.iter().map(|(r, k, m)| Rc::new(Mask::fill(&Path::rounded(r, k).apply(m), &rect, false)));
                let shape = c.bound.shape.iter().map(|(p, odd, m)| Rc::new(Mask::fill(&p.apply(m), &rect, *odd)));
                Clip { rect, masks: round.chain(shape).collect() }
            });
            let clip = &*clip;
            match &c.draw {
                Draw::Push => {
                    let layer = Pixmap::new(out.width, out.height);
                    below.push((std::mem::replace(out, layer), Rect::default()));
                    continue;
                }
                Draw::Pop(o, w, h) => {
                    if let Some((b, used)) = below.pop() {
                        let mut layer = std::mem::replace(out, b);
                        if let Some(s) = c.style.mask.as_ref().filter(|_| c.style.is_masked() && !used.is_empty()) {
                            self.mask(&mut layer, &c.m, s, *w, *h, &used);
                        }
                        out.cover(&layer, *o, &Rect { x0: used.x0.floor(), y0: used.y0.floor(), x1: used.x1.ceil(), y1: used.y1.ceil() });
                        if let Some(b) = below.last_mut() {
                            b.1 = if b.1.is_empty() { used } else { b.1.join(&used) };
                        }
                    }
                    continue;
                }
                _ => {}
            }
            if clip.rect.is_empty() || !c.style.visible {
                continue;
            }
            if let Some(b) = below.last_mut() {
                let r = c.extent().cut(&area);
                if r.is_empty() {
                    continue;
                }
                b.1 = if b.1.is_empty() { r } else { b.1.join(&r) };
            }
            match &c.draw {
                Draw::Bar { rect } => out.fill_path(&Path::rounded(rect, &[rect.w() / 2.0; 4]), clip, Color(120, 120, 130, 150)),
                Draw::Box { w, h, border, padding, what, canvas } => self.boxed(out, c, clip, *w, *h, border, padding, what.as_ref(), *canvas),
                Draw::Text { w, h, glyphs, base, back, .. } => {
                    if c.m.rect(&Rect::new(0.0, 0.0, *w, *h)).grow(60.0).cut(&clip.rect).is_empty() {
                        continue;
                    }
                    self.text(out, c, clip, *w, glyphs, *base, back.as_deref());
                }
                _ => {}
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn boxed(&self, out: &mut Pixmap, c: &Cmd, clip: &Clip, w: f32, h: f32, border: &[f32; 4], padding: &[f32; 4], what: Option<&What>, canvas: bool) {
        let s = &c.style;
        let far = s.shadow.iter().map(|x| x.blur * 2.0 + x.spread.abs() + x.x.abs().max(x.y.abs())).fold(s.outline.0 + s.outline.3.max(0.0), f32::max);
        if w <= 0.0 && h <= 0.0 || c.m.rect(&Rect::new(0.0, 0.0, w, h).grow(far)).cut(&clip.rect).is_empty() {
            return;
        }
        let full = Rect::new(0.0, 0.0, w, h);
        let round = radii(s, w, h);
        let plain = round.is_none() && c.m.0[1] == 0.0 && c.m.0[2] == 0.0;
        for x in s.shadow.iter().rev().filter(|x| !x.inset && !canvas) {
            self.shadow(out, c, clip, &full, &round, x);
        }
        if canvas && s.dark && s.background.3 < 255 {
            out.fill_rect(&c.m.rect(&full), clip, Color(18, 18, 18, 255));
        }
        // `body` hat die ganze Seite schon gefüllt; doppelt malen schadet nicht, solange die Farbe deckt.
        if s.background.3 > 0 {
            if plain {
                out.fill_rect(&c.m.rect(&full), clip, s.background);
            } else {
                out.fill_path(&Path::rounded(&full, &round).apply(&c.m), clip, s.background);
            }
        }
        if !s.images.is_empty() && !s.bg_text {
            let area = Rect { x0: border[3], y0: border[0], x1: w - border[1], y1: h - border[2] };
            let mask = Mask::fill(&Path::rounded(&full, &round).apply(&c.m), &clip.rect, false);
            for i in (0..s.images.len()).rev() {
                self.background(out, &c.m, clip, s, i, &area, &mask);
            }
        }
        for x in s.shadow.iter().rev().filter(|x| x.inset) {
            let color = x.color.unwrap_or(s.color);
            let shape = Mask::fill(&Path::rounded(&full, &round).apply(&c.m), &clip.rect, false);
            let hole = full.shift(x.x, x.y).grow(-x.spread);
            let ring = Path::rect(&full.grow(x.blur * 3.0 + 60.0)).and(Path::rounded(&hole, &round).reversed());
            let area = c.m.rect(&full).grow(x.blur * 2.0 * c.m.zoom() + 2.0);
            let mut m = Mask::fill(&ring.apply(&c.m), &area, false);
            if x.blur > 0.0 {
                m = m.blur(x.blur * c.m.zoom() / 2.0);
            }
            let limited = Clip { rect: clip.rect, masks: clip.masks.iter().cloned().chain([Rc::new(shape)]).collect() };
            out.fill(&m, &limited, color);
        }
        self.border(out, c, clip, &full, &round, border);
        if s.outline.1 != Line::None && s.outline.0 > 0.0 {
            let (a, b) = (full.grow(s.outline.3 + s.outline.0), full.grow(s.outline.3));
            let grown = |by: f32| round.grow(|_| (by, by));
            let ring = Path::rounded(&a, &grown(s.outline.3 + s.outline.0)).and(Path::rounded(&b, &grown(s.outline.3)).reversed());
            out.fill_path(&ring.apply(&c.m), clip, s.outline.2.unwrap_or(s.color));
        }
        let inner = Rect { x0: border[3] + padding[3], y0: border[0] + padding[0], x1: w - border[1] - padding[1], y1: h - border[2] - padding[2] };
        match what {
            Some(What::Image(url)) => {
                let Some(img) = (self.image)(url) else { return };
                let (iw, ih) = (img.width as f32, img.height as f32);
                let (dw, dh) = match s.fit {
                    Fit::Fill => (inner.w(), inner.h()),
                    Fit::None => (iw, ih),
                    f => {
                        let (a, b) = (inner.w() / iw, inner.h() / ih);
                        let k = match f {
                            Fit::Cover => a.max(b),
                            Fit::ScaleDown => a.min(b).min(1.0),
                            _ => a.min(b),
                        };
                        (iw * k, ih * k)
                    }
                };
                let at = Rect::new(inner.x0 + s.object_position.0.resolve(inner.w() - dw), inner.y0 + s.object_position.1.resolve(inner.h() - dh), dw, dh);
                let small = inside(&round, &std::array::from_fn(|i| border[i] + padding[i]));
                self.picture(out, &c.m, clip, &img, &at, &Path::rounded(&inner.cut(&at), &small));
            }
            Some(What::Svg(id, inks)) => {
                let k = c.m.zoom();
                let (pw, ph) = ((inner.w() * k).round().clamp(0.0, 4096.0) as usize, (inner.h() * k).round().clamp(0.0, 4096.0) as usize);
                if pw == 0 || ph == 0 {
                    return;
                }
                let color = s.color;
                let key = (*id, pw, ph, color, self.print(*id, s, inks));
                let found = self.cache.svgs.borrow().get(&key).cloned();
                let img = found.unwrap_or_else(|| {
                    let p = Rc::new(self.inline_svg(*id, pw, ph, s, inks));
                    self.cache.svgs.borrow_mut().insert(key, p.clone());
                    p
                });
                self.picture(out, &c.m, clip, &img, &inner, &Path::rect(&inner));
            }
            Some(What::Check { round: r, on }) => {
                let shape = if *r { [w / 2.0; 4] } else { [2.5; 4] };
                let (fill, edge) = if *on { (Color(47, 110, 235, 255), Color(47, 110, 235, 255)) } else { (Color::WHITE, Color(118, 118, 118, 255)) };
                out.fill_path(&Path::rounded(&full, &shape).apply(&c.m), clip, edge);
                out.fill_path(&Path::rounded(&full.grow(-1.0), &shape.map(|r| r - 1.0)).apply(&c.m), clip, fill);
                if *on && *r {
                    out.fill_path(&Path::rounded(&full.grow(-w * 0.3), &[w; 4]).apply(&c.m), clip, Color::WHITE);
                } else if *on {
                    let tick = Path::of(vec![vec![(w * 0.22, h * 0.52), (w * 0.42, h * 0.72), (w * 0.78, h * 0.28)]]);
                    out.fill_path(&tick.stroke(w * 0.13, true).apply(&c.m), clip, Color::WHITE);
                }
            }
            Some(What::Range(at)) => {
                let (y, k) = (h / 2.0, 7.0);
                let x = k + (w - 2.0 * k) * at;
                out.fill_path(&Path::rounded(&Rect::new(0.0, y - 2.0, w, 4.0), &[2.0; 4]).apply(&c.m), clip, Color(200, 200, 205, 255));
                out.fill_path(&Path::rounded(&Rect::new(0.0, y - 2.0, x, 4.0), &[2.0; 4]).apply(&c.m), clip, Color(47, 110, 235, 255));
                out.fill_path(&Path::rounded(&Rect::new(x - k, y - k, 2.0 * k, 2.0 * k), &[k; 4]).apply(&c.m), clip, Color(47, 110, 235, 255));
            }
            _ => {}
        }
        // Der kleine Pfeil an Auswahlfeldern
        if c.node.is_some_and(|n| self.dom.tag(n) == "select" && what.is_none()) && matches!(s.display, Display::Flex | Display::InlineFlex) && w > 24.0 && s.images.is_empty() {
            let (x, y) = (w - 14.0, h / 2.0);
            let p = Path::of(vec![vec![(x - 3.5, y - 2.0), (x, y + 2.0), (x + 3.5, y - 2.0)]]);
            out.fill_path(&p.stroke(1.5, true).apply(&c.m), clip, s.color);
        }
    }

    /// Fingerabdruck eines SVG im Dokument, um Änderungen darin zu bemerken
    fn print(&self, id: Id, s: &Style, inks: &[(Id, String)]) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::hash::DefaultHasher::new();
        (&s.fill, &s.stroke, inks).hash(&mut h);
        for n in std::iter::once(id).chain(self.dom.descendants(id)) {
            if let crate::dom::Kind::Element { tag, attrs, .. } = &self.dom.node(n).kind {
                tag.hash(&mut h);
                attrs.iter().for_each(|a| (&a.0, &a.1).hash(&mut h));
            }
        }
        h.finish()
    }

    /// Fingerabdrücke aller sichtbaren SVGs
    pub fn prints(&self, cmds: &[Cmd]) -> HashMap<Id, u64> {
        cmds.iter().filter_map(|c| match &c.draw { Draw::Box { what: Some(What::Svg(id, inks)), .. } => Some((*id, self.print(*id, &c.style, inks))), _ => None }).collect()
    }

    /// SVG im Dokument: Farben aus den Regeln der Seite gelten auch hier.
    fn inline_svg(&self, id: Id, w: usize, h: usize, s: &Style, inks: &[(Id, String)]) -> Pixmap {
        let mut own = Dom::default();
        let copy = own.create(self.dom.node(id).kind.clone());
        own.append(crate::dom::ROOT, copy);
        own.adopt(self.dom, id, copy);
        if !inks.is_empty() {
            let pairs: HashMap<Id, Id> = self.dom.descendants(id).zip(own.descendants(copy)).collect();
            for (n, t) in inks {
                let Some(&to) = pairs.get(n) else { continue };
                let all = format!("{};{t}", own.attr(to, "style").unwrap_or(""));
                own.set_attr(to, "style", &all);
            }
        }
        for (n, v) in [("fill", &s.fill), ("stroke", &s.stroke)] {
            if let Some(v) = v {
                own.set_attr(copy, n, v);
            }
        }
        // Verweise auf Symbole anderswo im Dokument mitnehmen
        let uses: Vec<String> = own.descendants(copy).filter(|n| own.tag(*n) == "use").filter_map(|n| own.attr(n, "href").or(own.attr(n, "xlink:href")).and_then(|h| h.strip_prefix('#')).map(str::to_string)).collect();
        for u in uses {
            if let (None, Some(from)) = (own.by_id(&u), self.dom.by_id(&u)) {
                let n = own.create(self.dom.node(from).kind.clone());
                own.append(crate::dom::ROOT, n);
                own.adopt(self.dom, from, n);
            }
        }
        svg::render(&own, copy, w, h, s.color)
    }

    fn shadow(&self, out: &mut Pixmap, c: &Cmd, clip: &Clip, full: &Rect, round: &Round, x: &Shadow) {
        let color = x.color.unwrap_or(c.style.color);
        if color.3 == 0 {
            return;
        }
        let r = full.grow(x.spread);
        if r.is_empty() {
            return;
        }
        let k = round.grow(|_| (x.spread, x.spread));
        let moved = c.m.then(&Matrix::shift(x.x, x.y));
        let zoom = c.m.zoom();
        // Unter dem Kasten selbst ist kein Schatten; das zählt bei durchsichtigen Kästen.
        let see_through = c.style.background.3 < 255;
        let inside = if see_through { Some(Mask::fill(&Path::rounded(full, round).apply(&c.m), &clip.rect, false)) } else { None };
        let origin = moved.at(r.x0, r.y0);
        let straight = c.m.0[1] == 0.0 && c.m.0[2] == 0.0;
        let mask = if x.blur > 0.0 && straight && r.w() * zoom < 3000.0 && r.h() * zoom < 3000.0 {
            let key = ((r.w() * zoom).to_bits(), (r.h() * zoom).to_bits(), [k.x, k.y].map(|k| k.map(|k| (k * zoom).to_bits())), (x.blur * zoom).to_bits());
            let found = self.cache.shadows.borrow().get(&key).cloned();
            let m = found.unwrap_or_else(|| {
                let p = Path::rounded(&Rect::new(0.0, 0.0, r.w() * zoom, r.h() * zoom), &Round { x: k.x.map(|k| k * zoom), y: k.y.map(|k| k * zoom) });
                let m = Rc::new(Mask::fill(&p, &Rect::new(0.0, 0.0, 4000.0, 4000.0), false).blur(x.blur * zoom / 2.0));
                let mut all = self.cache.shadows.borrow_mut();
                if all.len() > 200 {
                    all.clear();
                }
                all.insert(key, m.clone());
                m
            });
            Mask { x: m.x + origin.0.round() as i32, y: m.y + origin.1.round() as i32, ..(*m).clone() }
        } else {
            let far = clip.rect.grow(x.blur * 3.0 * zoom + 2.0);
            let m = Mask::fill(&Path::rounded(&r, &k).apply(&moved), &far, false);
            if x.blur > 0.0 { m.blur(x.blur * zoom / 2.0) } else { m }
        };
        let p = premultiply(color);
        out.paint(&mask, clip, |x, y| {
            let hide = inside.as_ref().map_or(0, |m| u32::from(m.at(x, y)));
            if hide == 0 { p } else { p.map(|v| (u32::from(v) * (255 - hide) / 255) as u8) }
        });
    }

    fn border(&self, out: &mut Pixmap, c: &Cmd, clip: &Clip, full: &Rect, round: &Round, b: &[f32; 4]) {
        let s = &c.style;
        if b.iter().all(|b| *b <= 0.0) {
            return;
        }
        let color = |i: usize| s.border_color[i].unwrap_or(s.color);
        let inner = Rect { x0: b[3], y0: b[0], x1: full.x1 - b[1], y1: full.y1 - b[2] };
        let same = (1..4).all(|i| color(i) == color(0) && s.border_style[i] == s.border_style[0] || b[i] == 0.0) && b[0] > 0.0;
        let solid = |l: Line| matches!(l, Line::Solid | Line::Double);
        let rounded = !round.is_none();
        if same && solid(s.border_style[0]) && (rounded || c.m.0[1] != 0.0) {
            let ring = Path::rounded(full, round).and(Path::rounded(&inner, &inside(round, b)).reversed());
            return out.fill_path(&ring.apply(&c.m), clip, color(0));
        }
        // Einzelne Seiten treffen sich schräg in den Ecken.
        let o = full;
        // Bei runden Ecken reichen die Seiten bis zur Mitte, denn der Ring ist dort breiter als die gerade Kante.
        let t = if rounded { (full.w() / (b[1] + b[3]).max(0.01)).min(full.h() / (b[0] + b[2]).max(0.01)).max(1.0) } else { 1.0 };
        let i = &Rect { x0: b[3] * t, y0: b[0] * t, x1: full.x1 - b[1] * t, y1: full.y1 - b[2] * t };
        let sides = [
            [(o.x0, o.y0), (o.x1, o.y0), (i.x1, i.y0), (i.x0, i.y0)],
            [(o.x1, o.y0), (o.x1, o.y1), (i.x1, i.y1), (i.x1, i.y0)],
            [(o.x1, o.y1), (o.x0, o.y1), (i.x0, i.y1), (i.x1, i.y1)],
            [(o.x0, o.y1), (o.x0, o.y0), (i.x0, i.y0), (i.x0, i.y1)],
        ];
        let ring = || Path::rounded(full, round).and(Path::rounded(&inner, &inside(round, b)).reversed());
        let within = rounded.then(|| Rc::new(Mask::fill(&ring().apply(&c.m), &clip.rect, false)));
        let clip = &Clip { rect: clip.rect, masks: clip.masks.iter().cloned().chain(within).collect() };
        for (n, q) in sides.iter().enumerate().filter(|(n, _)| b[*n] > 0.0 && color(*n).3 > 0) {
            let flat = n % 2 == 0;
            if !solid(s.border_style[n]) {
                let len = if flat { full.w() } else { full.h() };
                let dot = s.border_style[n] == Line::Dotted;
                let step = b[n] * if dot { 2.0 } else { 5.0 };
                let count = (len / step).round().max(1.0);
                for i in 0..count as usize {
                    let (a, l) = (i as f32 * len / count, b[n] * if dot { 1.0 } else { 3.0 });
                    let r = match n {
                        0 => Rect::new(a, 0.0, l, b[0]),
                        1 => Rect::new(full.x1 - b[1], a, b[1], l),
                        2 => Rect::new(a, full.y1 - b[2], l, b[2]),
                        _ => Rect::new(0.0, a, b[3], l),
                    };
                    let k = if dot { [b[n] / 2.0; 4] } else { [0.0; 4] };
                    out.fill_path(&Path::rounded(&r, &k).apply(&c.m), clip, color(n));
                }
                continue;
            }
            let neighbours = b[(n + 1) % 4] > 0.0 && color((n + 1) % 4) != color(n) || b[(n + 3) % 4] > 0.0 && color((n + 3) % 4) != color(n);
            if !neighbours && !rounded && c.m.0[1] == 0.0 {
                let r = [Rect::new(0.0, 0.0, full.x1, b[0]), Rect { x0: inner.x1, y0: 0.0, x1: full.x1, y1: full.y1 }, Rect { x0: 0.0, y0: inner.y1, x1: full.x1, y1: full.y1 }, Rect::new(0.0, 0.0, b[3], full.y1)][n];
                // Feine Linien sind immer mindestens einen Bildpunkt breit.
                let mut r = c.m.rect(&r);
                if flat && r.h() < 1.0 {
                    r.y1 = r.y0.round() + 1.0;
                } else if !flat && r.w() < 1.0 {
                    r.x1 = r.x0.round() + 1.0;
                }
                out.fill_rect(&r, clip, color(n));
            } else {
                out.fill_path(&Path::of(vec![q.to_vec()]).apply(&c.m), clip, color(n));
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn background(&self, out: &mut Pixmap, m: &Matrix, clip: &Clip, s: &Style, i: usize, area: &Rect, mask: &Mask) {
        let pick = |n: usize| if n == 0 { 0 } else { i % n };
        let (aw, ah) = (area.w(), area.h());
        if aw <= 0.0 || ah <= 0.0 {
            return;
        }
        let img = if let Image::Url(u) = &s.images[i] {
            match (self.image)(u) {
                Some(p) => Some(p),
                None => return,
            }
        } else {
            None
        };
        let natural = img.as_ref().map(|p| (p.width as f32, p.height as f32));
        let size = s.bg_size.get(pick(s.bg_size.len())).unwrap_or(&BgSize::Auto);
        let (w, h) = match (size, natural) {
            (BgSize::Auto, n) => n.unwrap_or((aw, ah)),
            (BgSize::Cover | BgSize::Contain, None) => (aw, ah),
            (BgSize::Cover, Some((w, h))) => {
                let k = (aw / w).max(ah / h);
                (w * k, h * k)
            }
            (BgSize::Contain, Some((w, h))) => {
                let k = (aw / w).min(ah / h);
                (w * k, h * k)
            }
            (BgSize::Of(x, y), n) => {
                let (w, h) = (x.get(Some(aw)), y.get(Some(ah)));
                match (w, h, n) {
                    (Some(w), Some(h), _) => (w, h),
                    (Some(w), None, Some(n)) => (w, w * n.1 / n.0),
                    (None, Some(h), Some(n)) => (h * n.0 / n.1, h),
                    (None, None, Some(n)) => n,
                    (w, h, None) => (w.unwrap_or(aw), h.unwrap_or(ah)),
                }
            }
        };
        if w < 0.5 || h < 0.5 {
            return;
        }
        let pos = s.bg_position.get(pick(s.bg_position.len())).cloned().unwrap_or((Len::ZERO, Len::ZERO));
        let (x, y) = (area.x0 + pos.0.resolve(aw - w), area.y0 + pos.1.resolve(ah - h));
        let (rx, ry) = s.bg_repeat.get(pick(s.bg_repeat.len())).copied().unwrap_or((true, true));
        let Some(inv) = m.invert() else { return };
        // Lage innerhalb der Kachel, oder nichts daneben
        let tile = move |px: f32, py: f32| -> Option<(f32, f32)> {
            let (lx, ly) = inv.at(px, py);
            let (u, v) = (lx - x, ly - y);
            let u = if rx { u.rem_euclid(w) } else { u };
            let v = if ry { v.rem_euclid(h) } else { v };
            (u >= 0.0 && v >= 0.0 && u < w && v < h).then_some((u, v))
        };
        if let Some(img) = img {
            let k = m.zoom();
            let scaled = self.scaled(&img, (w * k).round().max(1.0) as usize, (h * k).round().max(1.0) as usize);
            let (sx, sy) = (scaled.width as f32 / w, scaled.height as f32 / h);
            return out.paint(mask, clip, |px, py| tile(px as f32 + 0.5, py as f32 + 0.5).map_or([0; 4], |(u, v)| scaled.sample(u * sx, v * sy)));
        }
        let Some((table, at)) = gradient(&s.images[i], w, h) else { return };
        out.paint(mask, clip, |px, py| tile(px as f32 + 0.5, py as f32 + 0.5).map_or([0; 4], |(u, v)| table[(at(u, v).clamp(0.0, 1.0) * 1023.0) as usize]));
    }

    /// Lässt von einer Ebene nur stehen, was die Maske deckt.
    fn mask(&self, layer: &mut Pixmap, m: &Matrix, s: &Style, w: f32, h: f32, used: &Rect) {
        let r = Rect { x0: used.x0.floor(), y0: used.y0.floor(), x1: used.x1.ceil(), y1: used.y1.ceil() }.cut(&layer.area());
        let mut cover = Pixmap::new(r.w() as usize, r.h() as usize);
        let area = Rect::new(0.0, 0.0, w, h);
        let m = Matrix::shift(-r.x0, -r.y0).then(m);
        let clip = cover.clip();
        let shape = Mask::fill(&Path::rect(&area).apply(&m), &clip.rect, false);
        (0..s.images.len()).rev().for_each(|i| self.background(&mut cover, &m, &clip, s, i, &area, &shape));
        for (y, row) in cover.data.chunks(cover.width.max(1)).enumerate() {
            let at = (y + r.y0 as usize) * layer.width + r.x0 as usize;
            for (p, c) in layer.data[at..at + row.len()].iter_mut().zip(row) {
                if c[3] < 255 {
                    *p = p.map(|v| (u32::from(v) * u32::from(c[3]) / 255) as u8);
                }
            }
        }
    }

    fn scaled(&self, img: &Rc<Pixmap>, w: usize, h: usize) -> Rc<Pixmap> {
        // Nur Verkleinern lohnt sich vorab; vergrößert wird beim Zeichnen.
        if w >= img.width && h >= img.height || w == 0 || h == 0 {
            return img.clone();
        }
        let key = (Rc::as_ptr(img) as usize, w, h);
        if let Some(p) = self.cache.images.borrow().get(&key) {
            return p.1.clone();
        }
        let p = Rc::new(img.shrink(w.min(img.width), h.min(img.height)));
        let mut all = self.cache.images.borrow_mut();
        if all.len() > 400 {
            all.clear();
        }
        all.insert(key, (img.clone(), p.clone()));
        p
    }

    /// Ein Bild in ein Rechteck, abgeschnitten an `shape`.
    fn picture(&self, out: &mut Pixmap, m: &Matrix, clip: &Clip, img: &Rc<Pixmap>, at: &Rect, shape: &Path) {
        if at.is_empty() || img.width == 0 || img.height == 0 {
            return;
        }
        let k = m.zoom();
        let img = self.scaled(img, (at.w() * k).round().max(1.0) as usize, (at.h() * k).round().max(1.0) as usize);
        let Some(inv) = m.invert() else { return };
        let (sx, sy) = (img.width as f32 / at.w(), img.height as f32 / at.h());
        let mut mask = Mask::fill(&shape.apply(m), &clip.rect, false);
        // Bei passender Größe Bildpunkt auf Bildpunkt, das bleibt gestochen scharf.
        let to = m.rect(at);
        if m.0[1] == 0.0 && m.0[2] == 0.0 && m.0[0] > 0.0 && m.0[3] > 0.0 && (to.w().round() as usize, to.h().round() as usize) == (img.width, img.height) {
            let (x, y) = (to.x0.round() as i32, to.y0.round() as i32);
            if shape.lines.first().is_some_and(|l| l.len() == 4) {
                let r = Rect::new(x as f32, y as f32, img.width as f32, img.height as f32).cut(&{
                    let b = m.rect(&shape.bounds());
                    Rect { x0: b.x0.round(), y0: b.y0.round(), x1: b.x1.round(), y1: b.y1.round() }
                });
                mask = Mask::fill(&Path::rect(&r), &clip.rect, false);
            }
            return out.paint(&mask, clip, |px, py| {
                let (u, v) = ((px - x).clamp(0, img.width as i32 - 1), (py - y).clamp(0, img.height as i32 - 1));
                img.data[v as usize * img.width + u as usize]
            });
        }
        out.paint(&mask, clip, |px, py| {
            let (lx, ly) = inv.at(px as f32 + 0.5, py as f32 + 0.5);
            img.sample((lx - at.x0) * sx, (ly - at.y0) * sy)
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn text(&self, out: &mut Pixmap, c: &Cmd, clip: &Clip, w: f32, glyphs: &[Glyph], base: f32, back: Option<&(Rc<Style>, Matrix, f32, f32)>) {
        let s = &c.style;
        for x in s.text_shadow.iter().rev() {
            let m = c.m.then(&Matrix::shift(x.x, x.y));
            self.glyphs(out, &m, clip, glyphs, base, s.font_size, x.blur, &|out, mask| out.fill(mask, clip, x.color.unwrap_or(s.color)));
        }
        if let Some((bs, bm, bw, bh)) = back.filter(|_| s.color.3 < 255) {
            // Verlauf nur in den Buchstaben
            self.glyphs(out, &c.m, clip, glyphs, base, s.font_size, 0.0, &|out, mask| {
                for i in (0..bs.images.len()).rev() {
                    self.background(out, bm, clip, bs, i, &Rect::new(0.0, 0.0, *bw, *bh), mask);
                }
            });
        }
        if s.color.3 > 0 {
            self.glyphs(out, &c.m, clip, glyphs, base, s.font_size, 0.0, &|out, mask| out.fill(mask, clip, s.color));
        }
        if s.underline || s.strike {
            let color = s.decoration_color.unwrap_or(s.color);
            let thick = (s.font_size / 15.0).max(1.0);
            for y in [s.underline.then_some(base + s.font_size * 0.11), s.strike.then_some(base - s.font_size * 0.28)].into_iter().flatten() {
                let r = c.m.rect(&Rect::new(0.0, y, w, thick));
                let y0 = r.y0.round();
                out.fill_rect(&Rect { y0, y1: y0 + r.h().round().max(1.0), ..r }, clip, color);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn glyphs(&self, out: &mut Pixmap, m: &Matrix, clip: &Clip, glyphs: &[Glyph], base: f32, size: f32, blur: f32, ink: &dyn Fn(&mut Pixmap, &Mask)) {
        let k = m.0[0];
        let straight = m.0[1] == 0.0 && m.0[2] == 0.0 && m.0[0] == m.0[3] && k > 0.0;
        for g in glyphs {
            let (x, y) = m.at(g.x, base);
            if straight && size * k < 300.0 {
                if x > clip.rect.x1 + size * k || x < clip.rect.x0 - size * k * 2.0 {
                    continue;
                }
                let mask = self.fonts.mask(g, size * k, x);
                if mask.data.is_empty() {
                    continue;
                }
                let at = Mask { x: mask.x + x.floor() as i32, y: mask.y + y.round() as i32, ..Mask::default() };
                let area = Rect::new(at.x as f32, at.y as f32, mask.width as f32, mask.height as f32);
                if blur == 0.0 && area.cut(&clip.rect).is_empty() {
                    continue;
                }
                let full = Mask { x: at.x, y: at.y, width: mask.width, height: mask.height, data: mask.data.clone() };
                ink(out, &if blur > 0.0 { full.blur(blur * k / 2.0) } else { full });
            } else {
                let p = outline(g, size).apply(&m.then(&Matrix::shift(g.x, base)));
                ink(out, &Mask::fill(&p, &clip.rect, false));
            }
        }
    }
}

type Along = Box<dyn Fn(f32, f32) -> f32>;

/// Farbtabelle und Lage entlang eines Verlaufs.
fn gradient(i: &Image, w: f32, h: f32) -> Option<(Vec<[u8; 4]>, Along)> {
    let (stops, len, at): (_, f32, Along) = match i {
        Image::Linear { angle, stops, repeat } => {
            let (s, c) = angle.to_radians().sin_cos();
            let len = (w * s).abs() + (h * c).abs();
            let (cx, cy) = (w / 2.0, h / 2.0);
            let last = stops.last().and_then(|s| s.1.as_ref()).map_or(1.0, |l| l.resolve(len) / len.max(1e-3));
            let repeat = *repeat;
            (stops, len, Box::new(move |x, y| {
                let t = ((x - cx) * s - (y - cy) * c) / len.max(1e-3) + 0.5;
                if repeat && last > 0.0 { t.rem_euclid(last) } else { t }
            }))
        }
        Image::Radial { at, circle, stops } => {
            let (cx, cy) = (at.0.resolve(w), at.1.resolve(h));
            let (dx, dy) = (cx.max(w - cx), cy.max(h - cy));
            // Bis zur entferntesten Ecke
            let (rx, ry) = if *circle { (dx.hypot(dy), dx.hypot(dy)) } else { (dx * std::f32::consts::SQRT_2, dy * std::f32::consts::SQRT_2) };
            (stops, rx, Box::new(move |x, y| ((x - cx) / rx.max(1e-3)).hypot((y - cy) / ry.max(1e-3))))
        }
        Image::Conic { from, at, stops } => {
            let (cx, cy, from) = (at.0.resolve(w), at.1.resolve(h), from.to_radians());
            (stops, 1.0, Box::new(move |x, y| ((x - cx).atan2(cy - y) - from).rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU))
        }
        Image::Url(_) => return None,
    };
    // Fehlende Lagen gleichmäßig verteilen
    let n = stops.len();
    let mut pos: Vec<Option<f32>> = stops.iter().map(|s| s.1.as_ref().map(|l| l.resolve(len) / len.max(1e-3))).collect();
    if pos[0].is_none() {
        pos[0] = Some(0.0);
    }
    if pos[n - 1].is_none() {
        pos[n - 1] = Some(1.0);
    }
    let mut full: Vec<(f32, Color)> = Vec::with_capacity(n);
    for i in 0..n {
        let p = pos[i].unwrap_or_else(|| {
            let next = (i..n).find(|j| pos[*j].is_some()).unwrap_or(n - 1);
            let from = full.last().map_or(0.0, |f| f.0);
            from + (pos[next].unwrap_or(1.0) - from) / (next + 1 - i) as f32
        });
        full.push((p.max(full.last().map_or(f32::MIN, |f| f.0)), stops[i].0));
    }
    let table = (0..1024).map(|i| premultiply(fade(svg::at(&full, i as f32 / 1023.0), 1.0))).collect();
    Some((table, at))
}
