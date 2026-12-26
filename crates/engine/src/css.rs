//! Liest Stylesheets und prüft, welche Regeln zu einem Element gehören.

use crate::dom::{Dom, Id, Kind, ROOT};
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
pub struct Decl {
    pub name: String,
    pub value: String,
    pub important: bool,
}

#[derive(Clone, Debug)]
pub struct Rule {
    pub selector: Selector,
    pub decls: std::rc::Rc<Vec<Decl>>,
    /// Alle Bedingungen ringsum müssen gelten.
    pub media: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Sheet {
    pub rules: Vec<Rule>,
    pub imports: Vec<String>,
    pub fonts: Vec<Vec<Decl>>,
    /// Name → Schritte (0 bis 1) mit ihren Werten.
    pub keyframes: HashMap<String, Vec<(f32, Vec<Decl>)>>,
}

/// Was Media-Abfragen und Zustands-Selektoren über die Umgebung wissen müssen.
#[derive(Clone, Debug, Default)]
pub struct Env {
    pub width: f32,
    pub height: f32,
    pub dark: bool,
    pub hover: Option<Id>,
    pub active: Option<Id>,
    pub focus: Option<Id>,
    pub target: Option<String>,
    /// Bezugselement für `:scope` in `querySelector`
    pub scope: Option<Id>,
    /// Angemeldete eigene Elemente, für `:defined`
    pub known: std::collections::HashSet<String>,
}

pub fn parse(source: &str) -> Sheet {
    let mut sheet = Sheet::default();
    let clean = strip_comments(source);
    rules(&clean, &[], None, &mut sheet, 0);
    sheet
}

fn strip_comments(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(p) = rest.find("/*") {
        out.push_str(&rest[..p]);
        rest = rest[p + 2..].find("*/").map_or("", |e| &rest[p + 4 + e..]);
    }
    out + rest
}

/// Sucht `stops` außerhalb von Klammern und Anführungszeichen.
fn scan(s: &str, stops: &[u8]) -> Option<usize> {
    let b = s.as_bytes();
    let (mut depth, mut i) = (0i32, 0);
    while i < b.len() {
        match b[i] {
            c if depth == 0 && stops.contains(&c) => return Some(i),
            b'\\' => i += 1,
            q @ (b'"' | b'\'') => {
                i += 1;
                while i < b.len() && b[i] != q && b[i] != b'\n' {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
            }
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = (depth - 1).max(0),
            _ => {}
        }
        i += 1;
    }
    None
}

pub fn split(s: &str, by: u8) -> Vec<&str> {
    let (mut out, mut rest) = (Vec::new(), s);
    while let Some(p) = scan(rest, &[by]) {
        out.push(rest[..p].trim());
        rest = &rest[p + 1..];
    }
    out.push(rest.trim());
    out
}

/// Zerlegt an Leerraum außerhalb von Klammern.
pub fn words(s: &str) -> Vec<&str> {
    let (mut out, mut rest) = (Vec::new(), s.trim());
    while !rest.is_empty() {
        let p = scan(rest, b" \t\n\r\x0c").unwrap_or(rest.len());
        out.push(&rest[..p]);
        rest = rest[p..].trim_start();
    }
    out
}

fn rules(s: &str, media: &[String], parent: Option<&str>, sheet: &mut Sheet, depth: usize) {
    if depth > 32 {
        return;
    }
    let mut rest = s;
    // Eigene Werte zwischen verschachtelten Regeln.
    let mut own = String::new();
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == ';' || c == '}');
        if let Some(r) = rest.strip_prefix("<!--").or_else(|| rest.strip_prefix("-->")) {
            rest = r;
            continue;
        }
        if rest.is_empty() {
            break;
        }
        let Some(p) = scan(rest, b"{;") else {
            own.push_str(rest);
            break;
        };
        let head = rest[..p].trim();
        if rest.as_bytes()[p] == b';' {
            if let Some(url) = head.strip_prefix("@import") {
                let mut parts = words(url).into_iter();
                let url = parts.next().unwrap_or("");
                let when = parts.collect::<Vec<_>>().join(" ");
                if when.is_empty() || !when.contains("print") {
                    sheet.imports.push(unquote(url.strip_prefix("url(").and_then(|u| u.strip_suffix(')')).unwrap_or(url)));
                }
            } else if !head.starts_with('@') {
                own.push_str(head);
                own.push(';');
            }
            rest = &rest[p + 1..];
            continue;
        }
        let inner = &rest[p + 1..];
        let end = scan(inner, b"}").unwrap_or(inner.len());
        let body = &inner[..end];
        rest = inner.get(end + 1..).unwrap_or("");
        let Some(at) = head.strip_prefix('@') else {
            let selector = match parent {
                Some(p) => split(head, b',').iter().map(|h| nest(h, p)).collect::<Vec<_>>().join(","),
                None => head.to_string(),
            };
            rules(body, media, Some(&selector), sheet, depth + 1);
            continue;
        };
        let (name, cond) = at.split_at(at.find(|c: char| c.is_whitespace() || c == '(').unwrap_or(at.len()));
        let cond = cond.trim();
        match name {
            "media" => {
                let mut m = media.to_vec();
                m.push(cond.to_ascii_lowercase());
                group(body, &m, parent, sheet, depth);
            }
            "supports" if supports(cond) => group(body, media, parent, sheet, depth),
            "layer" | "scope" | "starting-style" if name == "layer" => group(body, media, parent, sheet, depth),
            "font-face" => sheet.fonts.push(declarations(body)),
            "keyframes" | "-webkit-keyframes" => {
                let mut frames = Vec::new();
                let mut r = body;
                while let Some(p) = r.find('{') {
                    let e = r[p..].find('}').map_or(r.len(), |e| p + e);
                    let decls = declarations(&r[p + 1..e]);
                    for k in r[..p].split(',').map(str::trim) {
                        let at = match k {
                            "from" => Some(0.0),
                            "to" => Some(1.0),
                            _ => k.strip_suffix('%').and_then(|n| n.trim().parse::<f32>().ok()).map(|n| n / 100.0),
                        };
                        frames.extend(at.map(|a| (a, decls.clone())));
                    }
                    r = r.get(e + 1..).unwrap_or("");
                }
                frames.sort_by(|a, b| a.0.total_cmp(&b.0));
                sheet.keyframes.insert(unquote(cond), frames);
            }
            _ => {}
        }
    }
    if let Some(selector) = parent {
        let decls = declarations(&own);
        if !decls.is_empty() {
            let decls = std::rc::Rc::new(decls);
            // Eigene Werte stehen vor den verschachtelten Regeln; bei gleichem Gewicht gewinnen letztere.
            let list = split(selector, b',');
            sheet.rules.extend(list.iter().filter_map(|s| Selector::parse(s)).map(|mut selector| {
                // Der Rollbalken ist kein eigener Kasten; wer ihn so ausblendet, meint `scrollbar-width: none`.
                let gone = |d: &Decl| matches!((d.name.as_str(), d.value.as_str()), ("display", "none") | ("width" | "height", "0" | "0px"));
                let hide = selector.pseudo.as_deref() == Some("-webkit-scrollbar") && decls.iter().any(gone);
                let decls = if hide {
                    selector.pseudo = None;
                    std::rc::Rc::new(vec![Decl { name: "scrollbar-width".into(), value: "none".into(), important: false }])
                } else {
                    decls.clone()
                };
                Rule { selector, decls, media: media.to_vec() }
            }));
        }
    }
}

