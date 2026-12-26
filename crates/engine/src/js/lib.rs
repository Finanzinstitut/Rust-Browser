//! Die eingebauten Objekte: Object, Array, String, Math, JSON und so weiter.
//! Was sich in JavaScript kürzer sagen lässt, steht in `prelude.js`.

use super::names::*;
use super::regex::Regex;
use super::text::radix_text;
use super::vm::*;
use super::{date, number_text, parse_number, PropKey, Text};
use std::rc::Rc;

impl Vm {
    pub fn method(&mut self, on: Ref, name: &str, len: u8, f: Native) {
        let k = self.names.key(name);
        let n = self.native(name, len, f);
        self.put_hidden(on, k, n.into());
    }

    pub fn getter(&mut self, on: Ref, k: PropKey, f: Native) {
        let n = self.native("get", 0, f);
        self.m(on).props.put(k, Slot::Acc(Some(n), None), CONFIG);
    }

    /// Eingebaute Klasse mit Prototyp; `f` läuft mit und ohne `new`.
    pub fn class(&mut self, name: &str, len: u8, proto: Ref, f: Native) -> Ref {
        let c = self.alloc(self.protos.function, Kind::Native { f, name: name.into(), len, data: Rc::new([]), new: true });
        self.m(c).props.put(PROTOTYPE, Slot::Val(proto.into()), 0);
        self.put_hidden(proto, CONSTRUCTOR, c.into());
        let (g, k) = (self.global, self.names.key(name));
        self.put_hidden(g, k, c.into());
        c
    }

    fn array_this(&self, v: &Val) -> Option<Ref> {
        v.obj().filter(|r| matches!(self.o(*r).kind, Kind::Array(_)))
    }

    /// Anfang aus einer Angabe, die von hinten zählen darf
    fn rel(&mut self, v: &Val, len: usize, default: usize) -> Res<usize> {
        if matches!(v, Val::Undef) {
            return Ok(default);
        }
        let n = self.to_int(v)?;
        Ok(if n < 0.0 { (len as f64 + n).max(0.0) as usize } else { (n as usize).min(len) })
    }

    fn need_fn(&mut self, f: &Val) -> Res<()> {
        if self.callable(f) {
            return Ok(());
        }
        let t = format!("{f:?} is not a function");
        self.type_error(&t)
    }

    pub fn eval_prelude(&mut self, name: &str, src: &str) {
        if let Err(e) = self.eval(src) {
            let t = self.describe(&e);
            panic!("{name}: {t}");
        }
    }
}

type R = Res;

/// Ruft `f(Eintrag, Platz, Feld)` der Reihe nach auf, bis `done` etwas liefert.
fn walk(vm: &mut Vm, a: &Args, mut done: impl FnMut(&mut Vm, usize, Val, Val) -> Option<Val>) -> Res<Option<Val>> {
    vm.need_fn(&a[0])?;
    if let Some(r) = vm.array_this(a.this) {
        let n = if let Kind::Array(l) = &vm.o(r).kind { l.len() } else { 0 };
        for i in 0..n {
            // Das Feld darf sich währenddessen ändern.
            let v = match &vm.o(r).kind {
                Kind::Array(l) => match l.get(i) {
                    Some(Val::Empty) | None => continue,
                    Some(v) => v.clone(),
                },
                _ => return Ok(None),
            };
            let out = vm.call(&a[0], &a[1], &[v.clone(), i.into(), a.this.clone()])?;
            if let Some(x) = done(vm, i, v, out) {
                return Ok(Some(x));
            }
        }
        return Ok(None);
    }
    for (i, v) in vm.elems(a.this)?.into_iter().enumerate() {
        let out = vm.call(&a[0], &a[1], &[v.clone(), i.into(), a.this.clone()])?;
        if let Some(x) = done(vm, i, v, out) {
            return Ok(Some(x));
        }
    }
    Ok(None)
}

/// Verändert die Einträge von `this`, auch wenn es nur wie ein Feld aussieht.
fn change<T>(vm: &mut Vm, this: &Val, f: impl FnOnce(&mut Vec<Val>) -> T) -> Res<T> {
    if let Some(r) = vm.array_this(this) {
        if vm.o(r).fixed > 0 {
            return vm.type_error("Cannot add property, object is not extensible");
        }
        if let Kind::Array(l) = &mut vm.m(r).kind {
            return Ok(f(l));
        }
    }
    let mut l = vm.elems(this)?;
    let old = l.len();
    let out = f(&mut l);
    let n = l.len();
    for (i, v) in l.into_iter().enumerate() {
        vm.set_index(this, &i.into(), v)?;
    }
    for i in n..old {
        let k = vm.names.key(&i.to_string());
        vm.delete(this, k)?;
    }
    vm.set(this, LENGTH, n.into())?;
    Ok(out)
}

/// Einträge samt Lücken
fn holes(vm: &mut Vm, v: &Val) -> Res<Vec<Val>> {
    match vm.array_this(v).map(|r| &vm.o(r).kind) {
        Some(Kind::Array(l)) => Ok(l.clone()),
        _ => vm.elems(v),
    }
}

fn find_at(vm: &mut Vm, a: &Args, same: fn(&Val, &Val) -> bool) -> Res<Option<usize>> {
    if let Some(r) = vm.array_this(a.this) {
        let n = if let Kind::Array(l) = &vm.o(r).kind { l.len() } else { 0 };
        let from = vm.rel(&a[1], n, 0)?;
        if let Kind::Array(l) = &vm.o(r).kind {
            return Ok(l.iter().skip(from).position(|v| same(v, &a[0])).map(|i| i + from));
        }
    }
    let l = vm.elems(a.this)?;
    let from = vm.rel(&a[1], l.len(), 0)?;
    Ok(l.iter().skip(from).position(|v| same(v, &a[0])).map(|i| i + from))
}

fn sort(vm: &mut Vm, l: Vec<Val>, f: &Val) -> Res<Vec<Val>> {
    let (mut l, undef): (Vec<Val>, Vec<Val>) = l.into_iter().partition(|v| !matches!(v, Val::Undef | Val::Empty));
    if f.is_nullish() {
        let mut keyed: Vec<(Rc<Text>, Val)> = l.into_iter().map(|v| Ok((vm.to_str(&v)?, v))).collect::<Res<_>>()?;
        keyed.sort_by(|a, b| if a.0.is_ascii() && b.0.is_ascii() { (**a.0).cmp(&**b.0) } else { a.0.wide().cmp(b.0.wide()) });
        l = keyed.into_iter().map(|k| k.1).collect();
    } else {
        // Eigenes Mischsortieren: Es bleibt stabil und verträgt unlogische Vergleiche.
        let mut width = 1;
        while width < l.len() {
            let mut out = Vec::with_capacity(l.len());
            for pair in l.chunks(width * 2) {
                let (a, b) = pair.split_at(width.min(pair.len()));
                let (mut i, mut j) = (0, 0);
                while i < a.len() && j < b.len() {
                    let c = vm.call(f, &Val::Undef, &[a[i].clone(), b[j].clone()])?;
                    if vm.to_num(&c)? > 0.0 {
                        out.push(b[j].clone());
                        j += 1;
                    } else {
                        out.push(a[i].clone());
                        i += 1;
                    }
                }
                out.extend_from_slice(&a[i..]);
                out.extend_from_slice(&b[j..]);
            }
            l = out;
            width *= 2;
        }
    }
    l.extend(undef.into_iter().map(|_| Val::Undef));
    Ok(l)
}

/// Geht einen Lauf durch und schließt ihn, sobald `f` scheitert.
fn each(vm: &mut Vm, v: &Val, mut f: impl FnMut(&mut Vm, Val) -> Res<()>) -> Res<()> {
    let it = vm.open(v)?;
    while let Some(v) = vm.step(it)? {
        if let Err(e) = f(vm, v) {
            let _ = vm.close(it);
            return Err(e);
        }
    }
    Ok(())
}

fn array_from(vm: &mut Vm, a: &Args) -> R {
    let f = a[1].clone();
    if a[0].is_nullish() {
        return vm.type_error("undefined is not iterable");
    }
    let it = vm.get(&a[0], ITERATOR)?;
    if !it.is_nullish() {
        let mut out = Vec::new();
        each(vm, &a[0], |vm, v| {
            let i = out.len();
            out.push(if f.is_nullish() { v } else { vm.call(&f, &a[2], &[v, i.into()])? });
            Ok(())
        })?;
        return Ok(vm.array(out));
    }
    let l = vm.elems(&a[0])?;
    let mut out = Vec::with_capacity(l.len());
    for (i, v) in l.into_iter().enumerate() {
        out.push(if f.is_nullish() { v } else { vm.call(&f, &a[2], &[v, i.into()])? });
    }
    Ok(vm.array(out))
}

fn is_array(vm: &Vm, v: &Val) -> bool {
    match v.obj().map(|r| vm.o(r)) {
        Some(o) => match o.kind {
            Kind::Array(_) => !o.list,
            Kind::Proxy(t, _) => is_array(vm, &Val::Obj(t)),
            _ => false,
        },
        None => false,
    }
}

fn arrays(vm: &mut Vm) {
    let p = vm.alloc(vm.protos.object, Kind::Array(Vec::new()));
    vm.protos.array = Some(p);
    let args = vm.object();
    vm.protos.arguments = Some(args);
    let c = vm.class("Array", 1, p, |vm, a| {
        let l = match a.list {
            [Val::Num(n)] => {
                if *n < 0.0 || n.fract() != 0.0 || *n > 4_294_967_295.0 {
                    return vm.range_error("Invalid array length");
                }
                vec![Val::Empty; (*n as usize).min(50_000_000)]
            }
            l => l.to_vec(),
        };
        let r = vm.array(l);
        if let (Val::Obj(r), Some(_)) = (&r, a.new) {
            vm.m(*r).proto = vm.proto_for(a.new, vm.protos.array)?;
        }
        Ok(r)
    });
    vm.method(c, "isArray", 1, |vm, a| Ok(is_array(vm, &a[0]).into()));
    vm.method(c, "from", 1, array_from);
    vm.method(c, "of", 0, |vm, a| Ok(vm.array(a.list.to_vec())));
    vm.method(p, "push", 1, |vm, a| if vm.array_this(a.this).is_none() {
        let n = vm.get(a.this, LENGTH)?;
        let n = vm.to_int(&n)?.clamp(0.0, 9_007_199_254_740_991.0);
        if n + a.list.len() as f64 > 9_007_199_254_740_991.0 {
            return vm.type_error("Pushing elements past the maximum array-like length");
        }
        for (i, v) in a.list.iter().enumerate() {
            vm.set_index(a.this, &Val::Num(n + i as f64), v.clone())?;
        }
        let n = Val::Num(n + a.list.len() as f64);
        vm.set(a.this, LENGTH, n.clone())?;
        Ok(n)
    } else { change(vm, a.this, |l| { l.extend_from_slice(a.list); l.len() }).map(Into::into) });
    vm.method(p, "pop", 0, |vm, a| change(vm, a.this, |l| l.pop().unwrap_or_default()));
    vm.method(p, "shift", 0, |vm, a| change(vm, a.this, |l| if l.is_empty() { Val::Undef } else { l.remove(0) }));
    vm.method(p, "unshift", 1, |vm, a| change(vm, a.this, |l| { l.splice(0..0, a.list.iter().cloned()); l.len() }).map(Into::into));
    vm.method(p, "reverse", 0, |vm, a| change(vm, a.this, |l| l.reverse()).map(|()| a.this.clone()));
    vm.method(p, "splice", 2, |vm, a| {
        let n = vm.get(a.this, LENGTH)?;
        let n = vm.to_int(&n)?.max(0.0) as usize;
        if a.list.is_empty() {
            return Ok(vm.array(Vec::new()));
        }
        let from = vm.rel(&a[0], n, 0)?;
        let count = if a.list.len() < 2 { n - from } else { vm.to_int(&a[1])?.clamp(0.0, (n - from) as f64) as usize };
        let out = change(vm, a.this, |l| l.splice(from..from + count, a.list.iter().skip(2).cloned()).collect::<Vec<_>>())?;
        Ok(vm.array(out))
    });
    vm.method(p, "slice", 2, |vm, a| {
        let l = holes(vm, a.this)?;
        let (from, to) = (vm.rel(&a[0], l.len(), 0)?, vm.rel(&a[1], l.len(), l.len())?);
        Ok(vm.array(if from < to { l[from..to].to_vec() } else { Vec::new() }))
    });
    vm.method(p, "concat", 1, |vm, a| {
        let mut out = Vec::new();
        for v in std::iter::once(a.this).chain(a.list) {
            if is_array(vm, v) { out.extend(holes(vm, v)?) } else { out.push(v.clone()) }
        }
        Ok(vm.array(out))
    });
    vm.method(p, "join", 1, |vm, a| {
        let sep = if matches!(a[0], Val::Undef) { ",".into() } else { vm.string(&a[0])? };
        // Felder, die sich selbst enthalten, enden hier statt nie.
        let mut out = String::new();
        for (i, v) in vm.elems(a.this)?.iter().enumerate() {
            if i > 0 {
                out.push_str(&sep);
            }
            if !v.is_nullish() {
                out.push_str(&vm.to_str(v)?);
            }
        }
        Ok(out.into())
    });
    vm.method(p, "toString", 0, |vm, a| {
        let j = vm.get_s(a.this, "join")?;
        vm.call(&j, a.this, &[])
    });
    vm.method(p, "indexOf", 1, |vm, a| Ok(find_at(vm, a, Vm::same)?.map_or(Val::Num(-1.0), Into::into)));
    vm.method(p, "includes", 1, |vm, a| Ok(find_at(vm, a, |x, y| Vm::same_value(x, y, true))?.is_some().into()));
    vm.method(p, "lastIndexOf", 1, |vm, a| Ok(vm.elems(a.this)?.iter().rposition(|v| Vm::same(v, &a[0])).map_or(Val::Num(-1.0), Into::into)));
    vm.method(p, "forEach", 1, |vm, a| walk(vm, a, |_, _, _, _| None).map(|_| Val::Undef));
    vm.method(p, "map", 1, |vm, a| {
        let mut out = Vec::new();
        walk(vm, a, |_, i, _, r| {
            out.resize(i, Val::Empty);
            out.push(r);
            None
        })?;
        Ok(vm.array(out))
    });
    vm.method(p, "filter", 1, |vm, a| {
        let mut out = Vec::new();
        walk(vm, a, |_, _, v, r| {
            if Vm::truthy(&r) {
                out.push(v);
            }
            None
        })?;
        Ok(vm.array(out))
    });
    vm.method(p, "some", 1, |vm, a| Ok(walk(vm, a, |_, _, _, r| Vm::truthy(&r).then_some(Val::Undef))?.is_some().into()));
    vm.method(p, "every", 1, |vm, a| Ok(walk(vm, a, |_, _, _, r| (!Vm::truthy(&r)).then_some(Val::Undef))?.is_none().into()));
    vm.method(p, "find", 1, |vm, a| Ok(walk(vm, a, |_, _, v, r| Vm::truthy(&r).then_some(v))?.unwrap_or_default()));
    vm.method(p, "findIndex", 1, |vm, a| Ok(walk(vm, a, |_, i, _, r| Vm::truthy(&r).then_some(i.into()))?.unwrap_or(Val::Num(-1.0))));
    vm.method(p, "reduce", 1, |vm, a| {
        vm.need_fn(&a[0])?;
        let mut l = vm.elems(a.this)?.into_iter().enumerate();
        let mut acc = match a.list.get(1) {
            Some(v) => v.clone(),
            None => match l.next() {
                Some(v) => v.1,
                None => return vm.type_error("Reduce of empty array with no initial value"),
            },
        };
        for (i, v) in l {
            acc = vm.call(&a[0], &Val::Undef, &[acc, v, i.into(), a.this.clone()])?;
        }
        Ok(acc)
    });
    vm.method(p, "reduceRight", 1, |vm, a| {
        vm.need_fn(&a[0])?;
        let mut l = vm.elems(a.this)?.into_iter().enumerate().rev();
        let mut acc = match a.list.get(1) {
            Some(v) => v.clone(),
            None => match l.next() {
                Some(v) => v.1,
                None => return vm.type_error("Reduce of empty array with no initial value"),
            },
        };
        for (i, v) in l {
            acc = vm.call(&a[0], &Val::Undef, &[acc, v, i.into(), a.this.clone()])?;
        }
        Ok(acc)
    });
    vm.method(p, "sort", 1, |vm, a| {
        let l = vm.elems(a.this)?;
        let l = sort(vm, l, &a[0])?;
        change(vm, a.this, |x| *x = l)?;
        Ok(a.this.clone())
    });
    vm.method(p, "fill", 1, |vm, a| {
        let n = vm.get(a.this, LENGTH)?;
        let n = vm.to_int(&n)?.max(0.0) as usize;
        let (from, to) = (vm.rel(&a[1], n, 0)?, vm.rel(&a[2], n, n)?);
        change(vm, a.this, |l| l.iter_mut().take(to).skip(from).for_each(|v| *v = a[0].clone()))?;
        Ok(a.this.clone())
    });
    fn flat(vm: &mut Vm, l: Vec<Val>, depth: f64, out: &mut Vec<Val>) -> Res<()> {
        for v in l {
            if depth >= 1.0 && is_array(vm, &v) {
                let l = vm.list(&v)?;
                flat(vm, l, depth.min(500.0) - 1.0, out)?;
            } else {
                out.push(v);
            }
        }
        Ok(())
    }
    vm.method(p, "flat", 0, |vm, a| {
        let d = if matches!(a[0], Val::Undef) { 1.0 } else { vm.to_num(&a[0])? };
        let (l, mut out) = (vm.elems(a.this)?, Vec::new());
        flat(vm, l, d, &mut out)?;
        Ok(vm.array(out))
    });
    for (name, mode) in [("keys", 0u8), ("values", 1), ("entries", 2)] {
        let k = vm.names.key(name);
        let f = vm.native_with(name, 0, |vm, a| {
            let Val::Num(m) = a.data[0] else { return Ok(Val::Undef) };
            let Val::Obj(r) = a.this else { return vm.type_error("not an array") };
            Ok(vm.iter(Source::List(*r, 0, m as u8)).into())
        }, vec![usize::from(mode).into()]);
        vm.put_hidden(p, k, f.into());
        if mode == 1 {
            vm.put_hidden(p, ITERATOR, f.into());
            vm.put_hidden(args, ITERATOR, f.into());
        }
    }
}

