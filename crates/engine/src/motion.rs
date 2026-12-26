//! Bewegung: Übergänge und Animationen. Merkt sich je Element, was gerade läuft, und mischt die Werte dazwischen.

use crate::css::{split, unquote, words, Decl, Env};
use crate::dom::Id;
use crate::layout::Frag;
use crate::raster::Matrix;
use crate::style::{Display, LineHeight, Move, Shadow, Style, Styler};
use crate::value::{number, time, Color, Len};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

// ---------- Zeitverlauf ----------

#[derive(Clone, Debug, PartialEq)]
pub enum Ease {
    Curve(f32, f32, f32, f32),
    /// Anzahl der Stufen und wann gesprungen wird: am Ende, am Anfang, an keinem, an beiden Enden
    Steps(u32, u8),
    /// `linear(…)`: Stützstellen
    Points(Vec<(f32, f32)>),
}

impl Ease {
    pub const EASE: Ease = Ease::Curve(0.25, 0.1, 0.25, 1.0);

    pub fn parse(s: &str) -> Option<Ease> {
        let s = s.trim().to_ascii_lowercase();
        Some(match s.as_str() {
            "ease" => Ease::EASE,
            "linear" => Ease::Curve(0.0, 0.0, 1.0, 1.0),
            "ease-in" => Ease::Curve(0.42, 0.0, 1.0, 1.0),
            "ease-out" => Ease::Curve(0.0, 0.0, 0.58, 1.0),
            "ease-in-out" => Ease::Curve(0.42, 0.0, 0.58, 1.0),
            "step-start" => Ease::Steps(1, 1),
            "step-end" => Ease::Steps(1, 0),
            _ => {
                let (name, rest) = s.split_once('(')?;
                let inner = rest.strip_suffix(')')?;
                let list = split(inner, b',');
                match name {
                    "cubic-bezier" => {
                        let n: Vec<f32> = list.iter().filter_map(|n| number(n.trim())).collect();
                        if n.len() != 4 {
                            return None;
                        }
                        Ease::Curve(n[0].clamp(0.0, 1.0), n[1], n[2].clamp(0.0, 1.0), n[3])
                    }
                    "steps" => {
                        let at = match list.get(1).map_or("", |s| s.trim()) {
                            "start" | "jump-start" => 1,
                            "jump-none" => 2,
                            "jump-both" => 3,
                            _ => 0,
                        };
                        Ease::Steps(list.first()?.trim().parse().ok().filter(|n| *n > 0)?, at)
                    }
                    "linear" => {
                        let mut p: Vec<(Option<f32>, f32)> = Vec::new();
                        for l in &list {
                            let w = words(l);
                            let v = w.iter().find(|w| !w.ends_with('%')).and_then(|w| number(w))?;
                            let mut at = w.iter().filter_map(|w| w.strip_suffix('%')).filter_map(|n| n.parse::<f32>().ok().map(|n| n / 100.0)).peekable();
                            if at.peek().is_none() {
                                p.push((None, v));
                            }
                            p.extend(at.map(|a| (Some(a), v)));
                        }
                        let n = p.len();
                        if n < 2 {
                            return None;
                        }
                        p[0].0 = p[0].0.or(Some(0.0));
                        p[n - 1].0 = p[n - 1].0.or(Some(1.0));
                        let mut out = Vec::with_capacity(n);
                        for i in 0..n {
                            let at = p[i].0.unwrap_or_else(|| {
                                // Ohne Angabe gleichmäßig zwischen den bekannten Nachbarn
                                let a = (0..i).rev().find(|j| p[*j].0.is_some()).unwrap_or(0);
                                let b = (i..n).find(|j| p[*j].0.is_some()).unwrap_or(n - 1);
                                let (x, y) = (p[a].0.unwrap_or(0.0), p[b].0.unwrap_or(1.0));
                                x + (y - x) * (i - a) as f32 / (b - a) as f32
                            });
                            out.push((at, p[i].1));
                        }
                        Ease::Points(out)
                    }
                    _ => return None,
                }
            }
        })
    }