/// Eine Gruppe wie `@media`: in einer Regel verschachtelt gelten ihre Werte für den äußeren Selektor.
fn group(body: &str, media: &[String], parent: Option<&str>, sheet: &mut Sheet, depth: usize) {
    rules(body, media, parent, sheet, depth + 1);
}

fn nest(selector: &str, parent: &str) -> String {
    let outer = if parent.contains(',') { format!(":is({parent})") } else { parent.to_string() };
    if selector.contains('&') { selector.replace('&', &outer) } else { format!("{outer} {selector}") }
}

pub fn declarations(s: &str) -> Vec<Decl> {
    let list = split(s, b';').into_iter().filter_map(|d| {
        let (name, value) = d.split_once(':')?;
        let name = name.trim();
        let name = if name.starts_with("--") { name.to_string() } else { name.to_ascii_lowercase() };
        let mut value = value.trim();
        let mut important = false;
        if let Some(v) = value.rfind('!').filter(|p| value[p + 1..].trim().eq_ignore_ascii_case("important")) {
            value = value[..v].trim_end();
            important = true;
        }
        let ok = !name.is_empty() && !name.contains(|c: char| c.is_whitespace() || c == '{') && (!value.is_empty() || name.starts_with("--"));
        ok.then(|| Decl { name, value: value.into(), important })
    });
    list.collect()
}

pub fn unquote(s: &str) -> String {
    let s = s.trim();
    let inner = s.strip_prefix('"').and_then(|s| s.strip_suffix('"')).or_else(|| s.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')));
    unescape(inner.unwrap_or(s))
}

/// `\2022` und `\:` in Namen und Texten.
fn unescape(s: &str) -> String {
    if !s.contains('\\') {
        return s.into();
    }
    let mut out = String::new();
    let mut c = s.chars().peekable();
    while let Some(x) = c.next() {
        if x != '\\' {
            out.push(x);
            continue;
        }
        let mut hex = String::new();
        while let Some(h) = c.peek().filter(|h| h.is_ascii_hexdigit() && hex.len() < 6) {
            hex.push(*h);
            c.next();
        }
        if hex.is_empty() {
            out.extend(c.next().filter(|n| *n != '\n'));
        } else {
            c.next_if(|n| n.is_whitespace());
            out.push(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32).unwrap_or('\u{fffd}'));
        }
    }
    out
}

/// `@supports`: Bekannt ist, was `style.rs` auswertet.
fn supports(cond: &str) -> bool {
    let c = cond.trim();
    if let Some(r) = c.strip_prefix("not").filter(|r| r.starts_with([' ', '('])) {
        return !supports(r);
    }
    let w = words(c);
    if w.contains(&"or") {
        return w.split(|x| *x == "or").any(|p| supports(&p.join(" ")));
    }
    if w.contains(&"and") {
        return w.split(|x| *x == "and").all(|p| supports(&p.join(" ")));
    }
    if c.starts_with("selector(") {
        return false;
    }
    match c.strip_prefix('(').and_then(|c| c.strip_suffix(')')) {
        Some(inner) if inner.trim_start().starts_with('(') || inner.trim_start().starts_with("not") => supports(inner),
        Some(inner) => {
            let (name, value) = inner.split_once(':').unwrap_or((inner, ""));
            crate::style::KNOWN.contains(&name.trim()) && !["subgrid", "masonry", "fit-content(", "oklch", "color(", "lab("].iter().any(|x| value.contains(x))
        }
        None => false,
    }
}