// --- Objekte und Funktionen ----------------------------------------------------------------------

fn to_object(vm: &mut Vm, v: &Val) -> Res<Ref> {
    Ok(match v {
        Val::Obj(r) => *r,
        Val::Undef | Val::Null | Val::Empty => return vm.type_error("Cannot convert undefined or null to object"),
        v => {
            let p = vm.proto_of(v);
            vm.alloc(p, Kind::Boxed(v.clone()))
        }
    })
}

fn describe_prop(vm: &mut Vm, p: Option<(Slot, u8)>) -> Val {
    let Some((s, flags)) = p else { return Val::Undef };
    let d = vm.object();
    match s {
        Slot::Val(v) => {
            vm.put(d, VALUE, v);
            vm.put(d, WRITABLE, (flags & WRITE != 0).into());
        }
        Slot::Cell(c) => {
            let v = c.borrow().clone();
            vm.put(d, VALUE, v);
            vm.put(d, WRITABLE, true.into());
        }
        Slot::Acc(g, s) => {
            vm.put(d, GET, g.map_or(Val::Undef, Val::Obj));
            vm.put(d, SET, s.map_or(Val::Undef, Val::Obj));
        }
    }
    vm.put(d, ENUMERABLE, (flags & ENUM != 0).into());
    vm.put(d, CONFIGURABLE, (flags & CONFIG != 0).into());
    d.into()
}

fn own_prop(vm: &mut Vm, r: Ref, k: PropKey) -> R {
    if let Kind::Proxy(t, h) = vm.o(r).kind {
        let h = Val::Obj(h);
        let trap = vm.get_s(&h, "getOwnPropertyDescriptor")?;
        if trap.is_nullish() {
            return own_prop(vm, t, k);
        }
        let k = vm.key_val(k);
        return vm.call(&trap, &h, &[t.into(), k]);
    }
    let p = vm.own(r, k);
    Ok(describe_prop(vm, p))
}

fn define(vm: &mut Vm, r: Ref, k: PropKey, d: &Val) -> Res<bool> {
    let Val::Obj(dr) = d else { return vm.type_error("Property description must be an object") };
    if let Kind::Proxy(t, h) = vm.o(r).kind {
        let h = Val::Obj(h);
        let trap = vm.get_s(&h, "defineProperty")?;
        if trap.is_nullish() {
            return define(vm, t, k, d);
        }
        let k = vm.key_val(k);
        return vm.call(&trap, &h, &[t.into(), k, d.clone()]).map(|v| Vm::truthy(&v));
    }
    let old = vm.own(r, k);
    if let Some((slot, had)) = old.as_ref().filter(|o| o.1 & CONFIG == 0) {
        // Festgelegtes darf nur noch bestätigt werden; was nicht genannt ist, stört nicht. Schreibbares darf noch schreibgeschützt werden.
        for (name, bit) in [(WRITABLE, WRITE), (ENUMERABLE, ENUM), (CONFIGURABLE, CONFIG)] {
            if vm.has(*dr, name)? {
                let want = Vm::truthy(&vm.get(d, name)?);
                if want != (had & bit != 0) && (want || bit != WRITE) {
                    return Ok(false);
                }
            }
        }
        for (name, first) in [(GET, true), (SET, false)] {
            if vm.has(*dr, name)? {
                let f = vm.get(d, name)?.obj();
                if !matches!(slot, Slot::Acc(a, b) if f == if first { *a } else { *b }) {
                    return Ok(false);
                }
            }
        }
        if had & WRITE == 0 {
            if vm.has(*dr, VALUE)? {
                let v = vm.get(d, VALUE)?;
                return Ok(matches!(slot, Slot::Val(o) if Vm::same_value(o, &v, false)));
            }
            return Ok(true);
        }
    }
    if old.is_none() && vm.o(r).fixed > 0 {
        return Ok(false);
    }
    let mut flags = old.as_ref().map_or(0, |o| o.1);
    for (name, bit) in [(WRITABLE, WRITE), (ENUMERABLE, ENUM), (CONFIGURABLE, CONFIG)] {
        if vm.has(*dr, name)? {
            let v = vm.get(d, name)?;
            flags = if Vm::truthy(&v) { flags | bit } else { flags & !bit };
        }
    }
    let (g, s) = (vm.has(*dr, GET)?, vm.has(*dr, SET)?);
    if g || s {
        let (mut a, mut b) = if let Some((Slot::Acc(a, b), _)) = old { (a, b) } else { (None, None) };
        if g {
            a = vm.get(d, GET)?.obj();
        }
        if s {
            b = vm.get(d, SET)?.obj();
        }
        vm.m(r).props.put(k, Slot::Acc(a, b), flags & !WRITE);
        return Ok(true);
    }
    let v = if vm.has(*dr, VALUE)? {
        Some(vm.get(d, VALUE)?)
    } else {
        match &old {
            Some((Slot::Val(v), _)) => Some(v.clone()),
            Some((Slot::Acc(..), _)) => None,
            _ => Some(Val::Undef),
        }
    };
    match v {
        // Listenplätze ohne Besonderheiten bleiben im Feld.
        Some(v) if matches!(vm.o(r).kind, Kind::Array(_)) && (k == LENGTH || vm.names.index(k).is_some()) => vm.set_ref(r, k, v, &Val::Obj(r))?,
        Some(v) => vm.m(r).props.put(k, Slot::Val(v), flags),
        None => {
            if let Some((s, _)) = old {
                vm.m(r).props.put(k, s, flags);
            }
        }
    }
    Ok(true)
}

fn define_all(vm: &mut Vm, r: Ref, from: &Val) -> Res<()> {
    let Val::Obj(f) = from else { return Ok(()) };
    for k in vm.keys(*f, false, true)? {
        let d = vm.get(from, k)?;
        if !define(vm, r, k, &d)? {
            let n = vm.names.text(k);
            return vm.type_error(&format!("Cannot redefine property: {n}"));
        }
    }
    Ok(())
}

fn tag(vm: &mut Vm, v: &Val) -> Res<String> {
    let own = if v.is_nullish() { Val::Undef } else { vm.get(v, TO_STRING_TAG)? };
    if let Val::Str(s) = own {
        return Ok(format!("[object {}]", &**s));
    }
    Ok(match v {
        Val::Null => "[object Null]",
        Val::Bool(_) => "[object Boolean]",
        Val::Num(_) => "[object Number]",
        Val::Str(_) => "[object String]",
        Val::Obj(r) => match &vm.o(*r).kind {
            Kind::Array(_) if !vm.o(*r).list => "[object Array]",
            Kind::Array(_) => "[object Arguments]",
            Kind::Func(_) | Kind::Native { .. } | Kind::Bound { .. } => "[object Function]",
            Kind::Date(_) => "[object Date]",
            Kind::Regex(..) => "[object RegExp]",
            Kind::Error => "[object Error]",
            Kind::Boxed(Val::Str(_)) => "[object String]",
            Kind::Boxed(Val::Num(_)) => "[object Number]",
            Kind::Boxed(Val::Bool(_)) => "[object Boolean]",
            _ => "[object Object]",
        },
        _ => "[object Undefined]",
    }
    .into())
}

fn entries(vm: &mut Vm, v: &Val, mode: u8) -> R {
    let r = to_object(vm, v)?;
    let mut out = Vec::new();
    for k in vm.keys(r, false, false)? {
        let name = vm.key_val(k);
        if mode == 0 {
            out.push(name);
            continue;
        }
        let x = vm.get_ref(r, k, &Val::Obj(r))?;
        out.push(if mode == 1 { x } else { vm.array(vec![name, x]) });
    }
    Ok(vm.array(out))
}