    pub fn at(&self, t: f32) -> f32 {
        match self {
            Ease::Curve(a, b, c, d) if a == b && c == d => t,
            Ease::Curve(x1, y1, x2, y2) => {
                if t <= 0.0 || t >= 1.0 {
                    return t.clamp(0.0, 1.0);
                }
                let f = |a: f32, b: f32, s: f32| ((1.0 - 3.0 * b + 3.0 * a) * s + (3.0 * b - 6.0 * a)) * s * s + 3.0 * a * s;
                let (mut lo, mut hi, mut s) = (0.0f32, 1.0f32, t);
                for _ in 0..18 {
                    let x = f(*x1, *x2, s);
                    if (x - t).abs() < 1e-4 {
                        break;
                    }
                    if x < t { lo = s } else { hi = s }
                    s = (lo + hi) / 2.0;
                }
                f(*y1, *y2, s)
            }
            Ease::Steps(n, how) => {
                let n = *n as f32;
                let i = (t * n).floor();
                match how {
                    1 => ((i + 1.0) / n).min(1.0),
                    2 => if n > 1.0 { (i / (n - 1.0)).min(1.0) } else { t.floor() },
                    3 => ((i + 1.0) / (n + 1.0)).min(1.0),
                    _ => (i / n).min(1.0),
                }
            }
            Ease::Points(p) => {
                let i = p.iter().rposition(|x| x.0 <= t).unwrap_or(0).min(p.len() - 2);
                let ((a, x), (b, y)) = (p[i], p[i + 1]);
                if b <= a { y } else { x + (y - x) * (t - a) / (b - a) }
            }
        }
    }
}

/// Die Angaben von `transition` oder `animation`; kürzere Listen fangen vorn wieder an.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Timing {
    pub names: Vec<String>,
    pub dur: Vec<f32>,
    pub delay: Vec<f32>,
    pub ease: Vec<Ease>,
    pub count: Vec<f32>,
    /// rückwärts, abwechselnd
    pub dir: Vec<(bool, bool)>,
    /// vor dem Anfang, nach dem Ende
    pub fill: Vec<(bool, bool)>,
    pub paused: Vec<bool>,
}

fn nth<T: Clone>(l: &[T], i: usize, or: T) -> T {
    if l.is_empty() { or } else { l[i % l.len()].clone() }
}

fn dir(s: &str) -> Option<(bool, bool)> {
    Some(match s {
        "normal" => (false, false),
        "reverse" => (true, false),
        "alternate" => (false, true),
        "alternate-reverse" => (true, true),
        _ => return None,
    })
}

fn fill(s: &str) -> Option<(bool, bool)> {
    Some(match s {
        "none" => (false, false),
        "backwards" => (true, false),
        "forwards" => (false, true),
        "both" => (true, true),
        _ => return None,
    })
}

fn count(s: &str) -> Option<f32> {
    if s == "infinite" { Some(f32::INFINITY) } else { s.parse().ok().filter(|n| *n >= 0.0) }
}

impl Timing {
    /// Wertet eine Eigenschaft aus; `name` ohne `transition-` oder `animation-`, leer für die Kurzform.
    pub fn set(&mut self, name: &str, v: &str, moves: bool) -> Option<()> {
        let list = split(v, b',');
        let low: Vec<String> = list.iter().map(|s| s.trim().to_ascii_lowercase()).collect();
        let each = |f: &dyn Fn(&str) -> Option<f32>| low.iter().map(|s| f(s)).collect::<Option<Vec<f32>>>();
        match name {
            "" => {
                *self = Timing::default();
                for l in list {
                    let (mut times, mut e, mut c, mut d, mut f, mut p, mut n) = (Vec::new(), None, None, None, None, false, None);
                    for w in words(l) {
                        let l = w.to_ascii_lowercase();
                        if let Some(t) = time(&l) {
                            times.push(t);
                        } else if e.is_none() && Ease::parse(&l).is_some() {
                            e = Ease::parse(&l);
                        } else if !moves && c.is_none() && count(&l).is_some() {
                            c = count(&l);
                        } else if !moves && d.is_none() && dir(&l).is_some() {
                            d = dir(&l);
                        } else if !moves && f.is_none() && l != "none" && fill(&l).is_some() {
                            f = fill(&l);
                        } else if !moves && (l == "running" || l == "paused") {
                            p = l == "paused";
                        } else if l != "allow-discrete" && n.is_none() {
                            n = Some(if moves { l } else { unquote(w) });
                        }
                    }
                    self.names.push(n.unwrap_or(if moves { "all".into() } else { "none".into() }));
                    self.dur.push(times.first().copied().unwrap_or(0.0));
                    self.delay.push(times.get(1).copied().unwrap_or(0.0));
                    self.ease.push(e.unwrap_or(Ease::EASE));
                    self.count.push(c.unwrap_or(1.0));
                    self.dir.push(d.unwrap_or_default());
                    self.fill.push(f.unwrap_or_default());
                    self.paused.push(p);
                }
            }
            "property" => self.names = low,
            "name" => self.names = list.iter().map(|s| unquote(s.trim())).collect(),
            "duration" => self.dur = each(&|s| if s == "auto" { Some(0.0) } else { time(s) })?,
            "delay" => self.delay = each(&time)?,
            "timing-function" => self.ease = low.iter().map(|s| Ease::parse(s)).collect::<Option<_>>()?,
            "iteration-count" => self.count = each(&count)?,
            "direction" => self.dir = low.iter().map(|s| dir(s)).collect::<Option<_>>()?,
            "fill-mode" => self.fill = low.iter().map(|s| fill(s)).collect::<Option<_>>()?,
            "play-state" => self.paused = low.iter().map(|s| s == "paused").collect(),
            _ => return None,
        }
        Some(())
    }

