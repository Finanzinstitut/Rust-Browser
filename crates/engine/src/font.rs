//! Liest TrueType-Schriften (auch WOFF) und macht aus Zeichen Umrisse.

use crate::inflate::zlib;
use crate::raster::{Mask, Matrix, Path, Rect};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

fn u16_at(d: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_be_bytes(d.get(i..i + 2)?.try_into().ok()?))
}
fn i16_at(d: &[u8], i: usize) -> Option<i16> {
    u16_at(d, i).map(|v| v as i16)
}
fn u32_at(d: &[u8], i: usize) -> Option<usize> {
    Some(u32::from_be_bytes(d.get(i..i + 4)?.try_into().ok()?) as usize)
}

pub struct Font {
    data: Vec<u8>,
    tables: HashMap<[u8; 4], (usize, usize)>,
    units: f32,
    long_loca: bool,
    glyphs: usize,
    metrics: usize,
    pub ascent: f32,
    pub descent: f32,
    pub gap: f32,
    pub x_height: f32,
    cmap: Option<(usize, u16)>,
    chars: RefCell<HashMap<char, u16>>,
    kerning: Vec<usize>,
}

/// Name, Gewicht, Schräge und Lage einer installierten Schrift.
#[derive(Clone, Debug)]
pub struct Face {
    pub family: String,
    pub weight: u16,
    pub italic: bool,
    pub path: PathBuf,
    pub index: usize,
}

fn tables(d: &[u8], index: usize) -> Option<HashMap<[u8; 4], (usize, usize)>> {
    let base = if d.starts_with(b"ttcf") { u32_at(d, 12 + index * 4)? } else { 0 };
    let n = u16_at(d, base + 4)? as usize;
    let mut out = HashMap::new();
    for i in 0..n {
        let r = base + 12 + i * 16;
        out.insert(d.get(r..r + 4)?.try_into().ok()?, (u32_at(d, r + 8)?, u32_at(d, r + 12)?));
    }
    Some(out)
}

/// WOFF ist TrueType mit einzeln gepackten Tabellen.
fn unwoff(d: &[u8]) -> Option<Vec<u8>> {
    let n = u16_at(d, 12)? as usize;
    let mut head = d.get(4..8)?.to_vec();
    head.extend((n as u16).to_be_bytes());
    head.extend([0; 6]);
    let mut body = Vec::new();
    for i in 0..n {
        let r = 44 + i * 20;
        let (at, packed, full) = (u32_at(d, r + 4)?, u32_at(d, r + 8)?, u32_at(d, r + 12)?);
        let raw = d.get(at..at + packed)?;
        let table = if packed < full { zlib(raw)? } else { raw.to_vec() };
        head.extend(d.get(r..r + 4)?);
        head.extend([0; 4]);
        head.extend(((12 + n * 16 + body.len()) as u32).to_be_bytes());
        head.extend((table.len() as u32).to_be_bytes());
        body.extend(table);
        body.resize(body.len().next_multiple_of(4), 0);
    }
    head.extend(body);
    Some(head)
}

impl Font {
    pub fn new(data: Vec<u8>, index: usize) -> Option<Font> {
        let data = if data.starts_with(b"wOFF") { unwoff(&data)? } else if data.starts_with(b"wOF2") { crate::woff2::unpack(&data)? } else { data };
        let tables = tables(&data, index)?;
        let at = |t: &[u8; 4]| tables.get(t).map(|t| t.0);
        // Ohne `glyf` stecken die Umrisse in einem Format, das Oxide nicht liest.
        at(b"glyf")?;
        let (head, hhea, maxp) = (at(b"head")?, at(b"hhea")?, at(b"maxp")?);
        let units = f32::from(u16_at(&data, head + 18)?).max(1.0);
        let m = |i: usize| i16_at(&data, i).map(|v| f32::from(v) / units);
        let (ascent, descent, gap) = (m(hhea + 4)?, -m(hhea + 6)?, m(hhea + 8)?);
        let x_height = at(b"OS/2").and_then(|o| m(o + 86)).filter(|x| *x > 0.0).unwrap_or(0.5);
        let mut cmap = None;
        if let Some(c) = at(b"cmap") {
            for i in 0..u16_at(&data, c + 2)? as usize {
                let sub = c + u32_at(&data, c + 8 + i * 8)?;
                let format = u16_at(&data, sub)?;
                let rank = |f: u16| [0, 6, 4, 12].iter().position(|x| *x == f);
                if rank(format) > cmap.and_then(|(_, f)| rank(f)) {
                    cmap = Some((sub, format));
                }
            }
        }
        let mut f = Font {
            units,
            long_loca: i16_at(&data, head + 50)? != 0,
            glyphs: u16_at(&data, maxp + 4)? as usize,
            metrics: (u16_at(&data, hhea + 34)? as usize).max(1),
            ascent,
            descent,
            gap: gap.max(0.0),
            x_height,
            cmap,
            chars: RefCell::default(),
            kerning: Vec::new(),
            tables,
            data,
        };
        f.kerning = f.pair_tables().unwrap_or_default();
        Some(f)
    }

