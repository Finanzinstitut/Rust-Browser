//! Werte, Objekte und die Maschine, die Befehle ausführt.

use super::ast::{Bin, Role};
use super::compile::{self, Op, Proto};
use super::names::*;
use super::regex::Regex;
use super::{number_text, parse_number, Text};
use crate::page::Page;
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::time::{Duration, Instant};

pub type Cell = Rc<RefCell<Val>>;
pub type Res<T = Val> = Result<T, Val>;
pub type Native = fn(&mut Vm, &Args) -> Res;

/// Verweis auf ein Objekt im Speicher der Maschine
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Ref(pub u32);

#[derive(Clone, Default)]
pub enum Val {
    /// Noch nicht belegt (`let` vor seiner Zeile); für Skripte unsichtbar.
    Empty,
    #[default]
    Undef,
    Null,
    Bool(bool),
    Num(f64),
    Str(Rc<Text>),
    Sym(PropKey),
    Obj(Ref),
    /// Gemeinsame Variable einer Funktion und ihrer inneren Funktionen
    Cell(Cell),
}

impl std::fmt::Debug for Val {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Val::Empty => f.write_str("leer"),
            Val::Undef => f.write_str("undefined"),
            Val::Null => f.write_str("null"),
            Val::Bool(b) => write!(f, "{b}"),
            Val::Num(n) => f.write_str(&number_text(*n)),
            Val::Str(s) => write!(f, "{:?}", &***s),
            Val::Sym(s) => write!(f, "Symbol({})", s.0),
            Val::Obj(r) => write!(f, "Objekt {}", r.0),
            Val::Cell(_) => f.write_str("Zelle"),
        }
    }
}

impl Val {
    pub fn str(s: &str) -> Val {
        Val::Str(Rc::new(Text::new(s)))
    }
    pub fn string(s: String) -> Val {
        Val::Str(Rc::new(Text::new(s)))
    }
    pub fn is_nullish(&self) -> bool {
        matches!(self, Val::Undef | Val::Null)
    }
    pub fn obj(&self) -> Option<Ref> {
        if let Val::Obj(r) = self { Some(*r) } else { None }
    }
}

impl From<f64> for Val {
    fn from(n: f64) -> Val {
        Val::Num(n)
    }
}
impl From<usize> for Val {
    fn from(n: usize) -> Val {
        Val::Num(n as f64)
    }
}
impl From<bool> for Val {
    fn from(b: bool) -> Val {
        Val::Bool(b)
    }
}
impl From<&str> for Val {
    fn from(s: &str) -> Val {
        Val::str(s)
    }
}
impl From<String> for Val {
    fn from(s: String) -> Val {
        Val::string(s)
    }
}
impl From<Ref> for Val {
    fn from(r: Ref) -> Val {
        Val::Obj(r)
    }
}
impl<T: Into<Val>> From<Option<T>> for Val {
    fn from(o: Option<T>) -> Val {
        o.map_or(Val::Null, Into::into)
    }
}

pub const WRITE: u8 = 1;
pub const ENUM: u8 = 2;
pub const CONFIG: u8 = 4;
pub const ALL: u8 = 7;
pub const HIDDEN: u8 = WRITE | CONFIG;

#[derive(Clone)]
pub enum Slot {
    Val(Val),
    Acc(Option<Ref>, Option<Ref>),
    Cell(Cell),
}

#[derive(Default)]
pub struct Props {
    keys: Vec<PropKey>,
    slots: Vec<(Slot, u8)>,
    index: Option<Box<FastMap<PropKey, u32>>>,
}

impl Props {
    fn at(&self, k: PropKey) -> Option<usize> {
        match &self.index {
            Some(i) => i.get(&k).map(|i| *i as usize),
            None => self.keys.iter().position(|x| *x == k),
        }
    }
    pub fn get(&self, k: PropKey) -> Option<&(Slot, u8)> {
        self.at(k).map(|i| &self.slots[i])
    }
    pub fn get_mut(&mut self, k: PropKey) -> Option<&mut (Slot, u8)> {
        self.at(k).map(|i| &mut self.slots[i])
    }
    pub fn put(&mut self, k: PropKey, s: Slot, flags: u8) {
        if let Some(i) = self.at(k) {
            self.slots[i] = (s, flags);
            return;
        }
        self.keys.push(k);
        self.slots.push((s, flags));
        let n = self.keys.len();
        if let Some(i) = &mut self.index {
            i.insert(k, n as u32 - 1);
        } else if n > 10 {
            self.index = Some(Box::new(self.keys.iter().enumerate().map(|(i, k)| (*k, i as u32)).collect()));
        }
    }
    pub fn remove(&mut self, k: PropKey) {
        if let Some(i) = self.at(k) {
            self.keys.remove(i);
            self.slots.remove(i);
            if let Some(x) = &mut self.index {
                x.remove(&k);
                if i < self.keys.len() {
                    x.values_mut().filter(|v| **v > i as u32).for_each(|v| *v -= 1);
                }
            }
        }
    }
    pub fn iter(&self) -> impl Iterator<Item = (PropKey, &(Slot, u8))> {
        self.keys.iter().copied().zip(&self.slots)
    }
}

pub struct Closure {
    pub proto: Rc<Proto>,
    ups: Rc<[Cell]>,
    home: Option<Ref>,
    fields: Option<Ref>,
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub enum HashKey {
    Undef,
    Null,
    Bool(bool),
    Num(u64),
    Str(Box<str>),
    Sym(PropKey),
    Obj(Ref),
}

pub fn hash_key(v: &Val) -> HashKey {
    match v {
        Val::Null => HashKey::Null,
        Val::Bool(b) => HashKey::Bool(*b),
        // -0 und NaN zählen wie 0 und NaN.
        Val::Num(n) => HashKey::Num(if *n == 0.0 { 0 } else if n.is_nan() { f64::NAN.to_bits() } else { n.to_bits() }),
        Val::Str(s) => HashKey::Str((***s).into()),
        Val::Sym(s) => HashKey::Sym(*s),
        Val::Obj(r) => HashKey::Obj(*r),
        _ => HashKey::Undef,
    }
}

#[derive(Default)]
pub struct Table {
    pub list: Vec<Option<(Val, Val)>>,
    pub map: HashMap<HashKey, usize>,
}

impl Table {
    pub fn set(&mut self, k: Val, v: Val) {
        let h = hash_key(&k);
        if let Some(i) = self.map.get(&h) {
            if let Some(e) = &mut self.list[*i] {
                e.1 = v;
            }
            return;
        }
        self.map.insert(h, self.list.len());
        let k = if matches!(k, Val::Num(n) if n == 0.0) { Val::Num(0.0) } else { k };
        self.list.push(Some((k, v)));
    }
    pub fn get(&self, k: &Val) -> Option<&Val> {
        self.map.get(&hash_key(k)).and_then(|i| self.list[*i].as_ref()).map(|e| &e.1)
    }
    pub fn remove(&mut self, k: &Val) -> bool {
        self.map.remove(&hash_key(k)).map(|i| self.list[i] = None).is_some()
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Num { I8, U8, C8, I16, U16, I32, U32, F32, F64 }

impl Num {
    pub fn size(self) -> usize {
        match self {
            Num::I8 | Num::U8 | Num::C8 => 1,
            Num::I16 | Num::U16 => 2,
            Num::I32 | Num::U32 | Num::F32 => 4,
            Num::F64 => 8,
        }
    }
}

pub enum Source {
    List(Ref, usize, u8),
    Text(Rc<Text>, usize),
    Table(Ref, usize, u8),
    Vals(std::vec::IntoIter<Val>),
    /// Fremder Lauf mit seiner `next`-Funktion
    Obj(Ref, Val),
    End,
}

pub struct Run {
    frame: Option<Frame>,
    promise: Option<Ref>,
    queue: VecDeque<(u8, Val, Ref)>,
    busy: bool,
    done: bool,
}

#[derive(Default)]
pub struct Promise {
    pub state: u8,
    pub value: Val,
    waiting: Vec<Job>,
    handled: bool,
}

struct Job {
    ok: Val,
    bad: Val,
    child: Option<Ref>,
}

pub enum Kind {
    Free,
    Plain,
    Array(Vec<Val>),
    Func(Box<Closure>),
    Native { f: Native, name: Rc<str>, len: u8, data: Rc<[Val]>, new: bool },
    Bound { f: Ref, this: Val, args: Vec<Val> },
    Boxed(Val),
    Date(f64),
    Regex(Rc<Regex>, Rc<Text>, Rc<str>),
    Table(Box<Table>, bool),
    Promise(Box<Promise>),
    Error,
    Proxy(Ref, Ref),
    Iter(Box<Source>, Val),
    Gen(Box<Run>),
    AsyncGen(Box<Run>),
    Buffer(Vec<u8>),
    Typed { buf: Ref, sort: Num, at: usize, len: usize },
    /// Ein Knoten des Dokuments
    Node(usize),
}

pub struct Obj {
    pub proto: Option<Ref>,
    pub props: Props,
    pub kind: Kind,
    /// 0 frei, 1 nicht erweiterbar, 2 eingefroren
    pub fixed: u8,
    /// Sieht wie ein Feld aus, ist aber keins (`arguments`, `NodeList`).
    pub list: bool,
}

pub struct Args<'a> {
    pub this: &'a Val,
    pub list: &'a [Val],
    pub new: Option<Ref>,
    pub data: &'a [Val],
}

static UNDEF: Undef = Undef(Val::Undef);
struct Undef(Val);
// Der eine Wert ist immer `undefined` und enthält nichts Geteiltes.
unsafe impl Sync for Undef {}

impl std::ops::Index<usize> for Args<'_> {
    type Output = Val;
    fn index(&self, i: usize) -> &Val {
        self.list.get(i).unwrap_or(&UNDEF.0)
    }
}

pub struct Frame {
    p: Rc<Proto>,
    ups: Rc<[Cell]>,
    pc: usize,
    s: Vec<Val>,
    /// Ziel, Höhe des Stapels, ob es ein `finally` ist
    tries: Vec<(u32, u32, bool)>,
    /// Wert eines von außen verlangten `return`
    ret: Option<Val>,
    me: Ref,
}

/// Kein echter Fehler, sondern ein `return` auf dem Weg durch die `finally`-Blöcke
const LEAVE: Val = Val::Sym(PropKey(u32::MAX));

/// Rechnet mit zwei Zahlen, ohne Umwege.
#[inline]
fn numbers(b: Bin, x: f64, y: f64) -> Val {
    let int = |n: f64| {
        let i = n as i32;
        if f64::from(i) == n { i } else { if n.is_finite() { n.trunc().rem_euclid(4_294_967_296.0) as u32 as i32 } else { 0 } }
    };
    match b {
        Bin::Add => Val::Num(x + y),
        Bin::Sub => Val::Num(x - y),
        Bin::Mul => Val::Num(x * y),
        Bin::Div => Val::Num(x / y),
        Bin::Lt => Val::Bool(x < y),
        Bin::Gt => Val::Bool(x > y),
        Bin::Le => Val::Bool(x <= y),
        Bin::Ge => Val::Bool(x >= y),
        Bin::Same | Bin::Eq => Val::Bool(x == y),
        Bin::NotSame | Bin::Ne => Val::Bool(x != y),
        Bin::Mod => {
            let (a, c) = (x as i64, y as i64);
            Val::Num(if a > 0 && c > 0 && a as f64 == x && c as f64 == y { (a % c) as f64 } else { x % y })
        }
        Bin::And => Val::Num(f64::from(int(x) & int(y))),
        Bin::Or => Val::Num(f64::from(int(x) | int(y))),
        Bin::Xor => Val::Num(f64::from(int(x) ^ int(y))),
        Bin::Shl => Val::Num(f64::from(int(x).wrapping_shl(int(y) as u32))),
        Bin::Shr => Val::Num(f64::from(int(x).wrapping_shr(int(y) as u32))),
        Bin::Ushr => Val::Num(f64::from((int(x) as u32).wrapping_shr(int(y) as u32))),
        Bin::Pow => Val::Num(if y.is_nan() || (x.abs() == 1.0 && y.is_infinite()) { f64::NAN } else { x.powf(y) }),
        Bin::In | Bin::Instance => Val::Bool(false),
    }
}

enum Exit {
    Return(Val),
    Yield(Val),
    Await(Val),
}

/// Die eingebauten Prototypen
#[derive(Default, Clone, Copy)]
pub struct Protos {
    pub object: Option<Ref>,
    pub function: Option<Ref>,
    /// `async`, Generator und beides zusammen
    pub special: [Option<Ref>; 3],
    pub array: Option<Ref>,
    pub arguments: Option<Ref>,
    pub string: Option<Ref>,
    pub number: Option<Ref>,
    pub boolean: Option<Ref>,
    pub symbol: Option<Ref>,
    pub error: Option<Ref>,
    pub iter: Option<Ref>,
    pub generator: Option<Ref>,
    pub async_generator: Option<Ref>,
    pub promise: Option<Ref>,
    pub regex: Option<Ref>,
    pub date: Option<Ref>,
    pub map: Option<Ref>,
    pub set: Option<Ref>,
    pub buffer: Option<Ref>,
}

pub struct Module {
    pub ns: Ref,
    pub proto: Rc<Proto>,
    /// 0 neu, 1 läuft, 2 fertig
    pub state: u8,
    pub deps: Vec<Rc<str>>,
    pub promise: Option<Ref>,
}

pub struct Vm {
    heap: Vec<Obj>,
    free: Vec<u32>,
    pub names: Names,
    pub global: Ref,
    lexicals: FastMap<PropKey, Val>,
    pub protos: Protos,
    jobs: VecDeque<(Val, Val, Option<Ref>, bool)>,
    depth: usize,
    ticks: u32,
    limit: Option<Instant>,
    /// Adresse des Skripts, das gerade geladen wird, und die der schon geladenen
    pub origin: Rc<str>,
    origins: Vec<(Rc<str>, Rc<str>)>,
    chatty: bool,
    /// Messfühler: Zeitpunkt der letzten Probe
    probe: Option<Instant>,
    dead: bool,
    stack: Vec<Rc<Proto>>,
    templates: HashMap<(usize, u32), (Rc<Proto>, Ref)>,
    pub modules: HashMap<Rc<str>, Module>,
    current: Option<Rc<str>>,
    pub roots: HashMap<&'static str, Val>,
    /// Zu jedem Knoten sein Objekt
    pub nodes: HashMap<usize, Ref>,
    fresh: usize,
    /// Nicht behandelte Fehler, für die Konsole
    pub errors: Vec<String>,
    letters: Vec<Rc<Text>>,
    unhandled: Vec<Ref>,
    pub page: Page,
    pub web: crate::web::Web,
    pub selectors: HashMap<String, Vec<crate::css::Selector>>,
    pub seed: u64,
    /// Abstand der Ortszeit zur Weltzeit in Minuten
    pub zone: fn(f64) -> f64,
}

const DEEP: usize = 1800;

impl Vm {
    pub fn new(page: Page) -> Vm {
        let mut vm = Vm {
            heap: Vec::new(), free: Vec::new(), names: Names::default(), global: Ref(0), lexicals: FastMap::default(), protos: Protos::default(),
            jobs: VecDeque::new(), depth: 0, ticks: 0, limit: None, origin: "".into(), origins: Vec::new(), chatty: std::env::var("OXIDE_LOG").is_ok_and(|v| v == "2"), probe: std::env::var_os("OXIDE_MESSEN").map(|_| Instant::now()), dead: false, stack: Vec::new(), templates: HashMap::new(), modules: HashMap::new(),
            current: None, roots: HashMap::new(), nodes: HashMap::new(), fresh: 0, errors: Vec::new(), letters: (0..128u8).map(|c| Rc::new(Text::new((c as char).to_string()))).collect(), unhandled: Vec::new(), page, web: crate::web::Web::new(crate::url::Url::default(), Rc::new(crate::font::Fonts::default()), Box::new(crate::web::NoHost)), selectors: HashMap::new(), seed: 0, zone: super::date::local,
        };
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64);
        vm.seed = now | 1;
        vm.protos.object = Some(vm.alloc(None, Kind::Plain));
        vm.global = vm.object();
        super::lib::setup(&mut vm);
        vm
    }