fn objects(vm: &mut Vm) {
    let Some(p) = vm.protos.object else { return };
    let c = vm.class("Object", 1, p, |vm, a| {
        if a[0].is_nullish() {
            let proto = vm.proto_for(a.new, vm.protos.object)?;
            return Ok(vm.alloc(proto, Kind::Plain).into());
        }
        to_object(vm, &a[0]).map(Into::into)
    });
    vm.method(c, "keys", 1, |vm, a| entries(vm, &a[0], 0));
    vm.method(c, "values", 1, |vm, a| entries(vm, &a[0], 1));
    vm.method(c, "entries", 1, |vm, a| entries(vm, &a[0], 2));
    vm.method(c, "assign", 2, |vm, a| {
        let r = to_object(vm, &a[0])?;
        for s in a.list.iter().skip(1) {
            let from = match s {
                Val::Obj(o) => *o,
                Val::Str(_) => to_object(vm, s)?,
                _ => continue,
            };
            for k in vm.keys(from, false, true)? {
                let v = vm.get_ref(from, k, &Val::Obj(from))?;
                vm.set_ref(r, k, v, &Val::Obj(r))?;
            }
        }
        Ok(r.into())
    });
    vm.method(c, "create", 2, |vm, a| {
        if !matches!(a[0], Val::Obj(_) | Val::Null) {
            return vm.type_error("Object prototype may only be an Object or null");
        }
        let r = vm.alloc(a[0].obj(), Kind::Plain);
        define_all(vm, r, &a[1])?;
        Ok(r.into())
    });
    vm.method(c, "getPrototypeOf", 1, |vm, a| Ok(match &a[0] {
        Val::Obj(r) => vm.parent(*r).map_or(Val::Null, Val::Obj),
        v => vm.proto_of(v).map_or(Val::Null, Val::Obj),
    }));
    vm.method(c, "setPrototypeOf", 2, |vm, a| {
        if let Val::Obj(r) = a[0] {
            vm.m(r).proto = a[1].obj();
        }
        Ok(a[0].clone())
    });
    vm.method(c, "defineProperty", 3, |vm, a| {
        let Val::Obj(r) = a[0] else { return vm.type_error("Object.defineProperty called on non-object") };
        let k = vm.to_key(&a[1])?;
        if !define(vm, r, k, &a[2])? {
            let n = vm.names.text(k);
            return vm.type_error(&format!("Cannot redefine property: {n}"));
        }
        Ok(a[0].clone())
    });
    vm.method(c, "defineProperties", 2, |vm, a| {
        let Val::Obj(r) = a[0] else { return vm.type_error("Object.defineProperties called on non-object") };
        define_all(vm, r, &a[1])?;
        Ok(a[0].clone())
    });
    vm.method(c, "getOwnPropertyNames", 1, |vm, a| {
        let r = to_object(vm, &a[0])?;
        let l = vm.keys(r, true, false)?.into_iter().map(|k| vm.key_val(k)).collect();
        Ok(vm.array(l))
    });
    vm.method(c, "getOwnPropertySymbols", 1, |vm, a| {
        let r = to_object(vm, &a[0])?;
        let l = vm.keys(r, true, true)?.into_iter().filter(|k| vm.names.is_symbol(*k)).map(Val::Sym).collect();
        Ok(vm.array(l))
    });
    vm.method(c, "getOwnPropertyDescriptor", 2, |vm, a| {
        let r = to_object(vm, &a[0])?;
        let k = vm.to_key(&a[1])?;
        own_prop(vm, r, k)
    });
    vm.method(c, "getOwnPropertyDescriptors", 1, |vm, a| {
        let r = to_object(vm, &a[0])?;
        let out = vm.object();
        for k in vm.keys(r, true, true)? {
            let d = own_prop(vm, r, k)?;
            vm.put(out, k, d);
        }
        Ok(out.into())
    });
    vm.method(c, "is", 2, |_, a| Ok(Vm::same_value(&a[0], &a[1], false).into()));
    vm.method(c, "freeze", 1, |vm, a| {
        if let Val::Obj(r) = a[0] {
            vm.m(r).fixed = 2;
            let keys: Vec<PropKey> = vm.o(r).props.iter().map(|k| k.0).collect();
            for k in keys {
                if let Some(s) = vm.m(r).props.get_mut(k) {
                    s.1 &= ENUM;
                }
            }
        }
        Ok(a[0].clone())
    });
    vm.method(c, "seal", 1, |vm, a| {
        if let Val::Obj(r) = a[0] {
            vm.m(r).fixed = vm.o(r).fixed.max(1);
        }
        Ok(a[0].clone())
    });
    vm.method(c, "preventExtensions", 1, |vm, a| {
        if let Val::Obj(r) = a[0] {
            vm.m(r).fixed = vm.o(r).fixed.max(1);
        }
        Ok(a[0].clone())
    });
    vm.method(c, "isFrozen", 1, |vm, a| Ok(a[0].obj().is_none_or(|r| vm.o(r).fixed == 2).into()));
    vm.method(c, "isSealed", 1, |vm, a| Ok(a[0].obj().is_none_or(|r| vm.o(r).fixed > 0).into()));
    vm.method(c, "isExtensible", 1, |vm, a| Ok(a[0].obj().is_some_and(|r| vm.o(r).fixed == 0).into()));
    vm.method(c, "fromEntries", 1, |vm, a| {
        let out = vm.object();
        for e in vm.list(&a[0])? {
            let (k, v) = (vm.at(&e, 0)?, vm.at(&e, 1)?);
            let k = vm.to_key(&k)?;
            vm.put(out, k, v);
        }
        Ok(out.into())
    });
    vm.method(p, "hasOwnProperty", 1, |vm, a| {
        let k = vm.to_key(&a[0])?;
        let r = to_object(vm, a.this)?;
        own_prop(vm, r, k).map(|d| (!d.is_nullish()).into())
    });
    vm.method(c, "hasOwn", 2, |vm, a| {
        let r = to_object(vm, &a[0])?;
        let k = vm.to_key(&a[1])?;
        own_prop(vm, r, k).map(|d| (!d.is_nullish()).into())
    });
    vm.method(p, "isPrototypeOf", 1, |vm, a| {
        let mut r = a[0].obj().and_then(|r| vm.parent(r));
        while let Some(x) = r {
            if a.this.obj() == Some(x) {
                return Ok(true.into());
            }
            r = vm.parent(x);
        }
        Ok(false.into())
    });
    vm.method(p, "propertyIsEnumerable", 1, |vm, a| {
        let k = vm.to_key(&a[0])?;
        let r = to_object(vm, a.this)?;
        Ok(vm.own(r, k).is_some_and(|p| p.1 & ENUM != 0).into())
    });
    vm.method(p, "toString", 0, |vm, a| tag(vm, a.this).map(Into::into));
    vm.method(p, "toLocaleString", 0, |vm, a| vm.to_str(a.this).map(Val::Str));
    vm.method(p, "valueOf", 0, |vm, a| to_object(vm, a.this).map(Into::into));
    let g = vm.native("get __proto__", 0, |vm, a| Ok(match a.this {
        Val::Obj(r) => vm.parent(*r).map_or(Val::Null, Val::Obj),
        v => vm.proto_of(v).map_or(Val::Null, Val::Obj),
    }));
    let s = vm.native("set __proto__", 1, |vm, a| {
        if let (Val::Obj(r), Val::Obj(_) | Val::Null) = (a.this, &a[0]) {
            vm.m(*r).proto = a[0].obj();
        }
        Ok(Val::Undef)
    });
    vm.m(p).props.put(PROTO, Slot::Acc(Some(g), Some(s)), CONFIG);
}

fn functions(vm: &mut Vm) {
    let Some(p) = vm.protos.function else { return };
    vm.class("Function", 1, p, |vm, a| {
        let mut l = a.list.iter().map(|v| vm.string(v)).collect::<Res<Vec<_>>>()?;
        let body = l.pop().unwrap_or_default();
        vm.new_function(&l.join(","), &body, "function")
    });
    macro_rules! special {
        ($i:literal, $name:literal, $head:literal) => {{
            let q = vm.alloc(Some(p), Kind::Plain);
            let c = vm.native($name, 1, |vm, a| {
                let mut l = a.list.iter().map(|v| vm.string(v)).collect::<Res<Vec<_>>>()?;
                let body = l.pop().unwrap_or_default();
                vm.new_function(&l.join(","), &body, $head)
            });
            if let Kind::Native { new, .. } = &mut vm.m(c).kind {
                *new = true;
            }
            vm.m(c).props.put(PROTOTYPE, Slot::Val(q.into()), 0);
            vm.put_hidden(q, CONSTRUCTOR, c.into());
            vm.put_hidden(q, TO_STRING_TAG, $name.into());
            vm.protos.special[$i] = Some(q);
        }};
    }
    special!(0, "AsyncFunction", "async function");
    special!(1, "GeneratorFunction", "function*");
    special!(2, "AsyncGeneratorFunction", "async function*");
    vm.method(p, "call", 1, |vm, a| vm.call(a.this, &a[0], a.list.get(1..).unwrap_or(&[])));
    vm.method(p, "apply", 2, |vm, a| {
        let l = vm.elems(&a[1])?;
        vm.call(a.this, &a[0], &l)
    });
    vm.method(p, "bind", 1, |vm, a| {
        let Val::Obj(f) = a.this else { return vm.type_error("Bind must be called on a function") };
        if !vm.callable(a.this) {
            return vm.type_error("Bind must be called on a function");
        }
        let proto = vm.o(*f).proto;
        Ok(vm.alloc(proto, Kind::Bound { f: *f, this: a[0].clone(), args: a.list.get(1..).unwrap_or(&[]).to_vec() }).into())
    });
    vm.method(p, "toString", 0, |vm, a| {
        let Val::Obj(r) = a.this else { return vm.type_error("not a function") };
        if let Kind::Func(c) = &vm.o(*r).kind {
            if let Some(s) = c.proto.source.as_ref().filter(|s| !s.starts_with("// oxide")) {
                return Ok(s.get(c.proto.range.0..c.proto.range.1).unwrap_or("").into());
            }
        }
        let n = vm.get(a.this, NAME)?;
        let n = vm.string(&n)?;
        Ok(format!("function {n}() {{ [native code] }}").into())
    });
    let f = vm.native("[Symbol.hasInstance]", 1, |vm, a| {
        let Val::Obj(p) = vm.get(a.this, PROTOTYPE)? else { return Ok(false.into()) };
        let mut r = a[0].obj().and_then(|r| vm.parent(r));
        while let Some(x) = r {
            if x == p {
                return Ok(true.into());
            }
            r = vm.parent(x);
        }
        Ok(false.into())
    });
    let k = vm.names.key("%hasInstance");
    vm.put_hidden(p, k, f.into());
}

// --- Fehler, Zahlen, Wahrheitswerte, Symbole -----------------------------------------------------

fn errors(vm: &mut Vm) {
    let base = vm.object();
    vm.protos.error = Some(base);
    for name in ["Error", "TypeError", "RangeError", "SyntaxError", "ReferenceError", "EvalError", "URIError", "AggregateError"] {
        let p = if name == "Error" { base } else { vm.alloc(Some(base), Kind::Plain) };
        let c = vm.class(name, 1, p, |vm, a| {
            let first = usize::from(matches!(&a.data.first(), Some(Val::Bool(true))));
            let e = vm.alloc(vm.protos.error, Kind::Error);
            let proto = match a.new {
                Some(_) => vm.proto_for(a.new, vm.protos.error)?,
                None => a.data.get(1).and_then(Val::obj),
            };
            vm.m(e).proto = proto.or(vm.protos.error);
            if first == 1 {
                let l = vm.list(&a[0])?;
                let l = vm.array(l);
                vm.put_hidden(e, ERRORS, l);
            }
            if !matches!(a[first], Val::Undef) {
                let m = vm.to_str(&a[first])?;
                vm.put_hidden(e, MESSAGE, Val::Str(m));
            }
            if let Val::Obj(o) = a[first + 1] {
                if vm.has(o, CAUSE)? {
                    let c = vm.get(&a[first + 1], CAUSE)?;
                    vm.put_hidden(e, CAUSE, c);
                }
            }
            let e = Val::Obj(e);
            let n = vm.get(&e, NAME)?;
            let m = vm.get(&e, MESSAGE)?;
            let head = format!("{}: {}", vm.string(&n)?, vm.string(&m)?);
            let t = vm.trace(&head);
            if let Val::Obj(r) = e {
                vm.put_hidden(r, STACK, t.into());
            }
            Ok(e)
        });
        if let Kind::Native { data, .. } = &mut vm.m(c).kind {
            *data = Rc::new([(name == "AggregateError").into(), p.into()]);
        }
        if name != "Error" {
            let (g, k) = (vm.global, vm.names.key("Error"));
            vm.m(c).proto = vm.own(g, k).and_then(|p| if let Slot::Val(v) = p.0 { v.obj() } else { None });
        } else {
            vm.method(c, "captureStackTrace", 1, |vm, a| {
                if let Val::Obj(r) = a[0] {
                    let t = vm.trace("Error");
                    vm.put_hidden(r, STACK, t.into());
                }
                Ok(Val::Undef)
            });
        }
        vm.put_hidden(p, NAME, name.into());
        vm.put_hidden(p, MESSAGE, "".into());
    }
    vm.method(base, "toString", 0, |vm, a| {
        let (n, m) = (vm.get(a.this, NAME)?, vm.get(a.this, MESSAGE)?);
        let (n, m) = (if n.is_nullish() { "Error".into() } else { vm.string(&n)? }, if m.is_nullish() { String::new() } else { vm.string(&m)? });
        Ok(if m.is_empty() { n } else if n.is_empty() { m } else { format!("{n}: {m}") }.into())
    });
}

fn unbox(vm: &Vm, v: &Val) -> Val {
    match v {
        Val::Obj(r) => if let Kind::Boxed(b) = &vm.o(*r).kind { b.clone() } else { v.clone() },
        v => v.clone(),
    }
}

/// Ausgabe mit fester Zahl von Nachkommastellen; Rust rundet dabei exakt.
fn fixed(n: f64, digits: usize) -> String {
    if n.abs() >= 1e21 {
        return number_text(n);
    }
    let s = format!("{n:.digits$}");
    // Halbe werden in JavaScript aufgerundet, wenn sie genau darstellbar sind.
    let up = n.abs() * 10f64.powi(digits as i32);
    if up.fract() == 0.5 && up < 1e15 && format!("{:.1$}", n.abs(), digits + 60)[..].trim_end_matches('0').rsplit('.').next().is_some_and(|f| f.len() == digits + 1) {
        let r = (up.floor() + 1.0) / 10f64.powi(digits as i32);
        return format!("{}{r:.digits$}", if n < 0.0 { "-" } else { "" });
    }
    if s.bytes().all(|b| matches!(b, b'-' | b'0' | b'.')) { s.trim_start_matches('-').into() } else { s }
}

