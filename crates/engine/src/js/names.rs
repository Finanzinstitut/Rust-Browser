//! Eigenschaftsnamen als Zahlen: Vergleiche kosten dann nichts.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PropKey(pub u32);

#[derive(Clone, Copy, PartialEq)]
enum Sort { Text, Symbol, Private }

struct Entry {
    text: Rc<str>,
    sort: Sort,
    index: Option<u32>,
}

pub struct Names {
    list: Vec<Entry>,
    map: HashMap<Rc<str>, u32>,
    private: HashMap<Rc<str>, u32>,
}

/// Schneller Hasher für die Nummern der Namen.
#[derive(Default)]
pub struct Fast(u64);

impl Hasher for Fast {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, b: &[u8]) {
        for c in b {
            self.0 = (self.0 ^ u64::from(*c)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    fn write_u32(&mut self, n: u32) {
        self.0 = u64::from(n).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }
}

pub type FastMap<K, V> = HashMap<K, V, BuildHasherDefault<Fast>>;

macro_rules! known {
    ($($id:ident = $text:expr),*; $($sym:ident = $name:expr),*) => {
        known!(@ 0; $($id)* $($sym)*);
        const TEXTS: &[&str] = &[$($text),*];
        const SYMBOLS: &[&str] = &[$($name),*];
    };
    (@ $n:expr; $id:ident $($rest:ident)*) => {
        pub const $id: PropKey = PropKey($n);
        known!(@ $n + 1; $($rest)*);
    };
    (@ $n:expr;) => {};
}

known! {
    LENGTH = "length", PROTOTYPE = "prototype", CONSTRUCTOR = "constructor", NAME = "name", MESSAGE = "message", STACK = "stack",
    VALUE = "value", DONE = "done", NEXT = "next", GET = "get", SET = "set", WRITABLE = "writable", ENUMERABLE = "enumerable",
    CONFIGURABLE = "configurable", TO_STRING = "toString", VALUE_OF = "valueOf", TO_JSON = "toJSON", THEN = "then", RETURN = "return",
    INDEX = "index", INPUT = "input", GROUPS = "groups", LAST_INDEX = "lastIndex", RAW = "raw", CAUSE = "cause", PROTO = "__proto__", HAS = "has",
    CALLEE = "callee", APPLY = "apply", CONSTRUCT = "construct", ERRORS = "errors", DEFAULT = "default", URL = "url";
    ITERATOR = "Symbol.iterator", ASYNC_ITERATOR = "Symbol.asyncIterator", HAS_INSTANCE = "Symbol.hasInstance",
    TO_PRIMITIVE = "Symbol.toPrimitive", TO_STRING_TAG = "Symbol.toStringTag", SPECIES = "Symbol.species"
}

impl Default for Names {
    fn default() -> Names {
        let mut n = Names { list: Vec::new(), map: HashMap::new(), private: HashMap::new() };
        TEXTS.iter().for_each(|t| {
            n.key(t);
        });
        SYMBOLS.iter().for_each(|t| {
            n.symbol(t);
        });
        n
    }
}

/// `"12"` ist ein Listenplatz, `"012"` nicht.
fn index_of(s: &str) -> Option<u32> {
    let b = s.as_bytes();
    let ok = !b.is_empty() && b.len() < 10 && b.iter().all(u8::is_ascii_digit) && (b[0] != b'0' || b.len() == 1);
    ok.then(|| s.parse().ok()).flatten()
}

impl Names {
    fn add(&mut self, text: Rc<str>, sort: Sort) -> PropKey {
        let index = if sort == Sort::Text { index_of(&text) } else { None };
        self.list.push(Entry { text, sort, index });
        PropKey(self.list.len() as u32 - 1)
    }

    pub fn key(&mut self, s: &str) -> PropKey {
        if let Some(i) = self.map.get(s) {
            return PropKey(*i);
        }
        let text: Rc<str> = s.into();
        let k = self.add(text.clone(), Sort::Text);
        self.map.insert(text, k.0);
        k
    }

    pub fn symbol(&mut self, s: &str) -> PropKey {
        self.add(s.into(), Sort::Symbol)
    }

    pub fn private(&mut self, s: &str) -> PropKey {
        if let Some(i) = self.private.get(s) {
            return PropKey(*i);
        }
        let text: Rc<str> = s.into();
        let k = self.add(text.clone(), Sort::Private);
        self.private.insert(text, k.0);
        k
    }

    pub fn text(&self, k: PropKey) -> Rc<str> {
        self.list[k.0 as usize].text.clone()
    }

    pub fn index(&self, k: PropKey) -> Option<u32> {
        self.list[k.0 as usize].index
    }

    pub fn is_symbol(&self, k: PropKey) -> bool {
        self.list[k.0 as usize].sort != Sort::Text
    }

    pub fn is_private(&self, k: PropKey) -> bool {
        self.list[k.0 as usize].sort == Sort::Private
    }
}
