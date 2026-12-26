//! Merkt sich fertige Kästen und findet nach Änderungen heraus, welche davon noch stimmen.

use crate::boxes::Node;
use crate::css::{codes, Env, Sieve, Spread, DOWN, SIDE};
use crate::dom::{Dom, Id, Touch, ROOT};
use crate::style::{Fast, Style, Styler};
use std::collections::HashMap;
use std::rc::Rc;

/// Regeln neu anwenden
pub const SELF: u8 = 1;
/// Regeln auf alles unterhalb neu anwenden
pub const SUB: u8 = 2;
/// Unterhalb hat sich etwas geändert.
pub const IN: u8 = 4;
/// Kasten neu bauen, die Regeln gelten weiter
pub const BOX: u8 = 8;

/// Alles, was von einem Element beim letzten Mal herauskam
pub struct Built {
    pub parent: Rc<Style>,
    pub styler: u64,
    pub list: Vec<u32>,
    /// Weder Attribute noch `style` haben mitgeredet.
    pub plain: bool,
    /// Zähler der Liste vorher und nachher
    pub count: Option<(i32, i32)>,
    /// Was die Regeln sagen, was gerade zu sehen ist, und worauf sich die Kinder berufen
    pub target: Rc<Style>,
    pub style: Rc<Style>,
    pub pass: Rc<Style>,
    pub kids: Vec<Rc<Node>>,
    pub out: Vec<Rc<Node>>,
    /// `::before` und `::after`: Regeln, Elternteil, Kasten
    #[allow(clippy::type_complexity)]
    pub extra: [Option<(Vec<u32>, Rc<Style>, Rc<Node>)>; 2],
}

/// Was von einem Layout zum nächsten erhalten bleibt
#[derive(Default)]
pub struct State {
    pub built: Fast<Id, Built>,
    pub texts: Fast<Id, (Rc<Style>, Rc<Node>)>,
    pub marks: Fast<Id, u8>,
    pub root: f32,
    /// Irgendwo steht `inherit` direkt am Element.
    pub strict: bool,
    /// Ein Zusatz wie `::before` zeigt ein Bild; dessen Größe zählt mit.
    pub pictured: bool,
    seen: (Option<Id>, Option<Id>, Option<Id>, Option<String>, usize),
}

pub type Styles = HashMap<Id, Rc<Style>>;

impl State {
    pub fn mark(&mut self, dom: &Dom, id: Id, how: u8) {
        *self.marks.entry(id).or_default() |= how;
        let mut at = id;
        loop {
            let p = match dom.node(at).parent {
                Some(p) if dom.shadow(p).is_some() => {
                    // Kinder eines Wirts stehen irgendwo in seinem Schattenbaum.
                    *self.marks.entry(p).or_default() |= SUB;
                    p
                }
                Some(p) => p,
                None => match dom.host(at) {
                    Some(h) => h,
                    None => return,
                },
            };
            let m = self.marks.entry(p).or_default();
            if *m & IN != 0 {
                return;
            }
            *m |= IN;
            at = p;
        }
    }

    /// Vergisst alles unterhalb, und mit `own` auch das Element selbst.
    pub fn forget(&mut self, dom: &Dom, id: Id, own: bool, styles: &mut Styles) {
        let mut stack = vec![id];
        while let Some(n) = stack.pop() {
            if own || n != id {
                self.built.remove(&n);
                self.texts.remove(&n);
                styles.remove(&n);
            }
            stack.extend(&dom.node(n).children);
            stack.extend(dom.shadow(n));
        }
    }

    /// Setzt die Marken für ein Element, dessen Zutreffen sich geändert haben kann.
    fn wake(&mut self, dom: &Dom, id: Id, how: u8) {
        self.mark(dom, id, SELF);
        if how & SIDE != 0 {
            if let Some(p) = dom.node(id).parent {
                if how & DOWN != 0 {
                    self.mark(dom, p, SUB);
                } else {
                    dom.node(p).children.iter().filter(|c| dom.is_element(**c)).for_each(|c| self.mark(dom, *c, SELF));
                }
            }
        } else if how & DOWN != 0 {
            self.mark(dom, id, SUB);
        }
    }

    /// `:has()`: Wer von `at` aus nach oben (und daneben) davon abhängt, dass sich bei diesen Namen etwas tut
    fn lift(&mut self, dom: &Dom, at: Id, changed: &[u32], whole: bool, spread: &Spread) {
        for h in &spread.has {
            if !(whole && h.vague) && !h.inner.iter().any(|c| changed.contains(c)) {
                continue;
            }
            for a in std::iter::once(at).chain(dom.ancestors(at)) {
                let near: &[Id] = if h.side { dom.node(a).parent.map_or(&[], |p| &dom.node(p).children) } else { &[] };
                for n in std::iter::once(a).chain(near.iter().copied()).filter(|n| dom.is_element(*n)) {
                    if h.names.iter().all(|c| carries(dom, n, *c)) {
                        self.wake(dom, n, h.how);
                    }
                }
            }
        }
    }