fn numbers(vm: &mut Vm) {
    let p = vm.alloc(vm.protos.object, Kind::Boxed(Val::Num(0.0)));
    vm.protos.number = Some(p);
    let c = vm.class("Number", 1, p, |vm, a| {
        let n = Val::Num(if a.list.is_empty() { 0.0 } else { vm.to_num(&a[0])? });
        Ok(if a.new.is_some() { vm.alloc(vm.protos.number, Kind::Boxed(n)).into() } else { n })
    });
    for (k, v) in [("MAX_SAFE_INTEGER", 9_007_199_254_740_991.0), ("MIN_SAFE_INTEGER", -9_007_199_254_740_991.0), ("MAX_VALUE", f64::MAX), ("MIN_VALUE", 5e-324), ("EPSILON", f64::EPSILON), ("POSITIVE_INFINITY", f64::INFINITY), ("NEGATIVE_INFINITY", f64::NEG_INFINITY), ("NaN", f64::NAN)] {
        let k = vm.names.key(k);
        vm.m(c).props.put(k, Slot::Val(Val::Num(v)), 0);
    }
    vm.method(c, "isInteger", 1, |_, a| Ok(matches!(a[0], Val::Num(n) if n.is_finite() && n.fract() == 0.0).into()));
    vm.method(c, "isSafeInteger", 1, |_, a| Ok(matches!(a[0], Val::Num(n) if n.fract() == 0.0 && n.abs() <= 9_007_199_254_740_991.0).into()));
    vm.method(c, "isFinite", 1, |_, a| Ok(matches!(a[0], Val::Num(n) if n.is_finite()).into()));
    vm.method(c, "isNaN", 1, |_, a| Ok(matches!(a[0], Val::Num(n) if n.is_nan()).into()));
    let g = vm.global;
    vm.method(g, "isNaN", 1, |vm, a| Ok(vm.to_num(&a[0])?.is_nan().into()));
    vm.method(g, "isFinite", 1, |vm, a| Ok(vm.to_num(&a[0])?.is_finite().into()));
    for on in [g, c] {
        vm.method(on, "parseFloat", 1, |vm, a| {
            let s = vm.to_str(&a[0])?;
            let s = s.trim_start();
            let b = s.as_bytes();
            let mut i = usize::from(matches!(b.first(), Some(b'+' | b'-')));
            if s[i..].starts_with("Infinity") {
                return Ok(Val::Num(if b[0] == b'-' { f64::NEG_INFINITY } else { f64::INFINITY }));
            }
            let digits = |i: &mut usize| while b.get(*i).is_some_and(u8::is_ascii_digit) { *i += 1 };
            digits(&mut i);
            if b.get(i) == Some(&b'.') {
                i += 1;
                digits(&mut i);
            }
            if matches!(b.get(i), Some(b'e' | b'E')) {
                let mut j = i + 1 + usize::from(matches!(b.get(i + 1), Some(b'+' | b'-')));
                if b.get(j).is_some_and(u8::is_ascii_digit) {
                    digits(&mut j);
                    i = j;
                }
            }
            Ok(Val::Num(s[..i].parse().unwrap_or(f64::NAN)))
        });
        vm.method(on, "parseInt", 2, |vm, a| {
            let s = vm.to_str(&a[0])?;
            let mut radix = vm.to_i32(&a[1])? as u32;
            let mut s = s.trim();
            let neg = s.starts_with('-');
            s = s.strip_prefix(['-', '+']).unwrap_or(s);
            if (radix == 0 || radix == 16) && (s.starts_with("0x") || s.starts_with("0X")) {
                s = &s[2..];
                radix = 16;
            }
            let radix = if radix == 0 { 10 } else { radix };
            if !(2..=36).contains(&radix) {
                return Ok(Val::Num(f64::NAN));
            }
            let digits: Vec<u32> = s.chars().map_while(|c| c.to_digit(radix)).collect();
            if digits.is_empty() {
                return Ok(Val::Num(f64::NAN));
            }
            let n = if radix == 10 { s[..digits.len()].parse().unwrap_or(f64::NAN) } else { digits.iter().fold(0.0, |n, d| n * f64::from(radix) + f64::from(*d)) };
            Ok(Val::Num(if neg { -n } else { n }))
        });
    }
    vm.method(p, "toString", 1, |vm, a| {
        let v = unbox(vm, a.this);
        let n = vm.to_num(&v)?;
        let r = if matches!(a[0], Val::Undef) { 10.0 } else { vm.to_int(&a[0])? };
        if !(2.0..=36.0).contains(&r) {
            return vm.range_error("toString() radix must be between 2 and 36");
        }
        Ok(radix_text(n, r as u32).into())
    });
    vm.method(p, "valueOf", 0, |vm, a| Ok(unbox(vm, a.this)));
    vm.method(p, "toFixed", 1, |vm, a| {
        let v = unbox(vm, a.this);
        let (n, d) = (vm.to_num(&v)?, vm.to_int(&a[0])?);
        if !(0.0..=100.0).contains(&d) {
            return vm.range_error("toFixed() digits argument must be between 0 and 100");
        }
        Ok(if n.is_finite() { fixed(n, d as usize) } else { number_text(n) }.into())
    });
    vm.method(p, "toPrecision", 1, |vm, a| {
        let v = unbox(vm, a.this);
        let n = vm.to_num(&v)?;
        if matches!(a[0], Val::Undef) || !n.is_finite() {
            return Ok(number_text(n).into());
        }
        let d = vm.to_int(&a[0])?.clamp(1.0, 100.0) as i32;
        let e = if n == 0.0 { 0 } else { format!("{:.*e}", d as usize - 1, n).split_once('e').and_then(|e| e.1.parse().ok()).unwrap_or(0) };
        if e < -6 || e >= d {
            let s = format!("{:.*e}", d as usize - 1, n);
            let (m, x) = s.split_once('e').unwrap_or((&s, "0"));
            return Ok(format!("{m}e{}{x}", if x.starts_with('-') { "" } else { "+" }).into());
        }
        Ok(format!("{:.*}", (d - 1 - e).max(0) as usize, n).into())
    });
    vm.method(p, "toExponential", 1, |vm, a| {
        let v = unbox(vm, a.this);
        let n = vm.to_num(&v)?;
        let s = if matches!(a[0], Val::Undef) { format!("{n:e}") } else { let d = vm.to_int(&a[0])?.clamp(0.0, 100.0) as usize; format!("{n:.d$e}") };
        let (m, x) = s.split_once('e').unwrap_or((&s, "0"));
        Ok(format!("{m}e{}{x}", if x.starts_with('-') { "" } else { "+" }).into())
    });
    let b = vm.alloc(vm.protos.object, Kind::Boxed(Val::Bool(false)));
    vm.protos.boolean = Some(b);
    vm.class("Boolean", 1, b, |vm, a| {
        let v = Val::Bool(Vm::truthy(&a[0]));
        Ok(if a.new.is_some() { vm.alloc(vm.protos.boolean, Kind::Boxed(v)).into() } else { v })
    });
    vm.method(b, "toString", 0, |vm, a| { let v = unbox(vm, a.this); vm.to_str(&v).map(Val::Str) });
    vm.method(b, "valueOf", 0, |vm, a| Ok(unbox(vm, a.this)));
}

fn symbols(vm: &mut Vm) {
    let p = vm.object();
    vm.protos.symbol = Some(p);
    let c = vm.class("Symbol", 0, p, |vm, a| {
        let t = if matches!(a[0], Val::Undef) { String::new() } else { vm.string(&a[0])? };
        Ok(Val::Sym(vm.names.symbol(&t)))
    });
    for (n, k) in [("iterator", ITERATOR), ("asyncIterator", ASYNC_ITERATOR), ("hasInstance", HAS_INSTANCE), ("toPrimitive", TO_PRIMITIVE), ("toStringTag", TO_STRING_TAG), ("species", SPECIES)] {
        let n = vm.names.key(n);
        vm.m(c).props.put(n, Slot::Val(Val::Sym(k)), 0);
    }
    vm.method(p, "toString", 0, |vm, a| match unbox(vm, a.this) {
        Val::Sym(k) => Ok(format!("Symbol({})", vm.names.text(k)).into()),
        _ => vm.type_error("not a symbol"),
    });
    vm.method(p, "valueOf", 0, |vm, a| Ok(unbox(vm, a.this)));
    let k = vm.names.key("description");
    vm.getter(p, k, |vm, a| match unbox(vm, a.this) {
        Val::Sym(k) => Ok((&*vm.names.text(k)).into()),
        _ => Ok(Val::Undef),
    });
    vm.m(p).props.put(TO_STRING_TAG, Slot::Val("Symbol".into()), CONFIG);
}

fn math(vm: &mut Vm) {
    let m = vm.object();
    let (g, k) = (vm.global, vm.names.key("Math"));
    vm.put_hidden(g, k, m.into());
    for (k, v) in [("PI", std::f64::consts::PI), ("E", std::f64::consts::E), ("LN2", std::f64::consts::LN_2), ("LN10", std::f64::consts::LN_10), ("LOG2E", std::f64::consts::LOG2_E), ("LOG10E", std::f64::consts::LOG10_E), ("SQRT2", std::f64::consts::SQRT_2), ("SQRT1_2", std::f64::consts::FRAC_1_SQRT_2)] {
        let k = vm.names.key(k);
        vm.m(m).props.put(k, Slot::Val(Val::Num(v)), 0);
    }
    vm.m(m).props.put(TO_STRING_TAG, Slot::Val("Math".into()), CONFIG);
    macro_rules! one {
        ($($n:literal => $f:expr),* $(,)?) => {
            $(vm.method(m, $n, 1, |vm, a| { let f: fn(f64) -> f64 = $f; Ok(Val::Num(f(vm.to_num(&a[0])?))) });)*
        };
    }
    one! {
        "abs" => f64::abs, "floor" => f64::floor, "ceil" => f64::ceil, "trunc" => f64::trunc, "sqrt" => f64::sqrt, "cbrt" => f64::cbrt,
        "sin" => f64::sin, "cos" => f64::cos, "tan" => f64::tan, "asin" => f64::asin, "acos" => f64::acos, "atan" => f64::atan,
        "sinh" => f64::sinh, "cosh" => f64::cosh, "tanh" => f64::tanh, "asinh" => f64::asinh, "acosh" => f64::acosh, "atanh" => f64::atanh,
        "exp" => f64::exp, "expm1" => f64::exp_m1, "log" => f64::ln, "log2" => f64::log2, "log10" => f64::log10, "log1p" => f64::ln_1p,
        "sign" => |n| if n == 0.0 || n.is_nan() { n } else { n.signum() },
        "round" => |n| if n.fract() == 0.0 { n } else { (n + 0.5).floor() },
        "fround" => |n| f64::from(n as f32),
        "clz32" => |n| f64::from((n as i64 as u32).leading_zeros()),
    }
    vm.method(m, "atan2", 2, |vm, a| Ok(Val::Num(vm.to_num(&a[0])?.atan2(vm.to_num(&a[1])?))));
    vm.method(m, "pow", 2, |vm, a| Ok(Val::Num(vm.to_num(&a[0])?.powf(vm.to_num(&a[1])?))));
    vm.method(m, "imul", 2, |vm, a| Ok(Val::Num(f64::from(vm.to_i32(&a[0])?.wrapping_mul(vm.to_i32(&a[1])?)))));
    vm.method(m, "hypot", 2, |vm, a| Ok(Val::Num(a.list.iter().try_fold(0.0, |s, v| vm.to_num(v).map(|n| s + n * n))?.sqrt())));
    vm.method(m, "max", 2, |vm, a| Ok(Val::Num(a.list.iter().try_fold(f64::NEG_INFINITY, |s, v| vm.to_num(v).map(|n| if n.is_nan() || s.is_nan() { f64::NAN } else { s.max(n) }))?)));
    vm.method(m, "min", 2, |vm, a| Ok(Val::Num(a.list.iter().try_fold(f64::INFINITY, |s, v| vm.to_num(v).map(|n| if n.is_nan() || s.is_nan() { f64::NAN } else { s.min(n) }))?)));
    vm.method(m, "random", 0, |vm, _| Ok(Val::Num(vm.random())));
}

impl Vm {
    pub fn random(&mut self) -> f64 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        (self.seed.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 11) as f64 / (1u64 << 53) as f64
    }
}

// --- Zeichenketten -------------------------------------------------------------------------------

fn this_text(vm: &mut Vm, a: &Args) -> Res<Rc<Text>> {
    if a.this.is_nullish() {
        return vm.type_error("String.prototype method called on null or undefined");
    }
    let v = unbox(vm, a.this);
    vm.to_str(&v)
}

fn regex_of(vm: &Vm, v: &Val) -> Option<(Ref, Rc<Regex>)> {
    let r = v.obj()?;
    if let Kind::Regex(x, ..) = &vm.o(r).kind { Some((r, x.clone())) } else { None }
}

type Groups = Vec<Option<(usize, usize)>>;

fn match_array(vm: &mut Vm, t: &Rc<Text>, x: &Regex, g: &Groups) -> Val {
    let l: Vec<Val> = g.iter().map(|g| g.map_or(Val::Undef, |(a, b)| t.cut(a, b).into())).collect();
    let names = named(vm, x, &l);
    let r = vm.array(l);
    if let Val::Obj(r) = r {
        vm.put(r, INDEX, g[0].map_or(0, |g| g.0).into());
        vm.put(r, INPUT, Val::Str(t.clone()));
        vm.put(r, GROUPS, names);
        if x.indices {
            let l: Vec<Val> = g.iter().map(|g| g.map_or(Val::Undef, |(a, b)| vm.array(vec![a.into(), b.into()]))).collect();
            let i = vm.array(l);
            vm.put_s(r, "indices", i);
        }
    }
    r
}

fn named(vm: &mut Vm, x: &Regex, l: &[Val]) -> Val {
    if x.names.is_empty() {
        return Val::Undef;
    }
    let o = vm.alloc(None, Kind::Plain);
    for (n, i) in &x.names {
        vm.put_s(o, n, l[*i].clone());
    }
    o.into()
}

fn exec(vm: &mut Vm, r: Ref, x: &Regex, t: &Rc<Text>) -> Res<Option<Groups>> {
    let keep = x.global || x.sticky;
    let from = if keep { let l = vm.get_ref(r, LAST_INDEX, &Val::Obj(r))?; vm.to_int(&l)?.max(0.0) as usize } else { 0 };
    let g = if from > t.len16() { None } else { x.find(t.wide(), from) };
    if keep {
        let to = g.as_ref().and_then(|g| g[0]).map_or(0, |g| g.1);
        vm.set_ref(r, LAST_INDEX, to.into(), &Val::Obj(r))?;
    }
    Ok(g)
}

/// Alle Treffer nacheinander, ohne leere doppelt zu zählen
fn all_matches(x: &Regex, t: &Rc<Text>) -> Vec<Groups> {
    let (mut at, mut out) = (0, Vec::new());
    while at <= t.len16() {
        let Some(g) = x.find(t.wide(), at) else { break };
        let (a, b) = g[0].unwrap_or((at, at));
        at = if a == b { b + 1 } else { b };
        out.push(g);
    }
    out
}

/// Setzt `$1`, `$&`, `$<name>` in einen Ersatztext ein.
fn expand(vm: &mut Vm, with: &str, t: &Rc<Text>, l: &[Val], (a, b): (usize, usize), names: &Val) -> Res<String> {
    if !with.contains('$') {
        return Ok(with.into());
    }
    let mut out = String::new();
    let mut rest = with;
    while let Some(i) = rest.find('$') {
        out.push_str(&rest[..i]);
        let tail = &rest[i + 1..];
        let c = tail.chars().next();
        let mut used = 1;
        match c {
            Some('$') => out.push('$'),
            Some('&') => out.push_str(&t.cut(a, b)),
            Some('`') => out.push_str(&t.cut(0, a)),
            Some('\'') => out.push_str(&t.cut(b, usize::MAX)),
            Some('0'..='9') => {
                let two = tail.get(..2).and_then(|d| d.parse::<usize>().ok()).filter(|n| *n > 0 && *n < l.len());
                let one = tail[..1].parse::<usize>().ok().filter(|n| *n > 0 && *n < l.len());
                match (two, one) {
                    (Some(n), _) => {
                        used = 2;
                        if !l[n].is_nullish() {
                            out.push_str(&vm.to_str(&l[n])?);
                        }
                    }
                    (_, Some(n)) => if !l[n].is_nullish() { out.push_str(&vm.to_str(&l[n])?) },
                    _ => {
                        out.push('$');
                        used = 0;
                    }
                }
            }
            Some('<') if !names.is_nullish() && tail.contains('>') => {
                let end = tail.find('>').unwrap_or(1);
                let v = vm.get_s(names, &tail[1..end])?;
                if !v.is_nullish() {
                    out.push_str(&vm.to_str(&v)?);
                }
                used = end + 1;
            }
            _ => {
                out.push('$');
                used = 0;
            }
        }
        rest = &tail[used..];
    }
    out.push_str(rest);
    Ok(out)
}

