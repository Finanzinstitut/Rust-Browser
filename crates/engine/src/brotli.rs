//! Entpackt Brotli (RFC 7932), gebraucht für Schriften im Format WOFF2.

use crate::bits::{Bits, Code};
use std::sync::OnceLock;

/// Mehr entsteht aus keiner Datei.
const MAX: usize = 60_000_000;
/// Nachbarschaftstabellen (2048 Byte), 121 Umformungen zu je drei Byte, Vor- und Nachsilben (208 Byte), Wörterbuch
fn norm() -> &'static [u8] {
    static N: OnceLock<Vec<u8>> = OnceLock::new();
    N.get_or_init(|| crate::inflate::zlib(include_bytes!("norm/brotli.zz")).unwrap_or_default())
}
const FORMS: usize = 2048;
const SYLLABLES: usize = FORMS + 363;
const WORDS: usize = SYLLABLES + 208;
/// Zweierpotenz der Zahl der Wörter je Länge
const MANY: [u32; 25] = [0, 0, 0, 0, 10, 10, 11, 11, 10, 10, 10, 10, 10, 9, 9, 8, 7, 7, 8, 7, 7, 6, 6, 5, 5];

const INSERT: [(u32, u32); 24] = [(0, 0), (1, 0), (2, 0), (3, 0), (4, 0), (5, 0), (6, 1), (8, 1), (10, 2), (14, 2), (18, 3), (26, 3), (34, 4), (50, 4), (66, 5), (98, 5), (130, 6), (194, 7), (322, 8), (578, 9), (1090, 10), (2114, 12), (6210, 14), (22594, 24)];
const COPY: [(u32, u32); 24] = [(2, 0), (3, 0), (4, 0), (5, 0), (6, 0), (7, 0), (8, 0), (9, 0), (10, 1), (12, 1), (14, 2), (18, 2), (22, 3), (30, 3), (38, 4), (54, 4), (70, 5), (102, 5), (134, 6), (198, 7), (326, 8), (582, 9), (1094, 10), (2118, 24)];
const COUNT: [(u32, u32); 26] = [(1, 2), (5, 2), (9, 2), (13, 2), (17, 3), (25, 3), (33, 3), (41, 3), (49, 4), (65, 4), (81, 4), (97, 4), (113, 5), (145, 5), (177, 5), (209, 5), (241, 6), (305, 6), (369, 7), (497, 8), (753, 9), (1265, 10), (2289, 11), (4337, 12), (8433, 13), (16625, 24)];
/// Anfang der Einfüge- und Kopierlängen je Gruppe
const CELLS: [(usize, usize); 11] = [(0, 0), (0, 8), (0, 0), (0, 8), (8, 0), (8, 8), (0, 16), (16, 0), (8, 16), (16, 8), (16, 16)];

fn more(b: &mut Bits, t: (u32, u32)) -> usize {
    t.0 as usize + b.get(t.1)
}

/// Zahl von 1 bis 256
fn few(b: &mut Bits) -> usize {
    if !b.bit() {
        return 1;
    }
    let n = b.get(3) as u32;
    (1 << n) + 1 + b.get(n)
}

fn code(b: &mut Bits, size: usize) -> Option<Code> {
    let skip = b.get(2);
    let mut lens = vec![0u8; size];
    if skip == 1 {
        let n = b.get(2) + 1;
        let bits = usize::BITS - (size - 1).leading_zeros();
        let s: Vec<usize> = (0..n).map(|_| b.get(bits)).collect();
        if n == 1 {
            return (s[0] < size).then(|| Code::one(s[0] as u16));
        }
        let l: &[u8] = match n { 2 => &[1, 1], 3 => &[1, 2, 2], _ if b.bit() => &[1, 2, 3, 3], _ => &[2; 4] };
        for (s, l) in s.iter().zip(l) {
            *lens.get_mut(*s).filter(|x| **x == 0)? = *l;
        }
        return Code::new(&lens);
    }
    const ORDER: [usize; 18] = [1, 2, 3, 4, 0, 5, 17, 6, 16, 7, 8, 9, 10, 11, 12, 13, 14, 15];
    const VALUE: [(u8, u32); 16] = [(0, 2), (4, 2), (3, 2), (2, 3), (0, 2), (4, 2), (3, 2), (1, 4), (0, 2), (4, 2), (3, 2), (2, 3), (0, 2), (4, 2), (3, 2), (5, 4)];
    let (mut small, mut space) = ([0u8; 18], 32i32);
    for o in &ORDER[skip..] {
        let (v, n) = VALUE[(b.peek() & 15) as usize];
        b.skip(n);
        small[*o] = v;
        if v > 0 {
            space -= 32 >> v;
            if space <= 0 {
                break;
            }
        }
    }
    let small = Code::new(&small)?;
    let (mut at, mut last, mut space, mut run, mut kind) = (0, 8u8, 32768i32, 0usize, 0u8);
    while at < size && space > 0 {
        let s = small.read(b) as u8;
        if s < 16 {
            run = 0;
            lens[at] = s;
            at += 1;
            if s > 0 {
                last = s;
                space -= 32768 >> s;
            }
            continue;
        }
        let (n, v) = if s == 16 { (2, last) } else { (3, 0) };
        if kind != v {
            (run, kind) = (0, v);
        }
        let old = run;
        if run > 0 {
            run = (run - 2) << n;
        }
        run += b.get(n) + 3;
        let add = run - old;
        lens.get_mut(at..at + add)?.fill(v);
        at += add;
        if v > 0 {
            space -= (add as i32) << (15 - v);
        }
    }
    Code::new(&lens)
}