    /// Übersetzt die Änderungen am Dokument in Marken an den Elementen.
    pub fn renew(&mut self, dom: &Dom, log: &[Touch], env: &Env, styler: &dyn Fn(Id) -> Rc<Styler>, styles: &mut Styles) {
        let mut parents: Vec<Id> = Vec::new();
        let mut all = false;
        for t in log {
            match t {
                Touch::Attr(id, name, old) => {
                    if !dom.connected(*id) {
                        continue;
                    }
                    let styler = styler(*id);
                    let spread = styler.spread();
                    let (old, now) = (old.as_deref(), dom.attr(*id, name));
                    let mut have = codes(dom, *id);
                    let mut changed = vec![Sieve::code('[', name)];
                    let mut state = |l: &[&str]| changed.extend(l.iter().map(|s| Sieve::code(':', s)));
                    match name.as_str() {
                        "class" => {
                            let (a, b): (Vec<&str>, Vec<&str>) = (old.unwrap_or("").split_ascii_whitespace().collect(), now.unwrap_or("").split_ascii_whitespace().collect());
                            changed.extend(a.iter().filter(|c| !b.contains(c)).chain(b.iter().filter(|c| !a.contains(c))).map(|c| Sieve::code('.', c)));
                        }
                        "id" => {
                            state(&["target"]);
                            changed.extend([old, now].into_iter().flatten().map(|i| Sieve::code('#', i)));
                        }
                        "href" => state(&["link"]),
                        "disabled" => state(&["disabled", "enabled"]),
                        "required" => state(&["required", "optional"]),
                        "readonly" => state(&["read-only", "read-write"]),
                        "placeholder" | "value" | "%value" => state(&["placeholder-shown"]),
                        "slot" => {
                            if let Some(p) = dom.node(*id).parent {
                                self.mark(dom, p, SUB);
                            }
                        }
                        // Größe der Zellen und Bild in `<picture>`
                        "border" | "cellpadding" => self.mark(dom, *id, SUB),
                        "srcset" | "type" if dom.tag(*id) == "source" => parents.extend(dom.node(*id).parent),
                        // Ein Knopf einer Gruppe schaltet andere mit um.
                        "checked" | "selected" | "%checked" | "%selected" | "type" | "name" => all |= spread.codes.contains_key(&Sieve::code(':', "checked")) && matches!(dom.tag(*id), "input" | "option"),
                        _ => {}
                    }
                    have.extend(&changed);
                    let hit = changed[1..].iter().fold(spread.value(name, old, now, &have), |h, c| h | spread.of(*c, &have));
                    self.wake(dom, *id, hit);
                    self.lift(dom, *id, &changed, false, spread);
                }
                Touch::Put(id) => {
                    if dom.connected(*id) {
                        self.mark(dom, *id, SUB);
                        if let Some(p) = dom.node(*id).parent {
                            parents.push(p);
                            self.moved(dom, *id, p, &styler(*id));
                        }
                    }
                }
                Touch::Gone(id, p) => {
                    if !dom.connected(*id) {
                        self.forget(dom, *id, true, styles);
                    }
                    if dom.connected(*p) {
                        self.mark(dom, *p, IN);
                        parents.push(*p);
                        self.moved(dom, *id, *p, &styler(*p));
                    }
                }
                Touch::Text(id) => {
                    if dom.connected(*id) {
                        self.mark(dom, *id, SELF);
                    }
                }
                Touch::Whole(id) => {
                    if dom.connected(*id) {
                        self.forget(dom, *id, false, styles);
                        self.mark(dom, *id, SUB);
                    }
                }
            }
        }
        parents.sort_unstable();
        parents.dedup();
        for p in parents {
            if !dom.connected(p) {
                continue;
            }
            let styler = styler(p);
            let spread = styler.spread();
            if dom.is_element(p) {
                self.wake(dom, p, spread.of(Sieve::code(':', "empty"), &codes(dom, p)));
            }
            let picture = dom.tag(p) == "picture";
            for c in dom.node(p).children.iter().copied().filter(|c| dom.is_element(*c)) {
                if picture {
                    self.mark(dom, c, SELF);
                }
                let have = codes(dom, c);
                for (_, how) in spread.kin.iter().filter(|k| k.0.iter().all(|n| have.contains(n))) {
                    self.wake(dom, c, *how);
                }
            }
        }
        // Zeiger, Eingabefeld und Sprungziel
        let chain = |n: Option<Id>| -> Vec<Id> { n.map(|n| std::iter::once(n).chain(dom.ancestors(n)).collect()).unwrap_or_default() };
        let now = (env.hover, env.active, env.focus, env.target.clone(), env.known.len());
        let old = std::mem::replace(&mut self.seen, now.clone());
        let turn = |st: &mut State, ids: Vec<Id>, name: &str| {
            for id in ids.into_iter().filter(|i| dom.is_element(*i) && dom.connected(*i)) {
                let s = styler(id);
                let (code, spread) = (Sieve::code(':', name), s.spread());
                if spread.codes.contains_key(&code) {
                    st.wake(dom, id, spread.of(code, &codes(dom, id)));
                }
                st.lift(dom, id, &[code], false, spread);
            }
        };
        for (a, b, name) in [(old.0, now.0, "hover"), (old.1, now.1, "active"), (old.2, now.2, "focus-within")] {
            if a != b {
                let (a, b) = (chain(a), chain(b));
                turn(self, a.iter().filter(|i| !b.contains(i)).chain(b.iter().filter(|i| !a.contains(i))).copied().collect(), name);
            }
        }
        if old.2 != now.2 {
            for name in ["focus", "focus-visible"] {
                turn(self, old.2.into_iter().chain(now.2).collect(), name);
            }
        }
        if old.3 != now.3 {
            let ids = [&old.3, &now.3].into_iter().flatten().filter_map(|i| dom.by_id(i)).collect();
            turn(self, ids, "target");
        }
        if old.4 != now.4 {
            let ids = dom.descendants(ROOT).chain(dom.hosts().into_iter().flat_map(|h| dom.descendants(h.1)).collect::<Vec<_>>()).filter(|n| dom.tag(*n).contains('-')).collect();
            turn(self, ids, "defined");
        }
        if all {
            for c in dom.node(ROOT).children.clone() {
                self.mark(dom, c, SUB);
            }
            for (h, _) in dom.hosts() {
                self.mark(dom, h, SUB);
            }
        }
    }