    fn dur(&self, i: usize) -> f64 {
        f64::from(nth(&self.dur, i, 0.0)) * 1000.0
    }

    fn delay(&self, i: usize) -> f64 {
        f64::from(nth(&self.delay, i, 0.0)) * 1000.0
    }
}

// ---------- Mischen ----------

trait Mix: PartialEq {
    fn mix(&self, o: &Self, t: f32) -> Self;
    /// Gibt es Werte dazwischen?
    fn able(&self, _: &Self) -> bool {
        true
    }
}

impl Mix for f32 {
    fn mix(&self, o: &f32, t: f32) -> f32 {
        self + (o - self) * t
    }
}

impl Mix for u16 {
    fn mix(&self, o: &u16, t: f32) -> u16 {
        f32::from(*self).mix(&f32::from(*o), t).round() as u16
    }
}

impl Mix for bool {
    fn mix(&self, o: &bool, t: f32) -> bool {
        // Sichtbar, solange eines der beiden Enden es ist
        if t <= 0.0 { *self } else if t >= 1.0 { *o } else { *self || *o }
    }
}

impl Mix for Color {
    fn mix(&self, o: &Color, t: f32) -> Color {
        let a = f32::from(self.3).mix(&f32::from(o.3), t).clamp(0.0, 255.0);
        if a < 0.5 {
            return Color(o.0, o.1, o.2, 0);
        }
        let f = |x: u8, y: u8| ((f32::from(x) * f32::from(self.3)).mix(&(f32::from(y) * f32::from(o.3)), t) / a).round().clamp(0.0, 255.0) as u8;
        Color(f(self.0, o.0), f(self.1, o.1), f(self.2, o.2), a.round() as u8)
    }
}

impl Mix for Len {
    fn mix(&self, o: &Len, t: f32) -> Len {
        match (self, o) {
            (a, b) if a == b => a.clone(),
            (Len::Of(a, p), Len::Of(b, q)) => Len::Of(a.mix(b, t), p.mix(q, t)),
            (a, b) if a.able(b) => Len::Sum(vec![(1.0 - t, a.clone()), (t, b.clone())]),
            (a, b) => if t < 0.5 { a.clone() } else { b.clone() },
        }
    }
    fn able(&self, o: &Len) -> bool {
        !self.is_auto() && !o.is_auto()
    }
}

impl Mix for LineHeight {
    fn mix(&self, o: &LineHeight, t: f32) -> LineHeight {
        match (self, o) {
            (LineHeight::Times(a), LineHeight::Times(b)) => LineHeight::Times(a.mix(b, t)),
            (LineHeight::Px(a), LineHeight::Px(b)) => LineHeight::Px(a.mix(b, t)),
            _ => if t < 0.5 { *self } else { *o },
        }
    }
    fn able(&self, o: &LineHeight) -> bool {
        matches!((self, o), (LineHeight::Times(_), LineHeight::Times(_)) | (LineHeight::Px(_), LineHeight::Px(_)))
    }
}

impl<T: Mix, const N: usize> Mix for [T; N] {
    fn mix(&self, o: &[T; N], t: f32) -> [T; N] {
        std::array::from_fn(|i| self[i].mix(&o[i], t))
    }
    fn able(&self, o: &[T; N]) -> bool {
        self.iter().zip(o).any(|(a, b)| a != b && a.able(b))
    }
}

impl<T: Mix + Clone> Mix for Option<T> {
    fn mix(&self, o: &Option<T>, t: f32) -> Option<T> {
        match (self, o) {
            (Some(a), Some(b)) => Some(a.mix(b, t)),
            _ => if t < 0.5 { self.clone() } else { o.clone() },
        }
    }
    fn able(&self, o: &Option<T>) -> bool {
        matches!((self, o), (Some(a), Some(b)) if a.able(b))
    }
}

impl Mix for Rc<str> {
    fn mix(&self, o: &Rc<str>, t: f32) -> Rc<str> {
        match (Color::parse(self), Color::parse(o)) {
            (Some(a), Some(b)) => {
                let c = Mix::mix(&a, &b, t);
                format!("#{:02x}{:02x}{:02x}{:02x}", c.0, c.1, c.2, c.3).into()
            }
            _ => if t < 0.5 { self.clone() } else { o.clone() },
        }
    }
}

impl<A: Mix, B: Mix> Mix for (A, B) {
    fn mix(&self, o: &(A, B), t: f32) -> (A, B) {
        (self.0.mix(&o.0, t), self.1.mix(&o.1, t))
    }
    fn able(&self, o: &(A, B)) -> bool {
        self.0.able(&o.0) && self.1.able(&o.1)
    }
}

