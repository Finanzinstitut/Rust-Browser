//! Liest HTML so nachsichtig wie andere Browser: Fehlende und falsch verschachtelte Tags sind der Normalfall.

use crate::dom::{Dom, Id, Kind, ROOT};

pub const VOID: &[&str] = &["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr"];
/// Ihr Inhalt ist Text bis zum passenden Ende-Tag.
const RAW: &[&str] = &["script", "style", "xmp", "iframe", "noembed", "noframes"];
const RAW_ENTITIES: &[&str] = &["textarea", "title"];
const HEAD: &[&str] = &["base", "link", "meta", "script", "style", "template", "title", "noscript"];
/// Diese Tags beenden einen offenen Absatz.
const CLOSES_P: &[&str] = &[
    "address", "article", "aside", "blockquote", "center", "details", "dialog", "dir", "div", "dl", "fieldset", "figcaption", "figure", "footer", "form",
    "h1", "h2", "h3", "h4", "h5", "h6", "header", "hgroup", "hr", "main", "menu", "nav", "ol", "p", "pre", "section", "summary", "table", "ul",
];
const FORMATTING: &[&str] = &["a", "b", "big", "code", "em", "font", "i", "nobr", "s", "small", "strike", "strong", "tt", "u"];
/// Tiefer verschachtelte Elemente werden Geschwister, damit nichts den Stapel sprengt.
const MAX_DEPTH: usize = 400;

pub fn parse(source: &str) -> Dom {
    let mut p = Parser::new(source);
    p.run();
    p.ensure_body();
    p.dom
}

/// Ein Stück HTML ohne `html` und `body` darum, z. B. für `innerHTML`; der Inhalt hängt an der Wurzel.
pub fn fragment(source: &str) -> Dom {
    let mut p = Parser::new(source);
    p.fragment = true;
    p.run();
    p.dom
}

struct Parser<'a> {
    src: &'a str,
    at: usize,
    dom: Dom,
    open: Vec<Id>,
    fragment: bool,
}

impl<'a> Parser<'a> {
    fn new(src: &'a str) -> Self {
        Parser { src: src.strip_prefix('\u{feff}').unwrap_or(src), at: 0, dom: Dom::default(), open: vec![ROOT], fragment: false }
    }