fn replace(vm: &mut Vm, a: &Args, all: bool) -> R {
    let t = this_text(vm, a)?;
    let (mut found, mut names) = (Vec::new(), None);
    if let Some((r, x)) = regex_of(vm, &a[0]) {
        if x.global {
            found = all_matches(&x, &t);
            vm.set_ref(r, LAST_INDEX, 0usize.into(), &Val::Obj(r))?;
        } else {
            found.extend(exec(vm, r, &x, &t)?);
        }
        names = Some(x);
    } else {
        let s = vm.to_str(&a[0])?;
        let mut at = 0;
        while let Some(i) = t.get(at..).and_then(|r| r.find(&**s)) {
            let from = t.from_byte(at + i);
            found.push(vec![Some((from, from + s.len16()))]);
            at += i + s.len().max(t[at + i..].chars().next().map_or(1, char::len_utf8));
            if !all {
                break;
            }
        }
    }
    if found.is_empty() {
        return Ok(Val::Str(t));
    }
    let f = vm.callable(&a[1]);
    let with = if f { String::new() } else { vm.string(&a[1])? };
    let (mut out, mut at) = (String::new(), 0);
    for g in found {
        let (from, to) = g[0].unwrap_or((0, 0));
        out.push_str(&t.cut(at, from));
        let mut l: Vec<Val> = g.iter().map(|g| g.map_or(Val::Undef, |(a, b)| t.cut(a, b).into())).collect();
        let groups = names.as_ref().map_or(Val::Undef, |x| named(vm, x, &l));
        if f {
            l.extend([from.into(), Val::Str(t.clone())]);
            if !groups.is_nullish() {
                l.push(groups);
            }
            let r = vm.call(&a[1], &Val::Undef, &l)?;
            out.push_str(&vm.to_str(&r)?);
        } else {
            out.push_str(&expand(vm, &with, &t, &l, (from, to), &groups)?);
        }
        at = to;
    }
    out.push_str(&t.cut(at, usize::MAX));
    Ok(out.into())
}

fn split(vm: &mut Vm, a: &Args) -> R {
    let t = this_text(vm, a)?;
    let limit = if matches!(a[1], Val::Undef) { usize::MAX } else { vm.to_int(&a[1])? as usize };
    let mut out: Vec<Val> = Vec::new();
    if matches!(a[0], Val::Undef) {
        return Ok(vm.array(vec![Val::Str(t)]));
    }
    if let Some((_, x)) = regex_of(vm, &a[0]) {
        if t.is_empty() {
            let l = if x.find(&[], 0).is_some() { vec![] } else { vec![Val::Str(t)] };
            return Ok(vm.array(l));
        }
        let mut at = 0;
        for g in all_matches(&x, &t) {
            let (from, to) = g[0].unwrap_or((0, 0));
            if from == to && (from == 0 || from >= t.len16()) {
                continue;
            }
            out.push(t.cut(at, from).into());
            out.extend(g.iter().skip(1).map(|g| g.map_or(Val::Undef, |(a, b)| t.cut(a, b).into())));
            at = to;
        }
        out.push(t.cut(at, usize::MAX).into());
    } else {
        let s = vm.to_str(&a[0])?;
        if s.is_empty() {
            out = (0..t.len16()).map(|i| t.cut(i, i + 1).into()).collect();
        } else {
            out.extend(t.split(&**s).map(Val::from));
        }
    }
    out.truncate(limit);
    Ok(vm.array(out))
}

fn pad(vm: &mut Vm, a: &Args, start: bool) -> R {
    let t = this_text(vm, a)?;
    let n = vm.to_int(&a[0])?.clamp(0.0, 1e8) as usize;
    let with = if matches!(a[1], Val::Undef) { Rc::new(Text::new(" ")) } else { vm.to_str(&a[1])? };
    let missing = n.saturating_sub(t.len16());
    if missing == 0 || with.is_empty() {
        return Ok(Val::Str(t));
    }
    let fill: String = Text::new(with.repeat(missing / with.len16() + 1)).cut(0, missing);
    Ok(if start { fill + &t } else { t.to_string() + &fill }.into())
}

/// Quelltext eines Ausdrucks, so wie er zwischen Schrägstrichen stehen darf
fn slashes(s: &str) -> String {
    let (mut out, mut esc, mut class) = (String::new(), false, false);
    for c in s.chars() {
        match c {
            '/' if !esc && !class => out.push('\\'),
            '[' if !esc => class = true,
            ']' if !esc => class = false,
            _ => {}
        }
        esc = c == '\\' && !esc;
        out.push(c);
    }
    out
}

fn strings(vm: &mut Vm) {
    let p = vm.alloc(vm.protos.object, Kind::Boxed("".into()));
    vm.protos.string = Some(p);
    let c = vm.class("String", 1, p, |vm, a| {
        let s = match &a[0] {
            _ if a.list.is_empty() => "".into(),
            Val::Sym(k) if a.new.is_none() => format!("Symbol({})", vm.names.text(*k)).into(),
            v => Val::Str(vm.to_str(v)?),
        };
        Ok(if a.new.is_some() { let p = vm.proto_for(a.new, vm.protos.string)?; vm.alloc(p, Kind::Boxed(s)).into() } else { s })
    });
    vm.method(c, "fromCharCode", 1, |vm, a| {
        let u: Vec<u16> = a.list.iter().map(|v| vm.to_i32(v).map(|n| n as u16)).collect::<Res<_>>()?;
        Ok(String::from_utf16_lossy(&u).into())
    });
    vm.method(c, "fromCodePoint", 1, |vm, a| Ok(a.list.iter().map(|v| vm.to_i32(v).map(|n| char::from_u32(n as u32).unwrap_or('\u{fffd}'))).collect::<Res<String>>()?.into()));
    vm.method(c, "raw", 1, |vm, a| {
        let r = vm.get(&a[0], RAW)?;
        let mut out = String::new();
        for (i, s) in vm.elems(&r)?.iter().enumerate() {
            if i > 0 {
                if let Some(v) = a.list.get(i) {
                    out.push_str(&vm.to_str(v)?);
                }
            }
            out.push_str(&vm.to_str(s)?);
        }
        Ok(out.into())
    });
    vm.method(p, "toString", 0, |vm, a| this_text(vm, a).map(Val::Str));
    vm.method(p, "valueOf", 0, |vm, a| this_text(vm, a).map(Val::Str));
    vm.method(p, "charAt", 1, |vm, a| {
        let (t, i) = (this_text(vm, a)?, vm.to_int(&a[0])?);
        Ok(if i < 0.0 { String::new() } else { t.cut(i as usize, i as usize + 1) }.into())
    });
    vm.method(p, "charCodeAt", 1, |vm, a| {
        let (t, i) = (this_text(vm, a)?, vm.to_int(&a[0])?);
        Ok(Val::Num(if i < 0.0 { f64::NAN } else { t.unit(i as usize).map_or(f64::NAN, f64::from) }))
    });
    vm.method(p, "codePointAt", 1, |vm, a| {
        let (t, i) = (this_text(vm, a)?, vm.to_int(&a[0])?.max(0.0) as usize);
        let Some(u) = t.unit(i) else { return Ok(Val::Undef) };
        Ok(Val::Num(match t.unit(i + 1) {
            Some(l) if (0xd800..0xdc00).contains(&u) && (0xdc00..0xe000).contains(&l) => f64::from(0x10000 + ((u32::from(u) - 0xd800) << 10) + u32::from(l) - 0xdc00),
            _ => f64::from(u),
        }))
    });
    vm.method(p, "at", 1, |vm, a| {
        let (t, i) = (this_text(vm, a)?, vm.to_int(&a[0])?);
        let i = if i < 0.0 { i + t.len16() as f64 } else { i };
        Ok(if i < 0.0 { Val::Undef } else { t.unit(i as usize).map_or(Val::Undef, |_| t.cut(i as usize, i as usize + 1).into()) })
    });
    vm.method(p, "indexOf", 1, |vm, a| {
        let (t, s) = (this_text(vm, a)?, vm.to_str(&a[0])?);
        let from = t.to_byte(vm.to_int(&a[1])?.max(0.0) as usize);
        Ok(t[from..].find(&**s).map_or(Val::Num(-1.0), |i| t.from_byte(from + i).into()))
    });
    vm.method(p, "lastIndexOf", 1, |vm, a| {
        let (t, s) = (this_text(vm, a)?, vm.to_str(&a[0])?);
        let n = vm.to_num(&a[1])?;
        let end = if n.is_nan() { t.len() } else { (t.to_byte(n.max(0.0) as usize) + s.len()).min(t.len()) };
        let end = (end..=t.len()).find(|e| t.is_char_boundary(*e)).unwrap_or(t.len());
        Ok(t[..end].rfind(&**s).map_or(Val::Num(-1.0), |i| t.from_byte(i).into()))
    });
    vm.method(p, "includes", 1, |vm, a| {
        let (t, s) = (this_text(vm, a)?, vm.to_str(&a[0])?);
        let from = t.to_byte(vm.to_int(&a[1])?.max(0.0) as usize);
        Ok(t[from..].contains(&**s).into())
    });
    vm.method(p, "startsWith", 1, |vm, a| {
        let (t, s) = (this_text(vm, a)?, vm.to_str(&a[0])?);
        let from = t.to_byte(vm.to_int(&a[1])?.max(0.0) as usize);
        Ok(t[from..].starts_with(&**s).into())
    });
    vm.method(p, "endsWith", 1, |vm, a| {
        let (t, s) = (this_text(vm, a)?, vm.to_str(&a[0])?);
        let to = if matches!(a[1], Val::Undef) { t.len() } else { t.to_byte(vm.to_int(&a[1])?.max(0.0) as usize) };
        Ok(t[..to].ends_with(&**s).into())
    });
    vm.method(p, "slice", 2, |vm, a| {
        let t = this_text(vm, a)?;
        let n = t.len16();
        let (from, to) = (vm.rel(&a[0], n, 0)?, vm.rel(&a[1], n, n)?);
        Ok(t.cut(from, to).into())
    });
    vm.method(p, "substring", 2, |vm, a| {
        let t = this_text(vm, a)?;
        let n = t.len16() as f64;
        let x = vm.to_int(&a[0])?.clamp(0.0, n);
        let y = if matches!(a[1], Val::Undef) { n } else { vm.to_int(&a[1])?.clamp(0.0, n) };
        Ok(t.cut(x.min(y) as usize, x.max(y) as usize).into())
    });
    vm.method(p, "substr", 2, |vm, a| {
        let t = this_text(vm, a)?;
        let from = vm.rel(&a[0], t.len16(), 0)?;
        let n = if matches!(a[1], Val::Undef) { usize::MAX / 2 } else { vm.to_int(&a[1])?.max(0.0) as usize };
        Ok(t.cut(from, from + n).into())
    });
    vm.method(p, "toUpperCase", 0, |vm, a| Ok(this_text(vm, a)?.to_uppercase().into()));
    vm.method(p, "toLowerCase", 0, |vm, a| Ok(this_text(vm, a)?.to_lowercase().into()));
    vm.method(p, "toLocaleUpperCase", 0, |vm, a| Ok(this_text(vm, a)?.to_uppercase().into()));
    vm.method(p, "toLocaleLowerCase", 0, |vm, a| Ok(this_text(vm, a)?.to_lowercase().into()));
    fn blank(c: char) -> bool {
        c.is_whitespace() || c == '\u{feff}'
    }
    vm.method(p, "trim", 0, |vm, a| Ok(this_text(vm, a)?.trim_matches(blank).into()));
    for n in ["trimStart", "trimLeft"] {
        vm.method(p, n, 0, |vm, a| Ok(this_text(vm, a)?.trim_start_matches(blank).into()));
    }
    for n in ["trimEnd", "trimRight"] {
        vm.method(p, n, 0, |vm, a| Ok(this_text(vm, a)?.trim_end_matches(blank).into()));
    }
    vm.method(p, "padStart", 2, |vm, a| pad(vm, a, true));
    vm.method(p, "padEnd", 2, |vm, a| pad(vm, a, false));
    vm.method(p, "repeat", 1, |vm, a| {
        let (t, n) = (this_text(vm, a)?, vm.to_int(&a[0])?);
        if n < 0.0 || n * t.len() as f64 > 5e8 {
            return vm.range_error("Invalid count value");
        }
        Ok(t.repeat(n as usize).into())
    });
    vm.method(p, "concat", 1, |vm, a| {
        let mut s = this_text(vm, a)?.to_string();
        for v in a.list {
            s.push_str(&vm.to_str(v)?);
        }
        Ok(s.into())
    });
    vm.method(p, "split", 2, split);
    vm.method(p, "replace", 2, |vm, a| replace(vm, a, false));
    vm.method(p, "replaceAll", 2, |vm, a| replace(vm, a, true));
    vm.method(p, "normalize", 0, |vm, a| this_text(vm, a).map(Val::Str));
    vm.method(p, "isWellFormed", 0, |_, _| Ok(true.into()));
    vm.method(p, "toWellFormed", 0, |vm, a| this_text(vm, a).map(Val::Str));
    vm.method(p, "match", 1, |vm, a| {
        let t = this_text(vm, a)?;
        let x = if regex_of(vm, &a[0]).is_some() { a[0].clone() } else { let s = if matches!(a[0], Val::Undef) { Rc::new(Text::new("(?:)")) } else { vm.to_str(&a[0])? }; vm.regex(&s, "")? };
        let Some((r, x)) = regex_of(vm, &x) else { return Ok(Val::Null) };
        if x.global {
            vm.set_ref(r, LAST_INDEX, 0usize.into(), &Val::Obj(r))?;
            let l: Vec<Val> = all_matches(&x, &t).iter().filter_map(|g| g[0]).map(|(a, b)| t.cut(a, b).into()).collect();
            return Ok(if l.is_empty() { Val::Null } else { vm.array(l) });
        }
        Ok(match exec(vm, r, &x, &t)? {
            Some(g) => match_array(vm, &t, &x, &g),
            None => Val::Null,
        })
    });
    vm.method(p, "matchAll", 1, |vm, a| {
        let t = this_text(vm, a)?;
        let x = if regex_of(vm, &a[0]).is_some() { a[0].clone() } else { let s = vm.to_str(&a[0])?; vm.regex(&s, "g")? };
        let Some((_, x)) = regex_of(vm, &x) else { return Ok(Val::Null) };
        let l: Vec<Val> = all_matches(&x, &t).iter().map(|g| match_array(vm, &t, &x, g)).collect();
        Ok(vm.iter(Source::Vals(l.into_iter())).into())
    });
    vm.method(p, "search", 1, |vm, a| {
        let t = this_text(vm, a)?;
        let x = if regex_of(vm, &a[0]).is_some() { a[0].clone() } else { let s = vm.to_str(&a[0])?; vm.regex(&s, "")? };
        let Some((_, x)) = regex_of(vm, &x) else { return Ok(Val::Null) };
        Ok(x.find(t.wide(), 0).and_then(|g| g[0]).map_or(Val::Num(-1.0), |g| g.0.into()))
    });
    vm.method(p, "localeCompare", 1, |vm, a| {
        let (t, s) = (this_text(vm, a)?, vm.to_str(&a[0])?);
        // Umlaute stehen bei ihrem Grundbuchstaben, Groß und Klein nebeneinander.
        let plain = |s: &str| -> String { s.chars().flat_map(char::to_lowercase).map(|c| match c { 'ä' | 'à' | 'á' | 'â' | 'å' | 'ã' => 'a', 'ö' | 'ò' | 'ó' | 'ô' | 'õ' => 'o', 'ü' | 'ù' | 'ú' | 'û' => 'u', 'é' | 'è' | 'ê' | 'ë' => 'e', 'ß' => 's', 'ç' => 'c', 'ñ' => 'n', 'í' | 'ì' | 'î' | 'ï' => 'i', c => c }).collect() };
        let o = plain(&t).cmp(&plain(&s)).then_with(|| (**s).cmp(&**t));
        Ok(Val::Num(f64::from(o as i8)))
    });
    let f = vm.native("[Symbol.iterator]", 0, |vm, a| {
        let t = this_text(vm, a)?;
        Ok(vm.iter(Source::Text(t, 0)).into())
    });
    vm.put_hidden(p, ITERATOR, f.into());

    let r = vm.object();
    vm.protos.regex = Some(r);
    vm.class("RegExp", 2, r, |vm, a| {
        let (body, mut flags) = match a[0].obj().map(|r| &vm.o(r).kind) {
            Some(Kind::Regex(_, b, f)) => (b.clone(), f.to_string()),
            _ => (if matches!(a[0], Val::Undef) { Rc::new(Text::new("(?:)")) } else { vm.to_str(&a[0])? }, String::new()),
        };
        if !matches!(a[1], Val::Undef) {
            flags = vm.string(&a[1])?;
        }
        let v = vm.regex(&body, &flags)?;
        if let (Val::Obj(r), Some(_)) = (&v, a.new) {
            vm.m(*r).proto = vm.proto_for(a.new, vm.protos.regex)?;
        }
        Ok(v)
    });
    vm.method(r, "exec", 1, |vm, a| {
        let Some((r, x)) = regex_of(vm, a.this) else { return vm.type_error("not a RegExp") };
        let t = vm.to_str(&a[0])?;
        Ok(match exec(vm, r, &x, &t)? {
            Some(g) => match_array(vm, &t, &x, &g),
            None => Val::Null,
        })
    });
    vm.method(r, "test", 1, |vm, a| {
        let Some((r, x)) = regex_of(vm, a.this) else { return vm.type_error("not a RegExp") };
        let t = vm.to_str(&a[0])?;
        Ok(exec(vm, r, &x, &t)?.is_some().into())
    });
    vm.method(r, "toString", 0, |vm, a| Ok(match a.this.obj().map(|r| &vm.o(r).kind) {
        Some(Kind::Regex(_, b, f)) => format!("/{}/{f}", slashes(b)).into(),
        _ => "/(?:)/".into(),
    }));
    for (n, c) in [("source", ' '), ("flags", '*'), ("global", 'g'), ("ignoreCase", 'i'), ("multiline", 'm'), ("sticky", 'y'), ("unicode", 'u'), ("dotAll", 's'), ("hasIndices", 'd')] {
        let k = vm.names.key(n);
        let f = vm.native_with(n, 0, |vm, a| {
            let Some(Kind::Regex(_, b, f)) = a.this.obj().map(|r| &vm.o(r).kind) else { return Ok(Val::Undef) };
            let Val::Str(c) = &a.data[0] else { return Ok(Val::Undef) };
            Ok(match &***c {
                " " => slashes(b).into(),
                "*" => (&**f).into(),
                c => f.contains(c).into(),
            })
        }, vec![c.to_string().into()]);
        vm.m(r).props.put(k, Slot::Acc(Some(f), None), CONFIG);
    }
}