    fn table(&self, t: &[u8; 4]) -> Option<usize> {
        self.tables.get(t).map(|t| t.0)
    }

    /// Nummer des Umrisses; 0 heißt, die Schrift kennt das Zeichen nicht.
    pub fn glyph(&self, c: char) -> u16 {
        if let Some(g) = self.chars.borrow().get(&c) {
            return *g;
        }
        let g = self.lookup(c as u32).unwrap_or(0);
        self.chars.borrow_mut().insert(c, g);
        g
    }

    fn lookup(&self, c: u32) -> Option<u16> {
        let (t, format) = self.cmap?;
        let d = &self.data;
        match format {
            0 => d.get(t + 6 + c as usize).filter(|_| c < 256).map(|g| u16::from(*g)),
            4 => {
                let c = u16::try_from(c).ok()? as usize;
                let n = u16_at(d, t + 6)? as usize;
                let (mut lo, mut hi) = (0, n / 2);
                while lo < hi {
                    let mid = (lo + hi) / 2;
                    if (u16_at(d, t + 14 + mid * 2)? as usize) < c { lo = mid + 1 } else { hi = mid }
                }
                let start = u16_at(d, t + 16 + n + lo * 2)? as usize;
                if c < start {
                    return None;
                }
                let delta = u16_at(d, t + 16 + 2 * n + lo * 2)?;
                let ro = t + 16 + 3 * n + lo * 2;
                match u16_at(d, ro)? as usize {
                    0 => Some((c as u16).wrapping_add(delta)),
                    r => u16_at(d, ro + r + (c - start) * 2).filter(|g| *g != 0).map(|g| g.wrapping_add(delta)),
                }
            }
            6 => {
                let first = u32::from(u16_at(d, t + 6)?);
                let n = u32::from(u16_at(d, t + 8)?);
                (c >= first && c < first + n).then(|| u16_at(d, t + 10 + (c - first) as usize * 2))?
            }
            _ => {
                let (mut lo, mut hi) = (0, u32_at(d, t + 12)?);
                while lo < hi {
                    let mid = (lo + hi) / 2;
                    let g = t + 16 + mid * 12;
                    let (a, b) = (u32_at(d, g)? as u32, u32_at(d, g + 4)? as u32);
                    if c < a {
                        hi = mid;
                    } else if c > b {
                        lo = mid + 1;
                    } else {
                        return Some((u32_at(d, g + 8)? as u32 + c - a) as u16);
                    }
                }
                None
            }
        }
    }

    /// Vorschub bei Schriftgröße 1.
    pub fn advance(&self, g: u16) -> f32 {
        let i = (g as usize).min(self.metrics - 1);
        self.table(b"hmtx").and_then(|t| u16_at(&self.data, t + i * 4)).map_or(0.5, |a| f32::from(a) / self.units)
    }

    fn pair_tables(&self) -> Option<Vec<usize>> {
        let (d, t) = (&self.data, self.table(b"GPOS")?);
        let (features, lookups) = (t + u16_at(d, t + 6)? as usize, t + u16_at(d, t + 8)? as usize);
        let mut out = Vec::new();
        for i in 0..u16_at(d, features)? as usize {
            let r = features + 2 + i * 6;
            if d.get(r..r + 4)? != b"kern" {
                continue;
            }
            let f = features + u16_at(d, r + 4)? as usize;
            for j in 0..u16_at(d, f + 2)? as usize {
                let l = lookups + u16_at(d, lookups + 2 + u16_at(d, f + 4 + j * 2)? as usize * 2)? as usize;
                let kind = u16_at(d, l)?;
                for k in 0..u16_at(d, l + 4)? as usize {
                    let mut s = l + u16_at(d, l + 6 + k * 2)? as usize;
                    let mut inner = kind;
                    if kind == 9 {
                        inner = u16_at(d, s + 2)?;
                        s += u32_at(d, s + 4)?;
                    }
                    if inner == 2 && !out.contains(&s) {
                        out.push(s);
                    }
                }
            }
        }
        Some(out)
    }

