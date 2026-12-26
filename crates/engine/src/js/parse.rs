//! Liest JavaScript-Quelltext.

use super::ast::*;
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Id(Name),
    Private(Name),
    Num(f64),
    Str(Name),
    Punct(&'static str),
    /// Anfang einer Vorlage; ihr Inhalt wird erst beim Lesen zerlegt.
    Tick,
    End,
}

pub struct Parser<'a> {
    src: &'a str,
    b: &'a [u8],
    pos: usize,
    start: usize,
    tok: Tok,
    /// Vor dem aktuellen Zeichen stand ein Zeilenumbruch.
    newline: bool,
    /// Das Wort enthielt eine Umschreibung (`\u0061`) und ist kein Schlüsselwort.
    escaped: bool,
    last: usize,
    in_async: bool,
    in_gen: bool,
    strict: bool,
    depth: usize,
    module: bool,
}

type Res<T> = Result<T, String>;

const PUNCT: [&str; 59] = [
    ">>>=", "...", "===", "!==", "**=", "<<=", ">>=", ">>>", "&&=", "||=", "??=", "=>", "==", "!=", "<=", ">=", "&&", "||", "??", "?.", "++", "--", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<", ">>", "**", "{", "}", "(", ")", "[", "]", ";", ",", "<", ">", "+",
    "-", "*", "/", "%", "&", "|", "^", "!", "~", "?", ":", "=", ".", "@", "#",
];

const RESERVED: [&str; 36] = [
    "break", "case", "catch", "class", "const", "continue", "debugger", "default", "delete", "do", "else", "enum", "export", "extends", "false", "finally", "for", "function", "if", "import", "in", "instanceof", "new", "null", "return", "super", "switch", "this", "throw", "true", "try", "typeof", "var", "void", "while",
    "with",
];

pub struct Program {
    pub body: Vec<Stmt>,
    pub strict: bool,
}

pub fn program(src: &str, module: bool) -> Res<Program> {
    let mut p = Parser { src, b: src.as_bytes(), pos: 0, start: 0, tok: Tok::End, newline: false, escaped: false, last: 0, in_async: module, in_gen: false, strict: module, depth: 0, module };
    if src.starts_with("#!") {
        p.pos = src.find('\n').unwrap_or(src.len());
    }
    let run = |p: &mut Parser| {
        p.next()?;
        p.directives();
        let mut body = Vec::new();
        while p.tok != Tok::End {
            body.push(p.stmt()?);
        }
        Ok(body)
    };
    let body: Res<Vec<Stmt>> = run(&mut p);
    let body = body.map_err(|e| {
        let line = src.as_bytes()[..p.start.min(src.len())].iter().filter(|c| **c == b'\n').count() + 1;
        format!("{e} (Zeile {line})")
    })?;
    Ok(Program { body, strict: p.strict })
}

/// Für `new Function(...)`: Parameterliste und Rumpf getrennt.
pub fn function(src: &str) -> Res<Rc<Func>> {
    let p = program(src, false)?;
    match p.body.into_iter().next() {
        Some(Stmt::Expr(Expr::Paren(e))) => match *e {
            Expr::Func(f) => Ok(f),
            _ => Err("Function".into()),
        },
        _ => Err("Function".into()),
    }
}

fn id_start(c: char) -> bool {
    c == '$' || c == '_' || c.is_alphabetic()
}

fn id_part(c: char) -> bool {
    id_start(c) || c.is_numeric() || matches!(c, '\u{200c}' | '\u{200d}' | '\u{300}'..='\u{36f}')
}

impl<'a> Parser<'a> {
    // --- Zeichen -----------------------------------------------------------------------------

    fn peek_byte(&self, n: usize) -> u8 {
        self.b.get(self.pos + n).copied().unwrap_or(0)
    }

    fn char(&self) -> Option<char> {
        self.src[self.pos..].chars().next()
    }

    fn space(&mut self) -> Res<()> {
        loop {
            match self.peek_byte(0) {
                b'\n' | b'\r' => {
                    self.newline = true;
                    self.pos += 1;
                }
                b' ' | b'\t' | 11 | 12 => self.pos += 1,
                b'/' if self.peek_byte(1) == b'/' => self.line(),
                b'/' if self.peek_byte(1) == b'*' => {
                    let end = self.src[self.pos + 2..].find("*/").ok_or("Kommentar ohne Ende")?;
                    self.newline |= self.src[self.pos..self.pos + end + 2].contains('\n');
                    self.pos += end + 4;
                }
                b'<' if self.b[self.pos..].starts_with(b"<!--") && !self.module => self.line(),
                b'-' if self.newline && self.b[self.pos..].starts_with(b"-->") && !self.module => self.line(),
                c if c >= 128 => match self.char() {
                    Some(c @ ('\u{2028}' | '\u{2029}')) => {
                        self.newline = true;
                        self.pos += c.len_utf8();
                    }
                    Some(c) if c.is_whitespace() || c == '\u{feff}' => self.pos += c.len_utf8(),
                    _ => return Ok(()),
                },
                _ => return Ok(()),
            }
        }
    }

    fn line(&mut self) {
        while self.pos < self.b.len() && !matches!(self.b[self.pos], b'\n' | b'\r') {
            self.pos += 1;
        }
    }

    fn next(&mut self) -> Res<Tok> {
        self.last = self.pos;
        self.newline = false;
        self.escaped = false;
        self.space()?;
        self.start = self.pos;
        let tok = self.scan()?;
        Ok(std::mem::replace(&mut self.tok, tok))
    }

    fn scan(&mut self) -> Res<Tok> {
        let c = self.peek_byte(0);
        match c {
            0 if self.pos >= self.b.len() => return Ok(Tok::End),
            b'`' => {
                self.pos += 1;
                return Ok(Tok::Tick);
            }
            b'"' | b'\'' => return self.string(c),
            b'0'..=b'9' => return self.num(),
            b'.' if self.peek_byte(1).is_ascii_digit() => return self.num(),
            b'#' if self.peek_byte(1) >= 128 || self.peek_byte(1) == b'\\' || id_start(self.peek_byte(1) as char) => {
                self.pos += 1;
                return Ok(Tok::Private(format!("#{}", self.word()?).into()));
            }
            _ => {}
        }
        if c == b'\\' || self.char().is_some_and(id_start) {
            return Ok(Tok::Id(self.word()?.into()));
        }
        let rest = &self.b[self.pos..];
        // `a?.5:b` ist keine Kette.
        let found = PUNCT.iter().find(|p| rest.starts_with(p.as_bytes()) && !(**p == "?." && rest.get(2).is_some_and(u8::is_ascii_digit)));
        let p = found.ok_or_else(|| format!("Unerwartetes Zeichen {:?}", self.char().unwrap_or(' ')))?;
        self.pos += p.len();
        Ok(Tok::Punct(p))
    }

