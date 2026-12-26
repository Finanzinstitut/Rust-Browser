//! Übersetzt den Syntaxbaum in Befehle für die Maschine.
//!
//! Jede Variable bekommt einen festen Platz. Fängt eine innere Funktion eine Variable ein, werden
//! alle Befehle dafür am Ende auf eine gemeinsame Zelle umgestellt.

use super::ast::{self, *};
use super::parse::bound;
use super::{Names, PropKey, Val};
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    Nop, Const(u32), Int(i32), Undef, Null, True, False, Empty,
    Dup, Pop, Swap, Dup2, Rot3, Rot4,
    Get(u32), Set(u32), Init(u32), GetC(u32), SetC(u32), InitC(u32), GetUp(u32), SetUp(u32), InitUp(u32),
    Fresh(u32), FreshC(u32), Renew(u32), RenewC(u32),
    Global(PropKey), SetGlobal(PropKey, bool), TypeofGlobal(PropKey), InitGlobal(PropKey), VarGlobal(PropKey), DefGlobal(PropKey),
    Member(PropKey), MemberKeep(PropKey), SetMember(PropKey), DelMember(PropKey), Index, IndexKeep, SetIndex, DelIndex,
    HasPrivate(PropKey), SuperGet, SuperSet,
    Call(u32), CallArr, New(u32), NewArr, SuperCall,
    Bin(Bin), Not, Neg, Plus, BitNot, Typeof, Inc(i32), ToKey,
    Jump(u32), Loop(u32), JumpTrue(u32), JumpFalse(u32), AndKeep(u32), OrKeep(u32), NullKeep(u32), Chain(u32), Chain2(u32), JumpDef(u32),
    Closure(u32), NewArray(u32), Push, SpreadPush, NewObject, Def(PropKey), DefIndex, DefAcc(bool, bool), CopyProps, RestObj(u32), CheckObj,
    Class(bool), DefMethod, SetHome, SetFields,
    IterOpen(u32), AIterOpen(u32), KeysOpen(u32), IterNext(u32, u32), IterNextU(u32), IterRest(u32), IterClose(u32), AIterNext(u32), IterResult(u32), IterValue(u32),
    Throw, ThrowConst(PropKey), Try(u32), TryLast(u32), EndTry, Yield, Await, Return,
    /// Häufige Folgen in einem Schritt
    GetBin(u32, Bin), IntBin(i32, Bin), GetJump(u32, Bin, u32), IntJump(i32, Bin, u32), IncSlot(u32, i32), GetMember(u32, PropKey),
    Regex(u32), Text(u32), TplObj(u32), ImportCall, ImportMeta, ModuleNs(u32), Export(u32, PropKey), ExportVia(PropKey), ExportAll,
}

impl Op {
    fn target(&mut self) -> Option<&mut u32> {
        match self {
            Op::Jump(t) | Op::Loop(t) | Op::JumpTrue(t) | Op::JumpFalse(t) | Op::AndKeep(t) | Op::OrKeep(t) | Op::NullKeep(t) | Op::Chain(t) | Op::Chain2(t) | Op::JumpDef(t) | Op::Try(t) | Op::TryLast(t) | Op::IterNext(_, t) | Op::IterResult(t) | Op::GetJump(_, _, t) | Op::IntJump(_, _, t) => Some(t),
            _ => None,
        }
    }
}

/// Fasst häufige Folgen zusammen, sofern niemand mitten hinein springt.
fn fuse(code: &mut Vec<Op>) {
    let mut aim = vec![false; code.len() + 1];
    code.iter_mut().filter_map(Op::target).for_each(|t| aim[*t as usize] = true);
    let mut out: Vec<Op> = Vec::with_capacity(code.len());
    let mut moved = Vec::with_capacity(code.len() + 1);
    // Ab hier darf nichts mehr mit Früherem verschmelzen.
    let mut wall = 0;
    for (i, op) in code.iter().enumerate() {
        if aim[i] {
            wall = out.len();
        }
        moved.push(out.len() as u32);
        let n = out.len();
        let last = |k: usize| if n >= wall + k { Some(out[n - k]) } else { None };
        let (cut, new) = match (*op, last(1)) {
            (Op::Nop, _) => continue,
            (Op::Bin(b), Some(Op::Get(s))) => (1, Op::GetBin(s, b)),
            (Op::Bin(b), Some(Op::Int(s))) => (1, Op::IntBin(s, b)),
            (Op::JumpFalse(t), Some(Op::GetBin(s, b))) => (1, Op::GetJump(s, b, t)),
            (Op::JumpFalse(t), Some(Op::IntBin(s, b))) => (1, Op::IntJump(s, b, t)),
            (Op::Member(k), Some(Op::Get(s))) => (1, Op::GetMember(s, k)),
            (Op::Set(s), Some(Op::Inc(by))) if matches!(last(2), Some(Op::Get(x)) if x == s) => (2, Op::IncSlot(s, by)),
            (o, _) => (0, o),
        };
        out.truncate(n - cut);
        out.push(new);
    }
    moved.push(out.len() as u32);
    out.iter_mut().filter_map(Op::target).for_each(|t| *t = moved[*t as usize]);
    *code = out;
}

#[derive(Debug, Default)]
pub struct Proto {
    pub code: Vec<Op>,
    pub consts: Vec<Val>,
    pub protos: Vec<Rc<Proto>>,
    pub name: Option<Name>,
    pub slots: u32,
    pub params: u32,
    pub length: u32,
    /// Eingefangene Variablen: aus den Plätzen (`true`) oder Zellen der äußeren Funktion.
    pub ups: Vec<(bool, u32)>,
    pub captured: Vec<u32>,
    pub this: Option<u32>,
    pub args: Option<u32>,
    pub target: Option<u32>,
    pub home: Option<u32>,
    pub me: Option<u32>,
    pub rest: Option<u32>,
    pub role: Option<Role>,
    pub is_async: bool,
    pub is_gen: bool,
    pub strict: bool,
    pub source: Option<Rc<str>>,
    pub range: (usize, usize),
    /// Zeile und Spalte des Anfangs, sobald jemand danach gefragt hat
    pub line: std::cell::Cell<(u32, u32)>,
    /// Bei Modulen: was sie laden
    pub imports: Vec<Name>,
}

#[derive(Clone, Copy)]
struct Var {
    slot: u32,
    fixed: bool,
    import: Option<PropKey>,
}

enum Flow<'a> {
    Loop { labels: Vec<Name>, breaks: Vec<usize>, conts: Vec<usize>, real: bool },
    Iter(u32),
    Try,
    Finally(&'a [Stmt]),
}

#[derive(Default)]
struct Fun<'a> {
    p: Proto,
    captured: Vec<bool>,
    up_names: HashMap<Name, (u32, bool, Option<PropKey>)>,
    scopes: Vec<HashMap<Name, Var>>,
    flow: Vec<Flow<'a>>,
    labels: Vec<Name>,
    global: bool,
}

enum Found {
    Local(Var),
    Up(u32, bool, Option<PropKey>),
    Global,
}

pub struct Compiler<'a, 'n> {
    names: &'n mut Names,
    funs: Vec<Fun<'a>>,
    privates: Vec<(u32, Vec<Name>)>,
    source: Rc<str>,
    count: u32,
    /// Offene `with`-Blöcke, von außen nach innen
    withs: Vec<Name>,
    hint: Option<Name>,
    module: bool,
}

type Res<T> = Result<T, String>;

pub fn script(p: &super::parse::Program, source: Rc<str>, names: &mut Names, module: bool) -> Res<Rc<Proto>> {
    let mut c = Compiler { names, funs: Vec::new(), privates: Vec::new(), source: source.clone(), count: 0, withs: Vec::new(), hint: None, module };
    let mut top = Fun { global: !module, scopes: vec![HashMap::new()], ..Fun::default() };
    top.p.is_async = module;
    top.p.strict = p.strict;
    top.p.source = Some(source);
    c.funs.push(top);
    c.body(&p.body, true)?;
    c.finish()
}

/// Eine einzelne Funktion, für `new Function`.
pub fn function(f: &Func, source: Rc<str>, names: &mut Names) -> Res<Rc<Proto>> {
    let mut c = Compiler { names, funs: vec![Fun { global: true, scopes: vec![HashMap::new()], ..Fun::default() }], privates: Vec::new(), source, count: 0, withs: Vec::new(), hint: None, module: false };
    c.func(f, None)?;
    c.funs[0].p.protos.pop().ok_or_else(|| "Function".into())
}