    /// Abstandskorrektur zwischen zwei Umrissen bei Schriftgröße 1.
    pub fn kern(&self, a: u16, b: u16) -> f32 {
        self.kerning.iter().find_map(|t| self.pair(*t, a, b)).map_or(0.0, |v| f32::from(v) / self.units)
    }

    fn covered(&self, t: usize, g: u16) -> Option<usize> {
        let d = &self.data;
        let (format, n) = (u16_at(d, t)?, u16_at(d, t + 2)? as usize);
        let size = if format == 1 { 2 } else { 6 };
        let (mut lo, mut hi) = (0, n);
        while lo < hi {
            let mid = (lo + hi) / 2;
            let r = t + 4 + mid * size;
            let (a, b) = (u16_at(d, r)?, u16_at(d, r + if format == 1 { 0 } else { 2 })?);
            if g < a {
                hi = mid;
            } else if g > b {
                lo = mid + 1;
            } else {
                return Some(if format == 1 { mid } else { (u16_at(d, r + 4)? + g - a) as usize });
            }
        }
        None
    }

    fn class(&self, t: usize, g: u16) -> usize {
        let d = &self.data;
        let find = || {
            if u16_at(d, t)? == 1 {
                let i = g.checked_sub(u16_at(d, t + 2)?)?;
                return if i < u16_at(d, t + 4)? { u16_at(d, t + 6 + i as usize * 2) } else { None };
            }
            let (mut lo, mut hi) = (0, u16_at(d, t + 2)? as usize);
            while lo < hi {
                let mid = (lo + hi) / 2;
                let r = t + 4 + mid * 6;
                if g < u16_at(d, r)? {
                    hi = mid;
                } else if g > u16_at(d, r + 2)? {
                    lo = mid + 1;
                } else {
                    return u16_at(d, r + 4);
                }
            }
            None
        };
        find().unwrap_or(0) as usize
    }

    fn pair(&self, t: usize, a: u16, b: u16) -> Option<i16> {
        let d = &self.data;
        let i = self.covered(t + u16_at(d, t + 2)? as usize, a)?;
        let (f1, f2) = (u16_at(d, t + 4)?, u16_at(d, t + 6)?);
        // Nur der Vorschub des ersten Zeichens zählt.
        if f1 & 4 == 0 {
            return None;
        }
        let skip = (f1 & 3).count_ones() as usize * 2;
        let size = (f1.count_ones() + f2.count_ones()) as usize * 2;
        if u16_at(d, t)? == 1 {
            let set = t + u16_at(d, t + 10 + i * 2)? as usize;
            let (mut lo, mut hi) = (0, u16_at(d, set)? as usize);
            while lo < hi {
                let mid = (lo + hi) / 2;
                let r = set + 2 + mid * (2 + size);
                match u16_at(d, r)?.cmp(&b) {
                    std::cmp::Ordering::Equal => return i16_at(d, r + 2 + skip),
                    std::cmp::Ordering::Less => lo = mid + 1,
                    std::cmp::Ordering::Greater => hi = mid,
                }
            }
            return None;
        }
        let (c1, c2) = (self.class(t + u16_at(d, t + 8)? as usize, a), self.class(t + u16_at(d, t + 10)? as usize, b));
        let n2 = u16_at(d, t + 14)? as usize;
        i16_at(d, t + 16 + (c1 * n2 + c2) * size + skip)
    }

    /// Umriss bei Schriftgröße 1, y zeigt nach unten.
    pub fn outline(&self, g: u16) -> Path {
        let mut p = Path::default();
        self.outline_into(g, &Matrix::scale(1.0 / self.units, -1.0 / self.units), &mut p, 0);
        p
    }

