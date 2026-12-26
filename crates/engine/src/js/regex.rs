//! Reguläre Ausdrücke mit Zurückverfolgung, wie JavaScript sie verlangt.

#[derive(Clone, Copy, Debug, PartialEq)]
enum Prop { Letter, Upper, Lower, Number, Punct, Symbol, Space, Mark, Emoji, Latin, Greek, Cyrillic, Han, Kana, Hangul, Arabic, Hebrew, Any, Ascii, Block(u32, u32), None }

#[derive(Clone, Debug)]
enum Item {
    Range(u32, u32),
    Digit(bool),
    Word(bool),
    Space(bool),
    Prop(Prop, bool),
}

#[derive(Clone, Debug)]
enum Node {
    Empty,
    Char(u32),
    Any,
    Class(Vec<Item>, bool),
    Start,
    End,
    Word(bool),
    Group(Box<Node>, Option<usize>),
    Back(usize),
    NamedBack(String),
    Seq(Vec<Node>),
    Alt(Vec<Node>),
    Repeat(Box<Node>, u32, u32, bool, (usize, usize)),
    Look(Box<Node>, bool, bool),
}

#[derive(Clone, Debug)]
enum Op {
    Char(u32, bool),
    Any(bool),
    Class(Vec<Item>, bool, bool),
    Start,
    End,
    Word(bool),
    Save(usize),
    Clear(usize, usize),
    Back(usize, bool),
    /// Erst der eine, dann der andere Weg
    Split(usize, usize),
    Jump(usize),
    /// Merkt sich die Stelle; eine leere Runde wird nicht wiederholt.
    Mark(usize),
    Moved(usize),
    /// Zähler für begrenzte Wiederholungen: zurücksetzen, prüfen (Mindestzahl, Höchstzahl, gierig, Ausgang), erhöhen
    Reset(usize),
    Test(usize, u32, u32, bool, usize),
    Add(usize),
    /// Vorausschau: Ende, negativ
    Look(usize, bool),
    Done,
}

pub struct Regex {
    ops: Vec<Op>,
    pub groups: usize,
    marks: usize,
    pub names: Vec<(String, usize)>,
    pub global: bool,
    pub sticky: bool,
    pub unicode: bool,
    pub indices: bool,
    icase: bool,
    multi: bool,
    all: bool,
    first: Option<u16>,
}

struct Parser<'a> {
    c: Vec<char>,
    i: usize,
    groups: usize,
    names: Vec<(String, usize)>,
    unicode: bool,
    depth: usize,
    src: std::marker::PhantomData<&'a ()>,
}

type Res<T> = Result<T, String>;

fn is_word(c: u32) -> bool {
    c < 128 && (c as u8).is_ascii_alphanumeric() || c == 95
}

fn is_space(c: u32) -> bool {
    matches!(c, 9..=13 | 32 | 0xa0 | 0xfeff | 0x2028 | 0x2029) || c > 127 && char::from_u32(c).is_some_and(char::is_whitespace)
}

fn fold(c: u32) -> u32 {
    if c < 128 {
        return if (97..=122).contains(&c) { c - 32 } else { c };
    }
    let Some(ch) = char::from_u32(c) else { return c };
    let mut up = ch.to_uppercase();
    match (up.next(), up.next()) {
        (Some(u), None) => u as u32,
        _ => c,
    }
}