    fn word(&mut self) -> Res<String> {
        let from = self.pos;
        while matches!(self.peek_byte(0), b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | b'$') {
            self.pos += 1;
        }
        if self.peek_byte(0) < 128 && self.peek_byte(0) != b'\\' {
            return Ok(self.src[from..self.pos].into());
        }
        let mut s = self.src[from..self.pos].to_string();
        while let Some(c) = self.char() {
            if c == '\\' {
                self.pos += 1;
                self.escaped = true;
                self.escape(&mut s)?;
            } else if id_part(c) {
                s.push(c);
                self.pos += c.len_utf8();
            } else {
                break;
            }
        }
        Ok(s)
    }

    fn num(&mut self) -> Res<Tok> {
        let from = self.pos;
        let radix = match (self.peek_byte(0), self.peek_byte(1) | 32) {
            (b'0', b'x') => 16,
            (b'0', b'o') => 8,
            (b'0', b'b') => 2,
            _ => 10,
        };
        if radix != 10 {
            self.pos += 2;
            let mut n = 0f64;
            while self.peek_byte(0) == b'_' || (self.peek_byte(0) as char).is_digit(radix) {
                if let Some(d) = (self.peek_byte(0) as char).to_digit(radix) {
                    n = n * f64::from(radix) + f64::from(d);
                }
                self.pos += 1;
            }
            self.pos += usize::from(self.peek_byte(0) == b'n');
            return Ok(Tok::Num(n));
        }
        let digits = |p: &mut Self| {
            while p.peek_byte(0).is_ascii_digit() || p.peek_byte(0) == b'_' {
                p.pos += 1;
            }
        };
        digits(self);
        // Alte Schreibweise: 017 ist achtstellig gezählt.
        let old = &self.src[from..self.pos];
        if old.len() > 1 && old.starts_with('0') && old.bytes().all(|c| (b'0'..b'8').contains(&c)) {
            return Ok(Tok::Num(old.bytes().fold(0.0, |n, c| n * 8.0 + f64::from(c - b'0'))));
        }
        if self.peek_byte(0) == b'n' {
            self.pos += 1;
            return Ok(Tok::Num(old.replace('_', "").parse().unwrap_or(0.0)));
        }
        if self.peek_byte(0) == b'.' {
            self.pos += 1;
            digits(self);
        }
        if self.peek_byte(0) | 32 == b'e' && (self.peek_byte(1).is_ascii_digit() || matches!(self.peek_byte(1), b'+' | b'-') && self.peek_byte(2).is_ascii_digit()) {
            self.pos += 2;
            digits(self);
        }
        let text = &self.src[from..self.pos];
        Ok(Tok::Num(if text.contains('_') { text.replace('_', "").parse() } else { text.parse() }.map_err(|_| "Ungültige Zahl")?))
    }

    fn string(&mut self, quote: u8) -> Res<Tok> {
        self.pos += 1;
        let from = self.pos;
        while !matches!(self.peek_byte(0), b'\\' | b'\n' | 0) && self.peek_byte(0) != quote {
            self.pos += 1;
        }
        if self.peek_byte(0) == quote {
            self.pos += 1;
            return Ok(Tok::Str(self.src[from..self.pos - 1].into()));
        }
        let mut s = self.src[from..self.pos].to_string();
        loop {
            match self.char() {
                None | Some('\n') => return Err("Zeichenkette ohne Ende".into()),
                Some('\\') => {
                    self.pos += 1;
                    self.escape(&mut s)?;
                }
                Some(c) => {
                    self.pos += c.len_utf8();
                    if c == quote as char {
                        return Ok(Tok::Str(s.into()));
                    }
                    s.push(c);
                }
            }
        }
    }

    fn hex(&mut self, n: usize) -> Res<u32> {
        let h = self.src.get(self.pos..self.pos + n).and_then(|h| u32::from_str_radix(h, 16).ok()).ok_or("Ungültige Umschreibung")?;
        self.pos += n;
        Ok(h)
    }

    /// Nach dem umgekehrten Schrägstrich.
    fn escape(&mut self, s: &mut String) -> Res<()> {
        let Some(c) = self.char() else { return Err("Zeichenkette ohne Ende".into()) };
        self.pos += c.len_utf8();
        s.push(match c {
            'n' => '\n',
            't' => '\t',
            'r' => '\r',
            'b' => '\u{8}',
            'f' => '\u{c}',
            'v' => '\u{b}',
            '0'..='7' => {
                let mut n = c as u32 - 48;
                while n < 32 && matches!(self.peek_byte(0), b'0'..=b'7') {
                    n = n * 8 + u32::from(self.peek_byte(0) - b'0');
                    self.pos += 1;
                }
                char::from_u32(n).unwrap_or('\0')
            }
            'x' => char::from_u32(self.hex(2)?).unwrap_or('\0'),
            'u' if self.peek_byte(0) == b'{' => {
                let end = self.src[self.pos..].find('}').ok_or("Ungültige Umschreibung")?;
                let c = u32::from_str_radix(&self.src[self.pos + 1..self.pos + end], 16).map_err(|_| "Ungültige Umschreibung")?;
                self.pos += end + 1;
                char::from_u32(c).unwrap_or('\u{fffd}')
            }
            'u' => {
                let hi = self.hex(4)?;
                if (0xd800..0xdc00).contains(&hi) && self.b[self.pos..].starts_with(b"\\u") {
                    let back = self.pos;
                    self.pos += 2;
                    match self.hex(4) {
                        Ok(lo) if (0xdc00..0xe000).contains(&lo) => char::from_u32(0x10000 + ((hi - 0xd800) << 10) + lo - 0xdc00).unwrap_or('\u{fffd}'),
                        _ => {
                            self.pos = back;
                            '\u{fffd}'
                        }
                    }
                } else {
                    // Halbe Zeichen gibt es hier nicht; ein Ersatz steht für sie.
                    char::from_u32(hi).unwrap_or('\u{fffd}')
                }
            }
            '\r' => {
                self.pos += usize::from(self.peek_byte(0) == b'\n');
                return Ok(());
            }
            '\n' | '\u{2028}' | '\u{2029}' => return Ok(()),
            c => c,
        });
        Ok(())
    }

    /// Ein Stück Vorlage bis `${` oder zum Ende; liefert (Text, Rohtext, fertig).
    fn chunk(&mut self) -> Res<(Name, Name, bool)> {
        let (mut s, from) = (String::new(), self.pos);
        loop {
            match self.char() {
                None => return Err("Vorlage ohne Ende".into()),
                Some('`') => {
                    let raw = self.src[from..self.pos].into();
                    self.pos += 1;
                    return Ok((s.into(), raw, true));
                }
                Some('$') if self.peek_byte(1) == b'{' => {
                    let raw = self.src[from..self.pos].into();
                    self.pos += 2;
                    return Ok((s.into(), raw, false));
                }
                Some('\\') => {
                    self.pos += 1;
                    let at = self.pos;
                    if self.escape(&mut s).is_err() {
                        self.pos = at + 1;
                    }
                }
                Some('\r') => {
                    self.pos += 1 + usize::from(self.peek_byte(1) == b'\n');
                    s.push('\n');
                }
                Some(c) => {
                    s.push(c);
                    self.pos += c.len_utf8();
                }
            }
        }
    }