    fn outline_into(&self, g: u16, m: &Matrix, out: &mut Path, depth: usize) -> Option<()> {
        let d = &self.data;
        if depth > 6 || g as usize >= self.glyphs {
            return None;
        }
        let (loca, g) = (self.table(b"loca")?, g as usize);
        let at = |i: usize| if self.long_loca { u32_at(d, loca + i * 4) } else { u16_at(d, loca + i * 2).map(|v| v as usize * 2) };
        let (from, to) = (at(g)?, at(g + 1)?);
        if to <= from {
            return None;
        }
        let mut p = self.table(b"glyf")? + from;
        let n = i16_at(d, p)?;
        p += 10;
        if n < 0 {
            loop {
                let (flags, sub) = (u16_at(d, p)?, u16_at(d, p + 2)?);
                p += 4;
                let (x, y) = if flags & 1 != 0 {
                    p += 4;
                    (f32::from(i16_at(d, p - 4)?), f32::from(i16_at(d, p - 2)?))
                } else {
                    p += 2;
                    (f32::from(*d.get(p - 2)? as i8), f32::from(*d.get(p - 1)? as i8))
                };
                let (x, y) = if flags & 2 != 0 { (x, y) } else { (0.0, 0.0) };
                let mut f = |n: usize| -> Option<[f32; 4]> {
                    let mut v = [0.0; 4];
                    for (i, v) in v.iter_mut().enumerate().take(n) {
                        *v = f32::from(i16_at(d, p + i * 2)?) / 16384.0;
                    }
                    p += n * 2;
                    Some(v)
                };
                let s = if flags & 8 != 0 {
                    let v = f(1)?;
                    [v[0], 0.0, 0.0, v[0]]
                } else if flags & 0x40 != 0 {
                    let v = f(2)?;
                    [v[0], 0.0, 0.0, v[1]]
                } else if flags & 0x80 != 0 {
                    f(4)?
                } else {
                    [1.0, 0.0, 0.0, 1.0]
                };
                self.outline_into(sub, &m.then(&Matrix([s[0], s[1], s[2], s[3], x, y])), out, depth + 1);
                if flags & 0x20 == 0 {
                    return Some(());
                }
            }
        }
        let n = n as usize;
        let ends: Vec<usize> = (0..n).map(|i| u16_at(d, p + i * 2).map(|e| e as usize)).collect::<Option<_>>()?;
        p += n * 2;
        p += 2 + u16_at(d, p)? as usize;
        let count = ends.last()? + 1;
        let mut flags = Vec::with_capacity(count);
        while flags.len() < count {
            let f = *d.get(p)?;
            p += 1;
            flags.push(f);
            if f & 8 != 0 {
                (0..*d.get(p)?).for_each(|_| flags.push(f));
                p += 1;
            }
        }
        let mut axis = |short: u8, same: u8| -> Option<Vec<f32>> {
            let mut v = 0i32;
            let mut out = Vec::with_capacity(count);
            for f in &flags[..count] {
                if f & short != 0 {
                    let x = i32::from(*d.get(p)?);
                    p += 1;
                    v += if f & same != 0 { x } else { -x };
                } else if f & same == 0 {
                    v += i32::from(i16_at(d, p)?);
                    p += 2;
                }
                out.push(v as f32);
            }
            Some(out)
        };
        let (xs, ys) = (axis(2, 16)?, axis(4, 32)?);
        let mut start = 0;
        for end in ends {
            if end < start || end >= count {
                break;
            }
            let len = end + 1 - start;
            let pt = |i: usize| {
                let i = start + i % len;
                let (x, y) = m.at(xs[i], ys[i]);
                (x, y, flags[i] & 1 != 0)
            };
            let mid = |a: (f32, f32, bool), b: (f32, f32, bool)| ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
            let first = (0..len).find(|i| pt(*i).2);
            let (sx, sy) = first.map_or_else(|| mid(pt(0), pt(len - 1)), |i| (pt(i).0, pt(i).1));
            let from = first.map_or(0, |i| i + 1);
            out.move_to(sx, sy);
            let mut ctrl: Option<(f32, f32, bool)> = None;
            // Die Schritte der Kurven richten sich nach der Größe; hier wird vergrößert gerechnet.
            let mut curve = |c: (f32, f32, bool), x: f32, y: f32| {
                let (px, py) = out.lines.last().and_then(|l| l.last()).copied().unwrap_or((sx, sy));
                for k in 1..=6 {
                    let t = k as f32 / 6.0;
                    let q = 1.0 - t;
                    out.line_to(q * q * px + 2.0 * q * t * c.0 + t * t * x, q * q * py + 2.0 * q * t * c.1 + t * t * y);
                }
            };
            let steps = if first.is_some() { len - 1 } else { len };
            for i in from..from + steps {
                let q = pt(i);
                match (ctrl, q.2) {
                    (Some(c), true) => {
                        curve(c, q.0, q.1);
                        ctrl = None;
                    }
                    (Some(c), false) => {
                        let (x, y) = mid(c, q);
                        curve(c, x, y);
                        ctrl = Some(q);
                    }
                    (None, true) => curve((q.0, q.1, true), q.0, q.1),
                    (None, false) => ctrl = Some(q),
                }
            }
            if let Some(c) = ctrl {
                curve(c, sx, sy);
            }
            start = end + 1;
        }
        Some(())
    }
}