    // --- Speicher ----------------------------------------------------------------------------

    pub fn alloc(&mut self, proto: Option<Ref>, kind: Kind) -> Ref {
        self.fresh += 1;
        let o = Obj { proto, props: Props::default(), kind, fixed: 0, list: false };
        if let Some(i) = self.free.pop() {
            self.heap[i as usize] = o;
            return Ref(i);
        }
        self.heap.push(o);
        Ref(self.heap.len() as u32 - 1)
    }

    pub fn o(&self, r: Ref) -> &Obj {
        &self.heap[r.0 as usize]
    }

    pub fn m(&mut self, r: Ref) -> &mut Obj {
        &mut self.heap[r.0 as usize]
    }

    pub fn object(&mut self) -> Ref {
        self.alloc(self.protos.object, Kind::Plain)
    }

    pub fn array(&mut self, v: Vec<Val>) -> Val {
        Val::Obj(self.alloc(self.protos.array, Kind::Array(v)))
    }

    pub fn native(&mut self, name: &str, len: u8, f: Native) -> Ref {
        self.native_with(name, len, f, Vec::new())
    }

    pub fn native_with(&mut self, name: &str, len: u8, f: Native, data: Vec<Val>) -> Ref {
        self.alloc(self.protos.function, Kind::Native { f, name: name.into(), len, data: data.into(), new: false })
    }

    /// Räumt auf, was niemand mehr erreicht. Nur zwischen zwei Aufgaben erlaubt, nie mittendrin.
    pub fn gc(&mut self) {
        if self.depth > 0 || self.fresh < 300_000 {
            return;
        }
        self.fresh = 0;
        let mut seen = vec![false; self.heap.len()];
        let mut todo: Vec<Ref> = Vec::new();
        fn val(v: &Val, todo: &mut Vec<Ref>) {
            match v {
                Val::Obj(r) => todo.push(*r),
                Val::Cell(c) => {
                    if let Val::Obj(r) = &*c.borrow() {
                        todo.push(*r);
                    }
                }
                _ => {}
            }
        }
        let frame = |f: &Frame, todo: &mut Vec<Ref>| {
            f.s.iter().chain(&f.ret).for_each(|v| val(v, todo));
            f.ups.iter().for_each(|c| val(&c.borrow(), todo));
            todo.push(f.me);
        };
        let p = self.protos;
        todo.extend(p.special.into_iter().flatten());
        todo.extend([p.object, p.function, p.array, p.arguments, p.string, p.number, p.boolean, p.symbol, p.error, p.iter, p.generator, p.async_generator, p.promise, p.regex, p.date, p.map, p.set, p.buffer].into_iter().flatten());
        todo.push(self.global);
        self.lexicals.values().chain(self.roots.values()).for_each(|v| val(v, &mut todo));
        todo.extend(self.nodes.values().copied().chain(self.templates.values().map(|t| t.1)).chain(self.unhandled.iter().copied()));
        todo.extend(self.modules.values().flat_map(|m| m.promise.into_iter().chain([m.ns])));
        todo.extend(self.web.imports.iter().map(|i| i.2));
        for j in &self.jobs {
            val(&j.0, &mut todo);
            val(&j.1, &mut todo);
            todo.extend(j.2);
        }
        while let Some(r) = todo.pop() {
            if std::mem::replace(&mut seen[r.0 as usize], true) {
                continue;
            }
            let o = &self.heap[r.0 as usize];
            todo.extend(o.proto);
            for (s, _) in &o.props.slots {
                match s {
                    Slot::Val(v) => val(v, &mut todo),
                    Slot::Acc(a, b) => todo.extend(a.iter().chain(b)),
                    Slot::Cell(c) => val(&c.borrow(), &mut todo),
                }
            }
            match &o.kind {
                Kind::Array(v) => v.iter().for_each(|v| val(v, &mut todo)),
                Kind::Func(c) => {
                    c.ups.iter().for_each(|c| val(&c.borrow(), &mut todo));
                    todo.extend(c.home.iter().chain(&c.fields));
                }
                Kind::Native { data, .. } => data.iter().for_each(|v| val(v, &mut todo)),
                Kind::Bound { f, this, args } => {
                    todo.push(*f);
                    val(this, &mut todo);
                    args.iter().for_each(|v| val(v, &mut todo));
                }
                Kind::Boxed(v) => val(v, &mut todo),
                Kind::Table(t, _) => t.list.iter().flatten().for_each(|(a, b)| {
                    val(a, &mut todo);
                    val(b, &mut todo);
                }),
                Kind::Promise(p) => {
                    val(&p.value, &mut todo);
                    for j in &p.waiting {
                        val(&j.ok, &mut todo);
                        val(&j.bad, &mut todo);
                        todo.extend(j.child);
                    }
                }
                Kind::Proxy(a, b) => todo.extend([*a, *b]),
                Kind::Iter(s, v) => {
                    val(v, &mut todo);
                    match &**s {
                        Source::List(r, ..) | Source::Table(r, ..) => todo.push(*r),
                        Source::Obj(r, v) => {
                            todo.push(*r);
                            val(v, &mut todo);
                        }
                        Source::Vals(i) => i.as_slice().iter().for_each(|v| val(v, &mut todo)),
                        _ => {}
                    }
                }
                Kind::Gen(g) | Kind::AsyncGen(g) => {
                    g.frame.iter().for_each(|f| frame(f, &mut todo));
                    todo.extend(g.promise);
                    for q in &g.queue {
                        val(&q.1, &mut todo);
                        todo.push(q.2);
                    }
                }
                Kind::Typed { buf, .. } => todo.push(*buf),
                _ => {}
            }
        }
        for (i, s) in seen.iter().enumerate() {
            if !s && !matches!(self.heap[i].kind, Kind::Free) {
                self.heap[i] = Obj { proto: None, props: Props::default(), kind: Kind::Free, fixed: 0, list: false };
                self.free.push(i as u32);
            }
        }
    }

    // --- Fehler ------------------------------------------------------------------------------

    pub fn error(&mut self, kind: &str, message: &str) -> Val {
        let k = self.names.key(kind);
        let proto = match self.o(self.global).props.get(k) {
            Some((Slot::Val(Val::Obj(c)), _)) => match self.o(*c).props.get(PROTOTYPE) {
                Some((Slot::Val(Val::Obj(p)), _)) => Some(*p),
                _ => self.protos.error,
            },
            _ => self.protos.error,
        };
        let e = self.alloc(proto, Kind::Error);
        self.put_hidden(e, MESSAGE, message.into());
        let stack = self.trace(&format!("{kind}: {message}"));
        self.put_hidden(e, STACK, stack.into());
        Val::Obj(e)
    }

    /// Kopfzeile und die offenen Aufrufe, geschrieben wie bei den großen Browsern: Manche Skripte lesen das.
    pub fn trace(&self, head: &str) -> String {
        use std::fmt::Write;
        let mut s = head.to_string();
        for p in self.stack.iter().rev().take(12) {
            let text = p.source.as_deref().unwrap_or("");
            if p.line.get().0 == 0 {
                let before = &text.as_bytes()[..p.range.0.min(text.len())];
                let from = before.iter().rposition(|c| *c == b'\n').map_or(0, |i| i + 1);
                p.line.set((before.iter().filter(|c| **c == b'\n').count() as u32 + 1, (before.len() - from) as u32 + 1));
            }
            let ((line, col), url) = (p.line.get(), self.origins.iter().rev().find(|o| p.source.as_ref().is_some_and(|s| Rc::ptr_eq(s, &o.0))).map_or("anonymous", |o| &o.1));
            let _ = match p.name.as_deref().filter(|n| !n.is_empty()) {
                Some(n) => write!(s, "\n    at {n} ({url}:{line}:{col})"),
                None => write!(s, "\n    at {url}:{line}:{col}"),
            };
            // Bei der Fehlersuche gleich zeigen, was dort steht
            if s.len() < 6000 && self.chatty {
                s.push_str(&format!("    ⟦{}⟧", text.get(p.range.0..).unwrap_or("").chars().take(700).collect::<String>().replace('\n', " ")));
            }
        }
        s
    }

    pub fn type_error<T>(&mut self, m: &str) -> Res<T> {
        Err(self.error("TypeError", m))
    }

    pub fn range_error<T>(&mut self, m: &str) -> Res<T> {
        Err(self.error("RangeError", m))
    }

    /// Fehlertext für Menschen
    pub fn describe(&mut self, e: &Val) -> String {
        if let Val::Obj(r) = e {
            if matches!(self.o(*r).kind, Kind::Error) {
                let name = self.get(e, NAME).ok().and_then(|n| self.to_str(&n).ok()).map_or(String::new(), |s| s.to_string());
                let m = self.get(e, MESSAGE).ok().and_then(|n| self.to_str(&n).ok()).map_or(String::new(), |s| s.to_string());
                let stack = self.get(e, STACK).ok().and_then(|n| self.to_str(&n).ok()).map_or(String::new(), |s| s.to_string());
                let at = stack.split_once("\n    at").map_or(String::new(), |s| format!("\n    at{}", s.1));
                return format!("{name}: {m}{at}");
            }
        }
        self.to_str(e).map_or_else(|_| "Fehler".into(), |s| s.to_string())
    }

    // --- Umwandlungen ------------------------------------------------------------------------

    pub fn truthy(v: &Val) -> bool {
        match v {
            Val::Empty | Val::Undef | Val::Null => false,
            Val::Bool(b) => *b,
            Val::Num(n) => *n != 0.0 && !n.is_nan(),
            Val::Str(s) => !s.is_empty(),
            _ => true,
        }
    }

    pub fn to_prim(&mut self, v: &Val, text: bool) -> Res {
        let Val::Obj(r) = v else { return Ok(v.clone()) };
        let own = self.get(v, TO_PRIMITIVE)?;
        if !own.is_nullish() {
            let p = self.call(&own, v, &[if text { "string" } else { "default" }.into()])?;
            return if matches!(p, Val::Obj(_)) { self.type_error("Cannot convert object to primitive value") } else { Ok(p) };
        }
        let text = text || matches!(self.o(*r).kind, Kind::Date(_));
        for k in if text { [TO_STRING, VALUE_OF] } else { [VALUE_OF, TO_STRING] } {
            let f = self.get(v, k)?;
            if self.callable(&f) {
                let p = self.call(&f, v, &[])?;
                if !matches!(p, Val::Obj(_)) {
                    return Ok(p);
                }
            }
        }
        self.type_error("Cannot convert object to primitive value")
    }

    pub fn to_num(&mut self, v: &Val) -> Res<f64> {
        Ok(match v {
            Val::Num(n) => *n,
            Val::Undef | Val::Empty | Val::Cell(_) => f64::NAN,
            Val::Null => 0.0,
            Val::Bool(b) => f64::from(u8::from(*b)),
            Val::Str(s) => parse_number(s),
            Val::Sym(_) => return self.type_error("Cannot convert a Symbol value to a number"),
            Val::Obj(_) => {
                let p = self.to_num_prim(v)?;
                return self.to_num(&p);
            }
        })
    }

    fn to_num_prim(&mut self, v: &Val) -> Res {
        // Ein Datum wird als Zahl zu seinen Millisekunden.
        if let Val::Obj(r) = v {
            if let Kind::Date(t) = self.o(*r).kind {
                return Ok(Val::Num(t));
            }
        }
        self.to_prim(v, false)
    }

    pub fn to_int(&mut self, v: &Val) -> Res<f64> {
        let n = self.to_num(v)?;
        Ok(if n.is_nan() { 0.0 } else { n.trunc() })
    }

    pub fn to_i32(&mut self, v: &Val) -> Res<i32> {
        if let Val::Num(n) = v {
            if n.abs() < 2e9 {
                return Ok(*n as i32);
            }
        }
        let n = self.to_num(v)?;
        Ok(if n.is_finite() { n.trunc().rem_euclid(4_294_967_296.0) as u32 as i32 } else { 0 })
    }

    pub fn to_str(&mut self, v: &Val) -> Res<Rc<Text>> {
        Ok(match v {
            Val::Str(s) => s.clone(),
            Val::Num(n) => Rc::new(Text::new(number_text(*n))),
            Val::Bool(b) => Rc::new(Text::new(if *b { "true" } else { "false" })),
            Val::Null => Rc::new(Text::new("null")),
            Val::Undef | Val::Empty | Val::Cell(_) => Rc::new(Text::new("undefined")),
            Val::Sym(_) => return self.type_error("Cannot convert a Symbol value to a string"),
            Val::Obj(_) => {
                let p = self.to_prim(v, true)?;
                return self.to_str(&p);
            }
        })
    }

    pub fn string(&mut self, v: &Val) -> Res<String> {
        self.to_str(v).map(|s| s.to_string())
    }

    pub fn to_key(&mut self, v: &Val) -> Res<PropKey> {
        Ok(match v {
            Val::Sym(k) => *k,
            Val::Str(s) => {
                if let Some(k) = s.key.get() {
                    return Ok(k);
                }
                let k = self.names.key(s);
                s.key.set(Some(k));
                k
            }
            Val::Obj(_) => {
                let p = self.to_prim(v, true)?;
                return self.to_key(&p);
            }
            v => {
                let s = self.to_str(v)?;
                self.names.key(&s)
            }
        })
    }

    pub fn key_val(&self, k: PropKey) -> Val {
        if self.names.is_symbol(k) { Val::Sym(k) } else { Val::str(&self.names.text(k)) }
    }