    #[allow(clippy::type_complexity)]
    fn template(&mut self) -> Res<(Vec<(Name, Name)>, Vec<Expr>)> {
        let (mut parts, mut exprs) = (Vec::new(), Vec::new());
        loop {
            let (s, raw, end) = self.chunk()?;
            parts.push((s, raw));
            if end {
                self.next()?;
                return Ok((parts, exprs));
            }
            self.next()?;
            exprs.push(self.expr(true)?);
            if self.tok != Tok::Punct("}") {
                return self.fail();
            }
        }
    }

    fn regex(&mut self) -> Res<Expr> {
        self.pos = self.start + 1;
        let (from, mut class) = (self.pos, false);
        loop {
            match self.peek_byte(0) {
                0 | b'\n' => return Err("Muster ohne Ende".into()),
                b'\\' => self.pos += 1,
                b'[' => class = true,
                b']' => class = false,
                b'/' if !class => break,
                _ => {}
            }
            self.pos += 1;
        }
        let body = self.src[from..self.pos].into();
        self.pos += 1;
        let flags = self.word()?.into();
        self.next()?;
        Ok(Expr::Regex(body, flags))
    }

    // --- Hilfen ------------------------------------------------------------------------------

    fn fail<T>(&self) -> Res<T> {
        Err(match &self.tok {
            Tok::End => "Unerwartetes Ende".into(),
            Tok::Id(n) | Tok::Private(n) => format!("Unerwartetes Wort {n}"),
            Tok::Punct(p) => format!("Unerwartetes Zeichen {p}"),
            _ => "Unerwarteter Wert".into(),
        })
    }

    fn is(&self, p: &str) -> bool {
        matches!(&self.tok, Tok::Punct(q) if *q == p)
    }

    fn word_is(&self, w: &str) -> bool {
        !self.escaped && matches!(&self.tok, Tok::Id(n) if &**n == w)
    }

    fn eat(&mut self, p: &str) -> Res<bool> {
        let yes = self.is(p);
        if yes {
            self.next()?;
        }
        Ok(yes)
    }

    fn eat_word(&mut self, w: &str) -> Res<bool> {
        let yes = self.word_is(w);
        if yes {
            self.next()?;
        }
        Ok(yes)
    }

    fn need(&mut self, p: &str) -> Res<()> {
        if self.eat(p)? { Ok(()) } else { self.fail() }
    }

    fn need_word(&mut self, w: &str) -> Res<()> {
        if self.eat_word(w)? { Ok(()) } else { self.fail() }
    }

    fn semi(&mut self) -> Res<()> {
        if self.eat(";")? || self.newline || self.is("}") || self.tok == Tok::End { Ok(()) } else { self.fail() }
    }

    fn ident(&mut self) -> Res<Name> {
        match &self.tok {
            Tok::Id(n) if self.escaped || !RESERVED.contains(&&**n) => {
                let n = n.clone();
                self.next()?;
                Ok(n)
            }
            _ => self.fail(),
        }
    }

    /// Schaut auf das folgende Zeichen, ohne es zu verbrauchen.
    fn ahead(&mut self) -> Res<(Tok, bool)> {
        let keep = (self.pos, self.start, self.last, self.newline, self.escaped);
        self.newline = false;
        self.space()?;
        let tok = self.scan();
        let nl = self.newline;
        (self.pos, self.start, self.last, self.newline, self.escaped) = keep;
        Ok((tok.unwrap_or(Tok::End), nl))
    }

    fn deeper<T>(&mut self, f: impl FnOnce(&mut Self) -> Res<T>) -> Res<T> {
        self.depth += 1;
        if self.depth > 600 {
            return Err("Zu tief verschachtelt".into());
        }
        let r = f(self);
        self.depth -= 1;
        r
    }

    fn directives(&mut self) {
        if matches!(&self.tok, Tok::Str(s) if &**s == "use strict") {
            self.strict = true;
        }
    }

    // --- Anweisungen -------------------------------------------------------------------------

    fn block(&mut self) -> Res<Vec<Stmt>> {
        self.need("{")?;
        let mut out = Vec::new();
        while !self.is("}") {
            out.push(self.stmt()?);
        }
        self.next()?;
        Ok(out)
    }

    fn stmt(&mut self) -> Res<Stmt> {
        self.deeper(Self::stmt_inner)
    }

    fn stmt_inner(&mut self) -> Res<Stmt> {
        if self.is("{") {
            return Ok(Stmt::Block(self.block()?));
        }
        if self.eat(";")? {
            return Ok(Stmt::Empty);
        }
        let word = match &self.tok {
            Tok::Id(n) if !self.escaped => n.clone(),
            _ => return self.expr_stmt(),
        };
        match &*word {
            "var" | "const" => {
                let s = self.var(true)?;
                self.semi()?;
                Ok(s)
            }
            "let" if matches!(self.ahead()?.0, Tok::Id(ref n) if !matches!(&**n, "in" | "instanceof" | "of")) || matches!(self.ahead()?.0, Tok::Punct("[" | "{")) => {
                let s = self.var(true)?;
                self.semi()?;
                Ok(s)
            }
            "function" => Ok(Stmt::Func(self.func(false)?)),
            "async" if matches!(self.ahead()?, (Tok::Id(ref n), false) if &**n == "function") => {
                self.next()?;
                Ok(Stmt::Func(self.func(true)?))
            }
            "class" => Ok(Stmt::Class(self.class()?)),
            "if" => {
                self.next()?;
                let c = self.paren()?;
                // Eine Funktion ohne Klammern verhält sich wie im eigenen Block.
                let wrap = |s| if matches!(s, Stmt::Func(_)) { Stmt::Block(vec![s]) } else { s };
                let a = wrap(self.stmt()?);
                let b = if self.eat_word("else")? { Some(Box::new(wrap(self.stmt()?))) } else { None };
                Ok(Stmt::If(c, Box::new(a), b))
            }
            "for" => self.for_stmt(),
            "with" => {
                self.next()?;
                Ok(Stmt::With(self.paren()?, Box::new(self.stmt()?)))
            }
            "while" => {
                self.next()?;
                Ok(Stmt::While(self.paren()?, Box::new(self.stmt()?)))
            }
            "do" => {
                self.next()?;
                let body = self.stmt()?;
                self.need_word("while")?;
                let c = self.paren()?;
                self.eat(";")?;
                Ok(Stmt::DoWhile(Box::new(body), c))
            }
            "return" => {
                self.next()?;
                let e = if self.is(";") || self.is("}") || self.newline || self.tok == Tok::End { None } else { Some(self.expr(true)?) };
                self.semi()?;
                Ok(Stmt::Return(e))
            }
            "break" | "continue" => {
                self.next()?;
                let label = if self.newline || !matches!(self.tok, Tok::Id(_)) { None } else { Some(self.ident()?) };
                self.semi()?;
                Ok(if &*word == "break" { Stmt::Break(label) } else { Stmt::Continue(label) })
            }
            "throw" => {
                self.next()?;
                let e = self.expr(true)?;
                self.semi()?;
                Ok(Stmt::Throw(e))
            }
            "try" => {
                self.next()?;
                let body = self.block()?;
                let mut catch = None;
                if self.eat_word("catch")? {
                    let mut pat = None;
                    if self.eat("(")? {
                        pat = Some(self.pat()?);
                        self.need(")")?;
                    }
                    catch = Some((pat, self.block()?));
                }
                let last = if self.eat_word("finally")? { Some(self.block()?) } else { None };
                if catch.is_none() && last.is_none() {
                    return self.fail();
                }
                Ok(Stmt::Try(body, catch, last))
            }
            "switch" => {
                self.next()?;
                let on = self.paren()?;
                self.need("{")?;
                let mut cases = Vec::new();
                while !self.eat("}")? {
                    let test = if self.eat_word("default")? {
                        None
                    } else {
                        self.need_word("case")?;
                        Some(self.expr(true)?)
                    };
                    self.need(":")?;
                    let mut body = Vec::new();
                    while !self.is("}") && !self.word_is("case") && !self.word_is("default") {
                        body.push(self.stmt()?);
                    }
                    cases.push((test, body));
                }
                Ok(Stmt::Switch(on, cases))
            }
            "debugger" => {
                self.next()?;
                self.semi()?;
                Ok(Stmt::Empty)
            }
            "import" if !matches!(self.ahead()?.0, Tok::Punct("(" | ".")) => self.import(),
            "export" => self.export(),
            _ => {
                if !RESERVED.contains(&&*word) && self.ahead()?.0 == Tok::Punct(":") {
                    self.next()?;
                    self.next()?;
                    return Ok(Stmt::Label(word, Box::new(self.stmt()?)));
                }
                self.expr_stmt()
            }
        }
    }