// ---------- Installierte Schriften ----------

fn describe(path: PathBuf, index: usize, d: &[u8]) -> Option<Face> {
    let t = tables(d, index)?;
    t.get(b"glyf")?;
    let name = t.get(b"name")?.0;
    let store = name + u16_at(d, name + 4)? as usize;
    // 16 ist der Familienname ohne Schnitt, 1 der alte mit höchstens vier Schnitten.
    let mut family: Option<(u16, String)> = None;
    for i in 0..u16_at(d, name + 2)? as usize {
        let r = name + 6 + i * 12;
        let (platform, lang, id) = (u16_at(d, r)?, u16_at(d, r + 4)?, u16_at(d, r + 6)?);
        if platform != 3 || !(id == 1 || id == 16) || (lang != 0x409 && family.is_some()) {
            continue;
        }
        let (len, off) = (u16_at(d, r + 8)? as usize, u16_at(d, r + 10)? as usize);
        let raw: Vec<u16> = d.get(store + off..store + off + len)?.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        if family.as_ref().is_none_or(|f| id > f.0) {
            family = Some((id, String::from_utf16_lossy(&raw).to_lowercase()));
        }
    }
    let os2 = t.get(b"OS/2").map(|o| o.0);
    let weight = os2.and_then(|o| u16_at(d, o + 4)).unwrap_or(400);
    let italic = os2.and_then(|o| u16_at(d, o + 62)).is_some_and(|f| f & 0x201 != 0);
    Some(Face { family: family?.1, weight, italic, path, index })
}

/// Liest nur die Köpfe der Dateien, das geht auch bei hunderten Schriften schnell.
pub fn installed() -> Vec<Face> {
    let mut dirs: Vec<PathBuf> = if cfg!(windows) {
        let win = std::env::var_os("WINDIR").map_or_else(|| PathBuf::from("C:\\Windows"), PathBuf::from);
        let own = std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Microsoft\\Windows\\Fonts"));
        [Some(win.join("Fonts")), own].into_iter().flatten().collect()
    } else {
        vec!["/usr/share/fonts".into(), "/system/fonts".into(), "/usr/local/share/fonts".into()]
    };
    let mut out = Vec::new();
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                dirs.push(p);
                continue;
            }
            let ext = p.extension().map(|e| e.to_ascii_lowercase().to_string_lossy().into_owned()).unwrap_or_default();
            if !matches!(ext.as_str(), "ttf" | "ttc") {
                continue;
            }
            let Ok(d) = std::fs::read(&p) else { continue };
            let n = if d.starts_with(b"ttcf") { u32_at(&d, 8).unwrap_or(0).min(32) } else { 1 };
            out.extend((0..n).filter_map(|i| describe(p.clone(), i, &d)));
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

type GlyphKey = (usize, u16, u32, u8, bool);

/// Alle Schriften samt fertig gezeichneter Zeichen.
pub struct Fonts {
    faces: Vec<Face>,
    loaded: RefCell<HashMap<usize, Option<Rc<Font>>>>,
    web: RefCell<Vec<(String, u16, bool, Rc<Font>)>>,
    picks: RefCell<HashMap<(String, u16, bool), Vec<Pick>>>,
    fallback: RefCell<HashMap<(char, bool), Option<Rc<Font>>>>,
    masks: RefCell<HashMap<GlyphKey, Rc<Mask>>>,
}

#[derive(Clone)]
pub struct Pick {
    pub font: Rc<Font>,
    /// Kein fetter oder schräger Schnitt da: nachahmen
    pub bold: bool,
    pub slant: bool,
}