// ---------- Media-Abfragen ----------

pub fn media(query: &str, env: &Env) -> bool {
    query.trim().is_empty() || split(query, b',').iter().any(|q| media_one(q, env))
}

fn media_one(q: &str, env: &Env) -> bool {
    let w = words(q);
    if let Some(i) = w.iter().position(|x| *x == "or") {
        return media_one(&w[..i].join(" "), env) || media_one(&w[i + 1..].join(" "), env);
    }
    let not = w.first() == Some(&"not");
    let ok = w.iter().filter(|x| !matches!(**x, "and" | "only" | "not")).all(|x| match *x {
        "all" | "screen" => true,
        x if x.starts_with('(') => {
            let inner = x.trim_start_matches('(').strip_suffix(')').unwrap_or(x).trim();
            // `((min-width: …) and (…))` und `(not (…))`
            if x[1..].trim_start().starts_with('(') || inner.starts_with("not") {
                media_one(x[1..].strip_suffix(')').unwrap_or(&x[1..]), env)
            } else {
                feature(inner, env)
            }
        }
        _ => false,
    });
    ok != not
}

fn feature(f: &str, env: &Env) -> bool {
    let px = |v: &str| -> Option<f32> {
        let v = v.trim();
        let i = v.find(|c: char| c.is_ascii_alphabetic()).unwrap_or(v.len());
        let n: f32 = v[..i].trim().parse().ok()?;
        Some(match &v[i..] {
            "em" | "rem" => n * 16.0,
            _ => n,
        })
    };
    let size = |n: &str| match n.trim() {
        "width" | "device-width" => Some(env.width),
        "height" | "device-height" => Some(env.height),
        _ => None,
    };
    if let Some((name, value)) = f.split_once(':') {
        let (name, value) = (name.trim(), value.trim());
        if let Some(have) = name.strip_prefix("min-").and_then(size) {
            return px(value).is_some_and(|v| have >= v);
        }
        if let Some(have) = name.strip_prefix("max-").and_then(size) {
            return px(value).is_some_and(|v| have <= v);
        }
        return match name {
            "width" | "height" => size(name) == px(value),
            "prefers-color-scheme" => (value == "dark") == env.dark,
            "orientation" => (value == "landscape") == (env.width >= env.height),
            "hover" | "any-hover" => value == "hover",
            "pointer" | "any-pointer" => value == "fine",
            "prefers-reduced-motion" | "prefers-contrast" | "prefers-reduced-transparency" => value == "no-preference",
            "forced-colors" | "inverted-colors" => value == "none",
            "display-mode" => value == "browser",
            "min-resolution" | "-webkit-min-device-pixel-ratio" => px(value.trim_end_matches("dppx").trim_end_matches('x')).is_some_and(|v| v <= 1.0),
            "max-resolution" | "-webkit-max-device-pixel-ratio" => true,
            _ => false,
        };
    }
    // Neuere Schreibweise: `600px <= width < 900px`
    let mut parts = Vec::new();
    let (mut rest, mut ops) = (f, Vec::new());
    while let Some(p) = rest.find(['<', '>', '=']) {
        parts.push(&rest[..p]);
        let n = if rest[p + 1..].starts_with('=') { 2 } else { 1 };
        ops.push(&rest[p..p + n]);
        rest = &rest[p + n..];
    }
    parts.push(rest);
    if ops.is_empty() {
        return matches!(f, "hover" | "pointer" | "color" | "width" | "height" | "any-hover" | "any-pointer");
    }
    let values: Option<Vec<f32>> = parts.iter().map(|p| size(p).or_else(|| px(p))).collect();
    values.is_some_and(|v| {
        ops.iter().enumerate().all(|(i, op)| match *op {
            "<" => v[i] < v[i + 1],
            "<=" => v[i] <= v[i + 1],
            ">" => v[i] > v[i + 1],
            ">=" => v[i] >= v[i + 1],
            _ => v[i] == v[i + 1],
        })
    })
}

// ---------- Selektoren ----------