// --- JSON ----------------------------------------------------------------------------------------

struct Json<'a> {
    s: &'a str,
    b: &'a [u8],
    i: usize,
}

impl Json<'_> {
    fn space(&mut self) {
        while matches!(self.b.get(self.i), Some(b' ' | b'\n' | b'\r' | b'\t')) {
            self.i += 1;
        }
    }
    fn fail<T>(&self, vm: &mut Vm) -> Res<T> {
        let t = match self.s.get(self.i..).and_then(|s| s.chars().next()) {
            Some(c) => format!("Unexpected token '{c}' in JSON at position {}", self.i),
            None => "Unexpected end of JSON input".into(),
        };
        Err(vm.error("SyntaxError", &t))
    }
    fn text(&mut self, vm: &mut Vm) -> Res<String> {
        self.i += 1;
        let from = self.i;
        while self.b.get(self.i).is_some_and(|c| !matches!(c, b'"' | b'\\' | 0..=31)) {
            self.i += 1;
        }
        let mut out = self.s[from..self.i].to_string();
        loop {
            match self.b.get(self.i) {
                Some(b'"') => {
                    self.i += 1;
                    return Ok(out);
                }
                Some(b'\\') => {
                    self.i += 2;
                    let hex = |i: usize| self.s.get(i..i + 4).and_then(|h| u32::from_str_radix(h, 16).ok());
                    out.push(match self.b.get(self.i - 1) {
                        Some(b'n') => '\n',
                        Some(b't') => '\t',
                        Some(b'r') => '\r',
                        Some(b'b') => '\u{8}',
                        Some(b'f') => '\u{c}',
                        Some(c @ (b'"' | b'\\' | b'/')) => *c as char,
                        Some(b'u') => {
                            let Some(mut c) = hex(self.i) else { return self.fail(vm) };
                            self.i += 4;
                            if (0xd800..0xdc00).contains(&c) && self.b[self.i..].starts_with(b"\\u") {
                                if let Some(l) = hex(self.i + 2).filter(|l| (0xdc00..0xe000).contains(l)) {
                                    c = 0x10000 + ((c - 0xd800) << 10) + l - 0xdc00;
                                    self.i += 6;
                                }
                            }
                            char::from_u32(c).unwrap_or('\u{fffd}')
                        }
                        _ => return self.fail(vm),
                    });
                }
                Some(c) if *c > 31 => {
                    let from = self.i;
                    while self.b.get(self.i).is_some_and(|c| !matches!(c, b'"' | b'\\' | 0..=31)) {
                        self.i += 1;
                    }
                    out.push_str(&self.s[from..self.i]);
                }
                _ => return self.fail(vm),
            }
        }
    }
    fn value(&mut self, vm: &mut Vm, depth: usize) -> R {
        self.space();
        if depth > 2000 {
            return vm.range_error("JSON too deep");
        }
        let v = match self.b.get(self.i) {
            Some(b'"') => self.text(vm)?.into(),
            Some(b'{') => {
                let o = vm.object();
                self.i += 1;
                self.space();
                if self.b.get(self.i) == Some(&b'}') {
                    self.i += 1;
                    return Ok(o.into());
                }
                loop {
                    self.space();
                    if self.b.get(self.i) != Some(&b'"') {
                        return self.fail(vm);
                    }
                    let k = self.text(vm)?;
                    self.space();
                    if self.b.get(self.i) != Some(&b':') {
                        return self.fail(vm);
                    }
                    self.i += 1;
                    let v = self.value(vm, depth + 1)?;
                    vm.put_s(o, &k, v);
                    self.space();
                    self.i += 1;
                    match self.b.get(self.i - 1) {
                        Some(b',') => {}
                        Some(b'}') => break o.into(),
                        _ => {
                            self.i -= 1;
                            return self.fail(vm);
                        }
                    }
                }
            }
            Some(b'[') => {
                let mut l = Vec::new();
                self.i += 1;
                self.space();
                if self.b.get(self.i) == Some(&b']') {
                    self.i += 1;
                    return Ok(vm.array(l));
                }
                loop {
                    l.push(self.value(vm, depth + 1)?);
                    self.space();
                    self.i += 1;
                    match self.b.get(self.i - 1) {
                        Some(b',') => {}
                        Some(b']') => break vm.array(l),
                        _ => {
                            self.i -= 1;
                            return self.fail(vm);
                        }
                    }
                }
            }
            Some(b'-' | b'0'..=b'9') => {
                let from = self.i;
                while self.b.get(self.i).is_some_and(|c| matches!(c, b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-')) {
                    self.i += 1;
                }
                match self.s[from..self.i].parse::<f64>() {
                    Ok(n) => Val::Num(n),
                    Err(_) => return self.fail(vm),
                }
            }
            _ => {
                for (w, v) in [("true", Val::Bool(true)), ("false", Val::Bool(false)), ("null", Val::Null)] {
                    if self.s.get(self.i..).is_some_and(|s| s.starts_with(w)) {
                        self.i += w.len();
                        return Ok(v);
                    }
                }
                return self.fail(vm);
            }
        };
        Ok(v)
    }
}

pub fn json_parse(vm: &mut Vm, s: &str) -> R {
    let mut j = Json { s, b: s.as_bytes(), i: 0 };
    let v = j.value(vm, 0)?;
    j.space();
    if j.i < s.len() { j.fail(vm) } else { Ok(v) }
}

pub fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if c < ' ' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

struct Write {
    f: Val,
    only: Option<Vec<PropKey>>,
    gap: String,
    open: Vec<Ref>,
}