impl Mix for Shadow {
    fn mix(&self, o: &Shadow, t: f32) -> Shadow {
        let color = match (self.color, o.color) {
            (Some(a), Some(b)) => Some(Mix::mix(&a, &b, t)),
            (a, b) => if t < 0.5 { a.or(b) } else { b.or(a) },
        };
        Shadow { x: self.x.mix(&o.x, t), y: self.y.mix(&o.y, t), blur: self.blur.mix(&o.blur, t).max(0.0), spread: self.spread.mix(&o.spread, t), color, inset: o.inset }
    }
}

impl Mix for Vec<Shadow> {
    fn mix(&self, o: &Vec<Shadow>, t: f32) -> Vec<Shadow> {
        let none = |s: &Shadow| Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 0.0, color: Some(Color::CLEAR), inset: s.inset };
        (0..self.len().max(o.len()))
            .filter_map(|i| match (self.get(i), o.get(i)) {
                (Some(a), Some(b)) => Some(a.mix(b, t)),
                (Some(a), None) => Some(a.mix(&none(a), t)),
                (None, Some(b)) => Some(none(b).mix(b, t)),
                _ => None,
            })
            .collect()
    }
}

impl Mix for Rc<Vec<Shadow>> {
    fn mix(&self, o: &Rc<Vec<Shadow>>, t: f32) -> Rc<Vec<Shadow>> {
        Rc::new((**self).mix(o, t))
    }
}

impl Mix for Vec<(Len, Len)> {
    fn mix(&self, o: &Vec<(Len, Len)>, t: f32) -> Vec<(Len, Len)> {
        if self.len() == o.len() { self.iter().zip(o).map(|(a, b)| a.mix(b, t)).collect() } else { o.clone() }
    }
    fn able(&self, o: &Vec<(Len, Len)>) -> bool {
        self.len() == o.len()
    }
}

impl Move {
    fn none(&self) -> Move {
        match self {
            Move::Translate(..) => Move::Translate(Len::ZERO, Len::ZERO),
            Move::Scale(..) => Move::Scale(1.0, 1.0),
            Move::Rotate(_) => Move::Rotate(0.0),
            Move::Skew(..) => Move::Skew(0.0, 0.0),
            Move::Matrix(_) => Move::Matrix(Matrix::ID.0),
        }
    }

    fn pair(&self, o: &Move, t: f32) -> Option<Move> {
        Some(match (self, o) {
            (Move::Translate(a, b), Move::Translate(c, d)) => Move::Translate(a.mix(c, t), b.mix(d, t)),
            (Move::Scale(a, b), Move::Scale(c, d)) => Move::Scale(a.mix(c, t), b.mix(d, t)),
            (Move::Rotate(a), Move::Rotate(b)) => Move::Rotate(a.mix(b, t)),
            (Move::Skew(a, b), Move::Skew(c, d)) => Move::Skew(a.mix(c, t), b.mix(d, t)),
            (Move::Matrix(a), Move::Matrix(b)) => Move::Matrix(turned(a, b, t)),
            _ => return None,
        })
    }
}

/// Zerlegt beide Matrizen in Drehung, Größe, Neigung und Lage und mischt diese einzeln.
fn turned(a: &[f32; 6], b: &[f32; 6], t: f32) -> [f32; 6] {
    let parts = |m: &[f32; 6]| {
        let turn = m[1].atan2(m[0]);
        let sx = m[0].hypot(m[1]);
        let (s, c) = turn.sin_cos();
        let (kx, sy) = (c * m[2] + s * m[3], c * m[3] - s * m[2]);
        [turn, sx, kx, sy, m[4], m[5]]
    };
    let (p, mut q) = (parts(a), parts(b));
    let half = std::f32::consts::PI;
    if q[0] - p[0] > half { q[0] -= 2.0 * half } else if p[0] - q[0] > half { q[0] += 2.0 * half }
    let [turn, sx, kx, sy, x, y] = p.mix(&q, t);
    let (s, c) = turn.sin_cos();
    [c * sx, s * sx, c * kx - s * sy, s * kx + c * sy, x, y]
}

fn flat(l: &[Move]) -> Move {
    Move::Matrix(l.iter().fold(Matrix::ID, |m, t| m.then(&match t {
        Move::Translate(x, y) => Matrix::shift(x.resolve(0.0), y.resolve(0.0)),
        Move::Scale(x, y) => Matrix::scale(*x, *y),
        Move::Rotate(a) => Matrix::turn(*a),
        Move::Skew(x, y) => Matrix([1.0, y.to_radians().tan(), x.to_radians().tan(), 1.0, 0.0, 0.0]),
        Move::Matrix(m) => Matrix(*m),
    })).0)
}