    fn expr_stmt(&mut self) -> Res<Stmt> {
        let e = self.expr(true)?;
        self.semi()?;
        Ok(Stmt::Expr(e))
    }

    fn paren(&mut self) -> Res<Expr> {
        self.need("(")?;
        let e = self.expr(true)?;
        self.need(")")?;
        Ok(e)
    }

    fn var(&mut self, allow_in: bool) -> Res<Stmt> {
        let kind = match self.next()? {
            Tok::Id(n) if &*n == "var" => Decl::Var,
            Tok::Id(n) if &*n == "let" => Decl::Let,
            _ => Decl::Const,
        };
        let mut list = Vec::new();
        loop {
            let pat = self.pat()?;
            let init = if self.eat("=")? { Some(named(self.assign(allow_in)?, &pat)) } else { None };
            list.push((pat, init));
            if !self.eat(",")? {
                return Ok(Stmt::Var(kind, list));
            }
        }
    }

    fn for_stmt(&mut self) -> Res<Stmt> {
        self.next()?;
        let wait = self.eat_word("await")?;
        self.need("(")?;
        let decl = self.word_is("var") || self.word_is("const") || self.word_is("let") && !matches!(self.ahead()?.0, Tok::Id(ref n) if matches!(&**n, "in" | "of")) && !matches!(self.ahead()?.0, Tok::Punct("=" | "." | ";" | ")"));
        let mut init = None;
        if decl {
            let s = self.var(false)?;
            if self.word_is("of") || self.word_is("in") {
                let Stmt::Var(kind, mut list) = s else { return self.fail() };
                let Some((pat, _)) = list.pop() else { return self.fail() };
                return self.for_each(Some(kind), pat, wait);
            }
            init = Some(Box::new(s));
        } else if !self.is(";") {
            let e = self.expr(false)?;
            if self.word_is("of") || self.word_is("in") {
                let pat = to_pat(e)?;
                return self.for_each(None, pat, wait);
            }
            init = Some(Box::new(Stmt::Expr(e)));
        }
        self.need(";")?;
        let test = if self.is(";") { None } else { Some(self.expr(true)?) };
        self.need(";")?;
        let step = if self.is(")") { None } else { Some(self.expr(true)?) };
        self.need(")")?;
        Ok(Stmt::For(init, test, step, Box::new(self.stmt()?)))
    }

    fn for_each(&mut self, kind: Option<Decl>, pat: Pat, wait: bool) -> Res<Stmt> {
        let of = self.word_is("of");
        self.next()?;
        let on = if of { self.assign(true)? } else { self.expr(true)? };
        self.need(")")?;
        let body = Box::new(self.stmt()?);
        Ok(if of { Stmt::ForOf(kind, pat, on, body, wait) } else { Stmt::ForIn(kind, pat, on, body) })
    }

    // --- Module ------------------------------------------------------------------------------

    fn module_name(&mut self) -> Res<Name> {
        match &self.tok {
            Tok::Str(s) | Tok::Id(s) => {
                let s = s.clone();
                self.next()?;
                Ok(s)
            }
            _ => self.fail(),
        }
    }

    fn from(&mut self) -> Res<Name> {
        self.need_word("from")?;
        let n = self.module_name()?;
        if self.eat_word("with")? || self.eat_word("assert")? {
            self.assign(true)?;
        }
        self.semi()?;
        Ok(n)
    }

    fn names(&mut self) -> Res<Vec<(Name, Name)>> {
        self.need("{")?;
        let mut out = Vec::new();
        while !self.eat("}")? {
            let a = self.module_name()?;
            let b = if self.eat_word("as")? { self.module_name()? } else { a.clone() };
            out.push((a, b));
            if !self.is("}") {
                self.need(",")?;
            }
        }
        Ok(out)
    }

    fn import(&mut self) -> Res<Stmt> {
        self.next()?;
        if let Tok::Str(s) = &self.tok {
            let s = s.clone();
            self.next()?;
            self.semi()?;
            return Ok(Stmt::Import(s, Vec::new()));
        }
        let mut list = Vec::new();
        if matches!(self.tok, Tok::Id(_)) {
            list.push(("default".into(), self.ident()?));
            if !self.eat(",")? {
                return Ok(Stmt::Import(self.from()?, list));
            }
        }
        if self.eat("*")? {
            self.need_word("as")?;
            list.push(("*".into(), self.ident()?));
        } else {
            list.extend(self.names()?);
        }
        Ok(Stmt::Import(self.from()?, list))
    }