#[derive(Clone, Debug, PartialEq)]
enum Part {
    Tag(String),
    Id(String),
    Class(String),
    Attr { name: String, op: char, value: String, fold: bool },
    Is(Vec<Selector>),
    Not(Vec<Selector>),
    Has(Vec<Selector>),
    /// `an+b`, von hinten gezählt, nur gleiche Tags
    Nth { a: i32, b: i32, last: bool, of_type: bool },
    State(&'static str),
    Never,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Selector {
    /// Von rechts nach links; das Zeichen verbindet mit dem nächsten Teil (weiter links).
    parts: Vec<(char, Vec<Part>)>,
    pub weight: (u32, u32, u32),
    /// `before`, `after`, `placeholder` …
    pub pseudo: Option<String>,
}

const STATES: &[&str] = &["root", "hover", "active", "focus", "focus-within", "focus-visible", "checked", "disabled", "enabled", "link", "empty", "target", "scope", "required", "optional", "placeholder-shown", "read-only", "read-write", "defined"];

impl Selector {
    /// Enthält etwas, das es in CSS nicht gibt
    pub fn is_unknown(&self) -> bool {
        self.parts.iter().any(|p| p.1.iter().any(|p| matches!(p, Part::Never)))
    }

    /// Trifft nur den Wirt eines Schattenbaums selbst
    pub fn is_host(&self) -> bool {
        self.parts.len() == 1 && self.parts[0].1.iter().any(|p| matches!(p, Part::Attr { name, .. } if name == "%host"))
    }

    pub fn list(s: &str) -> Vec<Selector> {
        split(s, b',').iter().filter_map(|s| Selector::parse(s)).collect()
    }

    pub fn parse(s: &str) -> Option<Selector> {
        let s = s.trim();
        let mut sel = Selector { parts: Vec::new(), weight: (0, 0, 0), pseudo: None };
        let (mut chain, mut compound): (Vec<(char, Vec<Part>)>, Vec<Part>) = (Vec::new(), Vec::new());
        let mut link = ' ';
        let (b, mut i) = (s.as_bytes(), 0);
        let mut any = false;
        while i < b.len() {
            match b[i] {
                c if c.is_ascii_whitespace() || matches!(c, b'>' | b'+' | b'~') => {
                    let mut next = ' ';
                    while i < b.len() && (b[i].is_ascii_whitespace() || matches!(b[i], b'>' | b'+' | b'~')) {
                        if !b[i].is_ascii_whitespace() {
                            next = b[i] as char;
                        }
                        i += 1;
                    }
                    if any {
                        chain.push((link, std::mem::take(&mut compound)));
                    } else if !chain.is_empty() {
                        return None;
                    }
                    any = false;
                    link = next;
                    continue;
                }
                b'*' => i += 1,
                b'#' | b'.' => {
                    let (name, n) = ident(&s[i + 1..]);
                    if name.is_empty() {
                        return None;
                    }
                    if b[i] == b'#' {
                        sel.weight.0 += 1;
                        compound.push(Part::Id(name));
                    } else {
                        sel.weight.1 += 1;
                        compound.push(Part::Class(name));
                    }
                    i += 1 + n;
                }
                b'[' => {
                    let end = i + 1 + scan(&s[i + 1..], b"]")?;
                    let inner = s[i + 1..end].trim();
                    sel.weight.1 += 1;
                    let part = match inner.find('=') {
                        None => Part::Attr { name: inner.to_ascii_lowercase(), op: '?', value: String::new(), fold: false },
                        Some(p) => {
                            let op = inner[..p].chars().last().filter(|c| "~|^$*".contains(*c));
                            let name = inner[..p - op.map_or(0, |_| 1)].trim().to_ascii_lowercase();
                            let raw = inner[p + 1..].trim();
                            let fold = raw.ends_with(" i") || raw.ends_with("\"i");
                            let raw = if fold || raw.ends_with(" s") { raw[..raw.len() - 1].trim() } else { raw };
                            Part::Attr { name, op: op.unwrap_or('='), value: unquote(raw), fold }
                        }
                    };
                    compound.push(part);
                    i = end + 1;
                }
                b':' => {
                    let double = b.get(i + 1) == Some(&b':');
                    i += 1 + usize::from(double);
                    let (name, n) = ident(&s[i..]);
                    i += n;
                    let mut arg = "";
                    if b.get(i) == Some(&b'(') {
                        let end = i + 1 + scan(&s[i + 1..], b")")?;
                        arg = s[i + 1..end].trim();
                        i = end + 1;
                    }
                    let name = name.to_ascii_lowercase();
                    if double || matches!(name.as_str(), "before" | "after" | "first-line" | "first-letter") {
                        sel.weight.2 += 1;
                        sel.pseudo = Some(name);
                        any = true;
                        continue;
                    }
                    if name != "where" && !matches!(name.as_str(), "is" | "not" | "has" | "matches" | "-webkit-any") {
                        sel.weight.1 += 1;
                    }
                    let nested = |arg: &str, sel: &mut Selector| {
                        let list = Selector::list(arg);
                        let w = list.iter().map(|s| s.weight).max().unwrap_or_default();
                        sel.weight = (sel.weight.0 + w.0, sel.weight.1 + w.1, sel.weight.2 + w.2);
                        list
                    };
                    let part = match name.as_str() {
                        "is" | "matches" | "-webkit-any" => Part::Is(nested(arg, &mut sel)),
                        "where" => Part::Is(Selector::list(arg)),
                        "not" => Part::Not(nested(arg, &mut sel)),
                        "has" => Part::Has(nested(&split(arg, b',').iter().map(|a| if a.starts_with(['>', '+', '~']) { a.to_string() } else { format!(" {a}") }).collect::<Vec<_>>().join(","), &mut sel)),
                        "first-child" => Part::Nth { a: 0, b: 1, last: false, of_type: false },
                        "last-child" => Part::Nth { a: 0, b: 1, last: true, of_type: false },
                        "first-of-type" => Part::Nth { a: 0, b: 1, last: false, of_type: true },
                        "last-of-type" => Part::Nth { a: 0, b: 1, last: true, of_type: true },
                        "only-child" | "only-of-type" => {
                            let of_type = name == "only-of-type";
                            compound.push(Part::Nth { a: 0, b: 1, last: false, of_type });
                            Part::Nth { a: 0, b: 1, last: true, of_type }
                        }
                        "nth-child" | "nth-last-child" | "nth-of-type" | "nth-last-of-type" => {
                            let (a, b) = nth(arg)?;
                            Part::Nth { a, b, last: name.contains("last"), of_type: name.contains("type") }
                        }
                        "any-link" => Part::State("link"),
                        "lang" => Part::Attr { name: "lang".into(), op: '|', value: unquote(arg), fold: true },
                        "popover-open" => Part::Attr { name: "popover-open".into(), op: '?', value: String::new(), fold: false },
                        "modal" => Part::Attr { name: "%modal".into(), op: '?', value: String::new(), fold: false },
                        // Gibt es, trifft hier aber nie zu.
                        "fullscreen" | "autofill" | "-webkit-autofill" | "visited" | "host" | "picture-in-picture" | "user-invalid" | "-webkit-full-screen" | "default" | "playing" | "paused" => Part::Is(Vec::new()),
                        n => STATES.iter().find(|s| **s == n).map_or(Part::Never, |s| Part::State(s)),
                    };
                    compound.push(part);
                }
                _ => {
                    let (name, n) = ident(&s[i..]);
                    if n == 0 {
                        return None;
                    }
                    sel.weight.2 += 1;
                    compound.push(Part::Tag(name.to_ascii_lowercase()));
                    i += n;
                }
            }
            any = true;
        }
        if !any {
            return None;
        }
        chain.push((link, compound));
        // Jeder Teil merkt sich, womit er an seinem linken Nachbarn hängt.
        chain.reverse();
        sel.parts = chain;
        Some(sel)
    }

    /// Was in den Vorfahren vorkommen muss, damit die Regel überhaupt treffen kann
    pub fn needs(&self) -> Vec<u32> {
        let mut out = Vec::new();
        for (i, (_, compound)) in self.parts.iter().enumerate().skip(1) {
            if matches!(self.parts[i - 1].0, '+' | '~') {
                continue;
            }
            out.extend(compound.iter().filter_map(|p| match p {
                Part::Id(n) => Some(Sieve::code('#', n)),
                Part::Class(n) => Some(Sieve::code('.', n)),
                Part::Tag(n) => Some(Sieve::code('<', n)),
                _ => None,
            }));
        }
        out
    }

    pub fn matches(&self, dom: &Dom, id: Id, env: &Env) -> bool {
        self.from(0, dom, id, env, None)
    }

    fn from(&self, i: usize, dom: &Dom, id: Id, env: &Env, scope: Option<Id>) -> bool {
        let (link, compound) = &self.parts[i];
        if !dom.is_element(id) || !compound.iter().all(|p| part(p, dom, id, env)) {
            return false;
        }
        let last = i + 1 == self.parts.len();
        let test = |n: Id| if last { Some(n) == scope } else { self.from(i + 1, dom, n, env, scope) };
        if last && scope.is_none() {
            return true;
        }
        match link {
            '>' => dom.node(id).parent.is_some_and(test),
            '+' => before(dom, id).next().is_some_and(test),
            '~' => before(dom, id).any(test),
            _ => dom.ancestors(id).any(test),
        }
    }

    /// Woran die Regel frühestens scheitert: Kennung, Klasse oder Tag des Elements selbst.
    pub fn key(&self) -> Key<'_> {
        let own = &self.parts[0].1;
        let id = own.iter().find_map(|p| if let Part::Id(n) = p { Some(Key::Id(n)) } else { None });
        let class = || own.iter().find_map(|p| if let Part::Class(n) = p { Some(Key::Class(n)) } else { None });
        let tag = || own.iter().find_map(|p| if let Part::Tag(n) = p { Some(Key::Tag(n)) } else { None });
        let attr = || own.iter().find_map(|p| if let Part::Attr { name, .. } = p { Some(Key::Attr(name)) } else { None });
        id.or_else(class).or_else(tag).or_else(attr).unwrap_or(Key::Any)
    }

    /// Trägt ein, auf wen Änderungen an den einzelnen Teilen wirken. `base` gilt für verschachtelte Regeln wie in `:is()`.
    pub fn spread(&self, base: u8, out: &mut Spread) {
        let mut far = base;
        for (i, (link, compound)) in self.parts.iter().enumerate() {
            let names = names(compound);
            for p in compound {
                if let Some(c) = p.code() {
                    let others = names.iter().copied().filter(|n| *n != c).collect();
                    let test = if let Part::Attr { op, value, fold, .. } = p { Some((*op, value.clone(), *fold)) } else { None };
                    let w = Wake { names: others, how: far, test };
                    let l = out.codes.entry(c).or_default();
                    if !l.contains(&w) {
                        l.push(w);
                    }
                }
                match p {
                    Part::Is(l) | Part::Not(l) => l.iter().for_each(|s| s.spread(far, out)),
                    Part::Has(l) => {
                        let mut h = Has { names: names.clone(), how: far, ..Has::default() };
                        l.iter().for_each(|s| s.inside(&mut h));
                        h.inner.sort_unstable();
                        h.inner.dedup();
                        if !out.has.contains(&h) {
                            out.has.push(h);
                        }
                    }
                    _ => {}
                }
            }
            // Wer an der Stelle unter den Geschwistern hängt, muss bei neuen Nachbarn noch einmal geprüft werden.
            if compound.iter().any(|p| matches!(p, Part::Nth { .. })) || (matches!(link, '+' | '~') && i + 1 < self.parts.len()) {
                let k = (names, far);
                if !out.kin.contains(&k) {
                    out.kin.push(k);
                }
            }
            far |= if matches!(link, '+' | '~') { SIDE } else { DOWN };
        }
    }

    /// Alles, was in `:has(…)` vorkommt
    fn inside(&self, h: &mut Has) {
        for (link, compound) in &self.parts {
            h.side |= matches!(link, '+' | '~');
            h.vague |= names(compound).is_empty();
            for p in compound {
                h.inner.extend(p.code());
                match p {
                    Part::Is(l) | Part::Not(l) | Part::Has(l) => l.iter().for_each(|s| s.inside(h)),
                    Part::Nth { .. } | Part::State("empty") => h.vague = true,
                    _ => {}
                }
            }
        }
    }

    /// Ob das Zeigen mit der Maus etwas ändern kann.
    pub fn uses_hover(&self) -> bool {
        self.parts.iter().flat_map(|p| &p.1).any(|p| match p {
            Part::State(s) => *s == "hover" || *s == "active",
            Part::Is(l) | Part::Not(l) | Part::Has(l) => l.iter().any(Selector::uses_hover),
            _ => false,
        })
    }
}

/// Wirkt auf alles unterhalb
pub const DOWN: u8 = 1;
/// Wirkt auf Geschwister
pub const SIDE: u8 = 2;

/// Eine Stelle in den Regeln, an der ein Name vorkommt
#[derive(Debug, PartialEq)]
pub struct Wake {
    /// Was das Element an derselben Stelle noch tragen muss
    names: Vec<u32>,
    how: u8,
    /// Vergleich bei Attributen
    test: Option<(char, String, bool)>,
}

/// Eine Regel mit `:has(…)`
#[derive(Debug, Default, PartialEq)]
pub struct Has {
    /// Was das Element trägt, an dem `:has` steht
    pub names: Vec<u32>,
    pub how: u8,
    /// Was darin vorkommt; `vague`: auch Elemente ohne bestimmten Namen; `side`: auch Geschwister
    pub inner: Vec<u32>,
    pub vague: bool,
    pub side: bool,
}

/// Auf wen Änderungen wirken
#[derive(Debug, Default)]
pub struct Spread {
    /// Je Name: Tag, Klasse, Kennung, Attribut oder Zustand
    pub codes: HashMap<u32, Vec<Wake>>,
    /// Elemente mit diesen Namen hängen an ihrer Stelle unter den Geschwistern.
    pub kin: Vec<(Vec<u32>, u8)>,
    pub has: Vec<Has>,
}

impl Spread {
    /// Wohin es wirkt, wenn sich dieser Name an einem Element mit den Namen `have` ändert
    pub fn of(&self, code: u32, have: &[u32]) -> u8 {
        self.codes.get(&code).map_or(0, |l| l.iter().filter(|w| w.names.iter().all(|n| have.contains(n))).fold(0, |a, w| a | w.how))
    }