impl Prop {
    fn parse(s: &str) -> Option<Prop> {
        let v = s.rsplit('=').next().unwrap_or(s);
        Some(match v {
            "L" | "Letter" | "Alphabetic" | "Alpha" | "ID_Start" | "ID_Continue" => Prop::Letter,
            "Lu" | "Uppercase_Letter" | "Uppercase" | "Lt" => Prop::Upper,
            "Ll" | "Lowercase_Letter" | "Lowercase" => Prop::Lower,
            "N" | "Number" | "Nd" | "Decimal_Number" | "Nl" | "No" => Prop::Number,
            "P" | "Punctuation" | "Pd" | "Ps" | "Pe" | "Pi" | "Pf" | "Po" | "Pc" => Prop::Punct,
            "S" | "Symbol" | "Sm" | "Sc" | "Sk" | "So" => Prop::Symbol,
            "Z" | "Zs" | "Zl" | "Zp" | "Separator" | "Space_Separator" | "White_Space" => Prop::Space,
            "M" | "Mark" | "Mn" | "Mc" | "Me" | "Emoji_Modifier" => Prop::Mark,
            "Emoji" | "Emoji_Presentation" | "Extended_Pictographic" | "Emoji_Modifier_Base" | "RGI_Emoji" => Prop::Emoji,
            "Latin" | "Latn" => Prop::Latin,
            "Greek" | "Grek" => Prop::Greek,
            "Cyrillic" | "Cyrl" => Prop::Cyrillic,
            "Han" | "Hani" => Prop::Han,
            "Hiragana" | "Katakana" | "Hira" | "Kana" => Prop::Kana,
            "Hangul" | "Hang" => Prop::Hangul,
            "Arabic" | "Arab" => Prop::Arabic,
            "Hebrew" | "Hebr" => Prop::Hebrew,
            "Any" | "Assigned" => Prop::Any,
            "ASCII" => Prop::Ascii,
            // Seltene Angaben: lieber nichts treffen als das ganze Skript scheitern lassen.
            "C" | "Cc" | "Cf" | "Co" | "Cn" | "Cs" | "Control" | "Other" | "Default_Ignorable_Code_Point" | "Regional_Indicator" => Prop::Mark,
            _ => {
                const BLOCKS: &[(&str, u32, u32)] = &[
                    ("Armenian", 0x530, 0x58f), ("Syriac", 0x700, 0x74f), ("Thaana", 0x780, 0x7bf), ("Nko", 0x7c0, 0x7ff), ("Samaritan", 0x800, 0x83f), ("Mandaic", 0x840, 0x85f), ("Devanagari", 0x900, 0x97f),
                    ("Bengali", 0x980, 0x9ff), ("Gurmukhi", 0xa00, 0xa7f), ("Gujarati", 0xa80, 0xaff), ("Oriya", 0xb00, 0xb7f), ("Tamil", 0xb80, 0xbff), ("Telugu", 0xc00, 0xc7f), ("Kannada", 0xc80, 0xcff),
                    ("Malayalam", 0xd00, 0xd7f), ("Sinhala", 0xd80, 0xdff), ("Thai", 0xe00, 0xe7f), ("Lao", 0xe80, 0xeff), ("Tibetan", 0xf00, 0xfff), ("Myanmar", 0x1000, 0x109f), ("Georgian", 0x10a0, 0x10ff),
                    ("Ethiopic", 0x1200, 0x139f), ("Cherokee", 0x13a0, 0x13ff), ("Khmer", 0x1780, 0x17ff), ("Mongolian", 0x1800, 0x18af), ("Bopomofo", 0x3100, 0x312f),
                ];
                match BLOCKS.iter().find(|b| b.0 == v) {
                    Some(b) => Prop::Block(b.1, b.2),
                    // Eine seltene Schrift: trifft nichts, aber das Skript läuft weiter.
                    None if s.contains('=') => Prop::None,
                    None => return None,
                }
            }
        })
    }
    fn has(self, n: u32) -> bool {
        let Some(c) = char::from_u32(n) else { return self == Prop::Any };
        match self {
            Prop::Letter => c.is_alphabetic(),
            Prop::Upper => c.is_uppercase(),
            Prop::Lower => c.is_lowercase(),
            Prop::Number => c.is_numeric(),
            Prop::Space => c.is_whitespace(),
            Prop::Punct => c.is_ascii_punctuation() && !"$+<=>^`|~".contains(c) || matches!(n, 0xa1 | 0xa7 | 0xab | 0xb6 | 0xb7 | 0xbb | 0xbf | 0x2010..=0x2027 | 0x2030..=0x205e | 0x3001..=0x3003 | 0x3008..=0x3011),
            Prop::Symbol => "$+<=>^`|~".contains(c) || matches!(n, 0xa2..=0xa9 | 0xac | 0xae..=0xb1 | 0xb4 | 0xd7 | 0xf7 | 0x20a0..=0x20c0 | 0x2100..=0x2bff | 0x1f000..=0x1faff),
            Prop::Mark => matches!(n, 0x300..=0x36f | 0x483..=0x489 | 0x591..=0x5bd | 0x610..=0x61a | 0x64b..=0x65f | 0x900..=0x903 | 0x1ab0..=0x1aff | 0x1dc0..=0x1dff | 0x20d0..=0x20ff | 0xfe00..=0xfe0f | 0xfe20..=0xfe2f | 0x1f3fb..=0x1f3ff),
            Prop::Emoji => matches!(n, 0xa9 | 0xae | 0x203c | 0x2049 | 0x2122 | 0x2139 | 0x2194..=0x21aa | 0x231a..=0x23ff | 0x25aa..=0x27bf | 0x2934..=0x2b55 | 0x1f000..=0x1faff),
            Prop::Latin => c.is_alphabetic() && (n < 0x250 || (0x1e00..0x1f00).contains(&n)),
            Prop::Greek => matches!(n, 0x370..=0x3ff | 0x1f00..=0x1fff),
            Prop::Cyrillic => matches!(n, 0x400..=0x52f),
            Prop::Han => matches!(n, 0x2e80..=0x2fdf | 0x3005 | 0x3007 | 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xf900..=0xfaff | 0x20000..=0x323af),
            Prop::Kana => matches!(n, 0x3041..=0x30ff | 0x31f0..=0x31ff | 0xff66..=0xff9f),
            Prop::Hangul => matches!(n, 0x1100..=0x11ff | 0x3130..=0x318f | 0xac00..=0xd7af),
            Prop::Arabic => matches!(n, 0x600..=0x6ff | 0x750..=0x77f | 0x8a0..=0x8ff | 0xfb50..=0xfdff | 0xfe70..=0xfeff),
            Prop::Hebrew => matches!(n, 0x591..=0x5f4),
            Prop::Any => true,
            Prop::Ascii => n < 128,
            Prop::Block(a, b) => (a..=b).contains(&n),
            Prop::None => false,
        }
    }
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.c.get(self.i).copied()
    }

    fn eat(&mut self, s: &str) -> bool {
        let n = s.chars().count();
        let yes = self.c[self.i..].iter().take(n).copied().eq(s.chars());
        if yes {
            self.i += n;
        }
        yes
    }

    fn alt(&mut self) -> Res<Node> {
        self.depth += 1;
        if self.depth > 200 {
            return Err("zu tief verschachtelt".into());
        }
        let mut list = vec![self.seq()?];
        while self.eat("|") {
            list.push(self.seq()?);
        }
        self.depth -= 1;
        Ok(if list.len() == 1 { list.remove(0) } else { Node::Alt(list) })
    }

    fn seq(&mut self) -> Res<Node> {
        let mut out = Vec::new();
        while let Some(c) = self.peek() {
            if c == '|' || c == ')' {
                break;
            }
            let from = self.groups;
            let atom = self.atom()?;
            out.push(self.quantity(atom, from)?);
        }
        Ok(if out.len() == 1 { out.remove(0) } else { Node::Seq(out) })
    }

    fn quantity(&mut self, atom: Node, from: usize) -> Res<Node> {
        let (min, max) = match self.peek() {
            Some('*') => (0, u32::MAX),
            Some('+') => (1, u32::MAX),
            Some('?') => (0, 1),
            Some('{') => {
                let back = self.i;
                self.i += 1;
                let num = |p: &mut Self| {
                    let mut n: Option<u32> = None;
                    while let Some(d) = p.peek().and_then(|c| c.to_digit(10)) {
                        n = Some(n.unwrap_or(0).saturating_mul(10).saturating_add(d));
                        p.i += 1;
                    }
                    n
                };
                let min = num(self);
                let max = if self.eat(",") { num(self).or(Some(u32::MAX)) } else { min };
                match (min, max, self.peek()) {
                    (Some(a), Some(b), Some('}')) => (a, b),
                    _ => {
                        self.i = back;
                        return Ok(atom);
                    }
                }
            }
            _ => return Ok(atom),
        };
        self.i += 1;
        let lazy = self.eat("?");
        if matches!(atom, Node::Start | Node::End) {
            return Err("nichts zu wiederholen".into());
        }
        if min > max {
            return Err("Zahlen vertauscht".into());
        }
        Ok(Node::Repeat(Box::new(atom), min, max, !lazy, (from, self.groups)))
    }

    fn atom(&mut self) -> Res<Node> {
        let c = self.peek().ok_or("Ende")?;
        self.i += 1;
        Ok(match c {
            '^' => Node::Start,
            '$' => Node::End,
            '.' => Node::Any,
            '(' => {
                let node = if self.eat("?:") {
                    self.alt()?
                } else if self.eat("?=") {
                    Node::Look(Box::new(self.alt()?), false, false)
                } else if self.eat("?!") {
                    Node::Look(Box::new(self.alt()?), true, false)
                } else if self.eat("?<=") {
                    Node::Look(Box::new(self.alt()?), false, true)
                } else if self.eat("?<!") {
                    Node::Look(Box::new(self.alt()?), true, true)
                } else {
                    self.groups += 1;
                    let n = self.groups;
                    if self.eat("?<") {
                        let name = self.until('>')?;
                        self.names.push((name, n));
                    } else if self.peek() == Some('?') {
                        return Err("ungültige Gruppe".into());
                    }
                    Node::Group(Box::new(self.alt()?), Some(n))
                };
                if !self.eat(")") {
                    return Err("Klammer ohne Ende".into());
                }
                node
            }
            '*' | '+' | '?' => return Err("nichts zu wiederholen".into()),
            '[' => self.class()?,
            '\\' => self.escape()?,
            c => Node::Char(c as u32),
        })
    }

    fn until(&mut self, end: char) -> Res<String> {
        let mut s = String::new();
        while let Some(c) = self.peek() {
            self.i += 1;
            if c == end {
                return Ok(s);
            }
            s.push(c);
        }
        Err("Name ohne Ende".into())
    }

    fn hex(&mut self, n: usize) -> Option<u32> {
        let s: String = self.c.get(self.i..self.i + n)?.iter().collect();
        let v = u32::from_str_radix(&s, 16).ok()?;
        self.i += n;
        Some(v)
    }

    fn escape(&mut self) -> Res<Node> {
        let c = self.peek().ok_or("\\ am Ende")?;
        match c {
            'b' | 'B' => {
                self.i += 1;
                return Ok(Node::Word(c == 'b'));
            }
            '1'..='9' => {
                let back = self.i;
                let mut n = 0;
                while let Some(d) = self.peek().and_then(|c| c.to_digit(10)) {
                    n = (n * 10 + d as usize).min(9999);
                    self.i += 1;
                }
                let total = self.c.iter().enumerate().filter(|(i, c)| **c == '(' && self.c.get(i + 1) != Some(&'?') && (*i == 0 || self.c[i - 1] != '\\')).count() + self.names.len();
                if n <= total.max(self.groups) {
                    return Ok(Node::Back(n));
                }
                self.i = back;
            }
            'k' if self.c.get(self.i + 1) == Some(&'<') => {
                self.i += 2;
                return self.until('>').map(Node::NamedBack);
            }
            _ => {}
        }
        Ok(match self.item()? {
            Item::Range(a, b) if a == b => Node::Char(a),
            i => Node::Class(vec![i], false),
        })
    }

    /// Nach dem umgekehrten Schrägstrich, auch innerhalb eckiger Klammern
    fn item(&mut self) -> Res<Item> {
        let c = self.peek().ok_or("\\ am Ende")?;
        self.i += 1;
        let one = |c: u32| Item::Range(c, c);
        Ok(match c {
            'd' | 'D' => Item::Digit(c == 'D'),
            'w' | 'W' => Item::Word(c == 'W'),
            's' | 'S' => Item::Space(c == 'S'),
            'n' => one(10),
            'r' => one(13),
            't' => one(9),
            'v' => one(11),
            'f' => one(12),
            'b' => one(8),
            '0'..='7' if !self.unicode || c == '0' => {
                let mut n = c as u32 - 48;
                while let (Some(d), true) = (self.peek().and_then(|c| c.to_digit(8)), n < 32) {
                    n = n * 8 + d;
                    self.i += 1;
                }
                one(n)
            }
            'x' => one(self.hex(2).unwrap_or('x' as u32)),
            'c' if self.peek().is_some_and(|c| c.is_ascii_alphabetic()) => {
                let c = self.peek().unwrap_or('a') as u32 % 32;
                self.i += 1;
                one(c)
            }
            'u' if self.peek() == Some('{') && self.unicode => {
                self.i += 1;
                let h = self.until('}')?;
                one(u32::from_str_radix(&h, 16).map_err(|_| "ungültige Umschreibung")?)
            }
            'u' => {
                let hi = self.hex(4);
                match hi {
                    Some(h) if (0xd800..0xdc00).contains(&h) && self.eat("\\u") => {
                        let lo = self.hex(4).unwrap_or(0xdc00);
                        one(if (0xdc00..0xe000).contains(&lo) { 0x10000 + ((h - 0xd800) << 10) + lo - 0xdc00 } else { h })
                    }
                    Some(h) => one(h),
                    None => one('u' as u32),
                }
            }
            'p' | 'P' if self.unicode && self.eat("{") => {
                let n = self.until('}')?;
                Item::Prop(Prop::parse(&n).ok_or("unbekannte Eigenschaft")?, c == 'P')
            }
            c => one(c as u32),
        })
    }

    fn class(&mut self) -> Res<Node> {
        let not = self.eat("^");
        let mut items = Vec::new();
        loop {
            let Some(c) = self.peek() else { return Err("Klasse ohne Ende".into()) };
            self.i += 1;
            let item = match c {
                ']' => return Ok(Node::Class(items, not)),
                '\\' => self.item()?,
                c => Item::Range(c as u32, c as u32),
            };
            if let (Item::Range(a, _), Some('-'), Some(n)) = (&item, self.peek(), self.c.get(self.i + 1)) {
                if *n != ']' {
                    let (a, back) = (*a, self.i);
                    self.i += 2;
                    let end = if *n == '\\' { self.item()? } else { Item::Range(self.c[self.i - 1] as u32, self.c[self.i - 1] as u32) };
                    if let Item::Range(b, _) = end {
                        if b < a {
                            return Err("Bereich vertauscht".into());
                        }
                        items.push(Item::Range(a, b));
                        continue;
                    }
                    self.i = back;
                }
            }
            items.push(item);
        }
    }
}