impl<'a> Compiler<'a, '_> {
    fn f(&mut self) -> &mut Fun<'a> {
        self.funs.last_mut().expect("Funktion")
    }

    fn emit(&mut self, op: Op) -> usize {
        let code = &mut self.f().p.code;
        code.push(op);
        code.len() - 1
    }

    fn here(&mut self) -> u32 {
        self.f().p.code.len() as u32
    }

    /// Trägt bei einem Sprung das jetzige Ziel nach.
    fn land(&mut self, at: usize) {
        let to = self.here();
        let op = &mut self.f().p.code[at];
        *op = match *op {
            Op::Jump(_) => Op::Jump(to),
            Op::JumpTrue(_) => Op::JumpTrue(to),
            Op::JumpFalse(_) => Op::JumpFalse(to),
            Op::AndKeep(_) => Op::AndKeep(to),
            Op::OrKeep(_) => Op::OrKeep(to),
            Op::NullKeep(_) => Op::NullKeep(to),
            Op::Chain(_) => Op::Chain(to),
            Op::Chain2(_) => Op::Chain2(to),
            Op::JumpDef(_) => Op::JumpDef(to),
            Op::Try(_) => Op::Try(to),
            Op::TryLast(_) => Op::TryLast(to),
            Op::IterNext(s, _) => Op::IterNext(s, to),
            Op::IterResult(_) => Op::IterResult(to),
            o => o,
        };
    }

    fn slot(&mut self) -> u32 {
        let f = self.f();
        f.captured.push(false);
        f.p.slots += 1;
        f.p.slots - 1
    }

    fn constant(&mut self, v: Val) -> u32 {
        let c = &mut self.f().p.consts;
        c.push(v);
        c.len() as u32 - 1
    }

    fn string(&mut self, s: &Name) {
        let v = Val::str(s);
        let c = self.constant(v);
        self.emit(Op::Const(c));
    }

    fn number(&mut self, n: f64) {
        if n.fract() == 0.0 && n.abs() < 2e9 && !(n == 0.0 && n.is_sign_negative()) {
            self.emit(Op::Int(n as i32));
        } else {
            let c = self.constant(Val::Num(n));
            self.emit(Op::Const(c));
        }
    }

    fn key(&mut self, n: &str) -> PropKey {
        self.names.key(n)
    }

    fn private(&mut self, n: &Name) -> Res<PropKey> {
        let id = self.privates.iter().rev().find(|p| p.1.contains(n)).map(|p| p.0).ok_or_else(|| format!("{n} ist hier unbekannt"))?;
        Ok(self.names.private(&format!("{n}@{id}")))
    }

    fn finish(&mut self) -> Res<Rc<Proto>> {
        let Fun { mut p, captured, .. } = self.funs.pop().ok_or("leer")?;
        for op in &mut p.code {
            *op = match *op {
                Op::Get(s) if captured[s as usize] => Op::GetC(s),
                Op::Set(s) if captured[s as usize] => Op::SetC(s),
                Op::Init(s) if captured[s as usize] => Op::InitC(s),
                Op::Fresh(s) if captured[s as usize] => Op::FreshC(s),
                Op::Renew(s) => if captured[s as usize] { Op::RenewC(s) } else { Op::Nop },
                o => o,
            };
        }
        fuse(&mut p.code);
        p.captured = captured.iter().enumerate().filter(|c| *c.1).map(|c| c.0 as u32).collect();
        Ok(Rc::new(p))
    }

    // --- Variablen ---------------------------------------------------------------------------

    fn declare(&mut self, name: &Name, fixed: bool) -> Var {
        let f = self.f();
        if let Some(v) = f.scopes.last().and_then(|s| s.get(name)) {
            return *v;
        }
        let v = Var { slot: self.slot(), fixed, import: None };
        self.f().scopes.last_mut().expect("Bereich").insert(name.clone(), v);
        v
    }

    fn resolve(&mut self, level: usize, name: &Name) -> Found {
        let f = &mut self.funs[level];
        if let Some(v) = f.scopes.iter().rev().find_map(|s| s.get(name)) {
            return Found::Local(*v);
        }
        let special = matches!(&**name, "%this" | "%home" | "%new" | "%fn") || (&**name == "arguments" && level > 0);
        if special && f.p.role != Some(Role::Arrow) {
            let slot = f.p.slots;
            f.p.slots += 1;
            f.captured.push(false);
            *match &**name {
                "%this" => &mut f.p.this,
                "%home" => &mut f.p.home,
                "%new" => &mut f.p.target,
                "%fn" => &mut f.p.me,
                _ => &mut f.p.args,
            } = Some(slot);
            let v = Var { slot, fixed: false, import: None };
            f.scopes[0].insert(name.clone(), v);
            return Found::Local(v);
        }
        if let Some((i, fixed, import)) = f.up_names.get(name) {
            return Found::Up(*i, *fixed, *import);
        }
        if level == 0 {
            return Found::Global;
        }
        let (up, fixed, import) = match self.resolve(level - 1, name) {
            Found::Global => return Found::Global,
            Found::Local(v) => {
                self.funs[level - 1].captured[v.slot as usize] = true;
                ((true, v.slot), v.fixed, v.import)
            }
            Found::Up(i, fixed, import) => ((false, i), fixed, import),
        };
        let f = &mut self.funs[level];
        f.p.ups.push(up);
        let i = f.p.ups.len() as u32 - 1;
        f.up_names.insert(name.clone(), (i, fixed, import));
        Found::Up(i, fixed, import)
    }

    fn find(&mut self, name: &Name) -> Found {
        self.resolve(self.funs.len() - 1, name)
    }

    /// Funktion und Block, in dem ein Name zuerst gefunden wird
    fn spot(&self, name: &Name) -> Option<(usize, usize)> {
        self.funs.iter().enumerate().rev().find_map(|(i, f)| f.scopes.iter().rposition(|s| s.contains_key(name)).map(|j| (i, j)))
    }

    /// Die `with`-Objekte, die vor der eigentlichen Variable gefragt werden müssen
    fn masks(&self, name: &Name) -> Vec<Name> {
        if self.withs.is_empty() || name.starts_with('%') {
            return Vec::new();
        }
        let at = self.spot(name);
        self.withs.iter().rev().filter(|w| self.spot(w) > at).cloned().collect()
    }

    fn load(&mut self, name: &Name) {
        let mut ends = Vec::new();
        for w in self.masks(name) {
            let k = self.key(name);
            let t = self.constant(Val::from(&**name));
            self.emit(Op::Const(t));
            self.load_plain(&w);
            self.emit(Op::Bin(Bin::In));
            let no = self.emit(Op::JumpFalse(0));
            self.load_plain(&w);
            self.emit(Op::Member(k));
            ends.push(self.emit(Op::Jump(0)));
            self.land(no);
        }
        self.load_plain(name);
        ends.into_iter().for_each(|e| self.land(e));
    }

    fn load_plain(&mut self, name: &Name) {
        let import = match self.find(name) {
            Found::Local(v) => {
                self.emit(Op::Get(v.slot));
                v.import
            }
            Found::Up(i, _, import) => {
                self.emit(Op::GetUp(i));
                import
            }
            Found::Global => {
                if &**name == "undefined" {
                    self.emit(Op::Undef);
                } else {
                    let k = self.key(name);
                    self.emit(Op::Global(k));
                }
                None
            }
        };
        if let Some(k) = import {
            self.emit(Op::Member(k));
        }
    }

    fn special(&mut self, name: &str) {
        self.load(&name.into());
    }

    /// Nimmt den Wert vom Stapel.
    fn store(&mut self, name: &Name, init: bool) {
        let mut ends = Vec::new();
        for w in if init { Vec::new() } else { self.masks(name) } {
            let k = self.key(name);
            let t = self.constant(Val::from(&**name));
            self.emit(Op::Const(t));
            self.load_plain(&w);
            self.emit(Op::Bin(Bin::In));
            let no = self.emit(Op::JumpFalse(0));
            self.load_plain(&w);
            self.emit(Op::Swap);
            self.emit(Op::SetMember(k));
            self.emit(Op::Pop);
            ends.push(self.emit(Op::Jump(0)));
            self.land(no);
        }
        self.store_plain(name, init);
        ends.into_iter().for_each(|e| self.land(e));
    }

    fn store_plain(&mut self, name: &Name, init: bool) {
        let strict = self.f().p.strict;
        let found = self.find(name);
        let fixed = matches!(&found, Found::Local(Var { fixed: true, .. }) | Found::Up(_, true, _));
        if fixed && !init {
            let k = self.key(name);
            self.emit(Op::ThrowConst(k));
            return;
        }
        let k = self.key(name);
        self.emit(match found {
            Found::Local(v) => if init { Op::Init(v.slot) } else { Op::Set(v.slot) },
            Found::Up(i, ..) => if init { Op::InitUp(i) } else { Op::SetUp(i) },
            Found::Global => if init { Op::InitGlobal(k) } else { Op::SetGlobal(k, strict) },
        });
    }

    fn at_top(&mut self) -> bool {
        let f = self.f();
        f.global && f.scopes.len() == 1
    }

    // --- Vorab bekannte Namen ----------------------------------------------------------------

    /// Betritt einen Block: `let`, `const` und Klassen gelten ab jetzt, sind aber noch leer.
    fn hoist_lets(&mut self, body: &'a [Stmt]) {
        let top = self.at_top();
        for s in body {
            let (mut names, mut fixed) = (Vec::new(), false);
            match s {
                Stmt::Var(k @ (Decl::Let | Decl::Const), list) => {
                    fixed = *k == Decl::Const;
                    list.iter().for_each(|(p, _)| bound(p, &mut names));
                }
                Stmt::Class(c) => names.extend(c.name.clone()),
                // `export` hüllt seine Anweisung in einen Block.
                Stmt::Block(b) if is_export(b) => {
                    self.hoist_lets(&b[..1]);
                    continue;
                }
                _ => {}
            }
            if top {
                continue;
            }
            for n in names {
                let v = self.declare(&n, fixed);
                self.emit(Op::Fresh(v.slot));
            }
        }
    }

    fn hoist_funcs(&mut self, body: &'a [Stmt]) -> Res<()> {
        for s in body {
            match s {
                Stmt::Func(f) => {
                    let i = self.func(f, None)?;
                    self.emit(Op::Closure(i));
                    if self.f().global && matches!(self.find(&f.name), Found::Global) {
                        let k = self.key(&f.name);
                        self.emit(Op::DefGlobal(k));
                    } else {
                        self.store(&f.name, true);
                    }
                }
                Stmt::Block(b) if is_export(b) => self.hoist_funcs(&b[..1])?,
                _ => {}
            }
        }
        Ok(())
    }

    /// Alle mit `var` und als Funktion benannten Namen, auch tief in Blöcken.
    fn vars(body: &[Stmt], out: &mut Vec<Name>, deep: bool) {
        for s in body {
            let one = |s: &Stmt, out: &mut Vec<Name>| Self::vars(std::slice::from_ref(s), out, true);
            match s {
                Stmt::Var(Decl::Var, list) => list.iter().for_each(|(p, _)| bound(p, out)),
                Stmt::Func(f) => out.push(f.name.clone()),
                Stmt::If(_, a, b) => {
                    one(a, out);
                    b.iter().for_each(|b| one(b, out));
                }
                Stmt::For(i, _, _, b) => {
                    i.iter().for_each(|i| one(i, out));
                    one(b, out);
                }
                Stmt::ForIn(k, p, _, b) | Stmt::ForOf(k, p, _, b, _) => {
                    if *k == Some(Decl::Var) {
                        bound(p, out);
                    }
                    one(b, out);
                }
                Stmt::While(_, b) | Stmt::With(_, b) | Stmt::DoWhile(b, _) | Stmt::Label(_, b) => one(b, out),
                Stmt::Block(b) => Self::vars(b, out, deep || !is_export(b)),
                Stmt::Try(a, c, f) => {
                    Self::vars(a, out, true);
                    c.iter().for_each(|c| Self::vars(&c.1, out, true));
                    f.iter().for_each(|f| Self::vars(f, out, true));
                }
                Stmt::Switch(_, cases) => cases.iter().for_each(|c| Self::vars(&c.1, out, true)),
                _ => {}
            }
        }
    }

    fn body(&mut self, body: &'a [Stmt], top: bool) -> Res<()> {
        let mut names = Vec::new();
        Self::vars(body, &mut names, false);
        // Ein `let` im selben Bereich geht vor.
        for n in names {
            if self.at_top() {
                let k = self.key(&n);
                self.emit(Op::VarGlobal(k));
            } else {
                self.declare(&n, false);
            }
        }
        self.imports(body);
        self.hoist_lets(body);
        if self.module && self.funs.len() == 1 {
            self.exports(body);
        }
        self.hoist_funcs(body)?;
        // Ein Skript liefert den Wert seiner letzten Zeile.
        for (i, s) in body.iter().enumerate() {
            match s {
                Stmt::Expr(e) if top && !self.module && i + 1 == body.len() => {
                    self.expr(e)?;
                    self.emit(Op::Return);
                }
                s => self.stmt(s)?,
            }
        }
        self.emit(Op::Undef);
        self.emit(Op::Return);
        Ok(())
    }

    fn import_index(&mut self, from: &Name) -> u32 {
        let list = &mut self.f().p.imports;
        let i = list.iter().position(|i| i == from).unwrap_or_else(|| {
            list.push(from.clone());
            list.len() - 1
        });
        i as u32
    }

    fn imports(&mut self, body: &'a [Stmt]) {
        for s in body {
            match s {
                Stmt::Import(from, list) => {
                    let i = self.import_index(from);
                    let slot = self.slot();
                    self.emit(Op::ModuleNs(i));
                    self.emit(Op::Init(slot));
                    for (theirs, own) in list {
                        let import = if &**theirs == "*" { None } else { Some(self.key(theirs)) };
                        self.f().scopes.last_mut().expect("Bereich").insert(own.clone(), Var { slot, fixed: true, import });
                    }
                }
                Stmt::ExportFrom(from, _) | Stmt::ExportStar(from) => {
                    self.import_index(from);
                }
                _ => {}
            }
        }
    }

    fn exports(&mut self, body: &'a [Stmt]) {
        for s in body {
            match s {
                Stmt::Export(list) => {
                    for (own, theirs) in list {
                        let k = self.key(theirs);
                        match self.find(own) {
                            Found::Local(Var { slot, import: Some(i), .. }) => {
                                let name = Val::str(&self.names.text(i));
                                let c = self.constant(name);
                                self.emit(Op::Get(slot));
                                self.emit(Op::Const(c));
                                self.emit(Op::ExportVia(k));
                            }
                            Found::Local(v) => {
                                self.f().captured[v.slot as usize] = true;
                                self.emit(Op::Export(v.slot, k));
                            }
                            _ => {}
                        }
                    }
                }
                Stmt::ExportFrom(from, list) => {
                    let i = self.import_index(from);
                    for (theirs, own) in list {
                        self.emit(Op::ModuleNs(i));
                        if &**theirs == "*" {
                            self.emit(Op::Undef);
                        } else {
                            self.string(theirs);
                        }
                        let k = self.key(own);
                        self.emit(Op::ExportVia(k));
                    }
                }
                Stmt::ExportStar(from) => {
                    let i = self.import_index(from);
                    self.emit(Op::ModuleNs(i));
                    self.emit(Op::ExportAll);
                }
                Stmt::Block(b) if is_export(b) => self.exports(&b[1..]),
                _ => {}
            }
        }
    }

    // --- Funktionen --------------------------------------------------------------------------

    fn enter(&mut self, role: Role, strict: bool, name: Option<Name>) {
        let source = self.source.clone();
        let p = Proto { role: Some(role), strict, name, source: Some(source), ..Proto::default() };
        self.funs.push(Fun { p, scopes: vec![HashMap::new()], ..Fun::default() });
    }

    fn leave(&mut self) -> Res<u32> {
        let p = self.finish()?;
        let list = &mut self.f().p.protos;
        list.push(p);
        Ok(list.len() as u32 - 1)
    }

    fn func(&mut self, f: &Func, hint: Option<Name>) -> Res<u32> {
        // Die Funktion lebt so lange wie der ganze Baum; das bleibt innerhalb dieses Aufrufs wahr.
        let f: &'a Func = unsafe { &*std::ptr::from_ref(f) };
        self.enter(f.role, f.strict, if f.name.is_empty() { hint } else { Some(f.name.clone()) });
        let me = self.f();
        (me.p.is_async, me.p.is_gen, me.p.range) = (f.is_async, f.is_gen, f.source);
        me.p.params = f.params.len() as u32;
        me.p.length = f.params.iter().take_while(|p| p.default.is_none()).count() as u32;
        for _ in 0..f.params.len() {
            self.slot();
        }
        // Eine benannte Funktion kennt sich selbst; Parameter gleichen Namens verdecken sie.
        if f.role == Role::Plain && !f.name.is_empty() {
            let v = self.declare(&f.name, false);
            self.f().p.me = Some(v.slot);
            let found = self.f().scopes[0].remove(&f.name);
            self.f().scopes[0].extend(found.map(|v| ("%fn".into(), v)));
            self.f().scopes[0].insert(f.name.clone(), v);
        }
        self.f().scopes.push(HashMap::new());
        let simple = f.params.iter().all(|p| p.default.is_none() && matches!(p.pat, Pat::Ident(_)));
        for (i, p) in f.params.iter().enumerate() {
            if let (true, Pat::Ident(n)) = (simple, &p.pat) {
                self.f().scopes[1].insert(n.clone(), Var { slot: i as u32, fixed: false, import: None });
            }
        }
        if !simple {
            let mut names = Vec::new();
            f.params.iter().for_each(|p| bound(&p.pat, &mut names));
            names.iter().for_each(|n| {
                self.declare(n, false);
            });
            for (i, p) in f.params.iter().enumerate() {
                self.emit(Op::Get(i as u32));
                self.elem(p, true)?;
            }
        }
        if let Some(r) = &f.rest {
            let slot = self.slot();
            self.f().p.rest = Some(slot);
            let mut names = Vec::new();
            bound(r, &mut names);
            names.iter().for_each(|n| {
                self.declare(n, false);
            });
            self.emit(Op::Get(slot));
            self.bind(r, true)?;
        }
        let module = std::mem::take(&mut self.module);
        self.body(&f.body, false)?;
        self.module = module;
        self.leave()
    }

    fn class(&mut self, c: &'a ast::Class, hint: Option<Name>) -> Res<()> {
        self.f().scopes.push(HashMap::new());
        self.count += 1;
        let id = self.count;
        let private = |m: &(bool, ast::Member)| match &m.1 {
            ast::Member::Method(Key::Private(n), _) | ast::Member::Get(Key::Private(n), _) | ast::Member::Set(Key::Private(n), _) | ast::Member::Field(Key::Private(n), _) => Some(n.clone()),
            _ => None,
        };
        self.privates.push((id, c.members.iter().filter_map(private).collect()));
        if let Some(n) = &c.name {
            let v = self.declare(n, true);
            self.emit(Op::Fresh(v.slot));
        }
        match &c.parent {
            Some(p) => self.expr(p)?,
            None => {
                self.emit(Op::Empty);
            }
        }
        let name = c.name.clone().or(hint);
        let ctor = match &c.ctor {
            Some(f) => {
                let i = self.func(f, None)?;
                let p = &mut self.f().p.protos[i as usize];
                if let Some(p) = Rc::get_mut(p) {
                    p.name = name;
                    p.range = c.source;
                }
                i
            }
            None => {
                self.enter(if c.parent.is_some() { Role::Derived } else { Role::Ctor }, true, name);
                self.f().p.range = c.source;
                if c.parent.is_some() {
                    let rest = self.slot();
                    self.f().p.rest = Some(rest);
                    self.special("%new");
                    self.special("%fn");
                    self.emit(Op::Get(rest));
                    self.emit(Op::SuperCall);
                    self.store(&"%this".into(), true);
                }
                self.emit(Op::Undef);
                self.emit(Op::Return);
                self.leave()?
            }
        };
        self.emit(Op::Closure(ctor));
        self.emit(Op::Class(c.parent.is_some()));
        let (cs, ps) = (self.slot(), self.slot());
        self.emit(Op::Init(ps));
        self.emit(Op::Init(cs));
        // Feldnamen in eckigen Klammern gelten einmal, bei der Definition.
        let mut fields: Vec<(&Key, Option<Name>, &Option<Expr>)> = Vec::new();
        let mut later: Vec<(Option<(&Key, Option<Name>, &Option<Expr>)>, &'a [Stmt])> = Vec::new();
        for (fixed, m) in &c.members {
            let on = if *fixed { cs } else { ps };
            match m {
                ast::Member::Method(k, f) | ast::Member::Get(k, f) | ast::Member::Set(k, f) => {
                    self.emit(Op::Get(on));
                    self.key_value(k)?;
                    let i = self.func(f, None)?;
                    self.emit(Op::Closure(i));
                    match m {
                        ast::Member::Method(..) => self.emit(Op::DefMethod),
                        m => self.emit(Op::DefAcc(matches!(m, ast::Member::Set(..)), false)),
                    };
                    self.emit(Op::Pop);
                }
                ast::Member::Field(k, v) => {
                    let mut held = None;
                    if let Key::Computed(e) = k {
                        self.expr(e)?;
                        self.emit(Op::ToKey);
                        self.count += 1;
                        let n: Name = format!("%k{}", self.count).into();
                        self.declare(&n, false);
                        self.store(&n, true);
                        held = Some(n);
                    }
                    if *fixed { later.push((Some((k, held, v)), &[])) } else { fields.push((k, held, v)) }
                }
                ast::Member::Block(b) => later.push((None, b)),
            }
        }
        if !fields.is_empty() {
            self.emit(Op::Get(cs));
            self.enter(Role::Init, true, None);
            for f in fields {
                self.field(f)?;
            }
            self.emit(Op::Undef);
            self.emit(Op::Return);
            let i = self.leave()?;
            self.emit(Op::Get(ps));
            self.emit(Op::Closure(i));
            self.emit(Op::SetHome);
            self.emit(Op::Swap);
            self.emit(Op::Pop);
            self.emit(Op::SetFields);
            self.emit(Op::Pop);
        }
        if let Some(n) = &c.name {
            self.emit(Op::Get(cs));
            self.store(n, true);
        }
        for (field, block) in later {
            self.enter(Role::Init, true, None);
            match field {
                Some(f) => {
                    self.field(f)?;
                    self.emit(Op::Undef);
                    self.emit(Op::Return);
                }
                None => {
                    self.f().scopes.push(HashMap::new());
                    self.body(block, false)?;
                }
            }
            let i = self.leave()?;
            self.emit(Op::Get(cs));
            self.emit(Op::Closure(i));
            self.emit(Op::SetHome);
            self.emit(Op::Call(0));
            self.emit(Op::Pop);
        }
        self.privates.pop();
        self.emit(Op::Get(cs));
        self.f().scopes.pop();
        Ok(())
    }

    fn field(&mut self, (k, held, v): (&'a Key, Option<Name>, &'a Option<Expr>)) -> Res<()> {
        self.special("%this");
        match held {
            Some(n) => self.load(&n),
            None => self.key_value(k)?,
        }
        match v {
            Some(v) => self.named(v, if let Key::Name(n) | Key::Private(n) = k { Some(n) } else { None })?,
            None => {
                self.emit(Op::Undef);
            }
        }
        self.emit(Op::DefIndex);
        self.emit(Op::Pop);
        Ok(())
    }

    /// Der Eigenschaftsname als Wert auf den Stapel.
    fn key_value(&mut self, k: &'a Key) -> Res<()> {
        match k {
            Key::Name(n) => self.string(n),
            Key::Private(n) => {
                let k = self.private(n)?;
                let c = self.constant(Val::Sym(k));
                self.emit(Op::Const(c));
            }
            Key::Computed(e) => {
                self.expr(e)?;
                self.emit(Op::ToKey);
            }
        }
        Ok(())
    }

    /// Ein Ausdruck, der seinen Namen von der Variablen bekommt, falls er keinen hat.
    fn named(&mut self, e: &'a Expr, name: Option<&Name>) -> Res<()> {
        if matches!(e, Expr::Func(_) | Expr::Class(_)) {
            self.hint = name.cloned();
        }
        let r = self.expr(e);
        self.hint = None;
        r
    }

    // --- Muster ------------------------------------------------------------------------------

    fn elem(&mut self, e: &'a Elem, init: bool) -> Res<()> {
        if let Some(d) = &e.default {
            let j = self.emit(Op::JumpDef(0));
            self.named(d, if let Pat::Ident(n) = &e.pat { Some(n) } else { None })?;
            self.land(j);
        }
        self.bind(&e.pat, init)
    }

    /// Verteilt den obersten Wert auf ein Muster und nimmt ihn vom Stapel.
    fn bind(&mut self, p: &'a Pat, init: bool) -> Res<()> {
        match p {
            Pat::Ident(n) => self.store(n, init),
            Pat::Expr(e) => {
                match &**e {
                    Expr::Member(o, n, _) if !matches!(**o, Expr::Super) => {
                        self.expr(o)?;
                        self.emit(Op::Swap);
                        let k = self.key(n);
                        self.emit(Op::SetMember(k));
                    }
                    Expr::Private(o, n, _) => {
                        self.expr(o)?;
                        self.emit(Op::Swap);
                        let k = self.private(n)?;
                        self.emit(Op::SetMember(k));
                    }
                    Expr::Index(o, i, _) if !matches!(**o, Expr::Super) => {
                        self.expr(o)?;
                        self.expr(i)?;
                        let t = self.slot();
                        let k = self.slot();
                        self.emit(Op::Init(k));
                        self.emit(Op::Swap);
                        self.emit(Op::Init(t));
                        self.emit(Op::Get(k));
                        self.emit(Op::Get(t));
                        self.emit(Op::SetIndex);
                    }
                    _ => return Err("Ungültiges Ziel einer Zuweisung".into()),
                }
                self.emit(Op::Pop);
            }
            Pat::Array(list, rest) => {
                let s = self.slot();
                self.emit(Op::IterOpen(s));
                for e in list {
                    self.emit(Op::IterNextU(s));
                    match e {
                        Some(e) => self.elem(e, init)?,
                        None => {
                            self.emit(Op::Pop);
                        }
                    }
                }
                match rest {
                    Some(r) => {
                        self.emit(Op::IterRest(s));
                        self.bind(r, init)?;
                    }
                    None => {
                        self.emit(Op::IterClose(s));
                    }
                }
            }
            Pat::Object(list, rest) => {
                self.emit(Op::CheckObj);
                let mut keys = Vec::new();
                for (k, e) in list {
                    self.emit(Op::Dup);
                    match k {
                        Key::Name(n) => {
                            let k = self.key(n);
                            self.emit(Op::Member(k));
                            keys.push(Err(n));
                        }
                        k => {
                            self.key_value(k)?;
                            let s = self.slot();
                            self.emit(Op::Dup);
                            self.emit(Op::Init(s));
                            self.emit(Op::Index);
                            keys.push(Ok(s));
                        }
                    }
                    self.elem(e, init)?;
                }
                if let Some(r) = rest {
                    let n = keys.len() as u32;
                    for k in keys {
                        match k {
                            Ok(s) => {
                                self.emit(Op::Get(s));
                            }
                            Err(n) => self.string(n),
                        }
                    }
                    self.emit(Op::RestObj(n));
                    self.bind(r, init)?;
                } else {
                    self.emit(Op::Pop);
                }
            }
        }
        Ok(())
    }

    // --- Anweisungen -------------------------------------------------------------------------

    fn block(&mut self, body: &'a [Stmt]) -> Res<()> {
        self.f().scopes.push(HashMap::new());
        self.hoist_lets(body);
        self.hoist_funcs(body)?;
        for s in body {
            self.stmt(s)?;
        }
        self.f().scopes.pop();
        Ok(())
    }

    /// Räumt auf, was zwischen hier und der Ebene `to` offen ist.
    fn unwind(&mut self, to: usize) -> Res<()> {
        let mut i = self.f().flow.len();
        while i > to {
            i -= 1;
            match self.f().flow[i] {
                Flow::Loop { .. } => {}
                Flow::Iter(s) => {
                    self.emit(Op::IterClose(s));
                }
                Flow::Try => {
                    self.emit(Op::EndTry);
                }
                Flow::Finally(b) => {
                    let above = self.f().flow.split_off(i);
                    self.block(b)?;
                    self.f().flow.extend(above);
                }
            }
        }
        Ok(())
    }

    fn jump_out(&mut self, label: Option<&Name>, go_on: bool) -> Res<()> {
        let to = self.f().flow.iter().rposition(|f| match f {
            Flow::Loop { labels, real, .. } => match label {
                Some(l) => labels.contains(l),
                None => *real || (!go_on && labels.is_empty()),
            },
            _ => false,
        });
        let to = to.ok_or("Sprung ohne Ziel")?;
        self.unwind(to + 1)?;
        let j = self.emit(Op::Jump(0));
        if let Flow::Loop { breaks, conts, .. } = &mut self.f().flow[to] {
            if go_on { conts.push(j) } else { breaks.push(j) }
        }
        Ok(())
    }

    fn open_loop(&mut self, real: bool) {
        let labels = std::mem::take(&mut self.f().labels);
        self.f().flow.push(Flow::Loop { labels, breaks: Vec::new(), conts: Vec::new(), real });
    }

    fn land_conts(&mut self) {
        let Some(Flow::Loop { conts, .. }) = self.f().flow.last_mut() else { return };
        for j in std::mem::take(conts) {
            self.land(j);
        }
    }

    fn close_loop(&mut self) {
        if let Some(Flow::Loop { breaks, .. }) = self.f().flow.pop() {
            for j in breaks {
                self.land(j);
            }
        }
    }

    /// Bindet die Laufvariable einer `for…of`- oder `for…in`-Schleife.
    fn each(&mut self, kind: Option<Decl>, pat: &'a Pat) -> Res<()> {
        if let Some(k @ (Decl::Let | Decl::Const)) = kind {
            let mut names = Vec::new();
            bound(pat, &mut names);
            for n in names {
                let v = self.declare(&n, k == Decl::Const);
                self.emit(Op::Fresh(v.slot));
            }
            return self.bind(pat, true);
        }
        self.bind(pat, false)
    }

    fn stmt(&mut self, s: &'a Stmt) -> Res<()> {
        if !matches!(s, Stmt::For(..) | Stmt::ForIn(..) | Stmt::ForOf(..) | Stmt::While(..) | Stmt::DoWhile(..) | Stmt::Label(..)) && !self.f().labels.is_empty() {
            // Benannter Block: nur mit `break Name` zu verlassen.
            self.open_loop(false);
            self.stmt(s)?;
            self.close_loop();
            return Ok(());
        }
        match s {
            Stmt::Empty | Stmt::Func(_) | Stmt::Import(..) | Stmt::Export(_) | Stmt::ExportFrom(..) | Stmt::ExportStar(_) => {}
            Stmt::Expr(e) => self.drop(e)?,
            Stmt::Var(kind, list) => {
                for (p, v) in list {
                    match v {
                        Some(v) => self.named(v, if let Pat::Ident(n) = p { Some(n) } else { None })?,
                        None if *kind == Decl::Var => continue,
                        None => {
                            self.emit(Op::Undef);
                        }
                    }
                    self.bind(p, *kind != Decl::Var)?;
                }
            }
            Stmt::Class(c) => {
                self.class(c, None)?;
                if let Some(n) = &c.name {
                    self.store(n, true);
                }
            }
            Stmt::Return(e) => {
                match e {
                    Some(e) => self.expr(e)?,
                    None => {
                        self.emit(Op::Undef);
                    }
                }
                if self.f().p.is_async && self.f().p.is_gen {
                    self.emit(Op::Await);
                }
                self.unwind(0)?;
                self.emit(Op::Return);
            }
            Stmt::If(c, a, b) => {
                self.expr(c)?;
                let no = self.emit(Op::JumpFalse(0));
                self.stmt(a)?;
                if let Some(b) = b {
                    let end = self.emit(Op::Jump(0));
                    self.land(no);
                    self.stmt(b)?;
                    self.land(end);
                } else {
                    self.land(no);
                }
            }
            Stmt::For(init, test, step, body) => {
                self.f().scopes.push(HashMap::new());
                let mut own = Vec::new();
                if let Some(i) = init {
                    self.hoist_lets(std::slice::from_ref(&**i));
                    if matches!(**i, Stmt::Var(Decl::Let, _)) {
                        own = self.f().scopes.last().map_or(Vec::new(), |s| s.values().map(|v| v.slot).collect());
                    }
                    let labels = std::mem::take(&mut self.f().labels);
                    self.stmt(i)?;
                    self.f().labels = labels;
                }
                let start = self.here();
                let mut out = None;
                if let Some(t) = test {
                    self.expr(t)?;
                    out = Some(self.emit(Op::JumpFalse(0)));
                }
                self.open_loop(true);
                self.stmt(body)?;
                self.land_conts();
                // Jede Runde bekommt eigene Variablen, damit Funktionen darin den richtigen Wert sehen.
                for s in own {
                    self.emit(Op::Renew(s));
                }
                if let Some(s) = step {
                    self.drop(s)?;
                }
                self.emit(Op::Loop(start));
                out.into_iter().for_each(|o| self.land(o));
                self.close_loop();
                self.f().scopes.pop();
            }
            Stmt::With(o, body) => {
                self.count += 1;
                let name: Name = format!("%with{}", self.count).as_str().into();
                self.expr(o)?;
                self.f().scopes.push(HashMap::new());
                self.declare(&name, false);
                self.store_plain(&name, true);
                self.withs.push(name);
                self.stmt(body)?;
                self.withs.pop();
                self.f().scopes.pop();
            }
            Stmt::While(c, body) => {
                let start = self.here();
                self.expr(c)?;
                let out = self.emit(Op::JumpFalse(0));
                self.open_loop(true);
                self.stmt(body)?;
                self.land_conts();
                self.emit(Op::Loop(start));
                self.land(out);
                self.close_loop();
            }
            Stmt::DoWhile(body, c) => {
                let start = self.here();
                self.open_loop(true);
                self.stmt(body)?;
                self.land_conts();
                self.expr(c)?;
                let out = self.emit(Op::JumpFalse(0));
                self.emit(Op::Loop(start));
                self.land(out);
                self.close_loop();
            }
            Stmt::ForIn(kind, pat, on, body) | Stmt::ForOf(kind, pat, on, body, _) => {
                let of = matches!(s, Stmt::ForOf(..));
                let wait = matches!(s, Stmt::ForOf(.., true));
                let it = self.slot();
                self.expr(on)?;
                self.emit(if wait { Op::AIterOpen(it) } else if of { Op::IterOpen(it) } else { Op::KeysOpen(it) });
                let start = self.here();
                let done = if wait {
                    self.emit(Op::AIterNext(it));
                    self.emit(Op::Await);
                    self.emit(Op::IterResult(0))
                } else {
                    self.emit(Op::IterNext(it, 0))
                };
                let labels = std::mem::take(&mut self.f().labels);
                self.f().flow.push(Flow::Iter(it));
                self.f().labels = labels;
                self.open_loop(true);
                self.f().scopes.push(HashMap::new());
                self.each(*kind, pat)?;
                self.stmt(body)?;
                self.f().scopes.pop();
                self.land_conts();
                self.emit(Op::Loop(start));
                self.close_loop();
                self.f().flow.pop();
                // Hierher führt `break`: Der Lauf endet vorzeitig.
                self.emit(Op::IterClose(it));
                self.land(done);
            }
            Stmt::Block(b) if is_export(b) => {
                for s in b {
                    self.stmt(s)?;
                }
            }
            Stmt::Block(b) => self.block(b)?,
            Stmt::Break(l) => self.jump_out(l.as_ref(), false)?,
            Stmt::Continue(l) => self.jump_out(l.as_ref(), true)?,
            Stmt::Throw(e) => {
                self.expr(e)?;
                self.emit(Op::Throw);
            }
            Stmt::Label(n, s) => {
                self.f().labels.push(n.clone());
                self.stmt(s)?;
                self.f().labels.clear();
            }
            Stmt::Switch(on, cases) => {
                self.expr(on)?;
                let v = self.slot();
                self.emit(Op::Init(v));
                self.f().scopes.push(HashMap::new());
                for c in cases {
                    self.hoist_lets(&c.1);
                }
                for c in cases {
                    self.hoist_funcs(&c.1)?;
                }
                let mut jumps = Vec::new();
                for (t, _) in cases {
                    jumps.push(match t {
                        Some(t) => {
                            self.emit(Op::Get(v));
                            self.expr(t)?;
                            self.emit(Op::Bin(Bin::Same));
                            Some(self.emit(Op::JumpTrue(0)))
                        }
                        None => None,
                    });
                }
                let other = self.emit(Op::Jump(0));
                self.open_loop(false);
                let mut has_default = false;
                for ((t, body), j) in cases.iter().zip(jumps) {
                    match j {
                        Some(j) => self.land(j),
                        None => {
                            has_default = t.is_none();
                            self.land(other);
                        }
                    }
                    for s in body {
                        self.stmt(s)?;
                    }
                }
                self.close_loop();
                if !has_default {
                    self.land(other);
                }
                self.f().scopes.pop();
            }
            Stmt::Try(body, catch, last) => {
                let mut outer = None;
                if let Some(l) = last {
                    outer = Some(self.emit(Op::TryLast(0)));
                    self.f().flow.push(Flow::Finally(l));
                    self.f().flow.push(Flow::Try);
                }
                match catch {
                    Some((pat, handler)) => {
                        let t = self.emit(Op::Try(0));
                        self.f().flow.push(Flow::Try);
                        self.block(body)?;
                        self.f().flow.pop();
                        self.emit(Op::EndTry);
                        let end = self.emit(Op::Jump(0));
                        self.land(t);
                        self.f().scopes.push(HashMap::new());
                        match pat {
                            Some(p) => self.each(Some(Decl::Let), p)?,
                            None => {
                                self.emit(Op::Pop);
                            }
                        }
                        self.block(handler)?;
                        self.f().scopes.pop();
                        self.land(end);
                    }
                    None => self.block(body)?,
                }
                if let (Some(l), Some(t)) = (last, outer) {
                    self.f().flow.pop();
                    self.f().flow.pop();
                    self.emit(Op::EndTry);
                    self.block(l)?;
                    let end = self.emit(Op::Jump(0));
                    self.land(t);
                    let e = self.slot();
                    self.emit(Op::Init(e));
                    self.block(l)?;
                    self.emit(Op::Get(e));
                    self.emit(Op::Throw);
                    self.land(end);
                }
            }
        }
        Ok(())
    }

    // --- Ausdrücke ---------------------------------------------------------------------------

    /// Ein Ausdruck, dessen Wert niemand braucht.
    fn drop(&mut self, e: &'a Expr) -> Res<()> {
        match e {
            Expr::Assign(Set::Plain, p, v) if !matches!(**p, Pat::Expr(_)) => {
                self.named(v, if let Pat::Ident(n) = &**p { Some(n) } else { None })?;
                self.bind(p, false)
            }
            Expr::Update(step, _, t) => {
                self.update(*step, true, t)?;
                self.emit(Op::Pop);
                Ok(())
            }
            Expr::Paren(e) => self.drop(e),
            Expr::Seq(list) => list.iter().try_for_each(|e| self.drop(e)),
            e => {
                self.expr(e)?;
                self.emit(Op::Pop);
                Ok(())
            }
        }
    }

    /// Objekt und Name auf den Stapel, bereit zum Lesen und Schreiben.
    fn place(&mut self, e: &'a Expr) -> Res<()> {
        match e {
            Expr::Member(o, n, _) => {
                if matches!(**o, Expr::Super) {
                    return Err("super als Ziel".into());
                }
                self.expr(o)?;
                self.string(n);
            }
            Expr::Private(o, n, _) => {
                self.expr(o)?;
                let k = self.private(n)?;
                let c = self.constant(Val::Sym(k));
                self.emit(Op::Const(c));
            }
            Expr::Index(o, i, _) => {
                self.expr(o)?;
                self.expr(i)?;
                self.emit(Op::ToKey);
            }
            _ => return Err("Ungültiges Ziel einer Zuweisung".into()),
        }
        Ok(())
    }

    fn update(&mut self, step: f64, before: bool, t: &'a Expr) -> Res<()> {
        let step = Op::Inc(step as i32);
        if let Expr::Ident(n) = t {
            self.load(n);
            if before {
                self.emit(step);
                self.emit(Op::Dup);
            } else {
                self.emit(Op::Plus);
                self.emit(Op::Dup);
                self.emit(step);
            }
            self.store(n, false);
            return Ok(());
        }
        self.place(t)?;
        self.emit(Op::Dup2);
        self.emit(Op::Index);
        if before {
            self.emit(step);
            self.emit(Op::SetIndex);
        } else {
            self.emit(Op::Plus);
            // Der alte Wert wandert unter Objekt und Name.
            self.emit(Op::Dup);
            self.emit(Op::Rot4);
            self.emit(step);
            self.emit(Op::SetIndex);
            self.emit(Op::Pop);
        }
        Ok(())
    }

    fn args(&mut self, args: &'a [Expr]) -> Res<Option<u32>> {
        if args.iter().any(|a| matches!(a, Expr::Spread(_))) {
            self.list(args.iter().map(Some))?;
            return Ok(None);
        }
        for a in args {
            self.expr(a)?;
        }
        Ok(Some(args.len() as u32))
    }

    fn list(&mut self, items: impl Iterator<Item = Option<&'a Expr>>) -> Res<()> {
        self.emit(Op::NewArray(0));
        for e in items {
            match e {
                Some(Expr::Spread(e)) => {
                    self.expr(e)?;
                    self.emit(Op::SpreadPush);
                }
                Some(e) => {
                    self.expr(e)?;
                    self.emit(Op::Push);
                }
                None => {
                    self.emit(Op::Undef);
                    self.emit(Op::Push);
                }
            }
        }
        Ok(())
    }

    /// Legt `this` und die Funktion auf den Stapel.
    fn callee(&mut self, f: &'a Expr, chain: &mut Vec<usize>) -> Res<()> {
        match f {
            Expr::Member(o, n, opt) | Expr::Private(o, n, opt) => {
                if matches!(**o, Expr::Super) {
                    self.special("%this");
                    self.emit(Op::Dup);
                    self.special("%home");
                    self.string(n);
                    self.emit(Op::SuperGet);
                    return Ok(());
                }
                self.link(o, chain)?;
                if *opt {
                    let j = self.emit(Op::Chain(0));
                    chain.push(j);
                }
                let k = if matches!(f, Expr::Private(..)) { self.private(n)? } else { self.key(n) };
                self.emit(Op::MemberKeep(k));
            }
            Expr::Index(o, i, opt) => {
                if matches!(**o, Expr::Super) {
                    self.special("%this");
                    self.emit(Op::Dup);
                    self.special("%home");
                    self.expr(i)?;
                    self.emit(Op::SuperGet);
                    return Ok(());
                }
                self.link(o, chain)?;
                if *opt {
                    let j = self.emit(Op::Chain(0));
                    chain.push(j);
                }
                self.expr(i)?;
                self.emit(Op::IndexKeep);
            }
            // `(a.b)()` behält sein `this`.
            Expr::Paren(e) if matches!(**e, Expr::Member(..) | Expr::Index(..)) => self.callee(e, chain)?,
            f => {
                self.emit(Op::Undef);
                self.link(f, chain)?;
            }
        }
        Ok(())
    }

    /// Ein Glied einer Kette: `?.` weiter innen beendet die ganze Kette.
    fn link(&mut self, e: &'a Expr, chain: &mut Vec<usize>) -> Res<()> {
        match e {
            Expr::Member(o, n, opt) | Expr::Private(o, n, opt) if !matches!(**o, Expr::Super) => {
                self.link(o, chain)?;
                if *opt {
                    let j = self.emit(Op::Chain(0));
                    chain.push(j);
                }
                let k = if matches!(e, Expr::Private(..)) { self.private(n)? } else { self.key(n) };
                self.emit(Op::Member(k));
                Ok(())
            }
            Expr::Index(o, i, opt) if !matches!(**o, Expr::Super) => {
                self.link(o, chain)?;
                if *opt {
                    let j = self.emit(Op::Chain(0));
                    chain.push(j);
                }
                self.expr(i)?;
                self.emit(Op::Index);
                Ok(())
            }
            Expr::Call(f, args, opt) if !matches!(**f, Expr::Super) => {
                self.callee(f, chain)?;
                if *opt {
                    let j = self.emit(Op::Chain2(0));
                    chain.push(j);
                }
                match self.args(args)? {
                    Some(n) => self.emit(Op::Call(n)),
                    None => self.emit(Op::CallArr),
                };
                Ok(())
            }
            e => self.expr(e),
        }
    }

    fn expr(&mut self, e: &'a Expr) -> Res<()> {
        let hint = self.hint.take();
        match e {
            Expr::Num(n) => self.number(*n),
            Expr::Str(s) => self.string(s),
            Expr::Null => {
                self.emit(Op::Null);
            }
            Expr::Bool(b) => {
                self.emit(if *b { Op::True } else { Op::False });
            }
            Expr::This => self.special("%this"),
            Expr::NewTarget => self.special("%new"),
            Expr::Super => return Err("Unerwartetes super".into()),
            Expr::ImportMeta => {
                self.emit(Op::ImportMeta);
            }
            Expr::Import(e) => {
                self.expr(e)?;
                self.emit(Op::ImportCall);
            }
            Expr::Ident(n) => self.load(n),
            Expr::Paren(e) => {
                self.hint = hint;
                self.expr(e)?;
            }
            Expr::Template(parts, exprs) => {
                for (i, p) in parts.iter().enumerate() {
                    self.string(p);
                    if let Some(e) = exprs.get(i) {
                        self.expr(e)?;
                    }
                }
                self.emit(Op::Text((parts.len() + exprs.len()) as u32));
            }
            Expr::Tagged(f, parts, exprs) => {
                self.callee(f, &mut Vec::new())?;
                let first = self.f().p.consts.len() as u32;
                self.constant(Val::Num(parts.len() as f64));
                for (a, b) in parts {
                    self.constant(Val::str(a));
                    self.constant(Val::str(b));
                }
                // Platz für das fertige Feld: Es ist bei jedem Aufruf dasselbe.
                self.emit(Op::TplObj(first));
                for e in exprs {
                    self.expr(e)?;
                }
                self.emit(Op::Call(exprs.len() as u32 + 1));
            }
            Expr::Regex(b, f) => {
                let i = self.constant(Val::str(b));
                self.constant(Val::str(f));
                self.emit(Op::Regex(i));
            }
            Expr::Array(list) => self.list(list.iter().map(Option::as_ref))?,
            Expr::Object(list) => {
                self.emit(Op::NewObject);
                for p in list {
                    match p {
                        Prop::Value(Key::Name(n), v) if !matches!(v, Expr::Func(f) if f.role == Role::Method) => {
                            self.named(v, Some(n))?;
                            let k = self.key(n);
                            self.emit(Op::Def(k));
                        }
                        Prop::Value(k, v) => {
                            self.key_value(k)?;
                            self.named(v, None)?;
                            if matches!(v, Expr::Func(f) if f.role == Role::Method) {
                                self.home_later();
                            }
                            self.emit(Op::DefIndex);
                        }
                        Prop::Get(k, f) | Prop::Set(k, f) => {
                            self.key_value(k)?;
                            let i = self.func(f, None)?;
                            self.emit(Op::Closure(i));
                            self.emit(Op::DefAcc(matches!(p, Prop::Set(..)), true));
                        }
                        Prop::Spread(e) => {
                            self.expr(e)?;
                            self.emit(Op::CopyProps);
                        }
                    }
                }
            }
            Expr::Func(f) => {
                let i = self.func(f, hint)?;
                self.emit(Op::Closure(i));
            }
            Expr::Class(c) => self.class(c, hint)?,
            Expr::Unary(op, e) => {
                if let (Un::Typeof, Expr::Ident(n)) = (op, &**e) {
                    if matches!(self.find(n), Found::Global) {
                        let k = self.key(n);
                        self.emit(Op::TypeofGlobal(k));
                        return Ok(());
                    }
                }
                self.expr(e)?;
                match op {
                    Un::Not => self.emit(Op::Not),
                    Un::Neg => self.emit(Op::Neg),
                    Un::Plus => self.emit(Op::Plus),
                    Un::BitNot => self.emit(Op::BitNot),
                    Un::Typeof => self.emit(Op::Typeof),
                    Un::Void => {
                        self.emit(Op::Pop);
                        self.emit(Op::Undef)
                    }
                };
            }
            Expr::Delete(e) => match &**e {
                Expr::Paren(e) if matches!(**e, Expr::Member(..) | Expr::Index(..)) => {
                    self.place(e)?;
                    self.emit(Op::DelIndex);
                }
                Expr::Chain(e) => {
                    let mut chain = Vec::new();
                    match &**e {
                        Expr::Member(o, n, opt) => {
                            self.link(o, &mut chain)?;
                            if *opt {
                                let j = self.emit(Op::Chain(0));
                                chain.push(j);
                            }
                            let k = self.key(n);
                            self.emit(Op::DelMember(k));
                        }
                        Expr::Index(o, i, opt) => {
                            self.link(o, &mut chain)?;
                            if *opt {
                                let j = self.emit(Op::Chain(0));
                                chain.push(j);
                            }
                            self.expr(i)?;
                            self.emit(Op::DelIndex);
                        }
                        e => self.expr(e)?,
                    }
                    chain.into_iter().for_each(|j| self.land(j));
                }
                Expr::Member(..) | Expr::Index(..) => {
                    self.place(e)?;
                    self.emit(Op::DelIndex);
                }
                e => {
                    self.drop(e)?;
                    self.emit(Op::True);
                }
            },
            Expr::Update(step, before, t) => self.update(*step, *before, t)?,
            Expr::Binary(op, a, b) => {
                self.expr(a)?;
                self.expr(b)?;
                self.emit(Op::Bin(*op));
            }
            Expr::Logic(op, a, b) => {
                self.expr(a)?;
                let j = self.emit(match op {
                    Logic::And => Op::AndKeep(0),
                    Logic::Or => Op::OrKeep(0),
                    Logic::Nullish => Op::NullKeep(0),
                });
                self.expr(b)?;
                self.land(j);
            }
            Expr::Assign(op, p, v) => self.assign(*op, p, v)?,
            Expr::Cond(c, a, b) => {
                self.expr(c)?;
                let no = self.emit(Op::JumpFalse(0));
                self.expr(a)?;
                let end = self.emit(Op::Jump(0));
                self.land(no);
                self.expr(b)?;
                self.land(end);
            }
            Expr::Call(f, args, _) if matches!(**f, Expr::Super) => {
                self.special("%new");
                self.special("%fn");
                self.list(args.iter().map(Some))?;
                self.emit(Op::SuperCall);
                self.emit(Op::Dup);
                self.store(&"%this".into(), true);
            }
            Expr::Member(o, n, _) if matches!(**o, Expr::Super) => {
                self.special("%this");
                self.special("%home");
                self.string(n);
                self.emit(Op::SuperGet);
            }
            Expr::Index(o, i, _) if matches!(**o, Expr::Super) => {
                self.special("%this");
                self.special("%home");
                self.expr(i)?;
                self.emit(Op::SuperGet);
            }
            Expr::Call(..) | Expr::Member(..) | Expr::Index(..) | Expr::Private(..) => {
                let mut chain = Vec::new();
                self.link(e, &mut chain)?;
                chain.into_iter().for_each(|j| self.land(j));
            }
            Expr::Chain(e) => {
                let mut chain = Vec::new();
                self.link(e, &mut chain)?;
                chain.into_iter().for_each(|j| self.land(j));
            }
            Expr::New(f, args) => {
                self.expr(f)?;
                match self.args(args)? {
                    Some(n) => self.emit(Op::New(n)),
                    None => self.emit(Op::NewArr),
                };
            }
            Expr::PrivateIn(n, e) => {
                self.expr(e)?;
                let k = self.private(n)?;
                self.emit(Op::HasPrivate(k));
            }
            Expr::Seq(list) => {
                let Some((last, head)) = list.split_last() else { return Ok(()) };
                head.iter().try_for_each(|e| self.drop(e))?;
                self.expr(last)?;
            }
            Expr::Spread(_) => return Err("Unerwartetes ...".into()),
            Expr::Yield(e, false) => {
                match e {
                    Some(e) => self.expr(e)?,
                    None => {
                        self.emit(Op::Undef);
                    }
                }
                if self.f().p.is_async {
                    self.emit(Op::Await);
                }
                self.emit(Op::Yield);
            }
            Expr::Yield(e, true) => {
                let s = self.slot();
                match e {
                    Some(e) => self.expr(e)?,
                    None => return Err("yield*".into()),
                }
                let wait = self.f().p.is_async;
                self.emit(if wait { Op::AIterOpen(s) } else { Op::IterOpen(s) });
                let start = self.here();
                let done = if wait {
                    self.emit(Op::AIterNext(s));
                    self.emit(Op::Await);
                    self.emit(Op::IterResult(0))
                } else {
                    self.emit(Op::IterNext(s, 0))
                };
                self.emit(Op::Yield);
                self.emit(Op::Pop);
                self.emit(Op::Loop(start));
                self.land(done);
                self.emit(Op::IterValue(s));
            }
            Expr::Await(e) => {
                self.expr(e)?;
                self.emit(Op::Await);
            }
        }
        Ok(())
    }

    /// [Objekt Name Funktion]: Methoden kennen ihr Objekt, falls sie `super` benutzen.
    fn home_later(&mut self) {
        if self.f().p.protos.last().is_some_and(|p| p.home.is_some()) {
            // [o k f] → Heimat von f ist o; der Befehl schaut selbst zwei Plätze tiefer.
            let (k, f) = (self.slot(), self.slot());
            for op in [Op::Init(f), Op::Init(k), Op::Get(f), Op::SetHome, Op::Pop, Op::Get(k), Op::Get(f)] {
                self.emit(op);
            }
        }
    }

    fn assign(&mut self, op: Set, p: &'a Pat, v: &'a Expr) -> Res<()> {
        match (op, p) {
            (Set::Plain, Pat::Expr(e)) => match &**e {
                Expr::Member(o, n, _) if !matches!(**o, Expr::Super) => {
                    self.expr(o)?;
                    self.named(v, Some(n))?;
                    let k = self.key(n);
                    self.emit(Op::SetMember(k));
                }
                Expr::Private(o, n, _) => {
                    self.expr(o)?;
                    self.expr(v)?;
                    let k = self.private(n)?;
                    self.emit(Op::SetMember(k));
                }
                Expr::Member(_, n, _) => {
                    self.special("%this");
                    self.special("%home");
                    self.string(n);
                    self.expr(v)?;
                    self.emit(Op::SuperSet);
                }
                Expr::Index(o, i, _) if matches!(**o, Expr::Super) => {
                    self.special("%this");
                    self.special("%home");
                    self.expr(i)?;
                    self.expr(v)?;
                    self.emit(Op::SuperSet);
                }
                Expr::Index(o, i, _) => {
                    self.expr(o)?;
                    self.expr(i)?;
                    self.expr(v)?;
                    self.emit(Op::SetIndex);
                }
                _ => return Err("Ungültiges Ziel einer Zuweisung".into()),
            },
            (Set::Plain, p) => {
                self.named(v, if let Pat::Ident(n) = p { Some(n) } else { None })?;
                self.emit(Op::Dup);
                self.bind(p, false)?;
            }
            (op, Pat::Ident(n)) => {
                self.load(n);
                let skip = self.combine(op, v, Some(n))?;
                self.emit(Op::Dup);
                self.store(n, false);
                skip.into_iter().for_each(|j| self.land(j));
            }
            (op, Pat::Expr(e)) => {
                self.place(e)?;
                self.emit(Op::Dup2);
                self.emit(Op::Index);
                let skip = self.combine(op, v, None)?;
                self.emit(Op::SetIndex);
                if let Some(j) = skip {
                    // Abgekürzt: [Objekt Name Wert] → [Wert]
                    let end = self.emit(Op::Jump(0));
                    self.land(j);
                    self.emit(Op::Rot3);
                    self.emit(Op::Pop);
                    self.emit(Op::Pop);
                    self.land(end);
                }
            }
            _ => return Err("Ungültiges Ziel einer Zuweisung".into()),
        }
        Ok(())
    }

    fn combine(&mut self, op: Set, v: &'a Expr, name: Option<&Name>) -> Res<Option<usize>> {
        let skip = match op {
            Set::Logic(l) => Some(self.emit(match l {
                Logic::And => Op::AndKeep(0),
                Logic::Or => Op::OrKeep(0),
                Logic::Nullish => Op::NullKeep(0),
            })),
            _ => None,
        };
        self.named(v, name)?;
        if let Set::Bin(b) = op {
            self.emit(Op::Bin(b));
        }
        Ok(skip)
    }
}

fn is_export(b: &[Stmt]) -> bool {
    matches!(b, [_, Stmt::Export(_)])
}
