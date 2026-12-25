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

#[derive(Clone, Debug)]
pub struct Dom {
    nodes: Vec<Node>,
}

impl Default for Dom {
    fn default() -> Self {
        Dom { nodes: vec![Node { parent: None, children: Vec::new(), kind: Kind::Document }] }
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
    }

    pub fn detach(&mut self, id: Id) {
        if let Some(p) = self.nodes[id].parent.take() {
            self.nodes[p].children.retain(|c| *c != id);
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

    pub fn set_attr(&mut self, id: Id, name: &str, value: &str) {
        if let Kind::Element { attrs, .. } = &mut self.nodes[id].kind {
            match attrs.iter_mut().find(|a| a.0 == name) {
                Some(a) => a.1 = value.into(),
                None => attrs.push((name.into(), value.into())),
            }
        }
    }

    pub fn remove_attr(&mut self, id: Id, name: &str) {
        if let Kind::Element { attrs, .. } = &mut self.nodes[id].kind {
            attrs.retain(|a| a.0 != name);
        }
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
            return;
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
    }

    pub fn clear(&mut self, id: Id) {
        for c in std::mem::take(&mut self.nodes[id].children) {
            self.nodes[c].parent = None;
        }
    }

    pub fn copy(&mut self, id: Id, deep: bool) -> Id {
        let kind = self.nodes[id].kind.clone();
        let new = self.create(kind);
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