struct Build {
    ops: Vec<Op>,
    marks: usize,
    names: Vec<(String, usize)>,
}

impl Build {
    fn node(&mut self, n: &Node, back: bool) -> Res<()> {
        if self.ops.len() > 60_000 {
            return Err("zu groß".into());
        }
        match n {
            Node::Empty => {}
            Node::Char(c) => self.ops.push(Op::Char(*c, back)),
            Node::Any => self.ops.push(Op::Any(back)),
            Node::Class(i, not) => self.ops.push(Op::Class(i.clone(), *not, back)),
            Node::Start => self.ops.push(Op::Start),
            Node::End => self.ops.push(Op::End),
            Node::Word(w) => self.ops.push(Op::Word(*w)),
            Node::Back(n) => self.ops.push(Op::Back(*n, back)),
            Node::NamedBack(n) => {
                let i = self.names.iter().find(|x| x.0 == *n).ok_or("unbekannter Name")?.1;
                self.ops.push(Op::Back(i, back));
            }
            Node::Group(n, None) => self.node(n, back)?,
            Node::Group(n, Some(i)) => {
                self.ops.push(Op::Save(i * 2 + usize::from(back)));
                self.node(n, back)?;
                self.ops.push(Op::Save(i * 2 + usize::from(!back)));
            }
            Node::Seq(l) => {
                if back {
                    l.iter().rev().try_for_each(|n| self.node(n, back))?;
                } else {
                    l.iter().try_for_each(|n| self.node(n, back))?;
                }
            }
            Node::Alt(l) => {
                let mut ends = Vec::new();
                for (i, n) in l.iter().enumerate() {
                    if i + 1 == l.len() {
                        self.node(n, back)?;
                        break;
                    }
                    let s = self.ops.len();
                    self.ops.push(Op::Split(s + 1, 0));
                    self.node(n, back)?;
                    ends.push(self.ops.len());
                    self.ops.push(Op::Jump(0));
                    self.ops[s] = Op::Split(s + 1, self.ops.len());
                }
                for e in ends {
                    self.ops[e] = Op::Jump(self.ops.len());
                }
            }
            Node::Repeat(n, min, max, greedy, (from, to)) => {
                let clear = |b: &mut Self| {
                    if to > from {
                        b.ops.push(Op::Clear(from + 1, *to));
                    }
                };
                // Große Zahlen werden gezählt statt ausgeschrieben.
                let from_ops = self.ops.len();
                self.node(n, back)?;
                let size = self.ops.len() - from_ops;
                self.ops.truncate(from_ops);
                let turns = if *max == u32::MAX { *min } else { *max };
                if turns > 1 && size * turns as usize > 60 {
                    let c = self.marks;
                    self.marks += 1;
                    self.ops.push(Op::Reset(c));
                    let start = self.ops.len();
                    self.ops.push(Op::Done);
                    self.ops.push(Op::Add(c));
                    clear(self);
                    self.node(n, back)?;
                    self.ops.push(Op::Jump(start));
                    self.ops[start] = Op::Test(c, *min, *max, *greedy, self.ops.len());
                    return Ok(());
                }
                for _ in 0..*min {
                    clear(self);
                    self.node(n, back)?;
                }
                let split = |a: usize, b: usize| if *greedy { Op::Split(a, b) } else { Op::Split(b, a) };
                if *max == u32::MAX {
                    let start = self.ops.len();
                    self.ops.push(Op::Done);
                    let mark = self.marks;
                    self.marks += 1;
                    self.ops.push(Op::Mark(mark));
                    clear(self);
                    self.node(n, back)?;
                    self.ops.push(Op::Moved(mark));
                    self.ops.push(Op::Jump(start));
                    self.ops[start] = split(start + 1, self.ops.len());
                } else {
                    let mut holes = Vec::new();
                    for _ in *min..*max {
                        holes.push(self.ops.len());
                        self.ops.push(Op::Done);
                        clear(self);
                        self.node(n, back)?;
                    }
                    let end = self.ops.len();
                    for h in holes {
                        self.ops[h] = split(h + 1, end);
                    }
                }
            }
            Node::Look(n, not, behind) => {
                let at = self.ops.len();
                self.ops.push(Op::Done);
                self.node(n, *behind)?;
                self.ops.push(Op::Done);
                self.ops[at] = Op::Look(self.ops.len(), *not);
            }
        }
        Ok(())
    }
}