    fn export(&mut self) -> Res<Stmt> {
        self.next()?;
        if self.eat("*")? {
            if self.eat_word("as")? {
                let n = self.module_name()?;
                return Ok(Stmt::ExportFrom(self.from()?, vec![("*".into(), n)]));
            }
            return Ok(Stmt::ExportStar(self.from()?));
        }
        if self.is("{") {
            let names = self.names()?;
            if self.word_is("from") {
                return Ok(Stmt::ExportFrom(self.from()?, names));
            }
            self.semi()?;
            return Ok(Stmt::Export(names));
        }
        if self.eat_word("default")? {
            let own: Name = "*default*".into();
            let is_func = self.word_is("function") || self.word_is("async") && matches!(self.ahead()?, (Tok::Id(ref n), false) if &**n == "function");
            if is_func {
                let a = self.eat_word("async")?;
                let f = self.func(a)?;
                // Auch ohne Namen gilt die Funktion schon vor ihrer Zeile.
                let f = if f.name.is_empty() { Rc::new(Func { name: own.clone(), ..Rc::try_unwrap(f).map_err(|_| "export")? }) } else { f };
                let name = f.name.clone();
                return Ok(Stmt::Block(vec![Stmt::Func(f), Stmt::Export(vec![(name, "default".into())])]));
            }
            if self.word_is("class") {
                let mut c = self.class()?;
                let name = c.name.get_or_insert(own).clone();
                return Ok(Stmt::Block(vec![Stmt::Class(c), Stmt::Export(vec![(name, "default".into())])]));
            }
            let e = self.assign(true)?;
            self.semi()?;
            return Ok(Stmt::Block(vec![Stmt::Var(Decl::Const, vec![(Pat::Ident(own.clone()), Some(e))]), Stmt::Export(vec![(own, "default".into())])]));
        }
        let s = self.stmt()?;
        let mut names = Vec::new();
        match &s {
            Stmt::Var(_, list) => list.iter().for_each(|(p, _)| bound(p, &mut names)),
            Stmt::Func(f) => names.push(f.name.clone()),
            Stmt::Class(c) => names.extend(c.name.clone()),
            _ => return self.fail(),
        }
        Ok(Stmt::Block(vec![s, Stmt::Export(names.into_iter().map(|n| (n.clone(), n)).collect())]))
    }

    // --- Funktionen und Klassen --------------------------------------------------------------

    /// Ab `function`; `async` ist schon gelesen.
    fn func(&mut self, is_async: bool) -> Res<Rc<Func>> {
        let from = self.start;
        self.need_word("function")?;
        let is_gen = self.eat("*")?;
        let name = if self.is("(") { "".into() } else { self.ident()? };
        self.rest_of(name, Role::Plain, is_async, is_gen, from)
    }

    /// Parameter und Rumpf.
    fn rest_of(&mut self, name: Name, role: Role, is_async: bool, is_gen: bool, from: usize) -> Res<Rc<Func>> {
        let keep = (self.in_async, self.in_gen, self.strict);
        (self.in_async, self.in_gen) = (is_async, is_gen);
        self.need("(")?;
        let (mut params, mut rest) = (Vec::new(), None);
        while !self.eat(")")? {
            if self.eat("...")? {
                rest = Some(self.pat()?);
            } else {
                params.push(self.elem()?);
            }
            if !self.is(")") {
                self.need(",")?;
            }
        }
        let (body, end) = self.body()?;
        let strict = self.strict;
        (self.in_async, self.in_gen, self.strict) = keep;
        self.next()?;
        Ok(Rc::new(Func { name, params, rest, body, role, is_async, is_gen, strict, source: (from, end) }))
    }

    /// Rumpf ohne die schließende Klammer zu verbrauchen: Danach gilt wieder der äußere Zustand.
    fn body(&mut self) -> Res<(Vec<Stmt>, usize)> {
        self.need("{")?;
        self.directives();
        let mut body = Vec::new();
        while !self.is("}") {
            body.push(self.stmt()?);
        }
        Ok((body, self.pos))
    }

    fn elem(&mut self) -> Res<Elem> {
        let pat = self.pat()?;
        let default = if self.eat("=")? { Some(named(self.assign(true)?, &pat)) } else { None };
        Ok(Elem { pat, default })
    }

    fn pat(&mut self) -> Res<Pat> {
        if self.eat("[")? {
            let (mut list, mut rest) = (Vec::new(), None);
            while !self.eat("]")? {
                if self.eat(",")? {
                    list.push(None);
                    continue;
                }
                if self.eat("...")? {
                    rest = Some(Box::new(self.pat()?));
                } else {
                    list.push(Some(self.elem()?));
                }
                if !self.is("]") {
                    self.need(",")?;
                }
            }
            return Ok(Pat::Array(list, rest));
        }
        if self.eat("{")? {
            let (mut list, mut rest) = (Vec::new(), None);
            while !self.eat("}")? {
                if self.eat("...")? {
                    rest = Some(Box::new(self.pat()?));
                } else {
                    let plain = matches!(self.tok, Tok::Id(_));
                    let key = self.key()?;
                    let elem = if self.eat(":")? {
                        self.elem()?
                    } else if let (true, Key::Name(n)) = (plain, &key) {
                        let pat = Pat::Ident(n.clone());
                        let default = if self.eat("=")? { Some(named(self.assign(true)?, &pat)) } else { None };
                        Elem { pat, default }
                    } else {
                        return self.fail();
                    };
                    list.push((key, elem));
                }
                if !self.is("}") {
                    self.need(",")?;
                }
            }
            return Ok(Pat::Object(list, rest));
        }
        Ok(Pat::Ident(self.ident()?))
    }

    fn key(&mut self) -> Res<Key> {
        let k = match &self.tok {
            Tok::Id(n) | Tok::Str(n) => Key::Name(n.clone()),
            Tok::Private(n) => Key::Private(n.clone()),
            Tok::Num(n) => Key::Name(super::number_text(*n).into()),
            Tok::Punct("[") => {
                self.next()?;
                let e = self.assign(true)?;
                if !self.is("]") {
                    return self.fail();
                }
                Key::Computed(e)
            }
            _ => return self.fail(),
        };
        self.next()?;
        Ok(k)
    }

    /// Steht hier ein Zusatz wie `get` oder `async` und nicht selbst der Name?
    fn modifier(&mut self, w: &str) -> Res<bool> {
        if !self.word_is(w) {
            return Ok(false);
        }
        let (t, nl) = self.ahead()?;
        let name = matches!(t, Tok::Punct("(" | "," | "}" | ":" | "=" | ";") | Tok::End) || (w == "async" && nl) || (nl && w != "static" && w != "async" && t == Tok::Punct("*"));
        if name {
            return Ok(false);
        }
        self.next()?;
        Ok(true)
    }