fn map(b: &mut Bits, size: usize) -> Option<(Vec<u8>, usize)> {
    let trees = few(b);
    if trees == 1 {
        return Some((vec![0; size], 1));
    }
    let runs = if b.bit() { b.get(4) + 1 } else { 0 };
    let c = code(b, trees + runs)?;
    let mut out = Vec::with_capacity(size);
    while out.len() < size {
        match c.read(b) {
            0 => out.push(0),
            s if s <= runs => {
                let n = (1 << s) + b.get(s as u32);
                out.resize(out.len() + n, 0);
            }
            s => out.push((s - runs) as u8),
        }
    }
    if out.len() > size {
        return None;
    }
    if b.bit() {
        let mut list: Vec<u8> = (0..=255).collect();
        for v in &mut out {
            let i = usize::from(*v);
            *v = list[i];
            list[..=i].rotate_right(1);
        }
    }
    Some((out, trees))
}

/// Abschnitte einer Art: Literale, Befehle oder Entfernungen
struct Parts {
    n: usize,
    codes: Option<(Code, Code)>,
    left: usize,
    now: usize,
    before: usize,
}

impl Parts {
    fn new(b: &mut Bits) -> Option<Parts> {
        let n = few(b);
        let mut p = Parts { n, codes: None, left: usize::MAX, now: 0, before: 1 };
        if n > 1 {
            let c = (code(b, n + 2)?, code(b, 26)?);
            let k = c.1.read(b);
            p.left = more(b, COUNT[k]);
            p.codes = Some(c);
        }
        Some(p)
    }
    fn step(&mut self, b: &mut Bits) -> usize {
        if self.left == 0 {
            if let Some((kind, count)) = &self.codes {
                let next = match kind.read(b) { 0 => self.before, 1 => (self.now + 1) % self.n, k => k - 2 };
                (self.before, self.now) = (self.now, next);
                let k = count.read(b);
                self.left = more(b, COUNT[k]);
            }
        }
        self.left -= 1;
        self.now
    }
}

/// Ein Wort aus dem Wörterbuch mit seiner Umformung
fn word(len: usize, id: usize, out: &mut Vec<u8>) -> Option<()> {
    let n = norm();
    if !(4..=24).contains(&len) {
        return None;
    }
    let from: usize = (4..len).map(|l| l << MANY[l]).sum();
    let (i, form) = (id & ((1 << MANY[len]) - 1), id >> MANY[len]);
    let form = n.get(FORMS + form * 3..FORMS + form * 3 + 3).filter(|_| form < 121)?;
    let word = n.get(WORDS + from + i * len..WORDS + from + (i + 1) * len)?;
    let part = |i: u8| n[SYLLABLES + usize::from(i)..].iter().copied().take_while(|c| *c != 0);
    out.extend(part(form[0]));
    let kind = usize::from(form[1]);
    let at = out.len();
    out.extend(match kind { 0..=9 => &word[..len.saturating_sub(kind)], 12.. => &word[(kind - 11).min(len)..], _ => word });
    if kind == 10 || kind == 11 {
        let mut i = at;
        while i < out.len() {
            let c = out[i];
            let (step, flip) = match c { 0..=0xbf => (1, if c.is_ascii_lowercase() { 32 } else { 0 }), 0xc0..=0xdf => (2, 32), _ => (3, 5) };
            if let Some(x) = out.get_mut(i + step - 1) {
                *x ^= flip;
            }
            i += step;
            if kind == 10 {
                break;
            }
        }
    }
    out.extend(part(form[2]));
    Some(())
}