    pub fn type_of(&self, v: &Val) -> &'static str {
        match v {
            Val::Undef | Val::Empty | Val::Cell(_) => "undefined",
            Val::Null => "object",
            Val::Bool(_) => "boolean",
            Val::Num(_) => "number",
            Val::Str(_) => "string",
            Val::Sym(_) => "symbol",
            Val::Obj(_) => if self.callable(v) { "function" } else { "object" },
        }
    }

    pub fn callable(&self, v: &Val) -> bool {
        let Val::Obj(r) = v else { return false };
        match &self.o(*r).kind {
            Kind::Func(_) | Kind::Native { .. } | Kind::Bound { .. } => true,
            Kind::Proxy(t, _) => self.callable(&Val::Obj(*t)),
            _ => false,
        }
    }

    pub fn same(a: &Val, b: &Val) -> bool {
        match (a, b) {
            (Val::Num(a), Val::Num(b)) => a == b,
            (Val::Str(a), Val::Str(b)) => Rc::ptr_eq(a, b) || ***a == ***b,
            (Val::Obj(a), Val::Obj(b)) => a == b,
            (Val::Bool(a), Val::Bool(b)) => a == b,
            (Val::Sym(a), Val::Sym(b)) => a == b,
            (Val::Undef | Val::Empty, Val::Undef | Val::Empty) | (Val::Null, Val::Null) => true,
            _ => false,
        }
    }

    /// Wie `Object.is`, nur dass +0 und -0 gleich sind, wenn `zero` gilt.
    pub fn same_value(a: &Val, b: &Val, zero: bool) -> bool {
        match (a, b) {
            (Val::Num(a), Val::Num(b)) => (a.is_nan() && b.is_nan()) || (a == b && (zero || a.is_sign_negative() == b.is_sign_negative())),
            _ => Self::same(a, b),
        }
    }

    fn loose(&mut self, a: &Val, b: &Val) -> Res<bool> {
        Ok(match (a, b) {
            (Val::Undef | Val::Null, Val::Undef | Val::Null) => true,
            (Val::Undef | Val::Null, _) | (_, Val::Undef | Val::Null) => false,
            (Val::Obj(_), Val::Obj(_)) => Self::same(a, b),
            (Val::Obj(_), _) => {
                let p = self.to_prim(a, false)?;
                self.loose(&p, b)?
            }
            (_, Val::Obj(_)) => {
                let p = self.to_prim(b, false)?;
                self.loose(a, &p)?
            }
            (Val::Str(_), Val::Str(_)) | (Val::Sym(_), _) | (_, Val::Sym(_)) => Self::same(a, b),
            _ => self.to_num(a)? == self.to_num(b)?,
        })
    }

    // --- Eigenschaften -----------------------------------------------------------------------

    pub fn proto_of(&self, v: &Val) -> Option<Ref> {
        match v {
            Val::Obj(r) => Some(*r),
            Val::Str(_) => self.protos.string,
            Val::Num(_) => self.protos.number,
            Val::Bool(_) => self.protos.boolean,
            Val::Sym(_) => self.protos.symbol,
            _ => None,
        }
    }

    pub fn get(&mut self, o: &Val, k: PropKey) -> Res {
        if let Val::Str(s) = o {
            if k == LENGTH {
                return Ok(s.len16().into());
            }
            if let Some(i) = self.names.index(k) {
                return Ok(self.letter(s, i as usize));
            }
        }
        match self.proto_of(o) {
            Some(r) => self.get_ref(r, k, o),
            None => {
                let (name, what) = (self.names.text(k), if matches!(o, Val::Null) { "null" } else { "undefined" });
                self.type_error(&format!("Cannot read properties of {what} (reading '{name}')"))
            }
        }
    }

    pub fn get_s(&mut self, o: &Val, k: &str) -> Res {
        let k = self.names.key(k);
        self.get(o, k)
    }

    pub fn get_ref(&mut self, start: Ref, k: PropKey, this: &Val) -> Res {
        let mut r = start;
        loop {
            let o = &self.heap[r.0 as usize];
            if let Some((s, _)) = o.props.get(k) {
                return match s {
                    Slot::Val(v) => Ok(v.clone()),
                    Slot::Cell(c) => Ok(c.borrow().clone()),
                    Slot::Acc(Some(g), _) => {
                        let g = Val::Obj(*g);
                        self.call(&g, this, &[])
                    }
                    Slot::Acc(None, _) => Ok(Val::Undef),
                };
            }
            match &o.kind {
                Kind::Plain => {}
                Kind::Proxy(t, h) => {
                    let (t, h) = (*t, Val::Obj(*h));
                    let trap = self.get(&h, GET)?;
                    if trap.is_nullish() {
                        r = t;
                        continue;
                    }
                    let k = self.key_val(k);
                    return self.call(&trap, &h, &[t.into(), k, this.clone()]);
                }
                _ => {
                    if let Some(v) = self.exotic(r, k) {
                        return Ok(v);
                    }
                }
            }
            match self.heap[r.0 as usize].proto {
                Some(p) => r = p,
                None => return self.named(start, k),
            }
        }
    }

    /// `form.feldname` und `document.formname`
    fn named(&mut self, start: Ref, k: PropKey) -> Res {
        let Kind::Node(id) = self.o(start).kind else { return Ok(Val::Undef) };
        let dom = &self.page.dom;
        if id != 0 && dom.tag(id) != "form" {
            return Ok(Val::Undef);
        }
        let name = self.names.text(k);
        let fits = |n: &usize| dom.is_element(*n) && matches!(dom.tag(*n), "input" | "select" | "textarea" | "button" | "form" | "img" | "output" | "fieldset") && (dom.attr(*n, "name") == Some(&*name) || dom.attr(*n, "id") == Some(&*name));
        let found: Vec<usize> = dom.descendants(id).filter(|n| fits(n) && (id != 0 || matches!(dom.tag(*n), "form" | "img"))).collect();
        match found[..] {
            [] => Ok(Val::Undef),
            [n] => self.wrap(n),
            _ => {
                // Gleichnamige Felder kommen als Liste, etwa Auswahlknöpfe.
                let l = found.into_iter().map(|n| self.wrap(n)).collect::<Res<Vec<_>>>()?;
                let on = l.iter().find(|v| matches!(v, Val::Obj(r) if matches!(self.o(*r).kind, Kind::Node(n) if self.page.dom.checked(n)))).cloned();
                let value = match &on {
                    Some(v) => self.get_s(v, "value")?,
                    None => "".into(),
                };
                let l = self.array(l);
                if let Val::Obj(r) = l {
                    self.put_s(r, "value", value);
                }
                Ok(l)
            }
        }
    }

    /// Eigenschaften, die nicht einzeln gespeichert sind: Längen, Listenplätze, Funktionsnamen.
    fn exotic(&mut self, r: Ref, k: PropKey) -> Option<Val> {
        let o = &self.heap[r.0 as usize];
        match &o.kind {
            Kind::Array(v) => {
                if k == LENGTH {
                    return Some(v.len().into());
                }
                self.names.index(k).and_then(|i| v.get(i as usize)).filter(|v| !matches!(v, Val::Empty)).cloned()
            }
            Kind::Boxed(Val::Str(s)) => {
                if k == LENGTH {
                    return Some(s.len16().into());
                }
                let i = self.names.index(k)? as usize;
                s.unit(i).map(|_| s.cut(i, i + 1).into())
            }
            Kind::Func(c) => match k {
                NAME => Some(c.proto.name.as_deref().unwrap_or("").into()),
                LENGTH => Some((c.proto.length as usize).into()),
                PROTOTYPE if matches!(c.proto.role, Some(Role::Plain)) && !c.proto.is_async || c.proto.is_gen && k == PROTOTYPE => {
                    // Erst anlegen, wenn jemand danach fragt.
                    let (gen, wait) = (c.proto.is_gen, c.proto.is_async);
                    let p = if gen { self.alloc(if wait { self.protos.async_generator } else { self.protos.generator }, Kind::Plain) } else { self.object() };
                    if !gen {
                        self.put_hidden(p, CONSTRUCTOR, Val::Obj(r));
                    }
                    self.m(r).props.put(PROTOTYPE, Slot::Val(p.into()), WRITE);
                    Some(p.into())
                }
                _ => None,
            },
            Kind::Native { name, len, .. } => match k {
                NAME => Some((&**name).into()),
                LENGTH => Some((*len as usize).into()),
                _ => None,
            },
            Kind::Bound { f, args, .. } => match k {
                NAME => {
                    let (f, n) = (*f, args.len());
                    let name = self.get_ref(f, NAME, &Val::Obj(f)).ok()?;
                    let _ = n;
                    Some(format!("bound {}", self.to_str(&name).ok()?.to_string()).into())
                }
                LENGTH => {
                    let (f, n) = (*f, args.len() as f64);
                    let len = self.get_ref(f, LENGTH, &Val::Obj(f)).ok()?;
                    Some(Val::Num((self.to_num(&len).ok()? - n).max(0.0)))
                }
                _ => None,
            },
            Kind::Typed { len, .. } => {
                if k == LENGTH {
                    return Some((*len).into());
                }
                let i = self.names.index(k)? as usize;
                self.typed_get(r, i)
            }
            _ => None,
        }
    }

    pub fn typed_get(&self, r: Ref, i: usize) -> Option<Val> {
        let Kind::Typed { buf, sort, at, len } = &self.o(r).kind else { return None };
        if i >= *len {
            return None;
        }
        let Kind::Buffer(b) = &self.o(*buf).kind else { return None };
        let (n, at) = (sort.size(), at + i * sort.size());
        let b = b.get(at..at + n)?;
        Some(Val::Num(match sort {
            Num::I8 => f64::from(b[0] as i8),
            Num::U8 | Num::C8 => f64::from(b[0]),
            Num::I16 => f64::from(i16::from_le_bytes([b[0], b[1]])),
            Num::U16 => f64::from(u16::from_le_bytes([b[0], b[1]])),
            Num::I32 => f64::from(i32::from_le_bytes([b[0], b[1], b[2], b[3]])),
            Num::U32 => f64::from(u32::from_le_bytes([b[0], b[1], b[2], b[3]])),
            Num::F32 => f64::from(f32::from_le_bytes([b[0], b[1], b[2], b[3]])),
            Num::F64 => f64::from_le_bytes(b.try_into().ok()?),
        }))
    }

    pub fn typed_set(&mut self, r: Ref, i: usize, n: f64) {
        let Kind::Typed { buf, sort, at, len } = self.o(r).kind else { return };
        if i >= len {
            return;
        }
        let whole = if n.is_finite() { n.trunc().rem_euclid(4_294_967_296.0) as u32 } else { 0 };
        let bytes = match sort {
            Num::C8 => vec![n.clamp(0.0, 255.0).round_ties_even() as u8],
            Num::I8 | Num::U8 => vec![whole as u8],
            Num::I16 | Num::U16 => (whole as u16).to_le_bytes().to_vec(),
            Num::I32 | Num::U32 => whole.to_le_bytes().to_vec(),
            Num::F32 => (n as f32).to_le_bytes().to_vec(),
            Num::F64 => n.to_le_bytes().to_vec(),
        };
        let at = at + i * sort.size();
        if let Kind::Buffer(b) = &mut self.m(buf).kind {
            if let Some(to) = b.get_mut(at..at + bytes.len()) {
                to.copy_from_slice(&bytes);
            }
        }
    }

    /// Eigene Eigenschaft samt Merkmalen
    pub fn own(&mut self, r: Ref, k: PropKey) -> Option<(Slot, u8)> {
        if let Some(s) = self.o(r).props.get(k) {
            return Some(s.clone());
        }
        let flags = match self.o(r).kind {
            Kind::Array(_) if k != LENGTH => if self.o(r).fixed == 2 { ENUM } else { ALL },
            Kind::Array(_) => WRITE,
            Kind::Typed { .. } if k != LENGTH => ALL,
            Kind::Boxed(_) if k != LENGTH => ENUM,
            Kind::Func(_) | Kind::Native { .. } | Kind::Bound { .. } => CONFIG,
            _ => 0,
        };
        self.exotic(r, k).map(|v| (Slot::Val(v), flags))
    }

    pub fn has(&mut self, r: Ref, k: PropKey) -> Res<bool> {
        let mut r = r;
        loop {
            if let Kind::Proxy(t, h) = self.o(r).kind {
                let h = Val::Obj(h);
                let trap = self.get(&h, HAS)?;
                if !trap.is_nullish() {
                    let k = self.key_val(k);
                    return self.call(&trap, &h, &[t.into(), k]).map(|v| Self::truthy(&v));
                }
                r = t;
                continue;
            }
            if self.own(r, k).is_some() {
                return Ok(true);
            }
            match self.o(r).proto {
                Some(p) => r = p,
                None => return Ok(false),
            }
        }
    }

    pub fn put(&mut self, r: Ref, k: PropKey, v: Val) {
        if let (Kind::Array(_), Some(i)) = (&self.o(r).kind, self.names.index(k)) {
            return self.put_index(r, i as usize, v);
        }
        self.m(r).props.put(k, Slot::Val(v), ALL);
    }

    pub fn put_s(&mut self, r: Ref, k: &str, v: impl Into<Val>) {
        let k = self.names.key(k);
        self.put(r, k, v.into());
    }

    pub fn put_hidden(&mut self, r: Ref, k: PropKey, v: Val) {
        self.m(r).props.put(k, Slot::Val(v), HIDDEN);
    }

    fn put_index(&mut self, r: Ref, i: usize, v: Val) {
        let o = self.m(r);
        if o.fixed == 2 {
            return;
        }
        if let Kind::Array(list) = &mut o.kind {
            if i < list.len() {
                list[i] = v;
            } else if i == list.len() {
                list.push(v);
            } else if i < 50_000_000 {
                list.resize(i, Val::Empty);
                list.push(v);
            }
        }
    }

    pub fn set(&mut self, o: &Val, k: PropKey, v: Val) -> Res<()> {
        match o {
            Val::Obj(r) => self.set_ref(*r, k, v, o),
            Val::Undef | Val::Null | Val::Empty => {
                let (name, what) = (self.names.text(k), if matches!(o, Val::Null) { "null" } else { "undefined" });
                self.type_error(&format!("Cannot set properties of {what} (setting '{name}')"))
            }
            _ => Ok(()),
        }
    }

    pub fn set_s(&mut self, o: &Val, k: &str, v: Val) -> Res<()> {
        let k = self.names.key(k);
        self.set(o, k, v)
    }

    pub fn set_ref(&mut self, start: Ref, k: PropKey, v: Val, this: &Val) -> Res<()> {
        if k == PROTOTYPE && matches!(self.o(start).kind, Kind::Func(_)) && self.o(start).props.get(k).is_none() {
            // Das eigene `prototype` entsteht erst auf Nachfrage und verdeckt sonst nicht das geerbte, unveränderliche.
            self.exotic(start, k);
        }
        let mut r = start;
        loop {
            let o = &mut self.heap[r.0 as usize];
            if let Some((s, flags)) = o.props.get_mut(k) {
                match s {
                    Slot::Val(old) => {
                        if *flags & WRITE == 0 {
                            return Ok(());
                        }
                        if r == start && this.obj() == Some(start) {
                            *old = v;
                            return Ok(());
                        }
                        break;
                    }
                    Slot::Cell(_) => return Ok(()),
                    Slot::Acc(_, Some(f)) => {
                        let f = Val::Obj(*f);
                        return self.call(&f, this, &[v]).map(|_| ());
                    }
                    Slot::Acc(..) => {
                        // Ohne strengen Modus bleibt das folgenlos; manche Seiten verlassen sich darauf.
                        return Ok(());
                    }
                }
            }
            match &o.kind {
                Kind::Proxy(t, h) => {
                    let (t, h) = (*t, Val::Obj(*h));
                    let trap = self.get(&h, SET)?;
                    if trap.is_nullish() {
                        r = t;
                        let on = if this.obj() == Some(start) { Val::Obj(t) } else { this.clone() };
                        return self.set_ref(r, k, v, &on);
                    }
                    let k = self.key_val(k);
                    return self.call(&trap, &h, &[t.into(), k, v, this.clone()]).map(|_| ());
                }
                Kind::Array(_) if r == start => {
                    if let Some(i) = self.names.index(k) {
                        self.put_index(r, i as usize, v);
                        return Ok(());
                    }
                    if k == LENGTH {
                        let n = self.to_num(&v)?;
                        if !(0.0..4_294_967_296.0).contains(&n) || n.fract() != 0.0 {
                            return self.range_error("Invalid array length");
                        }
                        if let Obj { kind: Kind::Array(list), fixed: 0 | 1, .. } = self.m(r) {
                            if (n as usize) < list.len() + 20_000_000 {
                                list.resize(n as usize, Val::Empty);
                            }
                        }
                        return Ok(());
                    }
                }
                Kind::Typed { .. } => {
                    if let Some(i) = self.names.index(k) {
                        let n = self.to_num(&v)?;
                        self.typed_set(r, i as usize, n);
                        return Ok(());
                    }
                }
                _ => {}
            }
            match self.heap[r.0 as usize].proto {
                Some(p) => r = p,
                None => break,
            }
        }
        if let Val::Obj(t) = this {
            if self.o(*t).fixed == 0 || self.o(*t).props.get(k).is_some() {
                self.put(*t, k, v);
            }
        }
        Ok(())
    }

    pub fn delete(&mut self, o: &Val, k: PropKey) -> Res<bool> {
        let Val::Obj(r) = o else { return Ok(true) };
        if let Kind::Proxy(t, h) = self.o(*r).kind {
            let h = Val::Obj(h);
            let trap = self.get_s(&h, "deleteProperty")?;
            if trap.is_nullish() {
                return self.delete(&Val::Obj(t), k);
            }
            let k = self.key_val(k);
            return self.call(&trap, &h, &[t.into(), k]).map(|v| Self::truthy(&v));
        }
        let i = self.names.index(k);
        let o = self.m(*r);
        if o.fixed == 2 || o.props.get(k).is_some_and(|p| p.1 & CONFIG == 0) {
            return Ok(false);
        }
        o.props.remove(k);
        if let (Kind::Array(v), Some(i)) = (&mut o.kind, i) {
            if let Some(v) = v.get_mut(i as usize) {
                *v = Val::Empty;
            }
        }
        Ok(true)
    }

    /// Eigene Namen in der vorgeschriebenen Reihenfolge: Zahlen, Texte, Symbole.
    pub fn keys(&mut self, r: Ref, all: bool, symbols: bool) -> Res<Vec<PropKey>> {
        if let Kind::Proxy(t, h) = self.o(r).kind {
            let h = Val::Obj(h);
            let trap = self.get_s(&h, "ownKeys")?;
            let list = if trap.is_nullish() {
                self.keys(t, true, true)?
            } else {
                let l = self.call(&trap, &h, &[t.into()])?;
                self.list(&l)?.iter().map(|v| self.to_key(v)).collect::<Res<Vec<_>>>()?
            };
            let gopd = self.get_s(&h, "getOwnPropertyDescriptor")?;
            let mut out = Vec::new();
            for k in list {
                if self.names.is_symbol(k) != symbols && !(all && symbols) {
                    continue;
                }
                if !all {
                    let on = if gopd.is_nullish() {
                        self.own(t, k).is_some_and(|p| p.1 & ENUM != 0)
                    } else {
                        let kv = self.key_val(k);
                        let d = self.call(&gopd, &h, &[t.into(), kv])?;
                        !d.is_nullish() && { let e = self.get(&d, ENUMERABLE)?; Self::truthy(&e) }
                    };
                    if !on {
                        continue;
                    }
                }
                out.push(k);
            }
            return Ok(out);
        }
        let n = match &self.o(r).kind {
            Kind::Array(v) => v.len(),
            Kind::Boxed(Val::Str(s)) => s.len16(),
            Kind::Typed { len, .. } => *len,
            _ => 0,
        };
        let mut out = Vec::new();
        for i in 0..n {
            if !matches!(&self.o(r).kind, Kind::Array(v) if matches!(v[i], Val::Empty)) {
                out.push(self.names.key(&i.to_string()));
            }
        }
        let o = self.o(r);
        let names = &self.names;
        let own: Vec<PropKey> = o.props.iter().filter(|(k, s)| !names.is_private(*k) && (all || s.1 & ENUM != 0)).map(|p| p.0).collect();
        let mut nums: Vec<(u32, PropKey)> = own.iter().filter_map(|k| names.index(*k).map(|i| (i, *k))).collect();
        nums.sort_unstable();
        out.extend(nums.into_iter().map(|n| n.1));
        out.extend(own.iter().filter(|k| names.index(**k).is_none() && !names.is_symbol(**k)));
        if all {
            match &o.kind {
                Kind::Array(_) => out.push(LENGTH),
                Kind::Func(_) | Kind::Native { .. } => out.extend([LENGTH, NAME].into_iter().filter(|k| o.props.get(*k).is_none())),
                _ => {}
            }
        }
        if symbols {
            out.extend(own.iter().filter(|k| names.is_symbol(**k)));
        }
        Ok(out)
    }

    /// Alles, was eine Schleife durchlaufen würde, als Liste
    pub fn list(&mut self, v: &Val) -> Res<Vec<Val>> {
        if let Val::Obj(r) = v {
            if let Kind::Array(l) = &self.o(*r).kind {
                return Ok(l.iter().map(|v| if matches!(v, Val::Empty) { Val::Undef } else { v.clone() }).collect());
            }
        }
        let it = self.open(v)?;
        let mut out = Vec::new();
        while let Some(v) = self.step(it)? {
            out.push(v);
        }
        Ok(out)
    }

    /// Wie eine Liste gelesen: `length` und Plätze genügen.
    pub fn elems(&mut self, v: &Val) -> Res<Vec<Val>> {
        match v {
            Val::Obj(r) => {
                if let Kind::Array(_) = &self.o(*r).kind {
                    return self.list(v);
                }
                let l = self.get(v, LENGTH)?;
                let n = self.to_int(&l)?.clamp(0.0, 2e6) as usize;
                (0..n).map(|i| self.at(v, i)).collect()
            }
            Val::Str(s) => Ok((0..s.len16()).map(|i| s.cut(i, i + 1).into()).collect()),
            _ => Ok(Vec::new()),
        }
    }

    pub fn at(&mut self, o: &Val, i: usize) -> Res {
        self.index(o, &Val::Num(i as f64))
    }

    // --- Läufe -------------------------------------------------------------------------------

    pub fn iter(&mut self, s: Source) -> Ref {
        self.alloc(self.protos.iter, Kind::Iter(Box::new(s), Val::Undef))
    }

    pub fn open(&mut self, v: &Val) -> Res<Ref> {
        let s = match v {
            Val::Obj(r) => match &self.o(*r).kind {
                Kind::Array(_) => Source::List(*r, 0, 1),
                Kind::Table(_, set) => Source::Table(*r, 0, if *set { 0 } else { 2 }),
                Kind::Iter(..) => return Ok(*r),
                _ => {
                    let f = self.get(v, ITERATOR)?;
                    if !self.callable(&f) {
                        return self.type_error("object is not iterable");
                    }
                    let i = self.call(&f, v, &[])?;
                    let Val::Obj(i) = i else { return self.type_error("iterator is not an object") };
                    if matches!(self.o(i).kind, Kind::Iter(..)) {
                        return Ok(i);
                    }
                    let next = self.get(&Val::Obj(i), NEXT)?;
                    Source::Obj(i, next)
                }
            },
            Val::Str(s) => Source::Text(s.clone(), 0),
            v => {
                let t = format!("{v:?} is not iterable");
                return self.type_error(&t);
            }
        };
        Ok(self.iter(s))
    }

    pub fn step(&mut self, it: Ref) -> Res<Option<Val>> {
        let Kind::Iter(s, _) = &mut self.heap[it.0 as usize].kind else { return Ok(None) };
        let out = match &mut **s {
            Source::End => None,
            Source::Vals(i) => i.next(),
            Source::Text(t, at) => {
                let from = *at;
                match t.unit(from) {
                    None => None,
                    Some(u) => {
                        *at += if (0xd800..0xdc00).contains(&u) { 2 } else { 1 };
                        let to = *at;
                        Some(t.cut(from, to).into())
                    }
                }
            }
            Source::List(r, at, mode) => {
                let (r, i, mode) = (*r, *at, *mode);
                *at += 1;
                let v = match &self.o(r).kind {
                    Kind::Array(v) => v.get(i).map(|v| if matches!(v, Val::Empty) { Val::Undef } else { v.clone() }),
                    Kind::Typed { .. } => self.typed_get(r, i),
                    _ => {
                        let n = self.get(&Val::Obj(r), LENGTH)?;
                        if (i as f64) < self.to_num(&n)? { Some(self.at(&Val::Obj(r), i)?) } else { None }
                    }
                };
                v.map(|v| match mode {
                    0 => i.into(),
                    1 => v,
                    _ => self.array(vec![i.into(), v]),
                })
            }
            Source::Table(r, at, mode) => {
                let (r, mode, mut i) = (*r, *mode, *at);
                let mut found = None;
                if let Kind::Table(t, _) = &self.heap[r.0 as usize].kind {
                    while found.is_none() && i < t.list.len() {
                        found = t.list[i].clone();
                        i += 1;
                    }
                }
                if let Kind::Iter(s, _) = &mut self.heap[it.0 as usize].kind {
                    if let Source::Table(_, at, _) = &mut **s {
                        *at = i;
                    }
                }
                found.map(|(k, v)| match mode {
                    0 => k,
                    1 => v,
                    3 => self.array(vec![k.clone(), k]),
                    _ => self.array(vec![k, v]),
                })
            }
            Source::Obj(r, next) => {
                let (r, next) = (Val::Obj(*r), next.clone());
                let res = self.call(&next, &r, &[])?;
                if !matches!(res, Val::Obj(_)) {
                    return self.type_error("Iterator result is not an object");
                }
                let done = self.get(&res, DONE)?;
                let v = self.get(&res, VALUE)?;
                if Self::truthy(&done) {
                    if let Kind::Iter(_, last) = &mut self.m(it).kind {
                        *last = v;
                    }
                    None
                } else {
                    Some(v)
                }
            }
        };
        if out.is_none() {
            if let Kind::Iter(s, _) = &mut self.m(it).kind {
                **s = Source::End;
            }
        }
        Ok(out)
    }

    /// Bricht einen Lauf vorzeitig ab.
    pub fn close(&mut self, it: Ref) -> Res<()> {
        let Kind::Iter(s, _) = &mut self.m(it).kind else { return Ok(()) };
        if let Source::Obj(r, _) = std::mem::replace(&mut **s, Source::End) {
            let f = self.get(&Val::Obj(r), RETURN)?;
            if !f.is_nullish() {
                self.call(&f, &Val::Obj(r), &[])?;
            }
        }
        Ok(())
    }

    pub fn result(&mut self, v: Val, done: bool) -> Val {
        let r = self.object();
        self.put(r, VALUE, v);
        self.put(r, DONE, done.into());
        r.into()
    }

    // --- Aufrufe -----------------------------------------------------------------------------

    pub fn call(&mut self, f: &Val, this: &Val, args: &[Val]) -> Res {
        let Val::Obj(r) = f else {
            let t = format!("{f:?} is not a function");
            return self.type_error(&t);
        };
        match &self.o(*r).kind {
            Kind::Func(_) => self.call_closure(*r, this.clone(), args, None),
            Kind::Native { f, data, .. } => {
                let (f, data) = (*f, data.clone());
                self.depth += 1;
                let out = if self.depth > DEEP { self.range_error("Maximum call stack size exceeded") } else { f(self, &Args { this, list: args, new: None, data: &data }) };
                self.depth -= 1;
                out
            }
            Kind::Bound { f, this, args: first } => {
                let (f, this) = (Val::Obj(*f), this.clone());
                let all: Vec<Val> = first.iter().chain(args).cloned().collect();
                self.call(&f, &this, &all)
            }
            Kind::Proxy(t, h) => {
                let (t, h) = (Val::Obj(*t), Val::Obj(*h));
                let trap = self.get(&h, APPLY)?;
                if trap.is_nullish() {
                    return self.call(&t, this, args);
                }
                let list = self.array(args.to_vec());
                self.call(&trap, &h, &[t, this.clone(), list])
            }
            _ => self.type_error("object is not a function"),
        }
    }

    pub fn construct(&mut self, f: &Val, args: &[Val], target: Option<Ref>) -> Res {
        let Val::Obj(r) = f else {
            let t = format!("{f:?} is not a constructor");
            return self.type_error(&t);
        };
        let target = target.unwrap_or(*r);
        match &self.o(*r).kind {
            Kind::Func(c) => {
                let role = c.proto.role;
                if c.proto.is_async || c.proto.is_gen || !matches!(role, Some(Role::Plain | Role::Ctor | Role::Derived)) {
                    return self.type_error("function is not a constructor");
                }
                if role == Some(Role::Derived) {
                    return self.call_closure(*r, Val::Empty, args, Some(target));
                }
                let proto = self.proto_for(Some(target), self.protos.object)?;
                let this = Val::Obj(self.alloc(proto, Kind::Plain));
                self.run_fields(*r, &this)?;
                let out = self.call_closure(*r, this.clone(), args, Some(target))?;
                Ok(if matches!(out, Val::Obj(_)) { out } else { this })
            }
            Kind::Native { f, data, new: true, .. } => {
                let (f, data) = (*f, data.clone());
                f(self, &Args { this: &Val::Undef, list: args, new: Some(target), data: &data })
            }
            Kind::Bound { f, args: first, .. } => {
                let f = Val::Obj(*f);
                let all: Vec<Val> = first.iter().chain(args).cloned().collect();
                self.construct(&f, &all, None)
            }
            Kind::Proxy(t, h) => {
                let (t, h) = (Val::Obj(*t), Val::Obj(*h));
                let trap = self.get(&h, CONSTRUCT)?;
                if trap.is_nullish() {
                    return self.construct(&t, args, None);
                }
                let list = self.array(args.to_vec());
                self.call(&trap, &h, &[t, list, f.clone()])
            }
            _ => self.type_error("object is not a constructor"),
        }
    }

    /// Prototyp für ein neues Objekt; Unterklassen bringen ihren eigenen mit.
    pub fn proto_for(&mut self, new: Option<Ref>, usual: Option<Ref>) -> Res<Option<Ref>> {
        let Some(n) = new else { return Ok(usual) };
        Ok(self.get_ref(n, PROTOTYPE, &Val::Obj(n))?.obj().or(usual))
    }

    fn run_fields(&mut self, f: Ref, this: &Val) -> Res<()> {
        if let Kind::Func(c) = &self.o(f).kind {
            if let Some(i) = c.fields {
                self.call(&Val::Obj(i), this, &[])?;
            }
        }
        Ok(())
    }

    fn frame(&mut self, r: Ref, this: Val, args: &[Val], new: Option<Ref>) -> Frame {
        let Kind::Func(c) = &self.o(r).kind else { unreachable!("Funktion") };
        let (p, ups, home) = (c.proto.clone(), c.ups.clone(), c.home);
        let mut s = Vec::with_capacity(p.slots as usize + 8);
        let n = p.params as usize;
        s.extend(args.iter().take(n).cloned());
        s.resize(p.slots as usize, Val::Undef);
        if let Some(i) = p.this {
            s[i as usize] = if !p.strict && this.is_nullish() { Val::Obj(self.global) } else { this };
        }
        if let Some(i) = p.args {
            let a = self.alloc(self.protos.arguments, Kind::Array(args.to_vec()));
            self.m(a).list = true;
            if !p.strict {
                self.put_hidden(a, CALLEE, Val::Obj(r));
            }
            s[i as usize] = a.into();
        }
        if let Some(i) = p.rest {
            s[i as usize] = self.array(args.get(n..).unwrap_or(&[]).to_vec());
        }
        if let Some(i) = p.target {
            s[i as usize] = new.map_or(Val::Undef, Val::Obj);
        }
        if let Some(i) = p.home {
            s[i as usize] = home.map_or(Val::Undef, Val::Obj);
        }
        if let Some(i) = p.me {
            s[i as usize] = r.into();
        }
        for i in &p.captured {
            let v = std::mem::take(&mut s[*i as usize]);
            s[*i as usize] = Val::Cell(Rc::new(RefCell::new(v)));
        }
        Frame { p, ups, pc: 0, s, tries: Vec::new(), ret: None, me: r }
    }

    fn call_closure(&mut self, r: Ref, this: Val, args: &[Val], new: Option<Ref>) -> Res {
        self.tick()?;
        if new.is_none() {
            if let Kind::Func(c) = &self.o(r).kind {
                if matches!(c.proto.role, Some(Role::Ctor | Role::Derived)) {
                    let n = c.proto.name.clone().unwrap_or_default();
                    return self.type_error(&format!("Class constructor {n} cannot be invoked without 'new'"));
                }
            }
        }
        let mut f = self.frame(r, this, args, new);
        if f.p.is_gen {
            let proto = self.get_ref(r, PROTOTYPE, &Val::Obj(r))?.obj();
            let wait = f.p.is_async;
            let run = Box::new(Run { frame: Some(f), promise: None, queue: VecDeque::new(), busy: false, done: false });
            return Ok(Val::Obj(if wait { self.alloc(proto.or(self.protos.async_generator), Kind::AsyncGen(run)) } else { self.alloc(proto.or(self.protos.generator), Kind::Gen(run)) }));
        }
        if f.p.is_async {
            let p = self.promise();
            self.drive(f, p, Ok(None));
            return Ok(p.into());
        }
        let derived = f.p.role == Some(Role::Derived);
        match self.run(&mut f)? {
            Exit::Return(v) if derived && !matches!(v, Val::Obj(_)) => {
                let this = f.p.this.map_or(Val::Empty, |i| match &f.s[i as usize] {
                    Val::Cell(c) => c.borrow().clone(),
                    v => v.clone(),
                });
                if matches!(this, Val::Empty) { self.error_ref("Must call super constructor before returning from derived constructor") } else { Ok(this) }
            }
            Exit::Return(v) => Ok(v),
            _ => Ok(Val::Undef),
        }
    }

    fn error_ref<T>(&mut self, m: &str) -> Res<T> {
        Err(self.error("ReferenceError", m))
    }

    /// Führt eine async-Funktion bis zum nächsten `await` weiter.
    fn drive(&mut self, mut f: Frame, promise: Ref, input: Result<Option<Val>, Val>) {
        let out = match input {
            Ok(v) => {
                f.s.extend(v);
                self.run(&mut f)
            }
            Err(e) => if Self::catch(&mut f, e.clone()) { self.run(&mut f) } else { Err(e) },
        };
        match out {
            Ok(Exit::Return(v)) => self.resolve(promise, v),
            Ok(Exit::Await(v) | Exit::Yield(v)) => {
                let g = self.alloc(None, Kind::Gen(Box::new(Run { frame: Some(f), promise: Some(promise), queue: VecDeque::new(), busy: false, done: false })));
                self.await_on(v, g);
            }
            Err(e) => self.reject(promise, e),
        }
    }

    fn await_on(&mut self, v: Val, g: Ref) {
        fn go(vm: &mut Vm, a: &Args, bad: bool) -> Res {
            let Val::Obj(g) = a.data[0] else { return Ok(Val::Undef) };
            let v = a[0].clone();
            let input = if bad { Err(v) } else { Ok(Some(v)) };
            match &mut vm.m(g).kind {
                Kind::Gen(run) => {
                    if let (Some(f), Some(p)) = (run.frame.take(), run.promise) {
                        vm.drive(f, p, input);
                    }
                }
                Kind::AsyncGen(run) => {
                    run.busy = false;
                    if let Some(f) = run.frame.take() {
                        vm.agen(g, Some((f, input)));
                    }
                }
                _ => {}
            }
            Ok(Val::Undef)
        }
        let p = match self.promise_of(&v) {
            Ok(p) => p,
            Err(e) => {
                let p = self.promise();
                self.reject(p, e);
                p
            }
        };
        let ok = self.native_with("", 1, |vm, a| go(vm, a, false), vec![g.into()]);
        let bad = self.native_with("", 1, |vm, a| go(vm, a, true), vec![g.into()]);
        self.then(p, ok.into(), bad.into(), None);
    }

    /// Arbeitet die Wünsche an einen async-Generator der Reihe nach ab.
    fn agen(&mut self, g: Ref, mut resume: Option<(Frame, Result<Option<Val>, Val>)>) {
        loop {
            let Kind::AsyncGen(run) = &mut self.m(g).kind else { return };
            if run.busy {
                return;
            }
            let (mut f, input) = match resume.take() {
                Some(r) => r,
                None => {
                    let Some((mode, v, p)) = run.queue.front().cloned() else { return };
                    let frame = if run.done { None } else { run.frame.take() };
                    match frame {
                        Some(mut f) if mode != 2 || !f.tries.is_empty() => {
                            let started = f.pc > 0;
                            if mode == 2 {
                                f.ret = Some(v.clone());
                            }
                            (f, if mode == 2 { Err(LEAVE) } else if mode == 1 { Err(v) } else { Ok(started.then_some(v)) })
                        }
                        _ => {
                            run.done = true;
                            run.queue.pop_front();
                            if mode == 1 {
                                self.reject(p, v);
                            } else {
                                let r = self.result(if mode == 2 { v } else { Val::Undef }, true);
                                self.resolve(p, r);
                            }
                            continue;
                        }
                    }
                }
            };
            let out = match input {
                Ok(v) => {
                    f.s.extend(v);
                    self.run(&mut f)
                }
                Err(e) => if Self::catch(&mut f, e.clone()) { self.run(&mut f) } else { Err(e) },
            };
            let out = Self::left(&mut f, out);
            let Kind::AsyncGen(run) = &mut self.m(g).kind else { return };
            match out {
                Ok(Exit::Await(v)) => {
                    run.busy = true;
                    run.frame = Some(f);
                    return self.await_on(v, g);
                }
                Ok(Exit::Yield(v)) => {
                    run.frame = Some(f);
                    if let Some((_, _, p)) = run.queue.pop_front() {
                        let r = self.result(v, false);
                        self.resolve(p, r);
                    }
                }
                Ok(Exit::Return(v)) => {
                    run.done = true;
                    if let Some((_, _, p)) = run.queue.pop_front() {
                        let r = self.result(v, true);
                        self.resolve(p, r);
                    }
                }
                Err(e) => {
                    run.done = true;
                    if let Some((_, _, p)) = run.queue.pop_front() {
                        self.reject(p, e);
                    }
                }
            }
        }
    }

    /// `next`, `throw` (1) und `return` (2) eines Generators
    pub fn resume(&mut self, g: &Val, mode: u8, v: Val) -> Res {
        let Val::Obj(r) = g else { return self.type_error("not a generator") };
        match &mut self.m(*r).kind {
            Kind::Gen(run) => {
                if run.busy {
                    return self.type_error("Generator is already running");
                }
                let frame = run.frame.take();
                let Some(mut f) = frame else {
                    run.frame = None;
                    return if mode == 1 { Err(v) } else { Ok(self.result(if mode == 2 { v } else { Val::Undef }, true)) };
                };
                run.busy = true;
                let out = if mode == 2 {
                    self.finish(&mut f, v)
                } else if mode == 1 {
                    if Self::catch(&mut f, v.clone()) { self.run(&mut f) } else { Err(v) }
                } else {
                    if f.pc > 0 {
                        f.s.push(v);
                    }
                    self.run(&mut f)
                };
                let out = Self::left(&mut f, out);
                if let Kind::Gen(run) = &mut self.m(*r).kind {
                    run.busy = false;
                    if let Ok(Exit::Yield(_)) = out {
                        run.frame = Some(f);
                    }
                }
                Ok(match out? {
                    Exit::Yield(v) => self.result(v, false),
                    Exit::Return(v) | Exit::Await(v) => self.result(v, true),
                })
            }
            Kind::AsyncGen(_) => {
                let p = self.promise();
                if let Kind::AsyncGen(run) = &mut self.m(*r).kind {
                    run.queue.push_back((mode, v, p));
                }
                self.agen(*r, None);
                Ok(p.into())
            }
            _ => self.type_error("not a generator"),
        }
    }

    // --- Promises ----------------------------------------------------------------------------

    pub fn promise(&mut self) -> Ref {
        self.alloc(self.protos.promise, Kind::Promise(Box::default()))
    }

    pub fn promise_of(&mut self, v: &Val) -> Res<Ref> {
        if let Val::Obj(r) = v {
            if matches!(self.o(*r).kind, Kind::Promise(_)) {
                return Ok(*r);
            }
        }
        let p = self.promise();
        self.resolve(p, v.clone());
        Ok(p)
    }

    fn settle(&mut self, p: Ref, state: u8, v: Val) {
        let Kind::Promise(s) = &mut self.m(p).kind else { return };
        if s.state != 0 {
            return;
        }
        s.state = state;
        s.value = v.clone();
        let waiting = std::mem::take(&mut s.waiting);
        if state == 2 && !s.handled {
            self.unhandled.push(p);
        }
        for j in waiting {
            self.jobs.push_back((if state == 1 { j.ok } else { j.bad }, v.clone(), j.child, state == 1));
        }
    }

    pub fn reject(&mut self, p: Ref, e: Val) {
        self.settle(p, 2, e);
    }

    pub fn resolve(&mut self, p: Ref, v: Val) {
        if let Val::Obj(r) = v {
            if r == p {
                let e = self.error("TypeError", "Chaining cycle detected for promise");
                return self.reject(p, e);
            }
            let then = match self.get(&v, THEN) {
                Ok(t) => t,
                Err(e) => return self.reject(p, e),
            };
            if self.callable(&then) {
                // Ein eigenes Promise direkt verketten, ein fremdes über seine Funktion.
                if matches!(self.o(r).kind, Kind::Promise(_)) && matches!(then, Val::Obj(t) if matches!(self.o(t).kind, Kind::Native { .. })) {
                    let (ok, bad) = self.resolvers(p);
                    return self.then(r, ok, bad, None);
                }
                let job = self.native_with("", 0, |vm, a| {
                    let Val::Obj(p) = a.data[2] else { return Ok(Val::Undef) };
                    let (ok, bad) = vm.resolvers(p);
                    if let Err(e) = vm.call(&a.data[1], &a.data[0], &[ok, bad.clone()]) {
                        vm.call(&bad, &Val::Undef, &[e])?;
                    }
                    Ok(Val::Undef)
                }, vec![v.clone(), then, p.into()]);
                self.jobs.push_back((job.into(), Val::Undef, None, true));
                return;
            }
        }
        self.settle(p, 1, v);
    }

    /// Die beiden Funktionen, die ein Promise entscheiden; nur der erste Aufruf zählt.
    pub fn resolvers(&mut self, p: Ref) -> (Val, Val) {
        let once = Val::Cell(Rc::new(RefCell::new(Val::Bool(false))));
        fn used(a: &Args) -> bool {
            if let Val::Cell(c) = &a.data[1] { Vm::truthy(&c.replace(Val::Bool(true))) } else { true }
        }
        let ok = self.native_with("", 1, |vm, a| {
            if let (false, Val::Obj(p)) = (used(a), &a.data[0]) {
                vm.resolve(*p, a[0].clone());
            }
            Ok(Val::Undef)
        }, vec![p.into(), once.clone()]);
        let bad = self.native_with("", 1, |vm, a| {
            if let (false, Val::Obj(p)) = (used(a), &a.data[0]) {
                vm.reject(*p, a[0].clone());
            }
            Ok(Val::Undef)
        }, vec![p.into(), once]);
        (ok.into(), bad.into())
    }

    pub fn then(&mut self, p: Ref, ok: Val, bad: Val, child: Option<Ref>) {
        let Kind::Promise(s) = &mut self.m(p).kind else { return };
        s.handled = true;
        match s.state {
            0 => s.waiting.push(Job { ok, bad, child }),
            n => {
                let v = s.value.clone();
                self.jobs.push_back((if n == 1 { ok } else { bad }, v, child, n == 1));
            }
        }
    }

    pub fn run_jobs(&mut self) {
        let mut n = 0;
        while let Some((f, v, child, ok)) = self.jobs.pop_front() {
            n += 1;
            if self.dead || n > 200_000 {
                self.jobs.clear();
                break;
            }
            let out = if self.callable(&f) { self.call(&f, &Val::Undef, &[v]) } else if ok { Ok(v) } else { Err(v) };
            if let Some(c) = child {
                match out {
                    Ok(v) => self.resolve(c, v),
                    Err(e) => self.reject(c, e),
                }
            }
        }
        for p in std::mem::take(&mut self.unhandled) {
            if let Kind::Promise(s) = &self.o(p).kind {
                if !s.handled {
                    let e = s.value.clone();
                    self.report(&e);
                }
            }
        }
    }

    pub fn report(&mut self, e: &Val) {
        let t = self.describe(e);
        if self.errors.len() < 200 {
            self.errors.push(t);
        }
    }

    // --- Skripte -----------------------------------------------------------------------------

    /// Legt fest, wie lange die nächste Aufgabe höchstens rechnen darf.
    pub fn start(&mut self, limit: Duration) {
        self.limit = Some(Instant::now() + limit);
        self.probe = self.probe.map(|_| Instant::now());
        self.dead = false;
    }

    fn source(&mut self, src: &str) -> Rc<str> {
        let s: Rc<str> = src.into();
        if !self.origin.is_empty() {
            self.origins.push((s.clone(), self.origin.clone()));
        }
        s
    }

    pub fn eval(&mut self, src: &str) -> Res {
        let text = self.source(src);
        let compiled = super::parse::program(src, false).and_then(|p| compile::script(&p, text, &mut self.names, false));
        let p = match compiled {
            Ok(p) => p,
            Err(e) => return Err(self.error("SyntaxError", &e)),
        };
        let f = self.alloc(self.protos.function, Kind::Func(Box::new(Closure { proto: p, ups: Rc::new([]), home: None, fields: None })));
        let g = Val::Obj(self.global);
        self.call(&f.into(), &g, &[])
    }

    fn fn_proto(&self, p: &Proto) -> Option<Ref> {
        match (p.is_async, p.is_gen) {
            (false, false) => self.protos.function,
            (true, false) => self.protos.special[0],
            (false, true) => self.protos.special[1],
            _ => self.protos.special[2],
        }
    }

    pub fn new_function(&mut self, params: &str, body: &str, head: &str) -> Res {
        let src: Rc<str> = format!("({head} anonymous({params}\n) {{\n{body}\n}})").into();
        let p = super::parse::function(&src).and_then(|f| compile::function(&f, src.clone(), &mut self.names));
        match p {
            Ok(p) => Ok(Val::Obj(self.alloc(self.fn_proto(&p), Kind::Func(Box::new(Closure { proto: p, ups: Rc::new([]), home: None, fields: None }))))),
            Err(e) => Err(self.error("SyntaxError", &e)),
        }
    }

    /// Meldet ein Modul an und liefert, was es selbst braucht.
    pub fn add_module(&mut self, url: &str, src: &str, find: impl Fn(&str) -> String) -> Res<Vec<Rc<str>>> {
        let page = std::mem::replace(&mut self.origin, url.into());
        let text = self.source(src);
        let compiled = super::parse::program(src, true).and_then(|p| compile::script(&p, text, &mut self.names, true));
        self.origin = page;
        let proto = match compiled {
            Ok(p) => p,
            Err(e) => return Err(self.error("SyntaxError", &e)),
        };
        let ns = self.alloc(None, Kind::Plain);
        self.m(ns).props.put(TO_STRING_TAG, Slot::Val("Module".into()), 0);
        let deps: Vec<Rc<str>> = proto.imports.iter().map(|i| find(i).into()).collect();
        self.modules.insert(url.into(), Module { ns, proto, state: 0, deps: deps.clone(), promise: None });
        Ok(deps)
    }

    /// Führt ein Modul nach allen aus, die es braucht.
    pub fn run_module(&mut self, url: &str) -> Option<Ref> {
        let m = self.modules.get_mut(url)?;
        if m.state > 0 {
            return m.promise;
        }
        m.state = 1;
        let (deps, proto) = (m.deps.clone(), m.proto.clone());
        let mut wait = Vec::new();
        for d in &deps {
            wait.extend(self.run_module(d));
        }
        let f = self.alloc(self.protos.function, Kind::Func(Box::new(Closure { proto, ups: Rc::new([]), home: None, fields: None })));
        let pending = wait.into_iter().find(|p| matches!(&self.o(*p).kind, Kind::Promise(s) if s.state != 1));
        let url: Rc<str> = url.into();
        let p = match pending {
            // Wartet ein Baustein noch selbst, kommt dieses Modul danach.
            Some(p) => {
                let next = self.promise();
                let go = self.native_with("", 0, |vm, a| {
                    let u = vm.string(&a.data[1])?;
                    vm.module_body(&a.data[0], u.into())
                }, vec![f.into(), (&*url).into()]);
                self.then(p, go.into(), Val::Undef, Some(next));
                Some(next)
            }
            None => self.module_body(&f.into(), url.clone()).ok().and_then(|v| v.obj()),
        };
        if let Some(m) = self.modules.get_mut(&url) {
            m.state = 2;
            m.promise = p;
        }
        p
    }

    fn module_body(&mut self, f: &Val, url: Rc<str>) -> Res {
        let keep = self.current.replace(url);
        let r = self.call(f, &Val::Undef, &[]);
        self.current = keep;
        r
    }

    fn module_url(&self, f: &Frame) -> Option<Rc<str>> {
        self.modules.iter().find(|m| m.1.proto.source.as_ref().zip(f.p.source.as_ref()).is_some_and(|(a, b)| Rc::ptr_eq(a, b))).map(|m| m.0.clone())
    }

    // --- Rechnen -----------------------------------------------------------------------------

    fn binary(&mut self, op: Bin, a: &Val, b: &Val) -> Res {
        Ok(match op {
            Bin::Add => {
                if let (Val::Str(a), Val::Str(b)) = (a, b) {
                    return Ok(Val::Str(Text::join(a, b)));
                }
                let (a, b) = (self.to_prim(a, false)?, self.to_prim(b, false)?);
                if matches!(a, Val::Str(_)) || matches!(b, Val::Str(_)) {
                    let (a, b) = (self.to_str(&a)?, self.to_str(&b)?);
                    return Ok(Val::Str(Text::join(&a, &b)));
                }
                (self.to_num(&a)? + self.to_num(&b)?).into()
            }
            Bin::Sub => (self.to_num(a)? - self.to_num(b)?).into(),
            Bin::Mul => (self.to_num(a)? * self.to_num(b)?).into(),
            Bin::Div => (self.to_num(a)? / self.to_num(b)?).into(),
            Bin::Mod => (self.to_num(a)? % self.to_num(b)?).into(),
            Bin::Pow => {
                let (a, b) = (self.to_num(a)?, self.to_num(b)?);
                (if b.is_nan() || (a.abs() == 1.0 && b.is_infinite()) { f64::NAN } else { a.powf(b) }).into()
            }
            Bin::Shl => f64::from(self.to_i32(a)?.wrapping_shl(self.to_i32(b)? as u32)).into(),
            Bin::Shr => f64::from(self.to_i32(a)?.wrapping_shr(self.to_i32(b)? as u32)).into(),
            Bin::Ushr => f64::from((self.to_i32(a)? as u32).wrapping_shr(self.to_i32(b)? as u32)).into(),
            Bin::And => f64::from(self.to_i32(a)? & self.to_i32(b)?).into(),
            Bin::Or => f64::from(self.to_i32(a)? | self.to_i32(b)?).into(),
            Bin::Xor => f64::from(self.to_i32(a)? ^ self.to_i32(b)?).into(),
            Bin::Same => Self::same(a, b).into(),
            Bin::NotSame => (!Self::same(a, b)).into(),
            Bin::Eq => self.loose(a, b)?.into(),
            Bin::Ne => (!self.loose(a, b)?).into(),
            Bin::Lt | Bin::Gt | Bin::Le | Bin::Ge => {
                let (a, b) = (self.to_num_prim(a)?, self.to_num_prim(b)?);
                if let (Val::Str(a), Val::Str(b)) = (&a, &b) {
                    let o = if a.is_ascii() && b.is_ascii() { (***a).cmp(&***b) } else { a.wide().cmp(b.wide()) };
                    return Ok(match op { Bin::Lt => o.is_lt(), Bin::Gt => o.is_gt(), Bin::Le => o.is_le(), _ => o.is_ge() }.into());
                }
                let (a, b) = (self.to_num(&a)?, self.to_num(&b)?);
                match op { Bin::Lt => a < b, Bin::Gt => a > b, Bin::Le => a <= b, _ => a >= b }.into()
            }
            Bin::In => {
                let Val::Obj(r) = b else { return self.type_error("Cannot use 'in' operator to search for a key in a non-object") };
                let k = self.to_key(a)?;
                self.has(*r, k)?.into()
            }
            Bin::Instance => self.instance_of(a, b)?.into(),
        })
    }

    pub fn instance_of(&mut self, a: &Val, b: &Val) -> Res<bool> {
        if !matches!(b, Val::Obj(_)) {
            return self.type_error("Right-hand side of 'instanceof' is not callable");
        }
        let own = self.get(b, HAS_INSTANCE)?;
        if !own.is_nullish() {
            return self.call(&own, b, &[a.clone()]).map(|v| Self::truthy(&v));
        }
        let mut f = b.clone();
        while let Val::Obj(r) = &f {
            let Kind::Bound { f: g, .. } = &self.o(*r).kind else { break };
            f = Val::Obj(*g);
        }
        if !self.callable(&f) {
            return self.type_error("Right-hand side of 'instanceof' is not callable");
        }
        let Val::Obj(p) = self.get(&f, PROTOTYPE)? else { return Ok(false) };
        let mut r = a.obj().and_then(|r| self.parent(r));
        while let Some(x) = r {
            if x == p {
                return Ok(true);
            }
            r = self.parent(x);
        }
        Ok(false)
    }

    pub fn parent(&self, r: Ref) -> Option<Ref> {
        match self.o(r).kind {
            Kind::Proxy(t, _) => self.parent(t),
            _ => self.o(r).proto,
        }
    }

    /// Ein einzelnes Zeichen; die häufigen liegen fertig bereit.
    fn letter(&self, s: &Rc<Text>, i: usize) -> Val {
        match s.unit(i) {
            Some(u) if u < 128 => Val::Str(self.letters[u as usize].clone()),
            Some(_) => s.cut(i, i + 1).into(),
            None => Val::Undef,
        }
    }

    pub fn index(&mut self, o: &Val, k: &Val) -> Res {
        if let Val::Num(n) = k {
            let i = *n as usize;
            if i as f64 == *n {
                match o {
                    Val::Obj(r) => match &self.o(*r).kind {
                        Kind::Array(v) => {
                            if let Some(v) = v.get(i) {
                                if !matches!(v, Val::Empty) {
                                    return Ok(v.clone());
                                }
                            }
                            if self.o(*r).props.keys.is_empty() {
                                return Ok(Val::Undef);
                            }
                        }
                        Kind::Typed { .. } => return Ok(self.typed_get(*r, i).unwrap_or_default()),
                        _ => {}
                    },
                    Val::Str(s) => return Ok(self.letter(s, i)),
                    _ => {}
                }
            }
        }
        if o.is_nullish() {
            let k = if let Val::Sym(_) = k { "Symbol".into() } else { self.string(k).unwrap_or_default() };
            return self.type_error(&format!("Cannot read properties of {o:?} (reading '{k}')"));
        }
        let k = self.to_key(k)?;
        self.get(o, k)
    }

    pub fn set_index(&mut self, o: &Val, k: &Val, v: Val) -> Res<()> {
        if let (Val::Obj(r), Val::Num(n)) = (o, k) {
            let i = *n as usize;
            if i as f64 == *n {
                match self.o(*r).kind {
                    Kind::Array(_) => {
                        self.put_index(*r, i, v);
                        return Ok(());
                    }
                    Kind::Typed { .. } => {
                        let n = self.to_num(&v)?;
                        self.typed_set(*r, i, n);
                        return Ok(());
                    }
                    _ => {}
                }
            }
        }
        let k = self.to_key(k)?;
        self.set(o, k, v)
    }

    fn global(&mut self, k: PropKey) -> Res<Option<Val>> {
        if let Some(v) = self.lexicals.get(&k) {
            return Ok(Some(v.clone()));
        }
        let g = self.global;
        if let Some((Slot::Val(v), _)) = self.o(g).props.get(k) {
            return Ok(Some(v.clone()));
        }
        if self.has(g, k)? {
            return self.get_ref(g, k, &Val::Obj(g)).map(Some);
        }
        // Elemente mit `id` sind unter ihrem Namen erreichbar.
        let name = self.names.text(k);
        match self.page.dom.by_id(&name) {
            Some(n) if self.roots.contains_key("wrap") => self.wrap(n).map(Some),
            _ => Ok(None),
        }
    }

    /// Das Objekt zu einem Knoten; es bleibt immer dasselbe.
    pub fn wrap(&mut self, id: usize) -> Res {
        if let Some(r) = self.nodes.get(&id) {
            return Ok(Val::Obj(*r));
        }
        let r = self.alloc(self.protos.object, Kind::Node(id));
        self.nodes.insert(id, r);
        if let Some(f) = self.roots.get("wrap").cloned() {
            // Der passende Prototyp hängt vom Element ab.
            let p = self.call(&f, &Val::Undef, &[r.into()])?;
            if let Val::Obj(p) = p {
                self.m(r).proto = Some(p);
            }
        }
        Ok(r.into())
    }

    /// Name dessen, was gerade aufgerufen werden sollte, für verständliche Meldungen
    fn culprit(&self, f: &Frame, args: u32) -> String {
        let mut need = args as i32;
        for op in f.p.code[..f.pc.saturating_sub(1)].iter().rev().take(60) {
            match op {
                Op::MemberKeep(k) | Op::Global(k) if need <= 0 => return self.names.text(*k).to_string(),
                Op::Call(n) => need += *n as i32,
                Op::MemberKeep(_) => need -= 1,
                Op::Const(_) | Op::Int(_) | Op::Get(_) | Op::GetC(_) | Op::GetUp(_) | Op::Global(_) | Op::Closure(_) | Op::Null | Op::True | Op::False | Op::NewObject => need -= 1,
                _ => {}
            }
        }
        "Wert".into()
    }

    // --- Der Kern ----------------------------------------------------------------------------

    fn catch(f: &mut Frame, e: Val) -> bool {
        let leaving = matches!(e, Val::Sym(PropKey(u32::MAX)));
        while let Some((to, height, last)) = f.tries.pop() {
            if last || !leaving {
                f.s.truncate(height as usize);
                f.s.push(e);
                f.pc = to as usize;
                return true;
            }
        }
        false
    }

    /// Verlässt einen angehaltenen Ablauf mit `return`; nur `finally` läuft noch.
    fn finish(&mut self, f: &mut Frame, v: Val) -> Result<Exit, Val> {
        f.ret = Some(v);
        let out = if Self::catch(f, LEAVE) { self.run(f) } else { Err(LEAVE) };
        Self::left(f, out)
    }

    fn left(f: &mut Frame, out: Result<Exit, Val>) -> Result<Exit, Val> {
        match out {
            Err(Val::Sym(PropKey(u32::MAX))) => Ok(Exit::Return(f.ret.take().unwrap_or_default())),
            o => o,
        }
    }

    fn run(&mut self, f: &mut Frame) -> Res<Exit> {
        self.depth += 1;
        if self.depth > DEEP {
            self.depth -= 1;
            return self.range_error("Maximum call stack size exceeded");
        }
        self.stack.push(f.p.clone());
        let out = loop {
            match self.exec(f) {
                Err(e) if !self.dead => {
                    if !Self::catch(f, e.clone()) {
                        break Err(e);
                    }
                }
                r => break r,
            }
        };
        self.stack.pop();
        self.depth -= 1;
        out
    }

    fn tick(&mut self) -> Res<()> {
        self.ticks += 1;
        if self.ticks & 127 == 0 {
            if let Some(p) = self.probe.filter(|p| p.elapsed().as_millis() >= 2) {
                let l: Vec<String> = self.stack.iter().rev().take(14).map(|p| format!("{}@{}", p.name.as_deref().unwrap_or("?"), p.range.0)).collect();
                eprintln!("MESS {} {}", p.elapsed().as_millis(), l.join("|"));
                self.probe = Some(Instant::now());
            }
        }
        if self.ticks & 1023 == 0 && (self.heap.len() > 40_000_000 || self.limit.is_some_and(|l| Instant::now() > l)) {
            self.dead = true;
            return self.range_error("Das Skript rechnet zu lange und wurde angehalten");
        }
        Ok(())
    }

    #[allow(clippy::too_many_lines)]
    fn exec(&mut self, f: &mut Frame) -> Res<Exit> {
        macro_rules! pop {
            () => {
                f.s.pop().unwrap_or_default()
            };
        }
        macro_rules! push {
            ($v:expr) => {{
                let v = $v;
                f.s.push(v)
            }};
        }
        macro_rules! top {
            () => {{
                let n = f.s.len() - 1;
                &mut f.s[n]
            }};
        }
        let p = f.p.clone();
        let code = &p.code[..];
        loop {
            let op = code[f.pc];
            f.pc += 1;
            match op {
                Op::Nop | Op::Renew(_) => {}
                Op::Const(i) => push!(p.consts[i as usize].clone()),
                Op::Int(i) => push!(Val::Num(f64::from(i))),
                Op::Undef => push!(Val::Undef),
                Op::Null => push!(Val::Null),
                Op::True => push!(Val::Bool(true)),
                Op::False => push!(Val::Bool(false)),
                Op::Empty => push!(Val::Empty),
                Op::Dup => push!(top!().clone()),
                Op::Pop => {
                    f.s.pop();
                }
                Op::Swap => {
                    let n = f.s.len();
                    f.s.swap(n - 1, n - 2);
                }
                Op::Dup2 => {
                    let n = f.s.len();
                    push!(f.s[n - 2].clone());
                    push!(f.s[n - 1].clone());
                }
                Op::Rot3 => {
                    let n = f.s.len();
                    f.s[n - 3..].rotate_right(1);
                }
                Op::Rot4 => {
                    let n = f.s.len();
                    f.s[n - 4..].rotate_right(1);
                }
                Op::Get(i) => {
                    let v = f.s[i as usize].clone();
                    if matches!(v, Val::Empty) {
                        return self.error_ref("Cannot access variable before initialization");
                    }
                    push!(v);
                }
                Op::Set(i) => {
                    if matches!(f.s[i as usize], Val::Empty) {
                        return self.error_ref("Cannot access variable before initialization");
                    }
                    f.s[i as usize] = pop!();
                }
                Op::Init(i) => f.s[i as usize] = pop!(),
                Op::GetC(i) => {
                    let Val::Cell(c) = &f.s[i as usize] else { unreachable!("Zelle") };
                    let v = c.borrow().clone();
                    if matches!(v, Val::Empty) {
                        return self.error_ref("Cannot access variable before initialization");
                    }
                    push!(v);
                }
                Op::SetC(i) => {
                    let v = pop!();
                    let Val::Cell(c) = &f.s[i as usize] else { unreachable!("Zelle") };
                    if matches!(*c.borrow(), Val::Empty) {
                        return self.error_ref("Cannot access variable before initialization");
                    }
                    *c.borrow_mut() = v;
                }
                Op::InitC(i) => {
                    let v = pop!();
                    let Val::Cell(c) = &f.s[i as usize] else { unreachable!("Zelle") };
                    *c.borrow_mut() = v;
                }
                Op::GetUp(i) => {
                    let v = f.ups[i as usize].borrow().clone();
                    if matches!(v, Val::Empty) {
                        return self.error_ref("Cannot access variable before initialization");
                    }
                    push!(v);
                }
                Op::SetUp(i) => {
                    let v = pop!();
                    if matches!(*f.ups[i as usize].borrow(), Val::Empty) {
                        return self.error_ref("Cannot access variable before initialization");
                    }
                    *f.ups[i as usize].borrow_mut() = v;
                }
                Op::InitUp(i) => {
                    let v = pop!();
                    *f.ups[i as usize].borrow_mut() = v;
                }
                Op::Fresh(i) => f.s[i as usize] = Val::Empty,
                Op::FreshC(i) => f.s[i as usize] = Val::Cell(Rc::new(RefCell::new(Val::Empty))),
                Op::RenewC(i) => {
                    if let Val::Cell(c) = &f.s[i as usize] {
                        let v = c.borrow().clone();
                        f.s[i as usize] = Val::Cell(Rc::new(RefCell::new(v)));
                    }
                }
                Op::Global(k) => match self.global(k)? {
                    Some(v) => push!(v),
                    None => {
                        let n = self.names.text(k);
                        return self.error_ref(&format!("{n} is not defined"));
                    }
                },
                Op::TypeofGlobal(k) => {
                    let v = self.global(k)?.unwrap_or_default();
                    push!(self.type_of(&v).into());
                }
                Op::SetGlobal(k, strict) => {
                    let v = pop!();
                    if let Some(x) = self.lexicals.get_mut(&k) {
                        *x = v;
                    } else {
                        let g = self.global;
                        if strict && !self.has(g, k)? {
                            let n = self.names.text(k);
                            return self.error_ref(&format!("{n} is not defined"));
                        }
                        self.set_ref(g, k, v, &Val::Obj(g))?;
                    }
                }
                Op::InitGlobal(k) => {
                    let v = pop!();
                    self.lexicals.insert(k, v);
                }
                Op::DefGlobal(k) => {
                    let v = pop!();
                    let g = self.global;
                    self.put(g, k, v);
                }
                Op::VarGlobal(k) => {
                    let g = self.global;
                    if !self.has(g, k)? {
                        self.put(g, k, Val::Undef);
                    }
                }
                Op::Member(k) => {
                    let o = pop!();
                    push!(self.get(&o, k)?);
                }
                Op::MemberKeep(k) => {
                    let n = f.s.len() - 1;
                    push!(self.get(&f.s[n], k)?);
                }
                Op::SetMember(k) => {
                    let v = pop!();
                    let o = pop!();
                    self.set(&o, k, v.clone())?;
                    push!(v);
                }
                Op::DelMember(k) => {
                    let o = pop!();
                    push!(self.delete(&o, k)?.into());
                }
                Op::Index => {
                    let k = pop!();
                    let o = pop!();
                    push!(self.index(&o, &k)?);
                }
                Op::IndexKeep => {
                    let k = pop!();
                    let n = f.s.len() - 1;
                    push!(self.index(&f.s[n], &k)?);
                }
                Op::SetIndex => {
                    let v = pop!();
                    let k = pop!();
                    let o = pop!();
                    self.set_index(&o, &k, v.clone())?;
                    push!(v);
                }
                Op::DelIndex => {
                    let k = pop!();
                    let o = pop!();
                    let k = self.to_key(&k)?;
                    push!(self.delete(&o, k)?.into());
                }
                Op::HasPrivate(k) => {
                    let o = pop!();
                    push!(match o {
                        Val::Obj(r) => self.has(r, k)?,
                        _ => false,
                    }.into());
                }
                Op::SuperGet => {
                    let k = pop!();
                    let (home, this) = (pop!(), pop!());
                    let k = self.to_key(&k)?;
                    let up = home.obj().and_then(|h| self.parent(h));
                    push!(match up {
                        Some(u) => self.get_ref(u, k, &this)?,
                        None => Val::Undef,
                    });
                }
                Op::SuperSet => {
                    let v = pop!();
                    let k = pop!();
                    let (home, this) = (pop!(), pop!());
                    let k = self.to_key(&k)?;
                    if let Some(u) = home.obj().and_then(|h| self.parent(h)) {
                        self.set_ref(u, k, v.clone(), &this)?;
                    }
                    push!(v);
                }
                Op::Call(n) => {
                    let base = f.s.len() - n as usize;
                    if !matches!(f.s[base - 1], Val::Obj(_)) {
                        let (v, name) = (format!("{:?}", f.s[base - 1]), self.culprit(f, n));
                        return self.type_error(&format!("{name} is not a function ({v})"));
                    }
                    let v = self.call(&f.s[base - 1], &f.s[base - 2], &f.s[base..])?;
                    f.s.truncate(base - 2);
                    push!(v);
                }
                Op::CallArr => {
                    let list = pop!();
                    let list = self.list(&list)?;
                    let g = pop!();
                    let this = pop!();
                    push!(self.call(&g, &this, &list)?);
                }
                Op::New(n) => {
                    let base = f.s.len() - n as usize;
                    let v = self.construct(&f.s[base - 1], &f.s[base..], None)?;
                    f.s.truncate(base - 1);
                    push!(v);
                }
                Op::NewArr => {
                    let list = pop!();
                    let list = self.list(&list)?;
                    let g = pop!();
                    push!(self.construct(&g, &list, None)?);
                }
                Op::SuperCall => {
                    let list = pop!();
                    let list = self.list(&list)?;
                    let (me, target) = (pop!(), pop!());
                    let Val::Obj(me) = me else { return self.type_error("super") };
                    let up = self.parent(me).map_or(Val::Undef, Val::Obj);
                    let this = self.construct(&up, &list, target.obj())?;
                    self.run_fields(me, &this)?;
                    push!(this);
                }
                Op::Bin(b) => {
                    let y = pop!();
                    let x = pop!();
                    push!(if let (Val::Num(x), Val::Num(y)) = (&x, &y) { numbers(b, *x, *y) } else { self.binary(b, &x, &y)? });
                }
                Op::GetBin(i, b) => {
                    let n = f.s.len() - 1;
                    let v = match (&f.s[n], &f.s[i as usize]) {
                        (Val::Num(x), Val::Num(y)) => numbers(b, *x, *y),
                        (_, Val::Empty) => return self.error_ref("Cannot access variable before initialization"),
                        (x, y) => self.binary(b, x, y)?,
                    };
                    f.s[n] = v;
                }
                Op::IntBin(i, b) => {
                    let n = f.s.len() - 1;
                    let v = if let Val::Num(x) = &f.s[n] { numbers(b, *x, f64::from(i)) } else { self.binary(b, &f.s[n], &Val::Num(f64::from(i)))? };
                    f.s[n] = v;
                }
                Op::GetJump(i, b, t) => {
                    let x = pop!();
                    let yes = match (&x, &f.s[i as usize]) {
                        (Val::Num(x), Val::Num(y)) => Self::truthy(&numbers(b, *x, *y)),
                        (_, Val::Empty) => return self.error_ref("Cannot access variable before initialization"),
                        (x, y) => Self::truthy(&self.binary(b, x, y)?),
                    };
                    if !yes {
                        f.pc = t as usize;
                    }
                }
                Op::IntJump(i, b, t) => {
                    let x = pop!();
                    let i = f64::from(i);
                    let yes = if let Val::Num(x) = &x { Self::truthy(&numbers(b, *x, i)) } else { Self::truthy(&self.binary(b, &x, &Val::Num(i))?) };
                    if !yes {
                        f.pc = t as usize;
                    }
                }
                Op::IncSlot(i, by) => {
                    let v = match &mut f.s[i as usize] {
                        Val::Num(n) => {
                            *n += f64::from(by);
                            continue;
                        }
                        Val::Empty => return self.error_ref("Cannot access variable before initialization"),
                        v => v.clone(),
                    };
                    f.s[i as usize] = Val::Num(self.to_num(&v)? + f64::from(by));
                }
                Op::GetMember(i, k) => {
                    if matches!(f.s[i as usize], Val::Empty) {
                        return self.error_ref("Cannot access variable before initialization");
                    }
                    let v = self.get(&f.s[i as usize], k)?;
                    push!(v);
                }
                Op::Not => {
                    let v = pop!();
                    push!(Val::Bool(!Self::truthy(&v)));
                }
                Op::Neg => {
                    let v = pop!();
                    push!(Val::Num(-self.to_num(&v)?));
                }
                Op::Plus => {
                    if !matches!(top!(), Val::Num(_)) {
                        let v = pop!();
                        push!(Val::Num(self.to_num(&v)?));
                    }
                }
                Op::Inc(n) => {
                    let v = pop!();
                    push!(Val::Num(self.to_num(&v)? + f64::from(n)));
                }
                Op::BitNot => {
                    let v = pop!();
                    push!(Val::Num(f64::from(!self.to_i32(&v)?)));
                }
                Op::Typeof => {
                    let v = pop!();
                    push!(self.type_of(&v).into());
                }
                Op::ToKey => {
                    if !matches!(top!(), Val::Num(_) | Val::Str(_) | Val::Sym(_)) {
                        let v = pop!();
                        let k = self.to_key(&v)?;
                        push!(self.key_val(k));
                    }
                }
                Op::Jump(t) => f.pc = t as usize,
                Op::Loop(t) => {
                    f.pc = t as usize;
                    self.tick()?;
                }
                Op::JumpTrue(t) => {
                    if Self::truthy(&pop!()) {
                        f.pc = t as usize;
                    }
                }
                Op::JumpFalse(t) => {
                    if !Self::truthy(&pop!()) {
                        f.pc = t as usize;
                    }
                }
                Op::AndKeep(t) => {
                    if Self::truthy(top!()) { f.s.pop(); } else { f.pc = t as usize }
                }
                Op::OrKeep(t) => {
                    if Self::truthy(top!()) { f.pc = t as usize } else { f.s.pop(); }
                }
                Op::NullKeep(t) => {
                    if top!().is_nullish() { f.s.pop(); } else { f.pc = t as usize }
                }
                Op::Chain(t) => {
                    if top!().is_nullish() {
                        *top!() = Val::Undef;
                        f.pc = t as usize;
                    }
                }
                Op::Chain2(t) => {
                    if top!().is_nullish() {
                        f.s.pop();
                        *top!() = Val::Undef;
                        f.pc = t as usize;
                    }
                }
                Op::JumpDef(t) => {
                    if matches!(top!(), Val::Undef) { f.s.pop(); } else { f.pc = t as usize }
                }
                Op::Closure(i) => {
                    let proto = p.protos[i as usize].clone();
                    let ups: Rc<[Cell]> = proto.ups.iter().map(|(local, i)| match (local, f.s.get(*i as usize)) {
                        (true, Some(Val::Cell(c))) => c.clone(),
                        _ => f.ups[*i as usize].clone(),
                    }).collect();
                    let kin = self.fn_proto(&proto);
                    push!(Val::Obj(self.alloc(kin, Kind::Func(Box::new(Closure { proto, ups, home: None, fields: None })))));
                }
                Op::NewArray(_) => push!(self.array(Vec::new())),
                Op::Push => {
                    let v = pop!();
                    if let Val::Obj(r) = top!() {
                        if let Kind::Array(l) = &mut self.heap[r.0 as usize].kind {
                            l.push(v);
                        }
                    }
                }
                Op::SpreadPush => {
                    let v = pop!();
                    let more = self.list(&v)?;
                    if let Val::Obj(r) = top!() {
                        if let Kind::Array(l) = &mut self.heap[r.0 as usize].kind {
                            l.extend(more);
                        }
                    }
                }
                Op::NewObject => push!(Val::Obj(self.object())),
                Op::Def(k) => {
                    let v = pop!();
                    if let Val::Obj(r) = *top!() {
                        if k == PROTO {
                            if matches!(v, Val::Obj(_) | Val::Null) {
                                self.m(r).proto = v.obj();
                            }
                        } else {
                            self.put(r, k, v);
                        }
                    }
                }
                Op::DefIndex => {
                    let v = pop!();
                    let k = pop!();
                    let k = self.to_key(&k)?;
                    if let Val::Obj(r) = *top!() {
                        self.put(r, k, v);
                    }
                }
                Op::DefMethod => {
                    let v = pop!();
                    let k = pop!();
                    let k = self.to_key(&k)?;
                    if let (Val::Obj(r), Val::Obj(m)) = (top!().clone(), &v) {
                        if let Kind::Func(c) = &mut self.m(*m).kind {
                            c.home = Some(r);
                        }
                        self.put_hidden(r, k, v);
                    }
                }
                Op::DefAcc(set, visible) => {
                    let v = pop!();
                    let k = pop!();
                    let k = self.to_key(&k)?;
                    if let (Val::Obj(r), Val::Obj(m)) = (top!().clone(), v) {
                        if let Kind::Func(c) = &mut self.m(m).kind {
                            c.home = Some(r);
                        }
                        let (mut g, mut s) = match self.o(r).props.get(k) {
                            Some((Slot::Acc(g, s), _)) => (*g, *s),
                            _ => (None, None),
                        };
                        if set { s = Some(m) } else { g = Some(m) }
                        self.m(r).props.put(k, Slot::Acc(g, s), if visible { ENUM | CONFIG } else { CONFIG });
                    }
                }
                Op::CopyProps => {
                    let v = pop!();
                    if let Val::Obj(r) = *top!() {
                        self.copy_props(r, &v, &[])?;
                    }
                }
                Op::RestObj(n) => {
                    let base = f.s.len() - n as usize;
                    let skip: Vec<PropKey> = f.s.split_off(base).iter().map(|k| self.to_key(k)).collect::<Res<_>>()?;
                    let v = pop!();
                    let r = self.object();
                    self.copy_props(r, &v, &skip)?;
                    push!(r.into());
                }
                Op::CheckObj => {
                    if top!().is_nullish() {
                        let t = format!("Cannot destructure '{:?}' as it is undefined or null.", top!());
                        return self.type_error(&t);
                    }
                }
                Op::Class(derived) => {
                    let ctor = pop!();
                    let parent = pop!();
                    let Val::Obj(c) = ctor else { return self.type_error("class") };
                    let mut up = self.protos.object;
                    if derived {
                        match &parent {
                            Val::Null => up = None,
                            Val::Obj(p) if self.callable(&parent) => {
                                up = self.get(&parent, PROTOTYPE)?.obj();
                                self.m(c).proto = Some(*p);
                            }
                            _ => {
                                let t = format!("Class extends value {parent:?} is not a constructor or null");
                                return self.type_error(&t);
                            }
                        }
                    }
                    let proto = self.alloc(up, Kind::Plain);
                    self.put_hidden(proto, CONSTRUCTOR, ctor.clone());
                    self.m(c).props.put(PROTOTYPE, Slot::Val(proto.into()), 0);
                    if let Kind::Func(k) = &mut self.m(c).kind {
                        k.home = Some(proto);
                    }
                    push!(ctor);
                    push!(proto.into());
                }
                Op::SetHome => {
                    let n = f.s.len();
                    if let (Val::Obj(h), Val::Obj(m)) = (&f.s[n - 2], &f.s[n - 1]) {
                        if let Kind::Func(c) = &mut self.heap[m.0 as usize].kind {
                            c.home = Some(*h);
                        }
                    }
                }
                Op::SetFields => {
                    let i = pop!();
                    if let Val::Obj(c) = *top!() {
                        if let Kind::Func(c) = &mut self.m(c).kind {
                            c.fields = i.obj();
                        }
                    }
                }
                Op::IterOpen(s) => {
                    let v = pop!();
                    f.s[s as usize] = self.open(&v)?.into();
                }
                Op::AIterOpen(s) => {
                    let v = pop!();
                    let g = self.get(&v, ASYNC_ITERATOR)?;
                    f.s[s as usize] = if g.is_nullish() {
                        self.open(&v)?.into()
                    } else {
                        let i = self.call(&g, &v, &[])?;
                        let next = self.get(&i, NEXT)?;
                        let Val::Obj(i) = i else { return self.type_error("iterator is not an object") };
                        self.iter(Source::Obj(i, next)).into()
                    };
                }
                Op::KeysOpen(s) => {
                    let v = pop!();
                    let mut names: Vec<Val> = Vec::new();
                    if let Some(mut r) = self.proto_of(&v) {
                        let mut seen = std::collections::HashSet::new();
                        if let Val::Str(t) = &v {
                            names.extend((0..t.len16()).map(|i| Val::from(i.to_string())));
                        }
                        loop {
                            for k in self.keys(r, false, false)? {
                                if seen.insert(k) {
                                    names.push(self.key_val(k));
                                }
                            }
                            match self.parent(r) {
                                Some(p) => r = p,
                                None => break,
                            }
                        }
                    }
                    f.s[s as usize] = self.iter(Source::Vals(names.into_iter())).into();
                }
                Op::IterNext(s, t) => {
                    let Val::Obj(it) = f.s[s as usize] else { unreachable!("Lauf") };
                    match self.step(it)? {
                        Some(v) => push!(v),
                        None => f.pc = t as usize,
                    }
                }
                Op::IterNextU(s) => {
                    let Val::Obj(it) = f.s[s as usize] else { unreachable!("Lauf") };
                    push!(self.step(it)?.unwrap_or_default());
                }
                Op::IterRest(s) => {
                    let Val::Obj(it) = f.s[s as usize] else { unreachable!("Lauf") };
                    let mut l = Vec::new();
                    while let Some(v) = self.step(it)? {
                        l.push(v);
                    }
                    push!(self.array(l));
                }
                Op::IterClose(s) => {
                    if let Val::Obj(it) = f.s[s as usize] {
                        self.close(it)?;
                    }
                }
                Op::IterValue(s) => {
                    let v = match f.s[s as usize] {
                        Val::Obj(it) => if let Kind::Iter(_, v) = &self.o(it).kind { v.clone() } else { Val::Undef },
                        _ => Val::Undef,
                    };
                    push!(v);
                }
                Op::AIterNext(s) => {
                    let Val::Obj(it) = f.s[s as usize] else { unreachable!("Lauf") };
                    let direct = match &self.o(it).kind {
                        Kind::Iter(src, _) => if let Source::Obj(r, next) = &**src { Some((Val::Obj(*r), next.clone())) } else { None },
                        _ => None,
                    };
                    match direct {
                        Some((o, next)) => push!(self.call(&next, &o, &[])?),
                        None => {
                            // Gewöhnliche Listen: jeder Eintrag darf selbst ein Promise sein.
                            let v = self.step(it)?;
                            let done = v.is_none();
                            let v = v.unwrap_or_default();
                            let p = self.promise_of(&v)?;
                            let child = self.promise();
                            let wrap = self.native_with("", 1, |vm, a| Ok(vm.result(a[0].clone(), Vm::truthy(&a.data[0]))), vec![done.into()]);
                            self.then(p, wrap.into(), Val::Undef, Some(child));
                            push!(child.into());
                        }
                    }
                }
                Op::IterResult(t) => {
                    let r = pop!();
                    let done = self.get(&r, DONE)?;
                    if Self::truthy(&done) {
                        f.pc = t as usize;
                    } else {
                        push!(self.get(&r, VALUE)?);
                    }
                }
                Op::Throw => return Err(pop!()),
                Op::ThrowConst(k) => {
                    let _ = k;
                    return self.type_error("Assignment to constant variable.");
                }
                Op::Try(t) => f.tries.push((t, f.s.len() as u32, false)),
                Op::TryLast(t) => f.tries.push((t, f.s.len() as u32, true)),
                Op::EndTry => {
                    f.tries.pop();
                }
                Op::Yield => return Ok(Exit::Yield(pop!())),
                Op::Await => return Ok(Exit::Await(pop!())),
                Op::Return => return Ok(Exit::Return(pop!())),
                Op::Regex(i) => {
                    let (Val::Str(a), Val::Str(b)) = (&p.consts[i as usize], &p.consts[i as usize + 1]) else { unreachable!("Muster") };
                    push!(self.regex(a, b)?);
                }
                Op::Text(n) => {
                    let base = f.s.len() - n as usize;
                    let mut out = String::new();
                    for i in base..f.s.len() {
                        match &f.s[i] {
                            Val::Str(s) => out.push_str(s),
                            v => out.push_str(&self.to_str(&v.clone())?),
                        }
                    }
                    f.s.truncate(base);
                    push!(out.into());
                }
                Op::TplObj(i) => {
                    let key = (Rc::as_ptr(&p) as usize, i);
                    if let Some((_, r)) = self.templates.get(&key) {
                        push!((*r).into());
                        continue;
                    }
                    let Val::Num(n) = p.consts[i as usize] else { unreachable!("Vorlage") };
                    let part = |o: usize| (0..n as usize).map(|j| p.consts[i as usize + 1 + j * 2 + o].clone()).collect::<Vec<_>>();
                    let (a, b) = (self.array(part(0)), self.array(part(1)));
                    let Val::Obj(r) = a else { unreachable!("Vorlage") };
                    self.put_hidden(r, RAW, b);
                    self.templates.insert(key, (p.clone(), r));
                    push!(r.into());
                }
                Op::ImportCall => {
                    let v = pop!();
                    let from = self.module_url(f);
                    let base = from.map_or(Val::Undef, |u| (&*u).into());
                    let load = self.roots.get("import").cloned().unwrap_or_default();
                    push!(self.call(&load, &Val::Undef, &[v, base])?);
                }
                Op::ImportMeta => {
                    let r = self.object();
                    let u = self.module_url(f).map_or(Val::Undef, |u| (&*u).into());
                    self.put(r, URL, u);
                    push!(r.into());
                }
                Op::ModuleNs(i) => {
                    let url = self.module_url(f);
                    let ns = url.and_then(|u| self.modules.get(&u)?.deps.get(i as usize).cloned()).and_then(|d| self.modules.get(&d)).map(|m| m.ns);
                    match ns {
                        Some(n) => push!(n.into()),
                        None => {
                            let n = p.imports[i as usize].clone();
                            return self.type_error(&format!("Failed to load module '{n}'"));
                        }
                    }
                }
                Op::Export(s, k) => {
                    let ns = self.module_url(f).and_then(|u| self.modules.get(&u)).map(|m| m.ns);
                    if let (Some(ns), Val::Cell(c)) = (ns, &f.s[s as usize]) {
                        let c = c.clone();
                        self.m(ns).props.put(k, Slot::Cell(c), WRITE | ENUM);
                    }
                }
                Op::ExportVia(k) => {
                    let name = pop!();
                    let from = pop!();
                    if let Some(ns) = self.module_url(f).and_then(|u| self.modules.get(&u)).map(|m| m.ns) {
                        self.link(ns, k, from, name);
                    }
                }
                Op::ExportAll => {
                    let from = pop!();
                    let ns = self.module_url(f).and_then(|u| self.modules.get(&u)).map(|m| m.ns);
                    if let (Some(ns), Val::Obj(r)) = (ns, &from) {
                        for k in self.keys(*r, false, false)? {
                            if k != DEFAULT && self.o(ns).props.get(k).is_none() {
                                let n = self.key_val(k);
                                self.link(ns, k, from.clone(), n);
                            }
                        }
                    }
                }
            }
        }
    }

    /// Reicht einen Namen aus einem anderen Modul weiter.
    fn link(&mut self, ns: Ref, k: PropKey, from: Val, name: Val) {
        let slot = if name.is_nullish() {
            Slot::Val(from)
        } else {
            Slot::Acc(Some(self.native_with("", 0, |vm, a| vm.index(&a.data[0], &a.data[1]), vec![from, name])), None)
        };
        self.m(ns).props.put(k, slot, WRITE | ENUM);
    }

    pub fn copy_props(&mut self, to: Ref, from: &Val, skip: &[PropKey]) -> Res<()> {
        let from = match from {
            Val::Obj(_) => from.clone(),
            Val::Str(s) => Val::Obj(self.alloc(self.protos.string, Kind::Boxed(Val::Str(s.clone())))),
            _ => return Ok(()),
        };
        let Val::Obj(r) = from else { return Ok(()) };
        for k in self.keys(r, false, true)? {
            if !skip.contains(&k) {
                let v = self.get(&from, k)?;
                self.put(to, k, v);
            }
        }
        Ok(())
    }

    pub fn regex(&mut self, body: &Rc<Text>, flags: &str) -> Res {
        match Regex::new(body, flags) {
            Ok(r) => {
                let o = self.alloc(self.protos.regex, Kind::Regex(Rc::new(r), body.clone(), flags.into()));
                self.m(o).props.put(LAST_INDEX, Slot::Val(Val::Num(0.0)), WRITE);
                Ok(o.into())
            }
            Err(e) => Err(self.error("SyntaxError", &format!("Invalid regular expression: /{}/: {e}", &***body))),
        }
    }
}