impl Write {
    fn value(&mut self, vm: &mut Vm, holder: &Val, k: &Val, mut v: Val, out: &mut String) -> Res<bool> {
        if let Val::Obj(_) = v {
            let f = vm.get(&v, TO_JSON)?;
            if vm.callable(&f) {
                let k = vm.to_str(k)?;
                v = vm.call(&f, &v, &[Val::Str(k)])?;
            }
        }
        if !self.f.is_nullish() {
            let k = vm.to_str(k)?;
            v = vm.call(&self.f.clone(), holder, &[Val::Str(k), v])?;
        }
        match unbox(vm, &v) {
            Val::Null => out.push_str("null"),
            Val::Bool(b) => out.push_str(if b { "true" } else { "false" }),
            Val::Num(n) => out.push_str(&if n.is_finite() { number_text(n) } else { "null".into() }),
            Val::Str(s) => out.push_str(&quote(&s)),
            Val::Obj(r) if !vm.callable(&v) => {
                if self.open.contains(&r) {
                    return vm.type_error("Converting circular structure to JSON");
                }
                if self.open.len() > 1500 {
                    return vm.range_error("JSON too deep");
                }
                self.open.push(r);
                let inner = if self.gap.is_empty() { String::new() } else { format!("\n{}", self.gap.repeat(self.open.len())) };
                let outer = if self.gap.is_empty() { String::new() } else { format!("\n{}", self.gap.repeat(self.open.len() - 1)) };
                let list = is_array(vm, &v);
                out.push(if list { '[' } else { '{' });
                let mut first = true;
                if list {
                    for (i, x) in vm.elems(&v)?.into_iter().enumerate() {
                        if !first {
                            out.push(',');
                        }
                        first = false;
                        out.push_str(&inner);
                        if !self.value(vm, &v, &i.into(), x, out)? {
                            out.push_str("null");
                        }
                    }
                } else {
                    let keys = match &self.only {
                        Some(k) => k.clone(),
                        None => vm.keys(r, false, false)?,
                    };
                    for k in keys {
                        let x = vm.get(&v, k)?;
                        let back = out.len();
                        if !first {
                            out.push(',');
                        }
                        out.push_str(&inner);
                        out.push_str(&quote(&vm.names.text(k)));
                        out.push_str(if self.gap.is_empty() { ":" } else { ": " });
                        let kv = vm.key_val(k);
                        if self.value(vm, &v, &kv, x, out)? { first = false } else { out.truncate(back) }
                    }
                }
                if !first {
                    out.push_str(&outer);
                }
                out.push(if list { ']' } else { '}' });
                self.open.pop();
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}

pub fn json_text(vm: &mut Vm, v: &Val) -> Res<Option<String>> {
    stringify(vm, v, &Val::Undef, &Val::Undef)
}

fn stringify(vm: &mut Vm, v: &Val, f: &Val, gap: &Val) -> Res<Option<String>> {
    let gap = match unbox(vm, gap) {
        Val::Num(n) => " ".repeat(n.clamp(0.0, 10.0) as usize),
        Val::Str(s) => s.chars().take(10).collect(),
        _ => String::new(),
    };
    let only = if is_array(vm, f) { Some(vm.list(f)?.iter().map(|k| vm.to_key(k)).collect::<Res<Vec<_>>>()?) } else { None };
    let mut w = Write { f: if vm.callable(f) { f.clone() } else { Val::Undef }, only, gap, open: Vec::new() };
    let holder = vm.object();
    vm.put_s(holder, "", v.clone());
    let mut out = String::new();
    Ok(w.value(vm, &holder.into(), &"".into(), v.clone(), &mut out)?.then_some(out))
}

fn json(vm: &mut Vm) {
    let j = vm.object();
    let (g, k) = (vm.global, vm.names.key("JSON"));
    vm.put_hidden(g, k, j.into());
    vm.m(j).props.put(TO_STRING_TAG, Slot::Val("JSON".into()), CONFIG);
    vm.method(j, "parse", 2, |vm, a| {
        let s = vm.to_str(&a[0])?;
        let v = json_parse(vm, &s)?;
        if !vm.callable(&a[1]) {
            return Ok(v);
        }
        fn revive(vm: &mut Vm, holder: &Val, k: PropKey, f: &Val) -> R {
            let v = vm.get(holder, k)?;
            if let Val::Obj(r) = v {
                for k in vm.keys(r, false, false)? {
                    let n = revive(vm, &v, k, f)?;
                    if matches!(n, Val::Undef) {
                        vm.delete(&v, k)?;
                    } else {
                        vm.put(r, k, n);
                    }
                }
            }
            let k = vm.key_val(k);
            vm.call(f, holder, &[k, v])
        }
        let h = vm.object();
        let k = vm.names.key("");
        vm.put(h, k, v);
        revive(vm, &h.into(), k, &a[1])
    });
    vm.method(j, "stringify", 3, |vm, a| Ok(stringify(vm, &a[0], &a[1], &a[2])?.map_or(Val::Undef, Into::into)));
}

// --- Map, Set, Promise, Generatoren --------------------------------------------------------------

fn table<'a>(vm: &'a mut Vm, v: &Val) -> Option<&'a mut Table> {
    match &mut vm.m(v.obj()?).kind {
        Kind::Table(t, _) => Some(t),
        _ => None,
    }
}

fn tables(vm: &mut Vm) {
    for (name, set) in [("Map", false), ("Set", true), ("WeakMap", false), ("WeakSet", true)] {
        let p = vm.object();
        match name {
            "Map" => vm.protos.map = Some(p),
            "Set" => vm.protos.set = Some(p),
            _ => {}
        }
        let c = vm.class(name, 0, p, |vm, a| {
            if a.new.is_none() {
                return vm.type_error("Constructor requires 'new'");
            }
            let set = matches!(a.data[0], Val::Bool(true));
            let mut t = Table::default();
            if !a[0].is_nullish() {
                each(vm, &a[0], |vm, e| {
                    if set {
                        t.set(e, Val::Undef);
                    } else if matches!(e, Val::Obj(_)) {
                        let (k, v) = (vm.at(&e, 0)?, vm.at(&e, 1)?);
                        t.set(k, v);
                    } else {
                        return vm.type_error("Iterator value is not an entry object");
                    }
                    Ok(())
                })?;
            }
            let proto = vm.proto_for(a.new, a.data[1].obj())?;
            Ok(vm.alloc(proto, Kind::Table(Box::new(t), set)).into())
        });
        if let Kind::Native { data, .. } = &mut vm.m(c).kind {
            *data = Rc::new([set.into(), p.into()]);
        }
        vm.m(p).props.put(TO_STRING_TAG, Slot::Val(name.into()), CONFIG);
        vm.method(p, "has", 1, |vm, a| Ok(table(vm, a.this).is_some_and(|t| t.get(&a[0]).is_some()).into()));
        vm.method(p, "delete", 1, |vm, a| Ok(table(vm, a.this).is_some_and(|t| t.remove(&a[0])).into()));
        if set {
            vm.method(p, "add", 1, |vm, a| {
                match table(vm, a.this) {
                    Some(t) => t.set(a[0].clone(), Val::Undef),
                    None => return vm.type_error("not a Set"),
                }
                Ok(a.this.clone())
            });
        } else {
            vm.method(p, "get", 1, |vm, a| Ok(table(vm, a.this).and_then(|t| t.get(&a[0]).cloned()).unwrap_or_default()));
            vm.method(p, "set", 2, |vm, a| {
                match table(vm, a.this) {
                    Some(t) => t.set(a[0].clone(), a[1].clone()),
                    None => return vm.type_error("not a Map"),
                }
                Ok(a.this.clone())
            });
        }
        if name.starts_with("Weak") {
            continue;
        }
        vm.method(p, "clear", 0, |vm, a| {
            if let Some(t) = table(vm, a.this) {
                t.map.clear();
                t.list.iter_mut().for_each(|e| *e = None);
            }
            Ok(Val::Undef)
        });
        let k = vm.names.key("size");
        vm.getter(p, k, |vm, a| Ok(table(vm, a.this).map_or(0, |t| t.map.len()).into()));
        vm.method(p, "forEach", 1, |vm, a| {
            let mut i = 0;
            let set = matches!(a.this.obj().map(|r| &vm.o(r).kind), Some(Kind::Table(_, true)));
            loop {
                let e = match table(vm, a.this).and_then(|t| t.list.get(i).cloned()) {
                    Some(e) => e,
                    None => return Ok(Val::Undef),
                };
                i += 1;
                if let Some((k, v)) = e {
                    let v = if set { k.clone() } else { v };
                    vm.call(&a[0], &a[1], &[v, k, a.this.clone()])?;
                }
            }
        });
        for (n, mode) in [("keys", 0u8), ("values", if set { 0 } else { 1 }), ("entries", if set { 3 } else { 2 })] {
            let k = vm.names.key(n);
            let f = vm.native_with(n, 0, |vm, a| {
                let (Val::Obj(r), Val::Num(m)) = (a.this, &a.data[0]) else { return vm.type_error("not a collection") };
                Ok(vm.iter(Source::Table(*r, 0, *m as u8)).into())
            }, vec![usize::from(mode).into()]);
            vm.put_hidden(p, k, f.into());
            if n == if set { "values" } else { "entries" } {
                vm.put_hidden(p, ITERATOR, f.into());
            }
        }
    }
}

fn runs(vm: &mut Vm) {
    let p = vm.object();
    vm.protos.iter = Some(p);
    vm.method(p, "next", 0, |vm, a| {
        let Val::Obj(r) = a.this else { return vm.type_error("not an iterator") };
        let v = vm.step(*r)?;
        let done = v.is_none();
        Ok(vm.result(v.unwrap_or_default(), done))
    });
    let me = vm.native("[Symbol.iterator]", 0, |_, a| Ok(a.this.clone()));
    vm.put_hidden(p, ITERATOR, me.into());
    vm.m(p).props.put(TO_STRING_TAG, Slot::Val("Iterator".into()), CONFIG);
    let g = vm.alloc(Some(p), Kind::Plain);
    vm.protos.generator = Some(g);
    let ag = vm.object();
    vm.protos.async_generator = Some(ag);
    for on in [g, ag] {
        vm.method(on, "next", 1, |vm, a| vm.resume(a.this, 0, a[0].clone()));
        vm.method(on, "throw", 1, |vm, a| vm.resume(a.this, 1, a[0].clone()));
        vm.method(on, "return", 1, |vm, a| vm.resume(a.this, 2, a[0].clone()));
    }
    vm.m(g).props.put(TO_STRING_TAG, Slot::Val("Generator".into()), CONFIG);
    vm.m(ag).props.put(TO_STRING_TAG, Slot::Val("AsyncGenerator".into()), CONFIG);
    vm.put_hidden(ag, ASYNC_ITERATOR, me.into());
}

fn promises(vm: &mut Vm) {
    let p = vm.object();
    vm.protos.promise = Some(p);
    vm.m(p).props.put(TO_STRING_TAG, Slot::Val("Promise".into()), CONFIG);
    let c = vm.class("Promise", 1, p, |vm, a| {
        if a.new.is_none() {
            return vm.type_error("Promise constructor cannot be invoked without 'new'");
        }
        vm.need_fn(&a[0])?;
        let proto = vm.proto_for(a.new, vm.protos.promise)?;
        let p = vm.promise();
        vm.m(p).proto = proto;
        let (ok, bad) = vm.resolvers(p);
        if let Err(e) = vm.call(&a[0], &Val::Undef, &[ok, bad.clone()]) {
            vm.call(&bad, &Val::Undef, &[e])?;
        }
        Ok(p.into())
    });
    vm.method(p, "then", 2, |vm, a| {
        let Some(r) = a.this.obj().filter(|r| matches!(vm.o(*r).kind, Kind::Promise(_))) else { return vm.type_error("not a Promise") };
        let child = vm.promise();
        vm.then(r, a[0].clone(), a[1].clone(), Some(child));
        Ok(child.into())
    });
    vm.method(c, "resolve", 1, |vm, a| vm.promise_of(&a[0]).map(Into::into));
    vm.method(c, "reject", 1, |vm, a| {
        let p = vm.promise();
        vm.reject(p, a[0].clone());
        Ok(p.into())
    });
    let g = vm.global;
    vm.method(g, "queueMicrotask", 1, |vm, a| {
        let p = vm.promise();
        vm.resolve(p, Val::Undef);
        vm.then(p, a[0].clone(), Val::Undef, None);
        Ok(Val::Undef)
    });
}

// --- Datum ---------------------------------------------------------------------------------------

fn time(vm: &mut Vm, v: &Val) -> Res<f64> {
    match v.obj().map(|r| &vm.o(r).kind) {
        Some(Kind::Date(t)) => Ok(*t),
        _ => vm.type_error("this is not a Date object."),
    }
}

fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_millis() as f64)
}