pub fn decode(d: &[u8]) -> Option<Vec<u8>> {
    let mut b = Bits::new(d);
    let b = &mut b;
    let window = if !b.bit() {
        16
    } else {
        match b.get(3) {
            0 => match b.get(3) { 0 => 17, 1 => return None, n => 8 + n },
            n => 17 + n,
        }
    };
    let window = (1usize << window) - 16;
    let mut out: Vec<u8> = Vec::new();
    let mut ring = [4usize, 11, 15, 16];
    loop {
        let last = b.bit();
        if last && b.bit() {
            break;
        }
        let n = b.get(2) as u32;
        if n == 3 {
            b.bit();
            let n = b.get(2) as u32;
            let skip = if n > 0 { b.get(8 * n) + 1 } else { 0 };
            b.bytes(skip)?;
            if last { break } else { continue }
        }
        let end = out.len() + b.get(4 * (n + 4)) + 1;
        if end > MAX || b.over() {
            return None;
        }
        if !last && b.bit() {
            let n = end - out.len();
            out.extend(b.bytes(n)?);
            continue;
        }
        let (mut lit, mut cmd, mut dist) = (Parts::new(b)?, Parts::new(b)?, Parts::new(b)?);
        let post = b.get(2) as u32;
        let direct = b.get(4) << post;
        let modes: Vec<usize> = (0..lit.n).map(|_| b.get(2)).collect();
        let (lit_map, lit_trees) = map(b, 64 * lit.n)?;
        let (dist_map, dist_trees) = map(b, 4 * dist.n)?;
        let mut codes = |n: usize, size: usize| (0..n).map(|_| code(b, size)).collect::<Option<Vec<Code>>>();
        let lit_codes = codes(lit_trees, 256)?;
        let cmd_codes = codes(cmd.n, 704)?;
        let dist_codes = codes(dist_trees, 16 + direct + (48 << post))?;
        while out.len() < end {
            let kind = cmd.step(b);
            let c = cmd_codes.get(kind)?.read(b);
            let cell = CELLS[c >> 6];
            let insert = more(b, INSERT[cell.0 + (c >> 3 & 7)]);
            let copy = more(b, COPY[cell.1 + (c & 7)]);
            if out.len() + insert > end || b.over() {
                return None;
            }
            for _ in 0..insert {
                let kind = lit.step(b);
                let back = |i: usize| out.len().checked_sub(i).map_or(0, |i| usize::from(out[i]));
                let t = &norm()[modes.get(kind)? * 512..];
                let near = t[back(1)] | t[256 + back(2)];
                let tree = lit_map[kind * 64 + usize::from(near)];
                let v = lit_codes.get(usize::from(tree))?.read(b) as u8;
                out.push(v);
            }
            if out.len() >= end {
                break;
            }
            let k = if c < 128 {
                0
            } else {
                let kind = dist.step(b);
                let tree = *dist_map.get(kind * 4 + copy.min(5) - 2)?;
                dist_codes.get(usize::from(tree))?.read(b)
            };
            let far = match k {
                0..=3 => ring[k],
                4..=15 => {
                    let i = k - 4;
                    let by = (i % 6) / 2 + 1;
                    let from = ring[i / 6];
                    if i % 2 == 0 { from.checked_sub(by)? } else { from + by }
                }
                _ if k < 16 + direct => k - 15,
                _ => {
                    let k = k - direct - 16;
                    let n = 1 + (k >> (post + 1)) as u32;
                    let base = ((2 + (k >> post & 1)) << n) - 4;
                    ((base + b.get(n)) << post) + (k & ((1 << post) - 1)) + direct + 1
                }
            };
            let most = window.min(out.len());
            if far > most {
                word(copy, far - most - 1, &mut out)?;
                if out.len() > end {
                    return None;
                }
                continue;
            }
            if far == 0 || out.len() + copy > end {
                return None;
            }
            if k != 0 {
                ring = [far, ring[0], ring[1], ring[2]];
            }
            for _ in 0..copy {
                out.push(out[out.len() - far]);
            }
        }
        if last {
            break;
        }
    }
    (!b.over()).then_some(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn matches_reference() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/brotli");
        let mut n = 0;
        for f in std::fs::read_dir(dir).unwrap().flatten().filter(|f| f.path().extension().is_some_and(|e| e == "br")) {
            let d = std::fs::read(f.path()).unwrap();
            let want = super::super::inflate::zlib(&std::fs::read(f.path().with_extension("zz")).unwrap()).unwrap();
            let got = super::decode(&d).unwrap_or_else(|| panic!("{:?}", f.path()));
            assert!(got == want, "{:?}: {} statt {} Byte", f.path(), got.len(), want.len());
            for cut in (0..d.len()).step_by(d.len() / 60 + 1) {
                super::decode(&d[..cut]);
                let mut bad = d.clone();
                bad[cut] ^= 0x24;
                super::decode(&bad);
            }
            n += 1;
        }
        assert!(n >= 4);
    }
}