enum Undo {
    Branch(usize, usize),
    Slot(usize, usize),
    Mark(usize, usize),
}

const NONE: usize = usize::MAX;

struct Run<'a> {
    r: &'a Regex,
    t: &'a [u16],
    slots: Vec<usize>,
    marks: Vec<usize>,
    steps: usize,
}

impl Regex {
    pub fn new(src: &str, flags: &str) -> Res<Regex> {
        if let Some(f) = flags.chars().enumerate().find(|(i, c)| !"dgimsuvy".contains(*c) || flags[..*i].contains(*c)) {
            return Err(format!("ungültiger Schalter {}", f.1));
        }
        let has = |c: char| flags.contains(c);
        let unicode = has('u') || has('v');
        let mut p = Parser { c: src.chars().collect(), i: 0, groups: 0, names: Vec::new(), unicode, depth: 0, src: std::marker::PhantomData };
        let node = p.alt()?;
        if p.i < p.c.len() {
            return Err("Klammer ohne Anfang".into());
        }
        let mut b = Build { ops: Vec::new(), marks: 0, names: p.names.clone() };
        b.node(if matches!(node, Node::Seq(ref l) if l.is_empty()) { &Node::Empty } else { &node }, false)?;
        b.ops.push(Op::Done);
        let first = match b.ops.first() {
            Some(Op::Char(c, false)) if !has('i') && *c < 0xd800 => Some(*c as u16),
            _ => None,
        };
        Ok(Regex { ops: b.ops, groups: p.groups + 1, marks: b.marks, names: p.names, global: has('g'), sticky: has('y'), unicode, indices: has('d'), icase: has('i'), multi: has('m'), all: has('s'), first })
    }