fn dates(vm: &mut Vm) {
    let p = vm.object();
    vm.protos.date = Some(p);
    fn parts(vm: &mut Vm, l: &[Val]) -> Res<[f64; 7]> {
        let mut p = [f64::NAN, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0];
        for (i, v) in l.iter().enumerate().take(7) {
            p[i] = vm.to_num(v)?.trunc();
        }
        if (0.0..100.0).contains(&p[0]) {
            p[0] += 1900.0;
        }
        Ok(p)
    }
    let c = vm.class("Date", 7, p, |vm, a| {
        let zone = vm.zone;
        let t = match a.list {
            _ if a.new.is_none() => now(),
            [] => now(),
            [v] => {
                let v = if let Some(Kind::Date(t)) = v.obj().map(|r| &vm.o(r).kind) { Val::Num(*t) } else { vm.to_prim(v, false)? };
                match &v {
                    Val::Str(s) => date::parse(s, zone),
                    v => {
                        let n = vm.to_num(v)?.trunc();
                        if n.abs() <= 8.64e15 { n } else { f64::NAN }
                    }
                }
            }
            l => {
                let p = parts(vm, l)?;
                date::to_utc(date::make(&p), &zone)
            }
        };
        let proto = vm.proto_for(a.new, vm.protos.date)?;
        let d = Val::Obj(vm.alloc(proto, Kind::Date(t)));
        if a.new.is_none() { vm.to_str(&d).map(Val::Str) } else { Ok(d) }
    });
    vm.method(c, "now", 0, |_, _| Ok(Val::Num(now())));
    vm.method(c, "parse", 1, |vm, a| {
        let s = vm.to_str(&a[0])?;
        Ok(Val::Num(date::parse(&s, vm.zone)))
    });
    vm.method(c, "UTC", 7, |vm, a| Ok(Val::Num(date::make(&parts(vm, a.list)?))));
    for n in ["getTime", "valueOf"] {
        vm.method(p, n, 0, |vm, a| time(vm, a.this).map(Val::Num));
    }
    vm.method(p, "setTime", 1, |vm, a| {
        let t = vm.to_num(&a[0])?;
        if let Some(r) = a.this.obj() {
            vm.m(r).kind = Kind::Date(t);
        }
        Ok(Val::Num(t))
    });
    vm.method(p, "getTimezoneOffset", 0, |vm, a| {
        let t = time(vm, a.this)?;
        Ok(Val::Num(-(vm.zone)(t)))
    });
    for (i, n) in ["FullYear", "Month", "Date", "Hours", "Minutes", "Seconds", "Milliseconds", "Day"].iter().enumerate() {
        for utc in [false, true] {
            let name = format!("get{}{n}", if utc { "UTC" } else { "" });
            let k = vm.names.key(&name);
            let data = vec![i.into(), utc.into()];
            let f = vm.native_with(&name, 0, |vm, a| {
                let (t, Val::Num(i)) = (time(vm, a.this)?, &a.data[0]) else { return Ok(Val::Undef) };
                let off = if Vm::truthy(&a.data[1]) || t.is_nan() { 0.0 } else { (vm.zone)(t) * 60_000.0 };
                Ok(Val::Num(if t.is_nan() { t } else { date::split(t + off)[*i as usize] }))
            }, data.clone());
            vm.put_hidden(p, k, f.into());
            if i == 7 {
                continue;
            }
            let name = format!("set{}{n}", if utc { "UTC" } else { "" });
            let k = vm.names.key(&name);
            let f = vm.native_with(&name, 1, |vm, a| {
                let (t, Val::Num(i)) = (time(vm, a.this)?, &a.data[0]) else { return Ok(Val::Undef) };
                let (utc, zone, i) = (Vm::truthy(&a.data[1]), vm.zone, *i as usize);
                let t = if t.is_nan() { 0.0 } else { t };
                let s = date::split(if utc { t } else { t + zone(t) * 60_000.0 });
                let mut p = [s[0], s[1], s[2], s[3], s[4], s[5], s[6]];
                // Weitere Angaben setzen die kleineren Einheiten mit.
                let last = if i < 3 { 3 } else { 7 };
                for (j, v) in a.list.iter().enumerate().take(last - i) {
                    p[i + j] = vm.to_num(v)?.trunc();
                }
                let t = date::make(&p);
                let t = if utc { t } else { date::to_utc(t, &zone) };
                if let Some(r) = a.this.obj() {
                    vm.m(r).kind = Kind::Date(t);
                }
                Ok(Val::Num(t))
            }, data);
            vm.put_hidden(p, k, f.into());
        }
    }
    vm.method(p, "toISOString", 0, |vm, a| {
        let t = time(vm, a.this)?;
        if t.is_nan() {
            return vm.range_error("Invalid time value");
        }
        let s = date::split(t);
        Ok(format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z", s[0], s[1] + 1.0, s[2], s[3], s[4], s[5], s[6]).into())
    });
    vm.method(p, "toJSON", 1, |vm, a| {
        if time(vm, a.this)?.is_nan() {
            return Ok(Val::Null);
        }
        let f = vm.get_s(a.this, "toISOString")?;
        vm.call(&f, a.this, &[])
    });
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    fn show(vm: &mut Vm, a: &Args, mode: u8) -> R {
        let t = time(vm, a.this)?;
        if t.is_nan() {
            return Ok("Invalid Date".into());
        }
        let off = if mode == 3 { 0.0 } else { (vm.zone)(t) };
        let s = date::split(t + off * 60_000.0);
        let (day, month) = (DAYS[s[7] as usize], MONTHS[s[1] as usize]);
        let clock = format!("{:02}:{:02}:{:02}", s[3], s[4], s[5]);
        let zone = format!("GMT{}{:02}{:02}", if off < 0.0 { '-' } else { '+' }, (off.abs() / 60.0).floor(), off.abs() % 60.0);
        Ok(match mode {
            0 => format!("{day} {month} {:02} {} {clock} {zone}", s[2], s[0]),
            1 => format!("{day} {month} {:02} {}", s[2], s[0]),
            2 => format!("{clock} {zone}"),
            _ => format!("{day}, {:02} {month} {} {clock} GMT", s[2], s[0]),
        }
        .into())
    }
    vm.method(p, "toString", 0, |vm, a| show(vm, a, 0));
    vm.method(p, "toDateString", 0, |vm, a| show(vm, a, 1));
    vm.method(p, "toTimeString", 0, |vm, a| show(vm, a, 2));
    vm.method(p, "toUTCString", 0, |vm, a| show(vm, a, 3));
    vm.method(p, "toGMTString", 0, |vm, a| show(vm, a, 3));
}

// --- Speicherfelder ------------------------------------------------------------------------------

fn buffers(vm: &mut Vm) {
    let p = vm.object();
    vm.protos.buffer = Some(p);
    vm.class("ArrayBuffer", 1, p, |vm, a| {
        let n = vm.to_int(&a[0])?;
        if !(0.0..=1e9).contains(&n) {
            return vm.range_error("Array buffer allocation failed");
        }
        Ok(vm.alloc(vm.protos.buffer, Kind::Buffer(vec![0; n as usize])).into())
    });
    fn bytes<'a>(vm: &'a Vm, v: &Val) -> Option<&'a [u8]> {
        match &vm.o(v.obj()?).kind {
            Kind::Buffer(b) => Some(b),
            _ => None,
        }
    }
    let k = vm.names.key("byteLength");
    vm.getter(p, k, |vm, a| Ok(bytes(vm, a.this).map_or(0, <[u8]>::len).into()));
    vm.method(p, "slice", 2, |vm, a| {
        let n = bytes(vm, a.this).map_or(0, <[u8]>::len);
        let (from, to) = (vm.rel(&a[0], n, 0)?, vm.rel(&a[1], n, n)?);
        let b = bytes(vm, a.this).and_then(|b| b.get(from..to.max(from))).unwrap_or(&[]).to_vec();
        Ok(vm.alloc(vm.protos.buffer, Kind::Buffer(b)).into())
    });
    vm.m(p).props.put(TO_STRING_TAG, Slot::Val("ArrayBuffer".into()), CONFIG);
    // Gemeinsamer Vorfahr aller Zahlenfelder; seine Methoden kommen aus `prelude.js`.
    let base = vm.object();
    let (g, k) = (vm.global, vm.names.key("%TypedArray"));
    vm.put_hidden(g, k, base.into());
    for (n, k) in [("buffer", 0usize), ("byteOffset", 1), ("byteLength", 2)] {
        let key = vm.names.key(n);
        let f = vm.native_with(n, 0, |vm, a| {
            let Some(Kind::Typed { buf, sort, at, len }) = a.this.obj().map(|r| &vm.o(r).kind) else { return Ok(Val::Undef) };
            let Val::Num(k) = a.data[0] else { return Ok(Val::Undef) };
            Ok(if k == 0.0 { (*buf).into() } else if k == 1.0 { (*at).into() } else { (len * sort.size()).into() })
        }, vec![k.into()]);
        vm.m(base).props.put(key, Slot::Acc(Some(f), None), CONFIG);
    }
    for (name, sort) in [("Int8Array", Num::I8), ("Uint8Array", Num::U8), ("Uint8ClampedArray", Num::C8), ("Int16Array", Num::I16), ("Uint16Array", Num::U16), ("Int32Array", Num::I32), ("Uint32Array", Num::U32), ("Float32Array", Num::F32), ("Float64Array", Num::F64)] {
        let p = vm.alloc(Some(base), Kind::Plain);
        let c = vm.class(name, 3, p, |vm, a| {
            let Val::Num(s) = a.data[0] else { return Ok(Val::Undef) };
            let sort = [Num::I8, Num::U8, Num::C8, Num::I16, Num::U16, Num::I32, Num::U32, Num::F32, Num::F64][s as usize];
            let proto = vm.proto_for(a.new, a.data[1].obj())?;
            if let Some(b) = bytes(vm, &a[0]) {
                let total = b.len();
                let at = vm.to_int(&a[1])?.max(0.0) as usize;
                let len = if matches!(a[2], Val::Undef) { total.saturating_sub(at) / sort.size() } else { vm.to_int(&a[2])?.max(0.0) as usize };
                let Some(buf) = a[0].obj().filter(|_| at + len * sort.size() <= total && at % sort.size() == 0) else { return vm.range_error("Invalid typed array length") };
                return Ok(vm.alloc(proto, Kind::Typed { buf, sort, at, len }).into());
            }
            let l = match &a[0] {
                Val::Obj(_) => {
                    let it = vm.get(&a[0], ITERATOR)?;
                    Some(if it.is_nullish() { vm.elems(&a[0])? } else { vm.list(&a[0])? })
                }
                _ => None,
            };
            let len = match &l {
                Some(l) => l.len(),
                None => vm.to_int(&a[0])?.clamp(0.0, 5e8) as usize,
            };
            let buf = vm.alloc(vm.protos.buffer, Kind::Buffer(vec![0; len * sort.size()]));
            let r = vm.alloc(proto, Kind::Typed { buf, sort, at: 0, len });
            for (i, v) in l.into_iter().flatten().enumerate() {
                let n = vm.to_num(&v)?;
                vm.typed_set(r, i, n);
            }
            Ok(r.into())
        });
        if let Kind::Native { data, .. } = &mut vm.m(c).kind {
            *data = Rc::new([(sort as usize).into(), p.into()]);
        }
        let k = vm.names.key("BYTES_PER_ELEMENT");
        for on in [c, p] {
            vm.m(on).props.put(k, Slot::Val(sort.size().into()), 0);
        }
        vm.m(p).props.put(TO_STRING_TAG, Slot::Val(name.into()), CONFIG);
    }
}

fn proxies(vm: &mut Vm) {
    let g = vm.global;
    let p = vm.object();
    let c = vm.class("Proxy", 2, p, |vm, a| match (&a[0], &a[1]) {
        (Val::Obj(t), Val::Obj(h)) => Ok(vm.alloc(None, Kind::Proxy(*t, *h)).into()),
        _ => vm.type_error("Cannot create proxy with a non-object as target or handler"),
    });
    vm.m(c).props.remove(PROTOTYPE);
    let r = vm.object();
    let k = vm.names.key("Reflect");
    vm.put_hidden(g, k, r.into());
    vm.method(r, "get", 2, |vm, a| {
        let Val::Obj(o) = a[0] else { return vm.type_error("Reflect.get called on non-object") };
        let k = vm.to_key(&a[1])?;
        vm.get_ref(o, k, a.list.get(2).unwrap_or(&a[0]))
    });
    vm.method(r, "set", 3, |vm, a| {
        let Val::Obj(o) = a[0] else { return vm.type_error("Reflect.set called on non-object") };
        let k = vm.to_key(&a[1])?;
        // Ist der Empfänger ein Proxy vor genau diesem Ziel, landet der Wert im Ziel.
        let to = match a.list.get(3) {
            Some(Val::Obj(r)) if matches!(vm.o(*r).kind, Kind::Proxy(t, _) if t == o) => &a[0],
            Some(v) => v,
            None => &a[0],
        };
        vm.set_ref(o, k, a[2].clone(), to)?;
        Ok(true.into())
    });
    vm.method(r, "has", 2, |vm, a| {
        let Val::Obj(o) = a[0] else { return vm.type_error("Reflect.has called on non-object") };
        let k = vm.to_key(&a[1])?;
        vm.has(o, k).map(Into::into)
    });
    vm.method(r, "ownKeys", 1, |vm, a| {
        let Val::Obj(o) = a[0] else { return vm.type_error("Reflect.ownKeys called on non-object") };
        let l = vm.keys(o, true, true)?.into_iter().map(|k| vm.key_val(k)).collect();
        Ok(vm.array(l))
    });
    vm.method(r, "deleteProperty", 2, |vm, a| {
        let k = vm.to_key(&a[1])?;
        vm.delete(&a[0], k).map(Into::into)
    });
    vm.method(r, "defineProperty", 3, |vm, a| {
        let Val::Obj(o) = a[0] else { return vm.type_error("Reflect.defineProperty called on non-object") };
        let k = vm.to_key(&a[1])?;
        define(vm, o, k, &a[2]).map(Into::into)
    });
    vm.method(r, "apply", 3, |vm, a| {
        let l = vm.elems(&a[2])?;
        vm.call(&a[0], &a[1], &l)
    });
    vm.method(r, "construct", 2, |vm, a| {
        let l = vm.elems(&a[1])?;
        vm.construct(&a[0], &l, a[2].obj())
    });
    let o = vm.names.key("Object");
    let Some((Slot::Val(o), _)) = vm.own(g, o) else { return };
    for n in ["getPrototypeOf", "getOwnPropertyDescriptor", "isExtensible"] {
        if let Ok(f) = vm.get_s(&o, n) {
            let k = vm.names.key(n);
            vm.put_hidden(r, k, f);
        }
    }
    vm.method(r, "setPrototypeOf", 2, |vm, a| {
        if let Val::Obj(r) = a[0] {
            vm.m(r).proto = a[1].obj();
        }
        Ok(true.into())
    });
    vm.method(r, "preventExtensions", 1, |vm, a| {
        if let Val::Obj(r) = a[0] {
            vm.m(r).fixed = vm.o(r).fixed.max(1);
        }
        Ok(true.into())
    });
}

const PLAIN: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_.!~*'()";

fn encode(s: &str, keep: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii() && (PLAIN.contains(c) || keep.contains(c)) {
            out.push(c);
        } else {
            c.encode_utf8(&mut [0; 4]).bytes().for_each(|b| out.push_str(&format!("%{b:02X}")));
        }
    }
    out
}

fn decode(s: &str, keep: &str) -> Option<String> {
    let b = s.as_bytes();
    let (mut out, mut i) = (Vec::with_capacity(b.len()), 0);
    while i < b.len() {
        if b[i] == b'%' {
            let v = u8::from_str_radix(s.get(i + 1..i + 3)?, 16).ok()?;
            if keep.as_bytes().contains(&v) { out.extend_from_slice(&b[i..i + 3]) } else { out.push(v) }
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn globals(vm: &mut Vm) {
    let g = vm.global;
    for n in ["globalThis"] {
        let k = vm.names.key(n);
        vm.put_hidden(g, k, g.into());
    }
    for (n, v) in [("NaN", f64::NAN), ("Infinity", f64::INFINITY)] {
        let k = vm.names.key(n);
        vm.m(g).props.put(k, Slot::Val(Val::Num(v)), 0);
    }
    let k = vm.names.key("undefined");
    vm.m(g).props.put(k, Slot::Val(Val::Undef), 0);
    const URI: &str = ";/?:@&=+$,#";
    vm.method(g, "encodeURIComponent", 1, |vm, a| Ok(encode(&vm.string(&a[0])?, "").into()));
    vm.method(g, "encodeURI", 1, |vm, a| Ok(encode(&vm.string(&a[0])?, URI).into()));
    fn dec(vm: &mut Vm, a: &Args, keep: &str) -> R {
        let s = vm.string(&a[0])?;
        decode(&s, keep).map(Into::into).ok_or_else(|| vm.error("URIError", "URI malformed"))
    }
    vm.method(g, "decodeURIComponent", 1, |vm, a| dec(vm, a, ""));
    vm.method(g, "decodeURI", 1, |vm, a| dec(vm, a, URI));
    vm.method(g, "escape", 1, |vm, a| {
        let s = vm.to_str(&a[0])?;
        let mut out = String::new();
        for u in s.encode_utf16() {
            match char::from_u32(u32::from(u)) {
                Some(c) if c.is_ascii_alphanumeric() || "@*_+-./".contains(c) => out.push(c),
                _ if u < 256 => out.push_str(&format!("%{u:02X}")),
                _ => out.push_str(&format!("%u{u:04X}")),
            }
        }
        Ok(out.into())
    });
    vm.method(g, "unescape", 1, |vm, a| {
        let s = vm.string(&a[0])?;
        let (mut out, mut rest) = (Vec::new(), s.as_str());
        while let Some(c) = rest.chars().next() {
            let hex = |r: Option<&str>| r.and_then(|h| u16::from_str_radix(h, 16).ok());
            if let (true, Some(u)) = (rest.starts_with("%u"), hex(rest.get(2..6))) {
                out.push(u);
                rest = &rest[6..];
            } else if let (true, Some(u)) = (c == '%', hex(rest.get(1..3))) {
                out.push(u);
                rest = &rest[3..];
            } else {
                out.extend(c.encode_utf16(&mut [0; 2]).iter());
                rest = &rest[c.len_utf8()..];
            }
        }
        Ok(String::from_utf16_lossy(&out).into())
    });
    vm.method(g, "eval", 1, |vm, a| match &a[0] {
        Val::Str(s) => {
            let s = s.to_string();
            vm.eval(&s)
        }
        v => Ok(v.clone()),
    });
    vm.method(g, "%parseNumber", 1, |vm, a| Ok(Val::Num(parse_number(&vm.string(&a[0])?))));
}

pub fn setup(vm: &mut Vm) {
    let f = vm.alloc(vm.protos.object, Kind::Native { f: |_, _| Ok(Val::Undef), name: "".into(), len: 0, data: Rc::new([]), new: false });
    vm.protos.function = Some(f);
    globals(vm);
    objects(vm);
    functions(vm);
    arrays(vm);
    errors(vm);
    numbers(vm);
    symbols(vm);
    math(vm);
    strings(vm);
    json(vm);
    runs(vm);
    tables(vm);
    promises(vm);
    dates(vm);
    buffers(vm);
    proxies(vm);
    vm.eval_prelude("prelude.js", include_str!("prelude.js"));
}
