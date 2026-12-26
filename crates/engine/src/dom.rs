//! Der Dokumentbaum. Knoten liegen in einem Feld und kennen sich über ihre Nummer.

pub type Id = usize;
pub const ROOT: Id = 0;

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Document,
    Text(String),
    Comment(String),
    Element { tag: String, attrs: Vec<(String, String)> },
}

#[derive(Clone, Debug)]
pub struct Node {
    pub parent: Option<Id>,
    pub children: Vec<Id>,
    pub kind: Kind,
}

/// Eine Änderung, nach der Stil und Kästen neu zu rechnen sind
#[derive(Clone, Debug, PartialEq)]
pub enum Touch {
    /// Attribut mit seinem früheren Wert
    Attr(Id, String, Option<String>),
    /// Neu eingehängt
    Put(Id),
    /// Ausgehängt, mit dem früheren Elternteil
    Gone(Id, Id),
    Text(Id),
    /// Alles unterhalb gilt als neu.
    Whole(Id),
}

#[derive(Clone, Debug)]
pub struct Dom {
    nodes: Vec<Node>,
    /// Steigt mit jeder Änderung.
    pub version: u64,
    /// Änderungen seit dem letzten Layout; `None`, solange es keines gibt oder es zu viele sind
    pub log: Option<Vec<Touch>>,
    /// Wirt ↔ Schattenbaum
    marks: std::collections::HashMap<(Id, bool), Id>,
    /// Welche Regelsätze im Schattenbaum eines Wirts gelten
    rules: std::collections::HashMap<Id, Vec<usize>>,
}

impl Default for Dom {
    fn default() -> Self {
        Dom { nodes: vec![Node { parent: None, children: Vec::new(), kind: Kind::Document }], version: 0, log: None, marks: std::collections::HashMap::new(), rules: std::collections::HashMap::new() }
    }
}

impl Dom {
    pub fn node(&self, id: Id) -> &Node {
        &self.nodes[id]
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.len() == 1
    }

    pub fn create(&mut self, kind: Kind) -> Id {
        self.nodes.push(Node { parent: None, children: Vec::new(), kind });
        self.nodes.len() - 1
    }

    pub fn element(&mut self, tag: &str) -> Id {
        self.create(Kind::Element { tag: tag.into(), attrs: Vec::new() })
    }

    pub fn text_node(&mut self, text: &str) -> Id {
        self.create(Kind::Text(text.into()))
    }

    fn note(&mut self, t: Touch) {
        self.version += 1;
        if let Some(l) = &mut self.log {
            if l.len() >= 20_000 {
                self.log = None;
            } else if l.last() != Some(&t) {
                l.push(t);
            }
        }
    }

    pub fn append(&mut self, parent: Id, child: Id) {
        self.insert(parent, child, None);
    }

    /// Hängt `child` vor `before` ein (oder ans Ende). Ein Knoten kann nicht in sich selbst landen.
    pub fn insert(&mut self, parent: Id, child: Id, before: Option<Id>) {
        if before == Some(child) || self.ancestors(parent).any(|a| a == child) || parent == child {
            return;
        }
        self.detach(child);
        let list = &mut self.nodes[parent].children;
        let at = before.and_then(|b| list.iter().position(|c| *c == b)).unwrap_or(list.len());
        list.insert(at, child);
        self.nodes[child].parent = Some(parent);
        self.note(Touch::Put(child));
    }

    pub fn detach(&mut self, id: Id) {
        if let Some(p) = self.nodes[id].parent.take() {
            self.nodes[p].children.retain(|c| *c != id);
            self.note(Touch::Gone(id, p));
        }
    }

    pub fn tag(&self, id: Id) -> &str {
        match &self.nodes[id].kind {
            Kind::Element { tag, .. } => tag,
            _ => "",
        }
    }

    pub fn is_element(&self, id: Id) -> bool {
        matches!(self.nodes[id].kind, Kind::Element { .. })
    }

    pub fn attr(&self, id: Id, name: &str) -> Option<&str> {
        match &self.nodes[id].kind {
            Kind::Element { attrs, .. } => attrs.iter().find(|a| a.0 == name).map(|a| a.1.as_str()),
            _ => None,
        }
    }

    pub fn attrs(&self, id: Id) -> &[(String, String)] {
        if let Kind::Element { attrs, .. } = &self.nodes[id].kind { attrs } else { &[] }
    }

    pub fn set_attr(&mut self, id: Id, name: &str, value: &str) {
        let mut old = None;
        if let Kind::Element { attrs, .. } = &mut self.nodes[id].kind {
            match attrs.iter_mut().find(|a| a.0 == name) {
                Some(a) if a.1 == value => return,
                Some(a) => old = Some(std::mem::replace(&mut a.1, value.into())),
                None => attrs.push((name.into(), value.into())),
            }
        }
        self.note(Touch::Attr(id, name.into(), old));
    }

    pub fn remove_attr(&mut self, id: Id, name: &str) {
        if let Kind::Element { attrs, .. } = &mut self.nodes[id].kind {
            let Some(i) = attrs.iter().position(|a| a.0 == name) else { return };
            let old = attrs.remove(i).1;
            self.note(Touch::Attr(id, name.into(), Some(old)));
        }
    }