/// Ein gesetztes Zeichen: Umriss und Lage, x ab Textanfang.
#[derive(Clone)]
pub struct Glyph {
    pub pick: Pick,
    pub id: u16,
    pub x: f32,
}

impl Default for Fonts {
    fn default() -> Self {
        Fonts::new(installed())
    }
}

impl Fonts {
    pub fn new(faces: Vec<Face>) -> Fonts {
        Fonts { faces, loaded: RefCell::default(), web: RefCell::default(), picks: RefCell::default(), fallback: RefCell::default(), masks: RefCell::default() }
    }

    fn load(&self, i: usize) -> Option<Rc<Font>> {
        self.loaded.borrow_mut().entry(i).or_insert_with(|| Font::new(std::fs::read(&self.faces[i].path).ok()?, self.faces[i].index).map(Rc::new)).clone()
    }

    pub fn add_web(&self, family: &str, weight: u16, italic: bool, data: Vec<u8>) -> bool {
        let Some(f) = Font::new(data, 0) else { return false };
        self.web.borrow_mut().push((family.to_lowercase(), weight, italic, Rc::new(f)));
        self.picks.borrow_mut().clear();
        true
    }

    /// Passende Schriften in der Reihenfolge der Wünsche.
    pub fn pick(&self, families: &[String], weight: u16, italic: bool) -> Vec<Pick> {
        let key = (families.join(","), weight, italic);
        if let Some(p) = self.picks.borrow().get(&key) {
            return p.clone();
        }
        let mut out: Vec<Pick> = Vec::new();
        let score = |w: u16, i: bool| u32::from(w.abs_diff(weight)) * 2 + if (w > 500) == (weight > 500) { 0 } else { 200 } + if i == italic { 0 } else { 1000 };
        let make = |font: Rc<Font>, w: u16, i: bool| Pick { font, bold: weight >= 600 && w < 600, slant: italic && !i };
        let generic = |f: &str| -> &'static [&'static str] {
            match f {
                "serif" | "ui-serif" | "times" => &["times new roman", "dejavu serif", "noto serif", "liberation serif"],
                "monospace" | "ui-monospace" | "courier" => &["consolas", "courier new", "dejavu sans mono", "liberation mono"],
                "sans-serif" | "system-ui" | "ui-sans-serif" | "-apple-system" | "blinkmacsystemfont" | "ui-rounded" | "helvetica" | "helvetica neue" | "arial" => &["segoe ui", "arial", "roboto", "dejavu sans", "liberation sans"],
                "emoji" => &["segoe ui emoji", "segoe ui symbol"],
                _ => &[],
            }
        };
        let last = ["sans-serif".to_string()];
        for f in families.iter().chain(&last) {
            let web = self.web.borrow();
            if let Some(w) = web.iter().filter(|w| w.0 == *f).min_by_key(|w| score(w.1, w.2)) {
                out.push(make(w.3.clone(), w.1, w.2));
                continue;
            }
            for name in [f.as_str()].into_iter().chain(generic(f).iter().copied()) {
                let best = (0..self.faces.len()).filter(|i| self.faces[*i].family == name).min_by_key(|i| score(self.faces[*i].weight, self.faces[*i].italic));
                if let Some((i, font)) = best.and_then(|i| Some((i, self.load(i)?))) {
                    out.push(make(font, self.faces[i].weight, self.faces[i].italic));
                    break;
                }
            }
        }
        self.picks.borrow_mut().insert(key, out.clone());
        out
    }

    /// Sucht für ein seltenes Zeichen irgendeine Schrift, die es kennt.
    fn rescue(&self, c: char) -> Option<Rc<Font>> {
        if let Some(f) = self.fallback.borrow().get(&(c, false)) {
            return f.clone();
        }
        let first = ["segoe ui symbol", "segoe ui emoji", "yu gothic", "microsoft yahei", "malgun gothic", "segoe ui historic", "nirmala ui", "noto sans"];
        let rank = |i: &usize| first.iter().position(|f| self.faces[*i].family == *f).unwrap_or(99);
        let mut order: Vec<usize> = (0..self.faces.len()).collect();
        order.sort_by_key(rank);
        let found = order.into_iter().take(400).filter_map(|i| self.load(i)).find(|f| f.glyph(c) != 0);
        self.fallback.borrow_mut().insert((c, false), found.clone());
        found
    }

    /// Setzt einen Text; liefert die Zeichen und die Breite.
    pub fn shape(&self, text: &str, picks: &[Pick], size: f32, spacing: f32, word: f32) -> (Vec<Glyph>, f32) {
        let mut out: Vec<Glyph> = Vec::with_capacity(text.len());
        let mut x = 0.0;
        for c in text.chars() {
            if matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2060}' | '\u{feff}' | '\u{fe00}'..='\u{fe0f}' | '\n' | '\r') {
                continue;
            }
            let c = if c == '\t' || c == '\u{a0}' { ' ' } else { c };
            let pick = picks.iter().find(|p| p.font.glyph(c) != 0).cloned();
            let pick = pick.or_else(|| self.rescue(c).map(|font| Pick { font, bold: false, slant: false })).or_else(|| picks.first().cloned());
            let Some(pick) = pick else { continue };
            let id = pick.font.glyph(c);
            if let Some(last) = out.last().filter(|l| Rc::ptr_eq(&l.pick.font, &pick.font)) {
                x += pick.font.kern(last.id, id) * size;
            }
            let wide = pick.font.advance(id) * size + spacing + if c == ' ' { word } else { 0.0 };
            out.push(Glyph { pick, id, x });
            x += wide;
        }
        (out, x)
    }

    /// Fertig gezeichnetes Zeichen; die Lage zwischen Bildpunkten wird auf Viertel gerundet.
    pub fn mask(&self, g: &Glyph, size: f32, x: f32) -> Rc<Mask> {
        let sub = ((x - x.floor()) * 4.0) as u8;
        let key = (Rc::as_ptr(&g.pick.font) as usize, g.id, size.to_bits(), sub | if g.pick.bold { 16 } else { 0 }, g.pick.slant);
        if let Some(m) = self.masks.borrow().get(&key) {
            return m.clone();
        }
        let m = Matrix::shift(f32::from(sub) / 4.0, 0.0);
        let path = outline(g, size).apply(&m);
        let mask = Rc::new(Mask::fill(&path, &Rect { x0: -4096.0, y0: -4096.0, x1: 4096.0, y1: 4096.0 }, false));
        let mut all = self.masks.borrow_mut();
        if all.len() > 20_000 {
            all.clear();
        }
        all.insert(key, mask.clone());
        mask
    }
}