impl Mix for Vec<Move> {
    fn mix(&self, o: &Vec<Move>, t: f32) -> Vec<Move> {
        let mut out = Vec::new();
        for i in 0..self.len().max(o.len()) {
            let (a, b) = (self.get(i), o.get(i));
            let one = match (a, b) {
                (Some(a), Some(b)) => a.pair(b, t),
                (Some(a), None) => a.pair(&a.none(), t),
                (None, Some(b)) => b.none().pair(b, t),
                _ => None,
            };
            match one {
                Some(m) => out.push(m),
                None => {
                    out.extend(flat(&self[i.min(self.len())..]).pair(&flat(&o[i.min(o.len())..]), t));
                    break;
                }
            }
        }
        out
    }
}

/// Gruppen von Werten, die sich bewegen können. `true`: Ändert nur das Bild, nicht die Anordnung.
macro_rules! groups {
    ($($name:literal $quick:literal $($field:tt).+;)*) => {
        pub const GROUPS: &[(&str, bool)] = &[$(($name, $quick)),*];
        fn differs(g: &str, a: &Style, b: &Style) -> bool {
            match g { $($name => a.$($field).+ != b.$($field).+,)* _ => false }
        }
        fn able(g: &str, a: &Style, b: &Style) -> bool {
            match g { $($name => a.$($field).+.able(&b.$($field).+),)* _ => false }
        }
        fn blend(g: &str, a: &Style, b: &Style, t: f32, out: &mut Style) {
            match g { $($name => out.$($field).+ = Mix::mix(&a.$($field).+, &b.$($field).+, t),)* _ => {} }
        }
    };
}

groups! {
    "opacity" true opacity;
    "transform" true transform;
    "translate" true translate;
    "rotate" true rotate;
    "scale" true scale;
    "transform-origin" true transform_origin;
    "color" true color;
    "background-color" true background;
    "background-position" true bg_position;
    "border-color" true border_color;
    "border-radius" true radius;
    "box-shadow" true shadow;
    "outline-color" true outline.2;
    "outline-width" true outline.0;
    "outline-offset" true outline.3;
    "text-decoration-color" true decoration_color;
    "visibility" false visible;
    "text-shadow" false text_shadow;
    "fill" true fill;
    "stroke" true stroke;
    "width" false width;
    "height" false height;
    "min-width" false min_width;
    "min-height" false min_height;
    "max-width" false max_width;
    "max-height" false max_height;
    "margin" false margin;
    "padding" false padding;
    "inset" false inset;
    "border-width" false border_width;
    "font-size" false font_size;
    "font-weight" false font_weight;
    "line-height" false line_height;
    "letter-spacing" false letter_spacing;
    "word-spacing" false word_spacing;
    "flex-grow" false grow;
    "flex-shrink" false shrink;
    "flex-basis" false basis;
    "row-gap" false row_gap;
    "column-gap" false column_gap;
}

/// Zu welcher Gruppe eine einzelne Eigenschaft gehört
pub fn group(name: &str) -> Option<&'static str> {
    let find = |n: &str| GROUPS.iter().find(|g| g.0 == n).map(|g| g.0);
    if let Some(g) = find(name) {
        return Some(g);
    }
    match name {
        "top" | "right" | "bottom" | "left" => Some("inset"),
        "background" => Some("background-color"),
        "border" => Some("border-color"),
        "outline" => Some("outline-color"),
        "gap" => Some("row-gap"),
        "flex" => Some("flex-grow"),
        n if n.starts_with("inset") => Some("inset"),
        n if n.starts_with("margin") => Some("margin"),
        n if n.starts_with("padding") => Some("padding"),
        n if n.starts_with("border") && n.ends_with("radius") => Some("border-radius"),
        n if n.starts_with("border") && n.ends_with("color") => Some("border-color"),
        n if n.starts_with("border") && n.ends_with("width") => Some("border-width"),
        "-webkit-transform" => Some("transform"),
        _ => None,
    }
}

fn quick(g: &str) -> bool {
    GROUPS.iter().any(|x| x.0 == g && x.1)
}

// ---------- Was gerade läuft ----------

/// Element und Zusatz: 0 selbst, 1 `::before`, 2 `::after`
pub type Key = (Id, u8);