    /// Dasselbe für den Wert eines Attributs: zählt nur, wo der Vergleich jetzt anders ausgeht.
    pub fn value(&self, name: &str, old: Option<&str>, new: Option<&str>, have: &[u32]) -> u8 {
        let Some(l) = self.codes.get(&Sieve::code('[', name)) else { return 0 };
        let on = |w: &Wake, v: Option<&str>| v.is_some_and(|v| w.test.as_ref().is_none_or(|t| fits(t.0, &t.1, t.2, v)));
        l.iter().filter(|w| on(w, old) != on(w, new) && w.names.iter().all(|n| have.contains(n))).fold(0, |a, w| a | w.how)
    }
}

/// Tag, Klassen, Kennung und Attribute, die ein Element an dieser Stelle tragen muss
fn names(compound: &[Part]) -> Vec<u32> {
    compound.iter().filter(|p| !matches!(p, Part::State(_))).filter_map(Part::code).collect()
}

fn fits(op: char, value: &str, fold: bool, have: &str) -> bool {
    let low = fold.then(|| (have.to_lowercase(), value.to_lowercase()));
    let (h, v) = low.as_ref().map_or((have, value), |l| (&l.0, &l.1));
    match op {
        '?' => true,
        '=' => h == v,
        '~' => h.split_ascii_whitespace().any(|w| w == v),
        '|' => h == v || h.strip_prefix(v).is_some_and(|r| r.starts_with('-')),
        '^' => !v.is_empty() && h.starts_with(v),
        '$' => !v.is_empty() && h.ends_with(v),
        _ => !v.is_empty() && h.contains(v),
    }
}

/// Alle Namen eines Elements, wie `Spread` sie kennt
pub fn codes(dom: &Dom, id: Id) -> Vec<u32> {
    let mut out = vec![Sieve::code('<', dom.tag(id))];
    if let Kind::Element { attrs, .. } = &dom.node(id).kind {
        for (n, v) in attrs {
            out.push(Sieve::code('[', n));
            match n.as_str() {
                "id" => out.push(Sieve::code('#', v)),
                "class" => out.extend(v.split_ascii_whitespace().map(|c| Sieve::code('.', c))),
                _ => {}
            }
        }
    }
    out
}

impl Part {
    fn code(&self) -> Option<u32> {
        Some(match self {
            Part::Tag(n) => Sieve::code('<', n),
            Part::Id(n) => Sieve::code('#', n),
            Part::Class(n) => Sieve::code('.', n),
            Part::Attr { name, .. } => Sieve::code('[', name),
            Part::State(n) => Sieve::code(':', n),
            _ => return None,
        })
    }
}

/// Grobes Sieb über Tags, Klassen und Kennungen aller Vorfahren: Sagt es Nein, kommt der Name dort sicher nicht vor.
#[derive(Clone, Copy, Debug, Default)]
pub struct Sieve([u64; 16]);

impl Sieve {
    pub fn code(kind: char, name: &str) -> u32 {
        name.bytes().fold((0x811c_9dc5 ^ kind as u32).wrapping_mul(0x0100_0193), |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193))
    }