    fn rest(&self) -> &'a str {
        &self.src[self.at..]
    }

    fn run(&mut self) {
        while self.at < self.src.len() {
            let rest = self.rest();
            let bytes = rest.as_bytes();
            if bytes[0] != b'<' {
                let end = rest.find('<').unwrap_or(rest.len());
                self.at += end;
                self.text(&decode(&rest[..end], false));
            } else if let Some(body) = rest.strip_prefix("<!--") {
                // `<!-->` und `<!--->` sind leere Kommentare.
                let short = if body.starts_with('>') { Some(1) } else if body.starts_with("->") { Some(2) } else { None };
                let (text, len) = match (short, body.find("-->")) {
                    (Some(n), _) => ("", n),
                    (None, Some(e)) => (&body[..e], e + 3),
                    (None, None) => (body, body.len()),
                };
                self.at += 4 + len;
                let c = self.dom.create(Kind::Comment(text.into()));
                let parent = self.current();
                self.dom.append(parent, c);
            } else if bytes.get(1).is_some_and(|b| b.is_ascii_alphabetic()) {
                self.start_tag();
            } else if bytes.get(1) == Some(&b'/') && bytes.get(2).is_some_and(|b| b.is_ascii_alphabetic()) {
                let end = rest.find('>').map_or(rest.len(), |e| e + 1);
                let name: String = rest[2..end].chars().take_while(|c| !c.is_ascii_whitespace() && !matches!(c, '>' | '/')).collect();
                self.at += end;
                self.end_tag(&name.to_ascii_lowercase());
            } else if matches!(bytes.get(1), Some(b'!' | b'?' | b'/')) {
                // Doctype, CDATA und Unsinn überspringen.
                self.at += rest.find('>').map_or(rest.len(), |e| e + 1);
            } else {
                self.at += 1;
                self.text("<");
            }
        }
    }

    fn current(&self) -> Id {
        *self.open.last().expect("die Wurzel bleibt offen")
    }

    fn is_open(&self, tag: &str) -> bool {
        self.open.iter().any(|o| self.dom.tag(*o) == tag)
    }

    fn push(&mut self, tag: &str, attrs: Vec<(String, String)>) -> Id {
        let id = self.dom.create(Kind::Element { tag: tag.into(), attrs });
        let parent = self.current();
        self.dom.append(parent, id);
        self.open.push(id);
        id
    }

    fn ensure(&mut self, tag: &str) {
        if !self.fragment && self.dom.find("html").is_none() {
            self.push("html", Vec::new());
        }
        if tag == "head" && !self.fragment && self.dom.find("head").is_none() && self.dom.find("body").is_none() {
            self.push("head", Vec::new());
        }
    }

    fn ensure_body(&mut self) {
        if self.fragment || self.dom.find("body").is_some() {
            return;
        }
        self.ensure("head");
        let html = self.dom.find("html").expect("gerade angelegt");
        self.open = vec![ROOT, html];
        self.push("body", Vec::new());
    }

    fn text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let blank = text.chars().all(|c| c.is_ascii_whitespace());
        let raw = self.open.iter().any(|o| matches!(self.dom.tag(*o), "title" | "noscript" | "template"));
        if !self.fragment && !raw && self.dom.find("body").is_none() {
            if blank {
                return;
            }
            self.ensure_body();
        }
        if blank && matches!(self.dom.tag(self.current()), "table" | "tbody" | "thead" | "tfoot" | "tr" | "colgroup") {
            return;
        }
        let parent = self.current();
        match self.dom.node(parent).children.last().copied() {
            Some(last) if matches!(self.dom.node(last).kind, Kind::Text(_)) => self.dom.push_text(last, text),
            _ => {
                let t = self.dom.text_node(text);
                self.dom.append(parent, t);
            }
        }
    }

    /// Schließt alles bis einschließlich des innersten `tag`, sofern vorher keine Grenze aus `stop` kommt.
    fn close(&mut self, tags: &[&str], stop: &[&str]) -> bool {
        for i in (1..self.open.len()).rev() {
            let tag = self.dom.tag(self.open[i]);
            if tags.contains(&tag) {
                self.open.truncate(i);
                return true;
            }
            if stop.contains(&tag) {
                return false;
            }
        }
        false
    }

    fn start_tag(&mut self) {
        let (tag, attrs, closed) = self.read_tag();
        match tag.as_str() {
            "html" | "body" => {
                if tag == "body" {
                    self.ensure_body();
                } else {
                    self.ensure("html");
                }
                // Ein zweites Tag ergänzt nur fehlende Attribute.
                if let Some(id) = self.dom.find(&tag) {
                    for (k, v) in attrs {
                        if self.dom.attr(id, &k).is_none() {
                            self.dom.set_attr(id, &k, &v);
                        }
                    }
                }
                return;
            }
            "head" => return self.ensure("head"),
            _ => {}
        }
        if !self.fragment && self.dom.find("body").is_none() {
            let inside = self.open.iter().any(|o| matches!(self.dom.tag(*o), "noscript" | "template"));
            if HEAD.contains(&tag.as_str()) {
                self.ensure("head");
            } else if !inside {
                self.ensure_body();
            }
        }
        let table = ["table", "template"];
        if CLOSES_P.contains(&tag.as_str()) {
            self.close(&["p"], &["button", "table", "td", "th", "caption", "object", "template"]);
        }
        match tag.as_str() {
            "li" => drop(self.close(&["li"], &["ul", "ol", "menu", "table", "template"])),
            "dt" | "dd" => drop(self.close(&["dt", "dd"], &["dl", "table", "template"])),
            "option" => drop(self.close(&["option"], &["select", "datalist", "optgroup"])),
            "optgroup" => drop(self.close(&["optgroup"], &["select"]) || self.close(&["option"], &["select"])),
            "button" => drop(self.close(&["button"], &table)),
            "a" => drop(self.close(&["a"], &["table", "td", "th", "template", "object"])),
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" if matches!(self.dom.tag(self.current()), "h1" | "h2" | "h3" | "h4" | "h5" | "h6") => drop(self.open.pop()),
            "tr" => {
                self.close(&["tr"], &table);
                if self.dom.tag(self.current()) == "table" {
                    self.push("tbody", Vec::new());
                }
            }
            "td" | "th" => {
                self.close(&["td", "th"], &["table", "tr", "template"]);
                if matches!(self.dom.tag(self.current()), "table") {
                    self.push("tbody", Vec::new());
                }
                if matches!(self.dom.tag(self.current()), "tbody" | "thead" | "tfoot") {
                    self.push("tr", Vec::new());
                }
            }
            "tbody" | "thead" | "tfoot" | "caption" | "colgroup" => drop(self.close(&["tbody", "thead", "tfoot", "caption", "colgroup"], &table)),
            _ => {}
        }
        if self.open.len() > MAX_DEPTH {
            self.open.pop();
        }
        // In SVG und MathML schließt `/>` wirklich.
        let foreign = tag == "svg" || tag == "math" || self.is_open("svg") || self.is_open("math");
        let id = self.push(&tag, attrs);
        if VOID.contains(&tag.as_str()) || (closed && foreign) {
            self.open.pop();
            return;
        }
        let raw = RAW.contains(&tag.as_str());
        if (raw && !foreign) || RAW_ENTITIES.contains(&tag.as_str()) {
            let rest = self.rest();
            let end = find_end(rest, &tag);
            let body = if tag == "textarea" { rest[..end].strip_prefix('\n').unwrap_or(&rest[..end]) } else { &rest[..end] };
            let body = if raw { body.to_string() } else { decode(body, false) };
            self.dom.set_text(id, &body);
            self.at += end;
            self.at += self.rest().find('>').map_or(self.rest().len(), |e| e + 1);
            self.open.pop();
        } else if tag == "pre" && self.rest().starts_with('\n') {
            self.at += 1;
        }
    }

    fn read_tag(&mut self) -> (String, Vec<(String, String)>, bool) {
        let bytes = self.src.as_bytes();
        let mut i = self.at + 1;
        let start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && !matches!(bytes[i], b'>' | b'/') {
            i += 1;
        }
        let tag = self.src[start..i].to_ascii_lowercase();
        let (mut attrs, mut closed) = (Vec::<(String, String)>::new(), false);
        while i < bytes.len() && bytes[i] != b'>' {
            if bytes[i].is_ascii_whitespace() || bytes[i] == b'/' {
                closed = bytes[i] == b'/';
                i += 1;
                continue;
            }
            closed = false;
            let start = i;
            i += 1;
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() && !matches!(bytes[i], b'>' | b'/' | b'=') {
                i += 1;
            }
            let name = self.src[start..i].to_ascii_lowercase();
            let mut next = i;
            while next < bytes.len() && bytes[next].is_ascii_whitespace() {
                next += 1;
            }
            let mut value = String::new();
            if bytes.get(next) == Some(&b'=') {
                i = next + 1;
                while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                let start = i;
                match bytes.get(i) {
                    Some(&q @ (b'"' | b'\'')) => {
                        i += 1;
                        while i < bytes.len() && bytes[i] != q {
                            i += 1;
                        }
                        value = decode(&self.src[start + 1..i], true);
                        i = (i + 1).min(bytes.len());
                    }
                    _ => {
                        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
                            i += 1;
                        }
                        value = decode(&self.src[start..i], true);
                    }
                }
            }
            if !attrs.iter().any(|a| a.0 == name) {
                attrs.push((name, value));
            }
        }
        self.at = (i + 1).min(self.src.len());
        (tag, attrs, closed)
    }

    fn end_tag(&mut self, tag: &str) {
        match tag {
            "html" | "body" => {}
            "br" => {
                self.push("br", Vec::new());
                self.open.pop();
            }
            "p" => {
                if !self.close(&["p"], &["button", "table", "td", "th", "template"]) && self.dom.find("body").is_some() {
                    self.push("p", Vec::new());
                    self.open.pop();
                }
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => drop(self.close(&["h1", "h2", "h3", "h4", "h5", "h6"], &["table", "td", "th", "template"])),
            _ if FORMATTING.contains(&tag) => self.end_formatting(tag),
            "table" | "template" | "select" | "svg" => drop(self.close(&[tag], &[])),
            _ => drop(self.close(&[tag], &["table", "td", "th", "template"]) || (matches!(tag, "td" | "th" | "tr" | "tbody" | "thead" | "tfoot") && self.close(&[tag], &["table"]))),
        }
    }

    /// `<b><i>x</b>y</i>`: Schließt `b` und öffnet die darin noch offenen Auszeichnungen neu.
    fn end_formatting(&mut self, tag: &str) {
        let Some(i) = self.open.iter().rposition(|o| self.dom.tag(*o) == tag) else { return };
        let inner = self.open[i + 1..].to_vec();
        if inner.iter().any(|o| matches!(self.dom.tag(*o), "table" | "td" | "th" | "template")) {
            return;
        }
        if inner.iter().all(|o| FORMATTING.contains(&self.dom.tag(*o))) {
            self.open.truncate(i);
            for o in inner {
                let new = self.dom.copy(o, false);
                let parent = self.current();
                self.dom.append(parent, new);
                self.open.push(new);
            }
        } else {
            // Ein Block steckt darin, z. B. `<a><div></a>`: Der Block bleibt offen, die Auszeichnung endet.
            self.open.remove(i);
        }
    }
}