    fn class(&mut self) -> Res<Class> {
        let from = self.start;
        self.next()?;
        let name = if matches!(self.tok, Tok::Id(_)) && !self.word_is("extends") { Some(self.ident()?) } else { None };
        let keep = std::mem::replace(&mut self.strict, true);
        let parent = if self.eat_word("extends")? { Some(self.postfix_base()?) } else { None };
        self.need("{")?;
        let (mut ctor, mut members) = (None, Vec::new());
        while !self.is("}") {
            if self.eat(";")? {
                continue;
            }
            let fixed = self.modifier("static")?;
            if fixed && self.is("{") {
                let keep = std::mem::take(&mut self.in_async);
                members.push((true, Member::Block(self.block()?)));
                self.in_async = keep;
                continue;
            }
            let start = self.start;
            let is_async = self.modifier("async")?;
            let is_gen = self.eat("*")?;
            let get = !is_async && !is_gen && self.modifier("get")?;
            let set = !is_async && !is_gen && !get && self.modifier("set")?;
            let key = self.key()?;
            let name: Name = if let Key::Name(n) | Key::Private(n) = &key { n.clone() } else { "".into() };
            if self.is("(") {
                if !fixed && matches!(&key, Key::Name(n) if &**n == "constructor") {
                    let role = if parent.is_some() { Role::Derived } else { Role::Ctor };
                    ctor = Some(self.rest_of(name, role, false, false, start)?);
                    continue;
                }
                let f = self.rest_of(name, Role::Method, is_async, is_gen, start)?;
                members.push((fixed, if get { Member::Get(key, f) } else if set { Member::Set(key, f) } else { Member::Method(key, f) }));
                continue;
            }
            let keep = std::mem::take(&mut self.in_async);
            let init = if self.eat("=")? { Some(named(self.assign(true)?, &Pat::Ident(name))) } else { None };
            self.in_async = keep;
            self.semi()?;
            members.push((fixed, Member::Field(key, init)));
        }
        let end = self.pos;
        self.strict = keep;
        self.next()?;
        Ok(Class { name, parent, ctor, members, source: (from, end) })
    }

    fn arrow(&mut self, params: Vec<Expr>, is_async: bool, from: usize) -> Res<Expr> {
        let (mut list, mut rest) = (Vec::new(), None);
        for p in params {
            match p {
                Expr::Spread(e) => rest = Some(to_pat(*e)?),
                e => list.push(to_elem(e)?),
            }
        }
        self.need("=>")?;
        let keep = (self.in_async, self.in_gen, self.strict);
        (self.in_async, self.in_gen) = (is_async, false);
        let (body, end);
        if self.is("{") {
            (body, end) = self.body()?;
            (self.in_async, self.in_gen, self.strict) = keep;
            self.next()?;
        } else {
            let e = self.assign(true)?;
            body = vec![Stmt::Return(Some(e))];
            end = self.last;
            (self.in_async, self.in_gen, self.strict) = keep;
        }
        Ok(Expr::Func(Rc::new(Func { name: "".into(), params: list, rest, body, role: Role::Arrow, is_async, is_gen: false, strict: self.strict, source: (from, end) })))
    }

    // --- Ausdrücke ---------------------------------------------------------------------------

    fn expr(&mut self, allow_in: bool) -> Res<Expr> {
        let e = self.assign(allow_in)?;
        if !self.is(",") {
            return Ok(e);
        }
        let mut list = vec![e];
        while self.eat(",")? {
            list.push(self.assign(allow_in)?);
        }
        Ok(Expr::Seq(list))
    }

    fn assign(&mut self, allow_in: bool) -> Res<Expr> {
        self.deeper(|p| p.assign_inner(allow_in))
    }

    fn assign_inner(&mut self, allow_in: bool) -> Res<Expr> {
        let from = self.start;
        if self.in_gen && self.word_is("yield") {
            self.next()?;
            let all = !self.newline && self.eat("*")?;
            let none = self.newline || matches!(self.tok, Tok::End | Tok::Punct(")" | "]" | "}" | "," | ";" | ":")) || self.word_is("in") || self.word_is("of");
            return Ok(Expr::Yield(if none { None } else { Some(Box::new(self.assign(allow_in)?)) }, all));
        }
        if self.word_is("async") {
            let (t, nl) = self.ahead()?;
            if let (Tok::Id(n), false) = (&t, nl) {
                if !RESERVED.contains(&&**n) && !matches!(&**n, "of" | "in") {
                    self.next()?;
                    let n = self.ident()?;
                    return self.arrow(vec![Expr::Ident(n)], true, from);
                }
            }
        }
        let left = self.cond(allow_in)?;
        if self.is("=>") && !self.newline {
            return match left {
                Expr::Ident(_) => self.arrow(vec![left], false, from),
                Expr::Paren(e) => {
                    let list = match *e {
                        Expr::Seq(l) => l,
                        e => vec![e],
                    };
                    self.arrow(list, false, from)
                }
                // `async (a, b) =>` sieht bis hierhin wie ein Aufruf aus.
                Expr::Call(f, args, false) if matches!(&*f, Expr::Ident(n) if &**n == "async") => self.arrow(args, true, from),
                _ => self.fail(),
            };
        }
        let Tok::Punct(p) = &self.tok else { return Ok(left) };
        let set = match *p {
            "=" => Set::Plain,
            "+=" => Set::Bin(Bin::Add),
            "-=" => Set::Bin(Bin::Sub),
            "*=" => Set::Bin(Bin::Mul),
            "/=" => Set::Bin(Bin::Div),
            "%=" => Set::Bin(Bin::Mod),
            "**=" => Set::Bin(Bin::Pow),
            "<<=" => Set::Bin(Bin::Shl),
            ">>=" => Set::Bin(Bin::Shr),
            ">>>=" => Set::Bin(Bin::Ushr),
            "&=" => Set::Bin(Bin::And),
            "|=" => Set::Bin(Bin::Or),
            "^=" => Set::Bin(Bin::Xor),
            "&&=" => Set::Logic(Logic::And),
            "||=" => Set::Logic(Logic::Or),
            "??=" => Set::Logic(Logic::Nullish),
            _ => return Ok(left),
        };
        let pat = if set == Set::Plain { to_pat(left)? } else { target(left)? };
        self.next()?;
        let right = named(self.assign(allow_in)?, &pat);
        Ok(Expr::Assign(set, Box::new(pat), Box::new(right)))
    }

    fn cond(&mut self, allow_in: bool) -> Res<Expr> {
        let c = self.binary(0, allow_in)?;
        if !self.is("?") {
            return Ok(c);
        }
        self.next()?;
        let a = self.assign(true)?;
        self.need(":")?;
        let b = self.assign(allow_in)?;
        Ok(Expr::Cond(Box::new(c), Box::new(a), Box::new(b)))
    }