    /// Sucht ab `from`; liefert Anfang und Ende jeder Gruppe in 16-Bit-Einheiten.
    pub fn find(&self, t: &[u16], from: usize) -> Option<Vec<Option<(usize, usize)>>> {
        let mut run = Run { r: self, t, slots: vec![NONE; self.groups * 2], marks: vec![NONE; self.marks], steps: 0 };
        let mut at = from;
        while at <= t.len() {
            if let Some(f) = self.first {
                match t[at..].iter().position(|c| *c == f) {
                    Some(n) if n == 0 || !self.sticky => at += n,
                    _ => return None,
                }
            }
            run.slots.fill(NONE);
            if let Some(end) = run.go(0, at) {
                run.slots[0] = at;
                run.slots[1] = end;
                return Some(run.slots.chunks(2).map(|s| (s[0] != NONE && s[1] != NONE).then_some((s[0], s[1]))).collect());
            }
            if self.sticky || run.steps > 20_000_000 {
                return None;
            }
            at += 1;
        }
        None
    }
}

impl Run<'_> {
    fn read(&self, at: usize, back: bool) -> Option<(u32, usize)> {
        if back {
            let lo = *self.t.get(at.checked_sub(1)?)?;
            if (0xdc00..0xe000).contains(&lo) && at >= 2 {
                let hi = self.t[at - 2];
                if (0xd800..0xdc00).contains(&hi) {
                    return Some((0x10000 + ((u32::from(hi) - 0xd800) << 10) + u32::from(lo) - 0xdc00, at - 2));
                }
            }
            return Some((u32::from(lo), at - 1));
        }
        let hi = *self.t.get(at)?;
        if (0xd800..0xdc00).contains(&hi) {
            if let Some(lo) = self.t.get(at + 1).filter(|l| (0xdc00..0xe000).contains(*l)) {
                return Some((0x10000 + ((u32::from(hi) - 0xd800) << 10) + u32::from(*lo) - 0xdc00, at + 2));
            }
        }
        Some((u32::from(hi), at + 1))
    }

    fn class(&self, items: &[Item], c: u32) -> bool {
        let has = |c: u32| {
            items.iter().any(|i| match i {
                Item::Range(a, b) => (*a..=*b).contains(&c),
                Item::Digit(n) => (48..58).contains(&c) != *n,
                Item::Word(n) => is_word(c) != *n,
                Item::Space(n) => is_space(c) != *n,
                Item::Prop(p, n) => p.has(c) != *n,
            })
        };
        if has(c) {
            return true;
        }
        self.r.icase && {
            let up = fold(c);
            let low = char::from_u32(c).and_then(|c| c.to_lowercase().next()).map_or(c, |c| c as u32);
            up != c && has(up) || low != c && has(low)
        }
    }

    fn word_at(&self, at: usize) -> bool {
        self.t.get(at).is_some_and(|c| is_word(u32::from(*c)))
    }

    fn line_end(c: u16) -> bool {
        matches!(c, 10 | 13 | 0x2028 | 0x2029)
    }

    fn go(&mut self, mut pc: usize, mut at: usize) -> Option<usize> {
        let mut undo: Vec<Undo> = Vec::new();
        loop {
            self.steps += 1;
            if self.steps > 20_000_000 {
                return None;
            }
            let ok = match &self.r.ops[pc] {
                Op::Done => return Some(at),
                Op::Char(c, back) => match self.read(at, *back) {
                    Some((x, next)) if x == *c || self.r.icase && fold(x) == fold(*c) => {
                        at = next;
                        true
                    }
                    _ => false,
                },
                Op::Any(back) => match self.read(at, *back) {
                    Some((x, next)) if self.r.all || !(x < 0x10000 && Self::line_end(x as u16)) => {
                        at = next;
                        true
                    }
                    _ => false,
                },
                Op::Class(items, not, back) => match self.read(at, *back) {
                    Some((x, next)) if self.class(items, x) != *not => {
                        at = next;
                        true
                    }
                    _ => false,
                },
                Op::Start => at == 0 || self.r.multi && Self::line_end(self.t[at - 1]),
                Op::End => at == self.t.len() || self.r.multi && Self::line_end(self.t[at]),
                Op::Word(w) => (self.word_at(at) != (at > 0 && self.word_at(at - 1))) == *w,
                Op::Save(i) => {
                    undo.push(Undo::Slot(*i, self.slots[*i]));
                    self.slots[*i] = at;
                    true
                }
                Op::Clear(a, b) => {
                    for i in a * 2..b * 2 + 2 {
                        if self.slots[i] != NONE {
                            undo.push(Undo::Slot(i, self.slots[i]));
                            self.slots[i] = NONE;
                        }
                    }
                    true
                }
                Op::Back(n, back) => {
                    let (a, b) = (self.slots.get(n * 2).copied().unwrap_or(NONE), self.slots.get(n * 2 + 1).copied().unwrap_or(NONE));
                    if a == NONE || b == NONE {
                        true
                    } else {
                        let len = b - a;
                        let from = if *back { at.checked_sub(len) } else { Some(at) };
                        let same = from.and_then(|f| self.t.get(f..f + len)).is_some_and(|s| s.iter().zip(&self.t[a..b]).all(|(x, y)| x == y || self.r.icase && fold(u32::from(*x)) == fold(u32::from(*y))));
                        if same {
                            at = if *back { at - len } else { at + len };
                        }
                        same
                    }
                }
                Op::Split(a, b) => {
                    undo.push(Undo::Branch(*b, at));
                    pc = *a;
                    continue;
                }
                Op::Jump(a) => {
                    pc = *a;
                    continue;
                }
                Op::Mark(i) => {
                    undo.push(Undo::Mark(*i, self.marks[*i]));
                    self.marks[*i] = at;
                    true
                }
                Op::Reset(i) => {
                    undo.push(Undo::Mark(*i, self.marks[*i]));
                    self.marks[*i] = 0;
                    true
                }
                Op::Add(i) => {
                    undo.push(Undo::Mark(*i, self.marks[*i]));
                    self.marks[*i] += 1;
                    true
                }
                Op::Test(i, min, max, greedy, exit) => {
                    let n = self.marks[*i];
                    if n < *min as usize {
                        true
                    } else {
                        let more = *max == u32::MAX || n < *max as usize;
                        if more && *greedy {
                            undo.push(Undo::Branch(*exit, at));
                            pc += 1;
                        } else {
                            if more {
                                undo.push(Undo::Branch(pc + 1, at));
                            }
                            pc = *exit;
                        }
                        continue;
                    }
                }
                Op::Moved(i) => self.marks[*i] != at,
                Op::Look(end, not) => {
                    let (end, not) = (*end, *not);
                    let (slots, marks) = (self.slots.clone(), self.marks.clone());
                    let found = self.go(pc + 1, at).is_some();
                    self.marks = marks;
                    if found && !not {
                        for (i, s) in slots.iter().enumerate() {
                            if self.slots[i] != *s {
                                undo.push(Undo::Slot(i, *s));
                            }
                        }
                    } else {
                        self.slots = slots;
                    }
                    if found != not {
                        pc = end;
                        continue;
                    }
                    false
                }
            };
            if ok {
                pc += 1;
                continue;
            }
            loop {
                match undo.pop()? {
                    Undo::Branch(p, a) => {
                        (pc, at) = (p, a);
                        break;
                    }
                    Undo::Slot(i, v) => self.slots[i] = v,
                    Undo::Mark(i, v) => self.marks[i] = v,
                }
            }
        }
    }
}