    pub fn add(&mut self, dom: &Dom, id: Id) {
        let mut put = |h: u32| {
            for h in [h, h >> 12] {
                self.0[(h >> 6 & 15) as usize] |= 1 << (h & 63);
            }
        };
        put(Sieve::code('<', dom.tag(id)));
        if let Some(i) = dom.attr(id, "id") {
            put(Sieve::code('#', i));
        }
        for c in dom.attr(id, "class").unwrap_or("").split_ascii_whitespace() {
            put(Sieve::code('.', c));
        }
    }

    pub fn may(&self, needs: &[u32]) -> bool {
        needs.iter().all(|h| [*h, h >> 12].iter().all(|h| self.0[(h >> 6 & 15) as usize] >> (h & 63) & 1 == 1))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Key<'a> {
    Id(&'a str),
    Class(&'a str),
    Tag(&'a str),
    Attr(&'a str),
    Any,
}

fn ident(s: &str) -> (String, usize) {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() && (b[i].is_ascii_alphanumeric() || matches!(b[i], b'-' | b'_' | b'\\') || b[i] >= 0x80) {
        if b[i] == b'\\' {
            i += 1;
            let hex = b[i..].iter().take(6).take_while(|c| c.is_ascii_hexdigit()).count();
            if hex > 0 {
                i += hex + usize::from(b.get(i + hex) == Some(&b' '));
            } else {
                i += s[i..].chars().next().map_or(0, char::len_utf8);
            }
        } else {
            i += 1;
        }
    }
    (unescape(&s[..i]), i)
}

fn nth(arg: &str) -> Option<(i32, i32)> {
    let a = arg.split(" of ").next()?.replace(char::is_whitespace, "").to_ascii_lowercase();
    match a.as_str() {
        "odd" => return Some((2, 1)),
        "even" => return Some((2, 0)),
        _ => {}
    }
    match a.split_once('n') {
        None => Some((0, a.parse().ok()?)),
        Some((x, y)) => {
            let x = match x {
                "" | "+" => 1,
                "-" => -1,
                x => x.parse().ok()?,
            };
            Some((x, if y.is_empty() { 0 } else { y.parse().ok()? }))
        }
    }
}

fn before(dom: &Dom, id: Id) -> impl Iterator<Item = Id> + '_ {
    let list: &[Id] = dom.node(id).parent.map_or(&[], |p| &dom.node(p).children);
    let at = list.iter().position(|c| *c == id).unwrap_or(0);
    list[..at].iter().rev().copied().filter(|n| dom.is_element(*n))
}

fn part(p: &Part, dom: &Dom, id: Id, env: &Env) -> bool {
    match p {
        Part::Tag(t) => dom.tag(id) == t,
        Part::Id(i) => dom.attr(id, "id") == Some(i),
        Part::Class(c) => dom.has_class(id, c),
        Part::Attr { name, value, .. } if name == "%host" => dom.shadow(id).is_some() && value.parse() == Ok(id),
        Part::Attr { name, op, value, fold } => dom.attr(id, name).is_some_and(|have| fits(*op, value, *fold, have)),
        Part::Is(l) => l.iter().any(|s| s.matches(dom, id, env)),
        Part::Not(l) => !l.iter().any(|s| s.matches(dom, id, env)),
        Part::Has(l) => l.iter().any(|s| {
            // Kandidaten sind Nachfahren und folgende Geschwister samt Inhalt.
            let next = dom.node(id).parent.map_or(&[][..], |p| &dom.node(p).children);
            let at = next.iter().position(|c| *c == id).map_or(next.len(), |i| i + 1);
            let sibling = s.parts.last().is_some_and(|p| p.0 == '+' || p.0 == '~');
            let inside = dom.descendants(id).any(|n| s.from(0, dom, n, env, Some(id)));
            inside || (sibling && next[at..].iter().any(|n| s.from(0, dom, *n, env, Some(id)) || dom.descendants(*n).any(|n| s.from(0, dom, n, env, Some(id)))))
        }),
        Part::Nth { a, b, last, of_type } => {
            let list = dom.node(id).parent.map_or(&[][..], |p| &dom.node(p).children);
            let same = |n: &&Id| dom.is_element(**n) && (!of_type || dom.tag(**n) == dom.tag(id));
            let at = list.iter().filter(same).position(|n| *n == id).map_or(0, |i| i as i32 + 1);
            let at = if *last { list.iter().filter(same).count() as i32 + 1 - at } else { at };
            if *a == 0 { at == *b } else { (at - b) % a == 0 && (at - b) / a >= 0 }
        }
        Part::State(s) => {
            let within = |n: Option<Id>| n.is_some_and(|n| n == id || dom.ancestors(n).any(|a| a == id));
            let has = |n: &str| dom.attr(id, n).is_some();
            let field = matches!(dom.tag(id), "input" | "textarea" | "select" | "button" | "option" | "fieldset");
            match *s {
                "scope" if env.scope.is_some() => env.scope == Some(id),
                "root" | "scope" => dom.node(id).parent == Some(ROOT),
                "hover" => within(env.hover),
                "active" => within(env.active),
                "focus" | "focus-visible" => env.focus == Some(id),
                "focus-within" => within(env.focus),
                "checked" => dom.checked(id),
                "disabled" => field && has("disabled"),
                "enabled" => field && !has("disabled"),
                "link" => dom.tag(id) == "a" && has("href"),
                "empty" => dom.node(id).children.iter().all(|c| matches!(dom.node(*c).kind, Kind::Comment(_))),
                "target" => env.target.is_some() && dom.attr(id, "id") == env.target.as_deref(),
                "required" => has("required"),
                "optional" => field && !has("required"),
                "placeholder-shown" => has("placeholder") && dom.value(id).is_empty(),
                "defined" => !dom.tag(id).contains('-') || env.known.contains(dom.tag(id)),
                "read-write" => matches!(dom.tag(id), "input" | "textarea") && !has("readonly"),
                "read-only" => !matches!(dom.tag(id), "input" | "textarea") || has("readonly"),
                _ => true,
            }
        }
        Part::Never => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hits(html: &str, selector: &str) -> String {
        let dom = crate::html::parse(html);
        let list = Selector::list(selector);
        let env = Env { hover: dom.by_id("h"), ..Env::default() };
        let found = dom.descendants(ROOT).filter(|n| list.iter().any(|s| s.matches(&dom, *n, &env)));
        found.map(|n| dom.attr(n, "id").unwrap_or(dom.tag(n)).to_string()).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn selectors_find_the_right_elements() {
        let html = "<div id=a class='x y'><p id=b>1</p><p id=c lang=de-AT data-k=Wert>2</p><ul id=d><li id=e>1<li id=f>2<li id=h>3<li id=g>4</ul></div><a id=i href=/x/bild.PNG></a>";
        for (s, want) in [
            ("p", "b c"), (".x.y > p", "b c"), ("#a p + p", "c"), ("p ~ ul li:first-child", "e"), ("li:nth-child(2n+1)", "e h"), ("li:nth-child(odd)", "e h"),
            ("li:nth-last-child(-n+2)", "h g"), ("li:not(:last-child):not(#e)", "f h"), ("[data-k=Wert], [data-k='wert' i]", "c"), ("[lang|=de]", "c"), ("a[href$='.png' i]", "i"),
            ("div:has(> ul)", "a"), ("p:has(+ ul)", "c"), ("div:has(> li)", ""), (":is(ul, p):where(:hover)", "d"), ("li:hover", "h"), ("body > *", "a i"), ("p:last-of-type", "c"),
            ("div p:only-of-type", ""), ("a:link", "i"), (":root", "html"), ("p:unbekannt", ""), ("li:nth-child(3)", "h"),
        ] {
            assert_eq!(hits(html, s), want, "{s}");
        }
        let w = |s: &str| Selector::parse(s).unwrap().weight;
        assert_eq!((w("#a .b c"), w(":is(#a, b) :where(#x)"), w("a:not(.b)::before")), ((1, 1, 1), (1, 0, 0), (0, 1, 2)));
        assert_eq!(Selector::parse(".a\\:b\\/2").unwrap().key(), Key::Class("a:b/2"));
        assert!(["", "a >", "> > a b..", "[x", "a:nth-child(x)"].iter().all(|s| Selector::parse(s).is_none()));
    }

    #[test]
    fn reads_sheets_with_everything_around_the_rules() {
        let s = parse("@charset 'utf-8';@import url('a.css');/* { */ a,b{color:red;;width:calc(1px + 2px)!important; broken} @media (max-width:600px){ .m{top:0;} } @font-face{font-family:X;src:url(data:a;b)} @keyframes k{from{opacity:0}50%,to{opacity:1}} .n{color:blue; &:hover{color:green} .t{left:0} @media print{color:black}} @supports (display:grid){g{top:1px}} @supports not (display:grid){n{top:1px}} z{content:'}'}");
        assert_eq!(s.imports, ["a.css"]);
        assert_eq!((s.fonts[0].len(), s.keyframes["k"].len()), (2, 3));
        let got: Vec<String> = s.rules.iter().map(|r| format!("{:?} {}", r.selector.key(), r.decls.iter().map(|d| format!("{}:{}{}", d.name, d.value, if d.important { "!" } else { "" })).collect::<Vec<_>>().join(";"))).collect();
        assert_eq!(got[0], "Tag(\"a\") color:red;width:calc(1px + 2px)!");
        assert_eq!(got[2], "Class(\"m\") top:0");
        assert!(got.contains(&"Class(\"t\") left:0".to_string()) && got.contains(&"Tag(\"g\") top:1px".to_string()) && got.contains(&"Tag(\"z\") content:'}'".to_string()), "{got:?}");
        assert!(!got.iter().any(|g| g.starts_with("Tag(\"n\")")));
    }

    #[test]
    fn media_queries_follow_the_window() {
        let env = Env { width: 800.0, height: 600.0, dark: true, ..Env::default() };
        for (q, want) in [
            ("screen and (min-width: 600px)", true), ("(max-width: 50em)", true), ("(max-width: 600px)", false), ("print", false), ("not print", true), ("(prefers-color-scheme: dark)", true),
            ("print, (width >= 700px)", true), ("(600px <= width < 700px)", false), ("not all and (min-width: 900px)", true), ("(orientation: portrait)", false),
            ("((min-width: 700px) and (max-width: 900px))", true), ("only screen and (hover: none)", false), ("(max-width: 600px) or (hover)", true), ("", true),
        ] {
            assert_eq!(media(q, &env), want, "{q}");
        }
    }
}