/// Meldung an Skripte: Element, Zusatz, Art, Name, Sekunden
pub type Told = (Id, u8, &'static str, String, f32);

#[derive(Debug)]
struct Shift {
    group: &'static str,
    name: String,
    from: Rc<Style>,
    to: Rc<Style>,
    start: f64,
    dur: f64,
    ease: Ease,
}

#[derive(Debug)]
struct Step {
    at: f32,
    ease: Option<Ease>,
    style: Style,
    groups: Vec<&'static str>,
}

#[derive(Debug)]
struct Play {
    name: String,
    start: f64,
    /// Angehalten seit
    held: Option<f64>,
    index: usize,
    timing: Rc<Timing>,
    steps: Vec<Step>,
    begun: bool,
    ended: bool,
    /// Von `element.animate()`: Schritte aus dem Skript
    script: Option<Rc<Vec<(f32, Vec<Decl>)>>>,
}

#[derive(Debug, Default)]
struct Live {
    /// Zielwerte ohne Bewegung
    base: Rc<Style>,
    shown: Rc<Style>,
    shifts: Vec<Shift>,
    plays: Vec<Play>,
}

#[derive(Debug, Default)]
pub struct Motion {
    pub now: f64,
    live: HashMap<Key, Live>,
    /// Elemente, die gerade anders aussehen, als ihre Regeln sagen
    pub loose: HashSet<Id>,
    pub told: Vec<Told>,
}

impl Live {
    fn moves(&self) -> bool {
        !self.shifts.is_empty() || self.plays.iter().any(|p| !p.ended && p.held.is_none())
    }

    /// Zielwerte mit allen Übergängen, aber ohne Animationen
    fn shifted(&self, now: f64, groups: &mut Vec<&'static str>) -> Style {
        let mut s = (*self.base).clone();
        for x in &self.shifts {
            let t = if x.dur <= 0.0 { f64::from(now >= x.start) } else { ((now - x.start) / x.dur).clamp(0.0, 1.0) };
            blend(x.group, &x.from, &x.to, x.ease.at(t as f32), &mut s);
            groups.push(x.group);
        }
        s
    }

    fn step(&mut self, key: Key, now: f64, told: &mut Vec<Told>) -> (Style, Vec<&'static str>) {
        let mut groups = Vec::new();
        let mut s = self.shifted(now, &mut groups);
        self.shifts.retain(|x| {
            let done = now >= x.start + x.dur;
            if done {
                told.push((key.0, key.1, "transitionend", x.name.clone(), (x.dur / 1000.0) as f32));
            }
            !done
        });
        for p in &mut self.plays {
            let t = &p.timing;
            let i = p.index;
            let (dur, delay) = (t.dur(i), t.delay(i));
            let n = f64::from(nth(&t.count, i, 1.0));
            let (back, both) = nth(&t.dir, i, (false, false));
            let (before, after) = nth(&t.fill, i, (false, false));
            let at = p.held.unwrap_or(now) - p.start - delay;
            let whole = if dur > 0.0 { dur * n } else { 0.0 };
            if at >= 0.0 && !p.begun {
                p.begun = true;
                told.push((key.0, key.1, "animationstart", p.name.clone(), 0.0));
            }
            let over = at >= whole;
            if over && !p.ended {
                p.ended = true;
                told.push((key.0, key.1, "animationend", p.name.clone(), (whole / 1000.0) as f32));
            }
            if p.steps.is_empty() || (at < 0.0 && !before) || (over && !after) {
                // Beim letzten Bild zurück auf die Zielwerte
                groups.extend(p.steps.iter().flat_map(|s| &s.groups));
                continue;
            }
            // Der wievielte Durchlauf, und wo darin
            let (round, part) = if at < 0.0 {
                (0.0, 0.0)
            } else if over {
                let r = (n.min(1e9)).ceil().max(1.0) - 1.0;
                (r, if n.fract() == 0.0 || !n.is_finite() { if n == 0.0 { 0.0 } else { 1.0 } } else { n.fract() })
            } else {
                ((at / dur).floor(), (at / dur).fract())
            };
            let odd = both && round as u64 % 2 == 1;
            let part = if back != odd { 1.0 - part } else { part } as f32;
            let ease = nth(&t.ease, i, Ease::EASE);
            let mut all: Vec<&'static str> = p.steps.iter().flat_map(|s| s.groups.iter().copied()).collect();
            all.sort_unstable();
            all.dedup();
            let base = s.clone();
            for g in all {
                let on = |x: &&Step| x.groups.contains(&g);
                let a = p.steps.iter().filter(on).rfind(|x| x.at <= part);
                let b = p.steps.iter().filter(on).find(|x| x.at > part);
                let (x, from) = a.map_or((0.0, &base), |a| (a.at, &a.style));
                let (y, to) = b.map_or((1.0, if a.is_some_and(|a| a.at >= 1.0) { from } else { &base }), |b| (b.at, &b.style));
                let k = if y > x { (part - x) / (y - x) } else { 1.0 };
                let k = a.and_then(|a| a.ease.as_ref()).unwrap_or(&ease).at(k);
                blend(g, from, to, k, &mut s);
                groups.push(g);
            }
        }
        (s, groups)
    }
}

impl Motion {
    pub fn active(&self) -> bool {
        self.live.values().any(Live::moves)
    }

    /// Nimmt die neuen Zielwerte eines Elements und liefert, was gerade zu sehen ist. `old` sind die Werte vom letzten Mal.
    #[allow(clippy::too_many_arguments)]
    pub fn turn(&mut self, key: Key, to: Rc<Style>, old: Option<&Rc<Style>>, styler: &Styler, parent: &Style, root: f32, env: &Env) -> Rc<Style> {
        let known = self.live.contains_key(&key);
        if to.transition.is_none() && to.animation.is_none() && !known {
            return to;
        }
        let now = self.now;
        let live = self.live.entry(key).or_insert_with(|| Live { base: old.cloned().unwrap_or_else(|| to.clone()), ..Live::default() });
        // Übergänge
        let before = if live.base.display == Display::None { None } else { Some(Rc::new(live.shifted(now, &mut Vec::new()))) };
        let timing = to.transition.clone();
        for (g, _) in GROUPS {
            let hit = timing.as_ref().and_then(|t| t.names.iter().rposition(|n| n == "all" || group(n) == Some(g) || (n == "background" && *g == "background-position") || (n == "border" && *g == "border-width") || (n == "gap" && *g == "column-gap")).map(|i| (t, i)));
            let run = live.shifts.iter().position(|s| s.group == *g);
            if hit.is_some() && run.is_some_and(|r| !differs(g, &live.shifts[r].to, &to)) {
                continue;
            }
            if let Some(r) = run {
                live.shifts.swap_remove(r);
            }
            let (Some((t, i)), Some(from)) = (hit, &before) else { continue };
            let (dur, delay) = (t.dur(i), t.delay(i));
            if dur.max(0.0) + delay > 0.0 && differs(g, from, &to) && able(g, from, &to) {
                let name = if t.names[i] == "all" { (*g).to_string() } else { t.names[i].clone() };
                live.shifts.push(Shift { group: g, name, from: from.clone(), to: to.clone(), start: now + delay, dur, ease: nth(&t.ease, i, Ease::EASE) });
            }
        }
        // Animationen
        let mut old = std::mem::take(&mut live.plays);
        if let Some(t) = &to.animation {
            for (i, n) in t.names.iter().enumerate().filter(|n| n.1 != "none") {
                let Some(frames) = styler.keyframes.get(n) else { continue };
                let mut p = old.iter().position(|p| p.name == *n && p.script.is_none()).map_or_else(|| Play { name: n.clone(), start: now, held: None, index: i, timing: t.clone(), steps: Vec::new(), begun: false, ended: false, script: None }, |i| old.remove(i));
                (p.index, p.timing) = (i, t.clone());
                match (nth(&t.paused, i, false), p.held) {
                    (true, None) => p.held = Some(now),
                    (false, Some(h)) => {
                        p.start += now - h;
                        p.held = None;
                    }
                    _ => {}
                }
                p.steps = steps(frames, &to, styler, parent, root, env);
                live.plays.push(p);
            }
        }
        for mut p in old.into_iter().filter(|p| p.script.is_some()) {
            if let Some(f) = p.script.clone() {
                p.steps = steps(&f, &to, styler, parent, root, env);
                live.plays.push(p);
            }
        }
        live.base = to.clone();
        let s = if live.shifts.is_empty() && live.plays.is_empty() { to } else { Rc::new(live.step(key, now, &mut self.told).0) };
        live.shown = s.clone();
        if live.moves() || !Rc::ptr_eq(&s, &live.base) {
            self.loose.insert(key.0);
        }
        s
    }

    /// Ein Zusatz wie `::before` ist weg.
    pub fn drop(&mut self, key: Key) {
        if let Some(l) = self.live.remove(&key) {
            self.told.extend(l.shifts.iter().map(|s| (key.0, key.1, "transitioncancel", s.name.clone(), 0.0)));
        }
    }

    /// Nach einem Durchgang über die Seite: Was nicht mehr da ist, läuft nicht weiter.
    pub fn sweep(&mut self, styles: &HashMap<Id, Rc<Style>>) {
        let gone: Vec<Key> = self.live.keys().filter(|k| styles.get(&k.0).is_none_or(|s| s.display == Display::None)).copied().collect();
        gone.into_iter().for_each(|k| self.drop(k));
    }

    /// `element.animate()`
    pub fn play(&mut self, id: Id, name: &str, frames: Vec<(f32, Vec<Decl>)>, timing: Timing, style: &Rc<Style>) {
        let live = self.live.entry((id, 0)).or_insert_with(|| Live { base: style.clone(), shown: style.clone(), ..Live::default() });
        self.loose.insert(id);
        live.plays.push(Play { name: name.into(), start: self.now, held: None, index: 0, timing: Rc::new(timing), steps: Vec::new(), begun: true, ended: false, script: Some(Rc::new(frames)) });
    }

    pub fn stop(&mut self, id: Id, name: &str) {
        if let Some(l) = self.live.get_mut(&(id, 0)) {
            l.plays.retain(|p| p.name != name);
        }
        self.loose.insert(id);
    }

    /// Rechnet einen Augenblick weiter. `Err`: Die Anordnung ändert sich, es braucht ein neues Layout.
    pub fn go(&mut self, now: f64) -> Result<Vec<Swap>, ()> {
        self.now = now;
        let mut out = Vec::new();
        if self.live.values().any(|l| l.moves() && !(l.shifts.iter().all(|s| quick(s.group)) && l.plays.iter().filter(|p| !p.ended).all(|p| p.steps.iter().all(|s| s.groups.iter().all(|g| quick(g)))))) {
            return Err(());
        }
        for (k, l) in self.live.iter_mut().filter(|l| l.1.moves()) {
            let s = Rc::new(l.step(*k, now, &mut self.told).0);
            let old = std::mem::replace(&mut l.shown, s.clone());
            out.push(Swap { key: *k, old, new: s });
        }
        Ok(out)
    }
}

/// Alte und neue Werte eines Elements für das nächste Bild
pub struct Swap {
    pub key: Key,
    pub old: Rc<Style>,
    pub new: Rc<Style>,
}

/// Tauscht die Werte im fertigen Layout aus.
pub fn swap(f: &mut Frag, all: &HashMap<Id, Vec<Swap>>, color: Option<(Color, Color)>) {
    let mut color = color;
    let same = |a: &Style, b: &Style| {
        let eq = |a: &Option<Rc<Timing>>, b: &Option<Rc<Timing>>| matches!((a, b), (Some(a), Some(b)) if Rc::ptr_eq(a, b));
        eq(&a.transition, &b.transition) || eq(&a.animation, &b.animation)
    };
    let hit = f.node.and_then(|n| all.get(&n)).and_then(|l| l.iter().find(|s| Rc::ptr_eq(&s.old, &f.style) || same(&s.old, &f.style)));
    if let Some(s) = hit {
        f.style = if Rc::ptr_eq(&s.old, &f.style) { s.new.clone() } else { Rc::new(Style { display: f.style.display, height: f.style.height.clone(), bg_text: f.style.bg_text, ..(*s.new).clone() }) };
        color = (s.old.color != s.new.color).then_some((s.old.color, s.new.color));
    } else if let Some((a, b)) = color {
        // Vererbte Schriftfarbe wandert mit.
        if f.style.color == a {
            f.style = Rc::new(Style { color: b, ..(*f.style).clone() });
        }
    }
    for c in &mut f.children {
        swap(c, all, color);
    }
}

fn steps(frames: &[(f32, Vec<Decl>)], base: &Rc<Style>, styler: &Styler, parent: &Style, root: f32, env: &Env) -> Vec<Step> {
    frames
        .iter()
        .map(|(at, d)| {
            let (style, names) = styler.patch(base, d, parent, root, env);
            let mut groups: Vec<&'static str> = names.iter().filter_map(|n| group(n)).collect();
            groups.sort_unstable();
            groups.dedup();
            let ease = d.iter().find(|d| d.name.ends_with("animation-timing-function")).and_then(|d| Ease::parse(&d.value));
            Step { at: *at, ease, style, groups }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curves_and_lists() {
        assert!((Ease::EASE.at(0.5) - 0.8024).abs() < 0.002);
        assert_eq!(Ease::parse("steps(4, end)").unwrap().at(0.6), 0.5);
        assert!((Ease::parse("linear(0, 0.5 20%, 1)").unwrap().at(0.6) - 0.75).abs() < 1e-5);
        let mut t = Timing::default();
        t.set("", "opacity .3s ease-in 100ms, transform 1s cubic-bezier(.1,.2,.3,1)", true);
        assert_eq!((t.names.clone(), t.dur.clone(), t.delay.clone()), (vec!["opacity".to_string(), "transform".into()], vec![0.3, 1.0], vec![0.1, 0.0]));
        t.set("", "3s Dreh linear infinite alternate both", false);
        assert_eq!((t.names[0].as_str(), t.count[0], t.dir[0], t.fill[0]), ("Dreh", f32::INFINITY, (false, true), (true, true)));
    }

    #[test]
    fn values_in_between() {
        assert_eq!(Mix::mix(&Color(255, 0, 0, 255), &Color(0, 0, 0, 0), 0.5), Color(255, 0, 0, 128));
        let m = vec![Move::Rotate(90.0)].mix(&Vec::new(), 0.5);
        assert_eq!(m, vec![Move::Rotate(45.0)]);
        assert_eq!(Len::px(10.0).mix(&Len::Of(0.0, 1.0), 0.5), Len::Of(5.0, 0.5));
    }
}