    /// Ein Teilbaum kam unter `p` dazu oder ist dort weg: Was heißt das für `:has()`?
    fn moved(&mut self, dom: &Dom, id: Id, p: Id, styler: &Styler) {
        let spread = styler.spread();
        if spread.has.is_empty() || !dom.is_element(id) {
            return;
        }
        let mut changed: Vec<u32> = std::iter::once(id).chain(dom.descendants(id)).filter(|n| dom.is_element(*n)).flat_map(|n| codes(dom, n)).collect();
        changed.sort_unstable();
        changed.dedup();
        self.lift(dom, p, &changed, true, spread);
        // Neue Nachbarn untereinander
        for h in spread.has.iter().filter(|h| h.side) {
            for c in dom.node(p).children.iter().filter(|c| dom.is_element(**c)) {
                if h.names.iter().all(|n| carries(dom, *c, *n)) {
                    self.wake(dom, *c, h.how);
                }
            }
        }
    }
}

fn carries(dom: &Dom, id: Id, code: u32) -> bool {
    codes(dom, id).contains(&code)
}

/// Vergleicht den weitergeführten Stand mit einem von Grund auf gerechneten. Nur für Prüfungen.
pub fn differs(dom: &Dom, a: &Rc<Node>, b: &Rc<Node>, loose: &std::collections::HashSet<Id>, above: bool, path: &str) -> Option<String> {
    let name = |n: &Node| n.id.map_or("-".into(), |i| format!("{}{}{}", dom.tag(i), dom.attr(i, "id").map_or(String::new(), |i| format!("#{i}")), dom.attr(i, "class").map_or(String::new(), |c| format!(".{c}"))));
    let path = format!("{path} > {}", name(a));
    // Kästen ohne eigenes Element bewegen sich mit dem Kasten darüber.
    let moving = a.id.map_or(above, |i| loose.contains(&i) || dom.ancestors(i).any(|p| loose.contains(&p)));
    if (a.id, &a.kind, &a.marker, a.span) != (b.id, &b.kind, &b.marker, b.span) {
        return Some(format!("{path}: anderer Kasten {:?} statt {:?} {}", a.kind, b.kind, name(b)));
    }
    if !moving && !a.style.same(&b.style) {
        let (x, y) = (format!("{:#?}", a.style), format!("{:#?}", b.style));
        let l: Vec<String> = x.lines().zip(y.lines()).filter(|l| l.0 != l.1).take(4).map(|l| format!("{} statt {}", l.0.trim(), l.1.trim())).collect();
        return Some(format!("{path}: {}", l.join("; ")));
    }
    if a.children.len() != b.children.len() {
        return Some(format!("{path}: {:?} statt {:?}", a.children.iter().map(|c| name(c)).collect::<Vec<_>>(), b.children.iter().map(|c| name(c)).collect::<Vec<_>>()));
    }
    a.children.iter().zip(&b.children).find_map(|(a, b)| differs(dom, a, b, loose, moving, &path))
}
