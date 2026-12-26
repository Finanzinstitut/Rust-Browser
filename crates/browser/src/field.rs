//! Eingabefeld der Oberfläche: Text, Marke und Auswahl.

#[derive(Clone, Debug, Default)]
pub struct Field {
    pub text: Vec<char>,
    pub at: usize,
    /// Anderes Ende der Auswahl
    pub from: usize,
    pub secret: bool,
}

impl Field {
    pub fn new(text: &str) -> Field {
        let text: Vec<char> = text.chars().collect();
        let n = text.len();
        Field { text, at: n, from: n, secret: false }
    }

    pub fn secret() -> Field {
        Field { secret: true, ..Field::default() }
    }

    pub fn get(&self) -> String {
        self.text.iter().collect()
    }

    pub fn shown(&self) -> String {
        if self.secret { "•".repeat(self.text.len()) } else { self.get() }
    }

    pub fn marked(&self) -> (usize, usize) {
        (self.at.min(self.from), self.at.max(self.from))
    }

    pub fn selection(&self) -> String {
        let (a, b) = self.marked();
        if self.secret { String::new() } else { self.text[a..b].iter().collect() }
    }

    pub fn all(&mut self) {
        (self.from, self.at) = (0, self.text.len());
    }

    pub fn insert(&mut self, s: &str) {
        let (a, b) = self.marked();
        let new: Vec<char> = s.chars().filter(|c| !c.is_control()).collect();
        let n = new.len();
        self.text.splice(a..b, new);
        (self.at, self.from) = (a + n, a + n);
    }

    fn word(&self, mut i: usize, right: bool) -> usize {
        let part = |c: char| c.is_alphanumeric();
        if right {
            while i < self.text.len() && !part(self.text[i]) {
                i += 1;
            }
            while i < self.text.len() && part(self.text[i]) {
                i += 1;
            }
        } else {
            while i > 0 && !part(self.text[i - 1]) {
                i -= 1;
            }
            while i > 0 && part(self.text[i - 1]) {
                i -= 1;
            }
        }
        i
    }

    /// Bearbeitende Tasten; `true`, wenn das Feld sie gebraucht hat.
    pub fn key(&mut self, key: &str, ctrl: bool, shift: bool) -> bool {
        let (a, b) = self.marked();
        let n = self.text.len();
        let go = |f: &mut Field, to: usize| {
            f.at = to;
            if !shift {
                f.from = to;
            }
        };
        match key {
            "ArrowLeft" if a != b && !shift => go(self, a),
            "ArrowRight" if a != b && !shift => go(self, b),
            "ArrowLeft" => go(self, if ctrl { self.word(self.at, false) } else { self.at.saturating_sub(1) }),
            "ArrowRight" => go(self, if ctrl { self.word(self.at, true) } else { (self.at + 1).min(n) }),
            "Home" => go(self, 0),
            "End" => go(self, n),
            "Backspace" | "Delete" => {
                if a == b {
                    self.from = match (key, ctrl) {
                        ("Backspace", false) => a.saturating_sub(1),
                        ("Backspace", true) => self.word(a, false),
                        (_, false) => (a + 1).min(n),
                        _ => self.word(a, true),
                    };
                }
                self.insert("");
            }
            "a" if ctrl => self.all(),
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_like_a_text_field() {
        let mut f = Field::new("hallo welt");
        f.key("Backspace", true, false);
        assert_eq!(f.get(), "hallo ");
        f.insert("ü\n");
        f.key("Home", false, true);
        assert_eq!(f.selection(), "hallo ü");
        f.insert("a");
        f.key("ArrowLeft", false, false);
        f.key("Delete", false, false);
        assert_eq!((f.get().as_str(), f.at), ("", 0));
        assert_eq!(Field { text: vec!['x'], secret: true, ..Field::default() }.shown(), "•");
    }
}