    // Was jemand eingegeben hat, steht neben den Angaben der Seite in versteckten Attributen mit `%`.

    /// Der jetzige Inhalt eines Feldes
    pub fn value(&self, id: Id) -> String {
        if let Some(v) = self.attr(id, "%value") {
            return v.into();
        }
        match self.tag(id) {
            "textarea" => self.text(id).strip_prefix('\n').map_or_else(|| self.text(id), str::to_string),
            "select" => self.chosen(id).map(|o| self.value(o)).unwrap_or_default(),
            "option" => self.attr(id, "value").map_or_else(|| self.text(id).split_whitespace().collect::<Vec<_>>().join(" "), str::to_string),
            "input" if matches!(self.attr(id, "type"), Some("checkbox" | "radio")) => self.attr(id, "value").unwrap_or("on").into(),
            _ => self.attr(id, "value").unwrap_or("").into(),
        }
    }

    pub fn checked(&self, id: Id) -> bool {
        let name = if self.tag(id) == "option" { ("%selected", "selected") } else { ("%checked", "checked") };
        self.attr(id, name.0).map_or_else(|| self.attr(id, name.1).is_some(), |v| v == "1")
    }

    pub fn options(&self, id: Id) -> Vec<Id> {
        self.descendants(id).filter(|o| self.tag(*o) == "option").collect()
    }

    /// Der gewählte Eintrag einer Auswahlliste; ohne Angabe der erste
    pub fn chosen(&self, id: Id) -> Option<Id> {
        let all = self.options(id);
        all.iter().rev().find(|o| self.checked(**o)).or_else(|| all.iter().find(|o| self.attr(**o, "disabled").is_none())).copied()
    }

    /// Adresse eines Bildes; ohne `src` die erste aus `srcset`, sonst die aus `<picture>`
    pub fn picture(&self, id: Id) -> Option<&str> {
        let first = |s: &'_ str| s.split_ascii_whitespace().next().map(|u| s.find(u).map_or(0, |i| i)..s.find(u).map_or(0, |i| i + u.trim_end_matches(',').len()));
        let set = |n: Id| self.attr(n, "srcset").and_then(|s| s.get(first(s)?)).filter(|u| !u.is_empty());
        self.attr(id, "src").filter(|s| !s.trim().is_empty()).or_else(|| set(id)).or_else(|| {
            let p = self.nodes[id].parent.filter(|p| self.tag(*p) == "picture")?;
            self.nodes[p].children.iter().filter(|c| self.tag(**c) == "source" && self.attr(**c, "type").is_none_or(|t| !t.contains("webp") && !t.contains("avif"))).find_map(|c| set(*c))
        })
    }

    /// Hängt der Knoten am Dokument?
    pub fn connected(&self, id: Id) -> bool {
        let top = self.ancestors(id).last().unwrap_or(id);
        // Ein Schattenbaum hängt an seinem Wirt.
        top == ROOT || self.host(top).is_some_and(|h| h != id && self.connected(h))
    }

    fn mark(&self, id: Id, name: &str) -> Option<Id> {
        self.marks.get(&(id, name == "host")).copied()
    }

    pub fn host(&self, root: Id) -> Option<Id> {
        self.mark(root, "host")
    }

    pub fn shadow(&self, host: Id) -> Option<Id> {
        self.mark(host, "shadow")
    }

    pub fn set_shadow(&mut self, host: Id, root: Id) {
        self.marks.insert((host, false), root);
        self.marks.insert((root, true), host);
        self.note(Touch::Whole(host));
    }

    pub fn set_rules(&mut self, host: Id, root: Id, keys: Vec<usize>) {
        if self.shadow(host) == Some(root) && self.rules.get(&host) != Some(&keys) {
            self.rules.insert(host, keys);
            if let Some(l) = &mut self.log {
                l.push(Touch::Whole(host));
            }
        }
    }

    pub fn uses_rules(&self, host: Id, key: usize) -> bool {
        self.shadow(host).is_some() && self.rules.get(&host).is_some_and(|l| l.contains(&key))
    }

    /// `<template shadowrootmode>` wird beim Lesen der Seite zum Schattenbaum des Elements darüber.
    pub fn raise_shadows(&mut self) {
        let all: Vec<Id> = self.descendants(ROOT).filter(|n| self.tag(*n) == "template" && self.attr(*n, "shadowrootmode").is_some()).collect();
        for t in all {
            let Some(h) = self.nodes[t].parent.filter(|h| self.is_element(*h) && self.shadow(*h).is_none()) else { continue };
            let mode = if self.attr(t, "shadowrootmode") == Some("closed") { "closed" } else { "open" };
            let r = self.create(Kind::Document);
            for c in self.nodes[t].children.clone() {
                self.insert(r, c, None);
            }
            self.detach(t);
            self.set_attr(h, "%shadow", mode);
            self.set_shadow(h, r);
        }
    }