/// Anfang von `</tag`, ohne Rücksicht auf Groß- und Kleinschreibung.
fn find_end(text: &str, tag: &str) -> usize {
    let (b, n) = (text.as_bytes(), tag.len());
    let mut i = 0;
    while let Some(p) = text[i..].find("</") {
        let s = i + p;
        let name = b.get(s + 2..s + 2 + n);
        let after = b.get(s + 2 + n).copied().unwrap_or(b'>');
        if name.is_some_and(|x| x.eq_ignore_ascii_case(tag.as_bytes())) && (after.is_ascii_whitespace() || matches!(after, b'>' | b'/')) {
            return s;
        }
        i = s + 2;
    }
    text.len()
}

/// Ersetzt `&amp;` und Verwandte. In Attributen bleibt `&copy=1` stehen, weil es meist zu einer Adresse gehört.
pub fn decode(text: &str, attribute: bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(p) = rest.find('&') {
        out.push_str(&rest[..p]);
        rest = &rest[p..];
        match entity(rest, attribute) {
            Some((s, len)) => {
                out.push_str(&s);
                rest = &rest[len..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    if out.contains('\r') { out.replace("\r\n", "\n").replace('\r', "\n") } else { out }
}

fn entity(s: &str, attribute: bool) -> Option<(String, usize)> {
    let b = s.as_bytes();
    if b.get(1) == Some(&b'#') {
        let hex = matches!(b.get(2), Some(b'x' | b'X'));
        let start = if hex { 3 } else { 2 };
        let len = b[start..].iter().take_while(|c| if hex { c.is_ascii_hexdigit() } else { c.is_ascii_digit() }).count();
        if len == 0 {
            return None;
        }
        let n = u32::from_str_radix(&s[start..start + len], if hex { 16 } else { 10 }).unwrap_or(0xfffd);
        // 0x80–0x9f meinen im Netz die Zeichen aus Windows-1252.
        const W: [u16; 32] = [
            0x20ac, 0x81, 0x201a, 0x192, 0x201e, 0x2026, 0x2020, 0x2021, 0x2c6, 0x2030, 0x160, 0x2039, 0x152, 0x8d, 0x17d, 0x8f, 0x90, 0x2018, 0x2019, 0x201c, 0x201d,
            0x2022, 0x2013, 0x2014, 0x2dc, 0x2122, 0x161, 0x203a, 0x153, 0x9d, 0x17e, 0x178,
        ];
        let n = if (0x80..0xa0).contains(&n) { u32::from(W[n as usize - 0x80]) } else { n };
        let c = char::from_u32(n).filter(|c| *c != '\0').unwrap_or('\u{fffd}');
        let end = start + len;
        return Some((c.into(), end + usize::from(b.get(end) == Some(&b';'))));
    }
    let len = b[1..].iter().take(32).take_while(|c| c.is_ascii_alphanumeric()).count();
    let name = &s[1..1 + len];
    if b.get(1 + len) == Some(&b';') {
        return named(name).map(|v| (v.into(), len + 2));
    }
    // Ohne Semikolon gelten nur die ganz alten Namen.
    let old = ["amp", "lt", "gt", "quot", "nbsp", "copy", "reg", "auml", "ouml", "uuml", "Auml", "Ouml", "Uuml", "szlig", "eacute"];
    let found = old.iter().find(|o| name.starts_with(**o))?;
    let next = b.get(1 + found.len()).copied().unwrap_or(b' ');
    if attribute && (next == b'=' || next.is_ascii_alphanumeric()) {
        return None;
    }
    named(found).map(|v| (v.into(), 1 + found.len()))
}

fn named(name: &str) -> Option<&'static str> {
    const LATIN: &str = "nbsp iexcl cent pound curren yen brvbar sect uml copy ordf laquo not shy reg macr deg plusmn sup2 sup3 acute micro para middot cedil sup1 ordm raquo frac14 frac12 frac34 iquest Agrave Aacute Acirc Atilde Auml Aring AElig Ccedil Egrave Eacute Ecirc Euml Igrave Iacute Icirc Iuml ETH Ntilde Ograve Oacute Ocirc Otilde Ouml times Oslash Ugrave Uacute Ucirc Uuml Yacute THORN szlig agrave aacute acirc atilde auml aring aelig ccedil egrave eacute ecirc euml igrave iacute icirc iuml eth ntilde ograve oacute ocirc otilde ouml divide oslash ugrave uacute ucirc uuml yacute thorn yuml";
    const CHARS: &str = "\u{a0}¡¢£¤¥¦§¨©ª«¬\u{ad}®¯°±²³´µ¶·¸¹º»¼½¾¿ÀÁÂÃÄÅÆÇÈÉÊËÌÍÎÏÐÑÒÓÔÕÖ×ØÙÚÛÜÝÞßàáâãäåæçèéêëìíîïðñòóôõö÷øùúûüýþÿ";
    const MORE: &[(&str, &str)] = &[
        ("amp", "&"), ("AMP", "&"), ("lt", "<"), ("LT", "<"), ("gt", ">"), ("GT", ">"), ("quot", "\""), ("QUOT", "\""), ("apos", "'"), ("ndash", "–"), ("mdash", "—"),
        ("lsquo", "‘"), ("rsquo", "’"), ("sbquo", "‚"), ("ldquo", "“"), ("rdquo", "”"), ("bdquo", "„"), ("lsaquo", "‹"), ("rsaquo", "›"), ("hellip", "…"), ("bull", "•"),
        ("euro", "€"), ("trade", "™"), ("permil", "‰"), ("prime", "′"), ("Prime", "″"), ("larr", "←"), ("uarr", "↑"), ("rarr", "→"), ("darr", "↓"), ("harr", "↔"),
        ("rArr", "⇒"), ("lArr", "⇐"), ("hArr", "⇔"), ("ensp", "\u{2002}"), ("emsp", "\u{2003}"), ("thinsp", "\u{2009}"), ("zwnj", "\u{200c}"), ("zwj", "\u{200d}"),
        ("lrm", "\u{200e}"), ("rlm", "\u{200f}"), ("minus", "−"), ("infin", "∞"), ("ne", "≠"), ("le", "≤"), ("ge", "≥"), ("asymp", "≈"), ("sum", "∑"), ("radic", "√"),
        ("check", "✓"), ("cross", "✗"), ("star", "☆"), ("starf", "★"), ("hearts", "♥"), ("spades", "♠"), ("clubs", "♣"), ("diams", "♦"), ("OElig", "Œ"), ("oelig", "œ"),
        ("Scaron", "Š"), ("scaron", "š"), ("alpha", "α"), ("beta", "β"), ("gamma", "γ"), ("delta", "δ"), ("lambda", "λ"), ("mu", "μ"), ("pi", "π"), ("sigma", "σ"),
        ("omega", "ω"), ("Omega", "Ω"), ("Delta", "Δ"), ("Tab", "\t"), ("NewLine", "\n"), ("colon", ":"), ("comma", ","), ("period", "."), ("excl", "!"), ("quest", "?"),
        ("lpar", "("), ("rpar", ")"), ("lsqb", "["), ("rsqb", "]"), ("lbrace", "{"), ("rbrace", "}"), ("num", "#"), ("dollar", "$"), ("percnt", "%"), ("sol", "/"),
        ("bsol", "\\"), ("commat", "@"), ("equals", "="), ("plus", "+"), ("lowbar", "_"), ("vert", "|"), ("grave", "`"), ("ast", "*"), ("semi", ";"), ("triangle", "▵"),
    ];
    if let Some(m) = MORE.iter().find(|m| m.0 == name) {
        return Some(m.1);
    }
    let i = LATIN.split(' ').position(|n| n == name)?;
    let (start, c) = CHARS.char_indices().nth(i)?;
    Some(&CHARS[start..start + c.len_utf8()])
}

/// Schreibt den Inhalt eines Knotens wieder als HTML, z. B. für `innerHTML`.
pub fn serialize(dom: &Dom, id: Id) -> String {
    let mut out = String::new();
    let id = dom.content(id).unwrap_or(id);
    for &c in &dom.node(id).children {
        outer(dom, c, &mut out);
    }
    out
}

pub fn outer(dom: &Dom, id: Id, out: &mut String) {
    let escape = |t: &str| t.replace('&', "&amp;").replace('\u{a0}', "&nbsp;").replace('<', "&lt;").replace('>', "&gt;");
    match &dom.node(id).kind {
        Kind::Document => out.push_str(&serialize(dom, id)),
        Kind::Text(t) if dom.node(id).parent.is_some_and(|p| RAW.contains(&dom.tag(p))) => out.push_str(t),
        Kind::Text(t) => out.push_str(&escape(t)),
        Kind::Comment(t) => out.push_str(&format!("<!--{t}-->")),
        Kind::Element { tag, attrs } => {
            out.push_str(&format!("<{tag}"));
            for (k, v) in attrs.iter().filter(|a| !a.0.starts_with('%')) {
                out.push_str(&format!(" {k}=\"{}\"", v.replace('&', "&amp;").replace('\u{a0}', "&nbsp;").replace('"', "&quot;")));
            }
            out.push('>');
            if !VOID.contains(&tag.as_str()) {
                out.push_str(&serialize(dom, id));
                out.push_str(&format!("</{tag}>"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(html: &str) -> String {
        let dom = parse(html);
        serialize(&dom, dom.find("body").unwrap())
    }

    #[test]
    fn builds_the_usual_tree() {
        let dom = parse("<!DOCTYPE html><title>Hallo &amp; Welt</title><p class=a id='x'>Text");
        assert_eq!(serialize(&dom, ROOT), "<html><head><title>Hallo &amp; Welt</title></head><body><p class=\"a\" id=\"x\">Text</p></body></html>");
        assert_eq!(serialize(&parse(""), ROOT), "<html><head></head><body></body></html>");
        assert_eq!(serialize(&parse("<html lang=de><body class=b>x"), ROOT), "<html lang=\"de\"><head></head><body class=\"b\">x</body></html>");
    }

    #[test]
    fn repairs_sloppy_markup() {
        assert_eq!(body("<p>a<p>b<div>c</div>"), "<p>a</p><p>b</p><div>c</div>");
        assert_eq!(body("<ul><li>a<li>b<ul><li>c</ul><li>d</ul>"), "<ul><li>a</li><li>b<ul><li>c</li></ul></li><li>d</li></ul>");
        assert_eq!(body("<table><tr><td>a<td>b<tr><td>c</table>d"), "<table><tbody><tr><td>a</td><td>b</td></tr><tr><td>c</td></tr></tbody></table>d");
        assert_eq!(body("<b>a<i>b</b>c</i>d"), "<b>a<i>b</i></b><i>c</i>d");
        assert_eq!(body("a</div>b<br/>c</br>"), "ab<br>c<br>");
        assert_eq!(body("<div><span>a</div>b"), "<div><span>a</span></div>b");
        assert_eq!(body("<select><option>1<option selected>2</select>"), "<select><option>1</option><option selected=\"\">2</option></select>");
        assert_eq!(body("<svg><path d='M0 0'/><g/></svg>x"), "<svg><path d=\"M0 0\"></path><g></g></svg>x");
    }

    #[test]
    fn keeps_scripts_and_decodes_text() {
        assert_eq!(body("<div></div><script>if (a < b && c) x('</div>')</SCRIPT>y"), "<div></div><script>if (a < b && c) x('</div>')</script>y");
        assert_eq!(decode("&auml;&#228;&#xE4; &lt;b&gt; &hellip; &#150; &unbekannt; & &ampx", false), "äää <b> … – &unbekannt; & &x");
        assert_eq!(decode("?a=1&copy=2&amp;b=&euro;", true), "?a=1&copy=2&b=€");
        assert_eq!(body("1 < 2 <!-- weg --> <!-->3"), "1 &lt; 2 <!-- weg --> <!---->3");
    }

    #[test]
    fn never_panics_on_broken_input() {
        let nasty = "<!DOCTYPE html><div a='ü\" b=<p>&#xfffffff;<table><td><b></table></b><script>ä</scr<!--<a href=></a></p x><li></ul>&";
        let ends: Vec<usize> = nasty.char_indices().map(|c| c.0).collect();
        for &a in &ends {
            for &b in ends.iter().filter(|b| **b >= a) {
                parse(&nasty[a..b]);
                fragment(&nasty[a..b]);
            }
        }
        let deep = parse(&"<div>".repeat(20_000));
        assert!(serialize(&deep, ROOT).len() > 200_000);
    }
}
