//! Zeichenketten und Zahlen, wie JavaScript sie sieht.

use super::PropKey;
use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;

/// Eine Zeichenkette. JavaScript zählt in 16-Bit-Einheiten; reines ASCII braucht dafür nichts extra.
/// Aneinandergehängte Stücke bleiben getrennt, bis jemand den ganzen Text braucht.
pub struct Text {
    s: OnceCell<Box<str>>,
    parts: RefCell<Option<(Rc<Text>, Rc<Text>)>>,
    len: usize,
    ascii: bool,
    wide: OnceCell<Vec<u16>>,
    pub key: Cell<Option<PropKey>>,
}

impl std::ops::Deref for Text {
    type Target = str;
    fn deref(&self) -> &str {
        self.s.get_or_init(|| self.flat())
    }
}

impl Drop for Text {
    fn drop(&mut self) {
        // Lange Ketten Stück für Stück, sonst reicht der Aufrufstapel nicht.
        let mut todo: Vec<Rc<Text>> = self.parts.take().into_iter().flat_map(|(a, b)| [a, b]).collect();
        while let Some(t) = todo.pop() {
            if let Some(t) = Rc::into_inner(t) {
                todo.extend(t.parts.take().into_iter().flat_map(|(a, b)| [a, b]));
            }
        }
    }
}

impl Text {
    pub fn new(s: impl Into<Box<str>>) -> Text {
        let s = s.into();
        Text { ascii: s.is_ascii(), len: s.len(), s: s.into(), parts: RefCell::default(), wide: OnceCell::new(), key: Cell::new(None) }
    }

    pub fn join(a: &Rc<Text>, b: &Rc<Text>) -> Rc<Text> {
        if a.len == 0 || b.len == 0 {
            return if a.len == 0 { b.clone() } else { a.clone() };
        }
        let len = a.len + b.len;
        if len < 256 {
            let mut s = String::with_capacity(len);
            s.push_str(a);
            s.push_str(b);
            return Rc::new(Text { ascii: a.ascii && b.ascii, len, s: s.into_boxed_str().into(), parts: RefCell::default(), wide: OnceCell::new(), key: Cell::new(None) });
        }
        Rc::new(Text { ascii: a.ascii && b.ascii, len, s: OnceCell::new(), parts: RefCell::new(Some((a.clone(), b.clone()))), wide: OnceCell::new(), key: Cell::new(None) })
    }

    fn flat(&self) -> Box<str> {
        let mut out = String::with_capacity(self.len);
        let mut todo: Vec<Rc<Text>> = self.parts.take().into_iter().flat_map(|(a, b)| [b, a]).collect();
        while let Some(t) = todo.pop() {
            match (t.s.get(), &*t.parts.borrow()) {
                (None, Some((a, b))) => todo.extend([b.clone(), a.clone()]),
                (s, _) => out.push_str(s.map_or("", |s| s)),
            }
        }
        out.into_boxed_str()
    }

    pub fn wide(&self) -> &[u16] {
        self.wide.get_or_init(|| self.encode_utf16().collect())
    }

    pub fn len16(&self) -> usize {
        if self.ascii { self.len } else { self.wide().len() }
    }

    pub fn unit(&self, i: usize) -> Option<u16> {
        if self.ascii { self.as_bytes().get(i).map(|b| u16::from(*b)) } else { self.wide().get(i).copied() }
    }

    /// Ausschnitt in 16-Bit-Einheiten
    pub fn cut(&self, from: usize, to: usize) -> String {
        let (from, to) = (from.min(self.len16()), to.min(self.len16()));
        if from >= to {
            return String::new();
        }
        if self.ascii { self[from..to].into() } else { String::from_utf16_lossy(&self.wide()[from..to]) }
    }

    /// Rechnet eine Stelle in Bytes in 16-Bit-Einheiten um.
    pub fn from_byte(&self, i: usize) -> usize {
        if self.ascii { i } else { self[..i].encode_utf16().count() }
    }

    /// Umgekehrt; mitten in einem Zeichen gilt dessen Anfang.
    pub fn to_byte(&self, i: usize) -> usize {
        if self.ascii {
            return i.min(self.len);
        }
        let mut n = 0;
        for (at, c) in self.char_indices() {
            if n >= i {
                return at;
            }
            n += c.len_utf16();
        }
        self.len
    }
}

pub fn number_text(n: f64) -> String {
    if n.is_nan() {
        return "NaN".into();
    }
    if n.is_infinite() {
        return if n > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    if n == 0.0 {
        return "0".into();
    }
    if n.fract() == 0.0 && n.abs() < 1e15 {
        return format!("{}", n as i64);
    }
    // Kürzeste eindeutige Ziffernfolge, dann nach den Regeln der Sprache gesetzt
    let e = format!("{:e}", n.abs());
    let (mantissa, exp) = e.split_once('e').unwrap_or((&e, "0"));
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let point = exp.parse::<i32>().unwrap_or(0) + 1;
    let k = digits.len() as i32;
    let sign = if n < 0.0 { "-" } else { "" };
    if (k..=21).contains(&point) {
        format!("{sign}{digits}{}", "0".repeat((point - k) as usize))
    } else if (1..=21).contains(&point) {
        format!("{sign}{}.{}", &digits[..point as usize], &digits[point as usize..])
    } else if (-5..=0).contains(&point) {
        format!("{sign}0.{}{digits}", "0".repeat(-point as usize))
    } else {
        let x = point - 1;
        let rest = if k > 1 { format!(".{}", &digits[1..]) } else { String::new() };
        format!("{sign}{}{rest}e{}{}", &digits[..1], if x < 0 { '-' } else { '+' }, x.abs())
    }
}

pub fn radix_text(n: f64, radix: u32) -> String {
    if radix == 10 || !n.is_finite() {
        return number_text(n);
    }
    let digit = |d: u32| std::char::from_digit(d, radix).unwrap_or('0');
    let (mut whole, mut part) = (n.abs().trunc(), n.abs().fract());
    let mut out = Vec::new();
    while whole >= 1.0 {
        out.push(digit((whole % f64::from(radix)) as u32));
        whole = (whole / f64::from(radix)).trunc();
    }
    if out.is_empty() {
        out.push('0');
    }
    if n < 0.0 {
        out.push('-');
    }
    out.reverse();
    if part > 0.0 {
        out.push('.');
        for _ in 0..52 {
            part *= f64::from(radix);
            out.push(digit(part.trunc() as u32));
            part = part.fract();
            if part == 0.0 {
                break;
            }
        }
    }
    out.into_iter().collect()
}

/// Wandelt eine ganze Zeichenkette in eine Zahl um, wie `Number("…")`.
pub fn parse_number(s: &str) -> f64 {
    let s = s.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    if s.is_empty() {
        return 0.0;
    }
    if let Some((r, h)) = s.get(..2).and_then(|p| Some((match p { "0x" | "0X" => 16, "0b" | "0B" => 2, "0o" | "0O" => 8, _ => return None }, &s[2..]))) {
        return if h.is_empty() { f64::NAN } else { h.chars().try_fold(0.0, |n, c| c.to_digit(r).map(|d| n * f64::from(r) + f64::from(d))).unwrap_or(f64::NAN) };
    }
    match s {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    // Rust läse auch "inf" und "nan".
    if s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-')) { s.parse().unwrap_or(f64::NAN) } else { f64::NAN }
}