    pub fn hosts(&self) -> Vec<(Id, Id)> {
        let mut l: Vec<(Id, Id)> = self.marks.iter().filter(|m| !m.0.1).map(|m| (m.0.0, *m.1)).collect();
        l.sort_unstable();
        l
    }

    /// Was wirklich gezeigt wird: der Schattenbaum statt der eigenen Kinder, und in einem `slot` die Kinder des Wirts.
    pub fn shown(&self, id: Id) -> Vec<Id> {
        if let Some(r) = self.shadow(id) {
            return self.nodes[r].children.clone();
        }
        if self.tag(id) == "slot" && !self.marks.is_empty() {
            if let Some(h) = self.ancestors(id).last().and_then(|r| self.host(r)) {
                let name = self.attr(id, "name").unwrap_or("");
                let l: Vec<Id> = self.nodes[h].children.iter().copied().filter(|c| if self.is_element(*c) { self.attr(*c, "slot").unwrap_or("") == name } else { name.is_empty() && !self.text(*c).trim().is_empty() }).collect();
                if !l.is_empty() {
                    return l;
                }
            }
        }
        self.nodes[id].children.clone()
    }

    pub fn has_class(&self, id: Id, class: &str) -> bool {
        self.attr(id, "class").is_some_and(|c| c.split_ascii_whitespace().any(|c| c == class))
    }

    pub fn ancestors(&self, id: Id) -> impl Iterator<Item = Id> + '_ {
        std::iter::successors(self.nodes[id].parent, |p| self.nodes[*p].parent)
    }

    /// Alle Nachfahren in Dokumentreihenfolge.
    pub fn descendants(&self, id: Id) -> Descendants<'_> {
        Descendants { dom: self, stack: self.nodes[id].children.iter().rev().copied().collect() }
    }

    pub fn find(&self, tag: &str) -> Option<Id> {
        self.descendants(ROOT).find(|n| self.tag(*n) == tag)
    }

    pub fn by_id(&self, id: &str) -> Option<Id> {
        self.descendants(ROOT).find(|n| self.attr(*n, "id") == Some(id))
    }

    pub fn text(&self, id: Id) -> String {
        if let Kind::Text(t) = &self.nodes[id].kind {
            return t.clone();
        }
        let parts = self.descendants(id).filter_map(|n| match &self.nodes[n].kind {
            Kind::Text(t) => Some(t.as_str()),
            _ => None,
        });
        parts.collect()
    }

    /// Ersetzt den Inhalt durch reinen Text; bei Textknoten den Text selbst.
    pub fn set_text(&mut self, id: Id, text: &str) {
        if let Kind::Text(t) | Kind::Comment(t) = &mut self.nodes[id].kind {
            *t = text.into();
            return self.note(Touch::Text(id));
        }
        self.clear(id);
        if !text.is_empty() {
            let t = self.text_node(text);
            self.append(id, t);
        }
    }

    pub fn push_text(&mut self, id: Id, more: &str) {
        if let Kind::Text(t) = &mut self.nodes[id].kind {
            t.push_str(more);
        }
        self.note(Touch::Text(id));
    }

    pub fn clear(&mut self, id: Id) {
        for c in std::mem::take(&mut self.nodes[id].children) {
            self.nodes[c].parent = None;
            self.note(Touch::Gone(c, id));
        }
    }

    /// Der Inhalt von `<template>` liegt in einem eigenen Baum, damit ihn niemand für einen Teil der Seite hält.
    pub fn seal(&mut self, root: Id) {
        let all: Vec<Id> = std::iter::once(root).chain(self.descendants(root)).filter(|n| self.tag(*n) == "template" && self.attr(*n, "%content").is_none()).collect();
        for t in all {
            let f = self.create(Kind::Document);
            for c in self.nodes[t].children.clone() {
                self.insert(f, c, None);
            }
            self.set_attr(t, "%content", &f.to_string());
        }
    }

    pub fn content(&self, id: Id) -> Option<Id> {
        self.attr(id, "%content")?.parse().ok()
    }

    pub fn copy(&mut self, id: Id, deep: bool) -> Id {
        let kind = self.nodes[id].kind.clone();
        let new = self.create(kind);
        if let Some(c) = self.content(id) {
            let c = if deep { self.copy(c, true) } else { self.create(Kind::Document) };
            self.set_attr(new, "%content", &c.to_string());
        }
        if deep {
            for c in self.nodes[id].children.clone() {
                let c = self.copy(c, true);
                self.append(new, c);
            }
        }
        new
    }

    /// Übernimmt den Inhalt eines anderen Baums, z. B. für `innerHTML`.
    pub fn adopt(&mut self, from: &Dom, source: Id, parent: Id) {
        for &c in &from.nodes[source].children {
            let new = self.create(from.nodes[c].kind.clone());
            self.append(parent, new);
            self.adopt(from, c, new);
        }
    }
}

pub struct Descendants<'a> {
    dom: &'a Dom,
    stack: Vec<Id>,
}

impl Iterator for Descendants<'_> {
    type Item = Id;
    fn next(&mut self) -> Option<Id> {
        let id = self.stack.pop()?;
        self.stack.extend(self.dom.nodes[id].children.iter().rev());
        Some(id)
    }
}