    fn binary(&mut self, min: u8, allow_in: bool) -> Res<Expr> {
        let mut left = if let Tok::Private(n) = &self.tok {
            // `#x in obj`
            let n = n.clone();
            self.next()?;
            self.need_word("in")?;
            Expr::PrivateIn(n, Box::new(self.binary(8, allow_in)?))
        } else {
            self.unary()?
        };
        loop {
            let (level, op) = match &self.tok {
                Tok::Punct(p) => match *p {
                    "??" => (1, Err(Logic::Nullish)),
                    "||" => (1, Err(Logic::Or)),
                    "&&" => (2, Err(Logic::And)),
                    "|" => (3, Ok(Bin::Or)),
                    "^" => (4, Ok(Bin::Xor)),
                    "&" => (5, Ok(Bin::And)),
                    "==" => (6, Ok(Bin::Eq)),
                    "!=" => (6, Ok(Bin::Ne)),
                    "===" => (6, Ok(Bin::Same)),
                    "!==" => (6, Ok(Bin::NotSame)),
                    "<" => (7, Ok(Bin::Lt)),
                    ">" => (7, Ok(Bin::Gt)),
                    "<=" => (7, Ok(Bin::Le)),
                    ">=" => (7, Ok(Bin::Ge)),
                    "<<" => (8, Ok(Bin::Shl)),
                    ">>" => (8, Ok(Bin::Shr)),
                    ">>>" => (8, Ok(Bin::Ushr)),
                    "+" => (9, Ok(Bin::Add)),
                    "-" => (9, Ok(Bin::Sub)),
                    "*" => (10, Ok(Bin::Mul)),
                    "/" => (10, Ok(Bin::Div)),
                    "%" => (10, Ok(Bin::Mod)),
                    "**" => (11, Ok(Bin::Pow)),
                    _ => return Ok(left),
                },
                Tok::Id(n) if !self.escaped => match &**n {
                    "in" if allow_in => (7, Ok(Bin::In)),
                    "instanceof" => (7, Ok(Bin::Instance)),
                    _ => return Ok(left),
                },
                _ => return Ok(left),
            };
            if level <= min {
                return Ok(left);
            }
            self.next()?;
            // Potenzen gelten von rechts nach links.
            let right = Box::new(self.binary(if level == 11 { 10 } else { level }, allow_in)?);
            left = match op {
                Ok(b) => Expr::Binary(b, Box::new(left), right),
                Err(l) => Expr::Logic(l, Box::new(left), right),
            };
        }
    }

    fn unary(&mut self) -> Res<Expr> {
        let op = match &self.tok {
            Tok::Punct(p) => match *p {
                "!" => Un::Not,
                "-" => Un::Neg,
                "+" => Un::Plus,
                "~" => Un::BitNot,
                "++" | "--" => {
                    let step = if *p == "++" { 1.0 } else { -1.0 };
                    self.next()?;
                    let e = self.deeper(Self::unary)?;
                    return Ok(Expr::Update(step, true, Box::new(plain(e))));
                }
                _ => return self.postfix(),
            },
            Tok::Id(n) if !self.escaped => match &**n {
                "typeof" => Un::Typeof,
                "void" => Un::Void,
                "delete" => {
                    self.next()?;
                    return Ok(Expr::Delete(Box::new(self.deeper(Self::unary)?)));
                }
                "await" if self.in_async => {
                    self.next()?;
                    return Ok(Expr::Await(Box::new(self.deeper(Self::unary)?)));
                }
                _ => return self.postfix(),
            },
            _ => return self.postfix(),
        };
        self.next()?;
        let e = self.deeper(Self::unary)?;
        Ok(match (op, e) {
            (Un::Neg, Expr::Num(n)) => Expr::Num(-n),
            (op, e) => Expr::Unary(op, Box::new(e)),
        })
    }

    fn postfix(&mut self) -> Res<Expr> {
        let e = self.postfix_base()?;
        if (self.is("++") || self.is("--")) && !self.newline {
            let step = if self.is("++") { 1.0 } else { -1.0 };
            self.next()?;
            return Ok(Expr::Update(step, false, Box::new(plain(e))));
        }
        Ok(e)
    }

    fn args(&mut self) -> Res<Vec<Expr>> {
        self.need("(")?;
        let mut out = Vec::new();
        while !self.eat(")")? {
            out.push(self.spread()?);
            if !self.is(")") {
                self.need(",")?;
            }
        }
        Ok(out)
    }

    fn spread(&mut self) -> Res<Expr> {
        if self.eat("...")? {
            return Ok(Expr::Spread(Box::new(self.assign(true)?)));
        }
        self.assign(true)
    }

    fn postfix_base(&mut self) -> Res<Expr> {
        let e = if self.word_is("new") { self.new_expr()? } else { self.primary()? };
        self.tail(e, true)
    }

    fn new_expr(&mut self) -> Res<Expr> {
        self.next()?;
        if self.eat(".")? {
            self.need_word("target")?;
            return Ok(Expr::NewTarget);
        }
        let on = if self.word_is("new") { self.deeper(Self::new_expr)? } else { self.primary()? };
        let on = self.tail(on, false)?;
        let args = if self.is("(") { self.args()? } else { Vec::new() };
        Ok(Expr::New(Box::new(on), args))
    }

    fn tail(&mut self, mut e: Expr, calls: bool) -> Res<Expr> {
        let mut chain = false;
        loop {
            match &self.tok {
                Tok::Punct(".") => {
                    self.next()?;
                    e = match self.next()? {
                        Tok::Id(n) => Expr::Member(Box::new(e), n, false),
                        Tok::Private(n) => Expr::Private(Box::new(e), n, false),
                        _ => return self.fail(),
                    };
                }
                Tok::Punct("?.") if calls => {
                    chain = true;
                    self.next()?;
                    e = match &self.tok {
                        Tok::Punct("(") => Expr::Call(Box::new(e), self.args()?, true),
                        Tok::Punct("[") => {
                            self.next()?;
                            let i = self.expr(true)?;
                            self.need("]")?;
                            Expr::Index(Box::new(e), Box::new(i), true)
                        }
                        _ => match self.next()? {
                            Tok::Id(n) => Expr::Member(Box::new(e), n, true),
                            Tok::Private(n) => Expr::Private(Box::new(e), n, true),
                            _ => return self.fail(),
                        },
                    };
                }
                Tok::Punct("[") => {
                    self.next()?;
                    let i = self.expr(true)?;
                    self.need("]")?;
                    e = Expr::Index(Box::new(e), Box::new(i), false);
                }
                Tok::Punct("(") if calls => e = Expr::Call(Box::new(e), self.args()?, false),
                Tok::Tick => {
                    let (parts, exprs) = self.template()?;
                    e = Expr::Tagged(Box::new(e), parts, exprs);
                }
                _ => return Ok(if chain { Expr::Chain(Box::new(e)) } else { e }),
            }
        }
    }