/// Umriss in Bildpunkten, samt nachgeahmter Schnitte.
pub fn outline(g: &Glyph, size: f32) -> Path {
    let slant = if g.pick.slant { -0.21 } else { 0.0 };
    let p = g.pick.font.outline(g.id).apply(&Matrix([size, 0.0, slant * size, size, 0.0, 0.0]));
    if !g.pick.bold {
        return p;
    }
    let second = p.apply(&Matrix::shift(size / 28.0, 0.0));
    p.and(second)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measures_and_draws_text() {
        let fonts = Fonts::default();
        let picks = fonts.pick(&["gibt es nicht".into(), "sans-serif".into()], 400, false);
        assert!(!picks.is_empty(), "keine Schrift gefunden");
        let (glyphs, wide) = fonts.shape("Hallo Welt", &picks, 20.0, 0.0, 0.0);
        assert_eq!(glyphs.len(), 10);
        assert!((60.0..140.0).contains(&wide), "{wide}");
        assert_eq!(fonts.shape("a\u{ad}b", &picks, 20.0, 0.0, 0.0).0.len(), 2);
        let m = fonts.mask(&glyphs[0], 20.0, 0.0);
        let ink: u32 = m.data.iter().map(|v| u32::from(*v)).sum();
        assert!(m.height > 10 && m.y < -10 && ink > 5000, "{} {} {ink}", m.height, m.y);
        // „o“ hat ein Loch in der Mitte.
        let o = fonts.mask(&glyphs[4], 40.0, 0.0);
        assert!(o.at(o.x + o.width as i32 / 2, o.y + o.height as i32 / 2) < 40);
    }

    #[test]
    fn survives_broken_files() {
        let Some(f) = installed().into_iter().next() else { return };
        let d = std::fs::read(f.path).unwrap();
        for cut in [0, 3, 12, 100, d.len() / 2] {
            if let Some(f) = Font::new(d[..cut].to_vec(), 0) {
                (0..200).for_each(|g| drop(f.outline(g)));
            }
        }
        assert!(Font::new(b"wOFF".to_vec(), 0).is_none());
    }
}