    fn primary(&mut self) -> Res<Expr> {
        let from = self.start;
        match &self.tok {
            Tok::Num(n) => {
                let n = *n;
                self.next()?;
                Ok(Expr::Num(n))
            }
            Tok::Str(s) => {
                let s = s.clone();
                self.next()?;
                Ok(Expr::Str(s))
            }
            Tok::Tick => {
                let (parts, exprs) = self.template()?;
                Ok(Expr::Template(parts.into_iter().map(|p| p.0).collect(), exprs))
            }
            Tok::Punct("/" | "/=") => self.regex(),
            Tok::Punct("(") => {
                self.next()?;
                if self.eat(")")? {
                    return if self.is("=>") { self.arrow(Vec::new(), false, from) } else { self.fail() };
                }
                let mut list = Vec::new();
                loop {
                    list.push(self.spread()?);
                    if !self.eat(",")? || self.is(")") {
                        break;
                    }
                }
                self.need(")")?;
                if !self.is("=>") && list.iter().any(|e| matches!(e, Expr::Spread(_))) {
                    return self.fail();
                }
                let e = if list.len() == 1 { list.remove(0) } else { Expr::Seq(list) };
                Ok(Expr::Paren(Box::new(e)))
            }
            Tok::Punct("[") => {
                self.next()?;
                let mut list = Vec::new();
                while !self.eat("]")? {
                    if self.eat(",")? {
                        list.push(None);
                        continue;
                    }
                    list.push(Some(self.spread()?));
                    if !self.is("]") {
                        self.need(",")?;
                    }
                }
                Ok(Expr::Array(list))
            }
            Tok::Punct("{") => self.object(),
            Tok::Id(n) => {
                let n = n.clone();
                if self.escaped {
                    self.next()?;
                    return Ok(Expr::Ident(n));
                }
                let e = match &*n {
                    "function" => return Ok(Expr::Func(self.func(false)?)),
                    "class" => return Ok(Expr::Class(Box::new(self.class()?))),
                    "async" if matches!(self.ahead()?, (Tok::Id(ref n), false) if &**n == "function") => {
                        self.next()?;
                        return Ok(Expr::Func(self.func(true)?));
                    }
                    "import" => {
                        self.next()?;
                        if self.eat(".")? {
                            self.need_word("meta")?;
                            return Ok(Expr::ImportMeta);
                        }
                        let mut a = self.args()?;
                        return if a.is_empty() { self.fail() } else { Ok(Expr::Import(Box::new(a.remove(0)))) };
                    }
                    "this" => Expr::This,
                    "null" => Expr::Null,
                    "true" => Expr::Bool(true),
                    "false" => Expr::Bool(false),
                    "super" => Expr::Super,
                    w if RESERVED.contains(&w) => return self.fail(),
                    _ => Expr::Ident(n),
                };
                self.next()?;
                Ok(e)
            }
            _ => self.fail(),
        }
    }

    fn object(&mut self) -> Res<Expr> {
        self.next()?;
        let mut list = Vec::new();
        while !self.eat("}")? {
            if self.eat("...")? {
                list.push(Prop::Spread(self.assign(true)?));
            } else {
                let from = self.start;
                let is_async = self.modifier("async")?;
                let is_gen = self.eat("*")?;
                let get = !is_async && !is_gen && self.modifier("get")?;
                let set = !is_async && !is_gen && !get && self.modifier("set")?;
                let plain = matches!(&self.tok, Tok::Id(_)) && !get && !set;
                let key = self.key()?;
                let name: Name = if let Key::Name(n) = &key { n.clone() } else { "".into() };
                if self.is("(") {
                    let f = self.rest_of(name, Role::Method, is_async, is_gen, from)?;
                    list.push(if get { Prop::Get(key, f) } else if set { Prop::Set(key, f) } else { Prop::Value(key, Expr::Func(f)) });
                } else if self.eat(":")? {
                    let v = named(self.assign(true)?, &Pat::Ident(name));
                    list.push(Prop::Value(key, v));
                } else if plain {
                    let id = Expr::Ident(name.clone());
                    // `{a = 1}` ist nur als Muster gültig.
                    let v = if self.eat("=")? { Expr::Assign(Set::Plain, Box::new(Pat::Ident(name)), Box::new(self.assign(true)?)) } else { id };
                    list.push(Prop::Value(key, v));
                } else {
                    return self.fail();
                }
            }
            if !self.is("}") {
                self.need(",")?;
            }
        }
        Ok(Expr::Object(list))
    }
}

/// Namenlose Funktionen heißen wie die Variable, der sie zugewiesen werden.
fn named(e: Expr, pat: &Pat) -> Expr {
    let Pat::Ident(n) = pat else { return e };
    match e {
        // Arrow- und Funktionsausdrücke ohne Namen; `role` bleibt, nur der sichtbare Name ändert sich.
        Expr::Func(f) if f.name.is_empty() && f.role == Role::Arrow => match Rc::try_unwrap(f) {
            Ok(f) => Expr::Func(Rc::new(Func { name: n.clone(), ..f })),
            Err(f) => Expr::Func(f),
        },
        e => e,
    }
}

fn plain(e: Expr) -> Expr {
    if let Expr::Paren(e) = e { plain(*e) } else { e }
}

fn target(e: Expr) -> Res<Pat> {
    match plain(e) {
        Expr::Ident(n) => Ok(Pat::Ident(n)),
        e @ (Expr::Member(..) | Expr::Index(..) | Expr::Private(..)) => Ok(Pat::Expr(Box::new(e))),
        // Alte Skripte weisen Aufrufen etwas zu; das scheitert erst beim Ausführen.
        e @ Expr::Call(..) => Ok(Pat::Expr(Box::new(e))),
        _ => Err("Ungültiges Ziel einer Zuweisung".into()),
    }
}

fn to_elem(e: Expr) -> Res<Elem> {
    Ok(match e {
        Expr::Assign(Set::Plain, pat, v) => Elem { pat: *pat, default: Some(*v) },
        e => Elem { pat: to_pat(e)?, default: None },
    })
}

fn to_pat(e: Expr) -> Res<Pat> {
    match e {
        Expr::Array(list) => {
            let (mut out, mut rest) = (Vec::new(), None);
            for e in list {
                match e {
                    None => out.push(None),
                    Some(Expr::Spread(e)) => rest = Some(Box::new(to_pat(*e)?)),
                    Some(e) => out.push(Some(to_elem(e)?)),
                }
            }
            Ok(Pat::Array(out, rest))
        }
        Expr::Object(list) => {
            let (mut out, mut rest) = (Vec::new(), None);
            for p in list {
                match p {
                    Prop::Value(k, v) => out.push((k, to_elem(v)?)),
                    Prop::Spread(e) => rest = Some(Box::new(to_pat(e)?)),
                    _ => return Err("Ungültiges Muster".into()),
                }
            }
            Ok(Pat::Object(out, rest))
        }
        e => target(e),
    }
}

/// Alle Namen, die ein Muster belegt.
pub fn bound(p: &Pat, out: &mut Vec<Name>) {
    match p {
        Pat::Ident(n) => out.push(n.clone()),
        Pat::Array(list, rest) => {
            list.iter().flatten().for_each(|e| bound(&e.pat, out));
            rest.iter().for_each(|r| bound(r, out));
        }
        Pat::Object(list, rest) => {
            list.iter().for_each(|e| bound(&e.1.pat, out));
            rest.iter().for_each(|r| bound(r, out));
        }
        Pat::Expr(_) => {}
    }
}
