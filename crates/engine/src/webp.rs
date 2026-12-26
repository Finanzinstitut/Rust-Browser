//! Liest WebP: verlustbehaftet (VP8), verlustfrei (VP8L), mit Deckkraft und das erste Bild von Animationen.

use crate::bits::{Bits, Code};
use crate::raster::{premultiply, Pixmap};
use crate::value::Color;

/// Feste Tabellen aus der Norm (RFC 6386 und die Beschreibung von WebP)
static NORM: &[u8] = include_bytes!("norm/webp.dat");
const CHANGE: usize = 0;
const START: usize = 1056;
const MODES: usize = 2112;
const DC: usize = 3012;
const AC: usize = 3140;
const NEAR: usize = 3396;
const MAX: usize = 60_000_000;

fn le24(d: &[u8]) -> Option<usize> {
    let d = d.get(..3)?;
    Some(usize::from(d[0]) | usize::from(d[1]) << 8 | usize::from(d[2]) << 16)
}

fn chunks(d: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let head = d.get(at..at + 8)?;
        let n = u32::from_le_bytes(head[4..].try_into().ok()?) as usize;
        let body = &d[at + 8..(at + 8).checked_add(n)?.min(d.len())];
        at = (at + 8).checked_add(n + n % 2)?;
        Some((&head[..4], body))
    })
}

pub fn decode(d: &[u8]) -> Option<Pixmap> {
    let (mut size, mut alpha) = (None, None);
    for (kind, body) in chunks(d.get(12..)?) {
        match kind {
            b"VP8X" => size = Some((le24(body.get(4..)?)? + 1, le24(body.get(7..)?)? + 1)),
            b"ALPH" => alpha = Some(body),
            b"VP8 " | b"VP8L" => return picture(kind, body, alpha),
            b"ANMF" => {
                let (x, y) = (le24(body)? * 2, le24(body.get(3..)?)? * 2);
                let (w, h) = size.filter(|s| s.0 * s.1 <= MAX)?;
                let mut out = Pixmap::new(w, h);
                let mut alpha = None;
                for (kind, body) in chunks(body.get(16..)?) {
                    match kind {
                        b"ALPH" => alpha = Some(body),
                        b"VP8 " | b"VP8L" => {
                            let p = picture(kind, body, alpha)?;
                            for (i, row) in p.data.chunks(p.width).enumerate().take(h.saturating_sub(y)) {
                                let n = p.width.min(w.saturating_sub(x));
                                let at = (y + i) * w + x.min(w);
                                out.data.get_mut(at..at + n)?.copy_from_slice(&row[..n]);
                            }
                            return Some(out);
                        }
                        _ => {}
                    }
                }
                return None;
            }
            _ => {}
        }
    }
    None
}

fn picture(kind: &[u8], d: &[u8], alpha: Option<&[u8]>) -> Option<Pixmap> {
    if kind == b"VP8L" {
        let mut b = Bits::new(d);
        if b.get(8) != 0x2f {
            return None;
        }
        let (w, h) = (b.get(14) + 1, b.get(14) + 1);
        let clear = b.bit();
        b.get(3);
        let data = lossless(&mut b, w, h, true)?;
        let mut out = Pixmap::new(w, h);
        for (o, p) in out.data.iter_mut().zip(data) {
            let [a, r, g, b] = p.to_be_bytes();
            *o = premultiply(Color(r, g, b, if clear { a } else { 255 }));
        }
        return Some(out);
    }
    let mut out = Lossy::open(d)?.run()?;
    if let Some(a) = alpha.and_then(|a| opacity(a, out.width, out.height)) {
        for (o, a) in out.data.iter_mut().zip(a) {
            *o = premultiply(Color(o[0], o[1], o[2], a));
        }
    }
    Some(out)
}

fn opacity(d: &[u8], w: usize, h: usize) -> Option<Vec<u8>> {
    let (&head, body) = d.split_first()?;
    let mut a: Vec<u8> = match head & 3 {
        0 => body.get(..w * h)?.to_vec(),
        1 => lossless(&mut Bits::new(body), w, h, true)?.iter().map(|p| (p >> 8) as u8).collect(),
        _ => return None,
    };
    let filter = head >> 2 & 3;
    for i in (1..w * h).filter(|_| filter > 0) {
        let (x, y) = (i % w, i / w);
        let guess = match filter {
            _ if y == 0 => a[i - 1],
            _ if x == 0 => a[i - w],
            1 => a[i - 1],
            2 => a[i - w],
            _ => (i32::from(a[i - 1]) + i32::from(a[i - w]) - i32::from(a[i - w - 1])).clamp(0, 255) as u8,
        };
        a[i] = a[i].wrapping_add(guess);
    }
    Some(a)
}

// ---------- Verlustfrei ----------

fn code(b: &mut Bits, size: usize) -> Option<Code> {
    if b.bit() {
        let two = b.bit();
        let n = if b.bit() { 8 } else { 1 };
        let first = b.get(n);
        if !two {
            return (first < size).then(|| Code::one(first as u16));
        }
        let second = b.get(8);
        let mut lens = vec![0; size.max(256)];
        lens[first] = 1;
        lens[second] = 1;
        return if first.max(second) < size { Code::new(&lens) } else { None };
    }
    const ORDER: [usize; 19] = [17, 18, 0, 1, 2, 3, 4, 5, 16, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];
    let mut small = [0u8; 19];
    for o in &ORDER[..4 + b.get(4)] {
        small[*o] = b.get(3) as u8;
    }
    let mut left = if b.bit() {
        let n = 2 + 2 * b.get(3) as u32;
        2 + b.get(n)
    } else {
        size
    };
    let small = Code::new(&small)?;
    let (mut lens, mut last) = (Vec::with_capacity(size), 8u8);
    while lens.len() < size && left > 0 {
        left -= 1;
        let (v, n) = match small.read(b) {
            16 => (last, 3 + b.get(2)),
            17 => (0, 3 + b.get(3)),
            18 => (0, 11 + b.get(7)),
            l => {
                if l > 0 {
                    last = l as u8;
                }
                (l as u8, 1)
            }
        };
        lens.resize(lens.len() + n, v);
    }
    if lens.len() > size {
        return None;
    }
    Code::new(&lens)
}

fn long(b: &mut Bits, p: usize) -> usize {
    if p < 4 {
        return p + 1;
    }
    let n = (p - 2) >> 1;
    ((2 + (p & 1)) << n) + b.get(n as u32) + 1
}

fn part(a: u32, b: u32, f: impl Fn(i32, i32) -> i32) -> u32 {
    let (a, b) = (a.to_be_bytes(), b.to_be_bytes());
    u32::from_be_bytes(std::array::from_fn(|i| f(i32::from(a[i]), i32::from(b[i])) as u8))
}
fn add(a: u32, b: u32) -> u32 {
    let x = (a & 0xff00_ff00).wrapping_add(b & 0xff00_ff00) & 0xff00_ff00;
    x | (a & 0x00ff_00ff).wrapping_add(b & 0x00ff_00ff) & 0x00ff_00ff
}
fn mean(a: u32, b: u32) -> u32 {
    (((a ^ b) & 0xfefe_fefe) >> 1).wrapping_add(a & b)
}

enum Change {
    Guess(u32, Vec<u32>),
    Tint(u32, Vec<u32>),
    Green,
    Palette(u32, usize, Vec<u32>),
}

fn lossless(b: &mut Bits, w: usize, h: usize, top: bool) -> Option<Vec<u32>> {
    if w * h > MAX {
        return None;
    }
    let (mut changes, mut wide) = (Vec::new(), w);
    while top && b.bit() {
        let size = |n: u32| (wide.div_ceil(1 << n), h.div_ceil(1 << n));
        changes.push(match b.get(2) {
            k @ (0 | 1) => {
                let n = b.get(3) as u32 + 2;
                let data = lossless(b, size(n).0, size(n).1, false)?;
                if k == 0 { Change::Guess(n, data) } else { Change::Tint(n, data) }
            }
            2 => Change::Green,
            _ => {
                let n = b.get(8) + 1;
                let mut p = lossless(b, n, 1, false)?;
                (1..n).for_each(|i| p[i] = add(p[i], p[i - 1]));
                let pack = match n { 0..=2 => 3, 3..=4 => 2, 5..=16 => 1, _ => 0 };
                let full = wide;
                wide = wide.div_ceil(1 << pack);
                Change::Palette(pack, full, p)
            }
        });
        if changes.len() > 4 {
            return None;
        }
    }
    let mut data = pixels(b, wide, h, top)?;
    for c in changes.iter().rev() {
        match c {
            Change::Green => data.iter_mut().for_each(|p| {
                let g = *p >> 8 & 255;
                *p = add(*p, g << 16 | g);
            }),
            Change::Tint(n, t) => {
                let row = wide.div_ceil(1 << n);
                for (i, p) in data.iter_mut().enumerate() {
                    let [_, rb, gb, gr] = t[(i / wide >> n) * row + (i % wide >> n)].to_be_bytes().map(|v| i32::from(v as i8));
                    let [a, r, g, b] = p.to_be_bytes();
                    let green = i32::from(g as i8);
                    let r = r.wrapping_add((gr * green >> 5) as u8);
                    let b = b.wrapping_add((gb * green >> 5) as u8).wrapping_add((rb * i32::from(r as i8) >> 5) as u8);
                    *p = u32::from_be_bytes([a, r, g, b]);
                }
            }
            Change::Guess(n, t) => {
                let row = wide.div_ceil(1 << n);
                for i in 0..data.len() {
                    let (x, y) = (i % wide, i / wide);
                    let guess = if i == 0 {
                        0xff00_0000
                    } else if y == 0 {
                        data[i - 1]
                    } else if x == 0 {
                        data[i - wide]
                    } else {
                        let (l, t0, tr, tl) = (data[i - 1], data[i - wide], data[i - wide + 1], data[i - wide - 1]);
                        match t[(y >> n) * row + (x >> n)] >> 8 & 15 {
                            1 => l,
                            2 => t0,
                            3 => tr,
                            4 => tl,
                            5 => mean(mean(l, tr), t0),
                            6 => mean(l, tl),
                            7 => mean(l, t0),
                            8 => mean(tl, t0),
                            9 => mean(t0, tr),
                            10 => mean(mean(l, tl), mean(t0, tr)),
                            11 => {
                                let far = |a: u32| a.to_be_bytes().iter().zip(tl.to_be_bytes()).map(|(a, b)| i32::from(a.abs_diff(b))).sum::<i32>();
                                // Abstand der Schätzung zu links ist oben gegen oben links, und umgekehrt.
                                if far(t0) < far(l) { l } else { t0 }
                            }
                            12 => u32::from_be_bytes(std::array::from_fn(|k| (i32::from(l.to_be_bytes()[k]) + i32::from(t0.to_be_bytes()[k]) - i32::from(tl.to_be_bytes()[k])).clamp(0, 255) as u8)),
                            13 => part(mean(l, t0), tl, |a, b| (a + (a - b) / 2).clamp(0, 255)),
                            _ => 0xff00_0000,
                        }
                    };
                    data[i] = add(data[i], guess);
                }
            }
            Change::Palette(pack, full, p) => {
                let bits = 8 >> pack;
                let mut out = Vec::with_capacity(full * h);
                for row in data.chunks(wide) {
                    out.extend((0..*full).map(|x| {
                        let v = row[x >> pack] >> 8 & 255;
                        let i = v >> ((x & ((1 << pack) - 1)) * bits) & ((1u32 << bits) - 1);
                        p.get(i as usize).copied().unwrap_or(0)
                    }));
                }
                data = out;
                wide = *full;
            }
        }
    }
    Some(data)
}

fn pixels(b: &mut Bits, w: usize, h: usize, top: bool) -> Option<Vec<u32>> {
    let cache = if b.bit() { b.get(4) as u32 } else { 0 };
    if cache > 11 {
        return None;
    }
    let (mut step, mut which) = (0, Vec::new());
    if top && b.bit() {
        step = b.get(3) as u32 + 2;
        which = lossless(b, w.div_ceil(1 << step), h.div_ceil(1 << step), false)?;
    }
    let groups = which.iter().map(|p| p >> 8 & 0xffff).max().unwrap_or(0) as usize + 1;
    let colors = if cache > 0 { 1 << cache } else { 0 };
    let mut codes = Vec::new();
    for _ in 0..groups {
        let mut one = || -> Option<[Code; 5]> { Some([code(b, 280 + colors)?, code(b, 256)?, code(b, 256)?, code(b, 256)?, code(b, 40)?]) };
        codes.push(one()?);
        if b.over() {
            return None;
        }
    }
    let row = w.div_ceil(1 << step);
    let mut seen = vec![0u32; colors];
    let mut out: Vec<u32> = Vec::with_capacity(w * h);
    let keep = |seen: &mut Vec<u32>, p: u32| {
        if cache > 0 {
            seen[(p.wrapping_mul(0x1e35_a7bd) >> (32 - cache)) as usize] = p;
        }
    };
    while out.len() < w * h {
        let (x, y) = (out.len() % w, out.len() / w);
        let g = if which.is_empty() { 0 } else { (which[(y >> step) * row + (x >> step)] >> 8 & 0xffff) as usize };
        let c = &codes[g];
        match c[0].read(b) {
            s @ 0..=255 => {
                let (r, bl, a) = (c[1].read(b), c[2].read(b), c[3].read(b));
                let p = (a << 24 | r << 16 | s << 8 | bl) as u32;
                keep(&mut seen, p);
                out.push(p);
            }
            s @ 256..=279 => {
                let n = long(b, s - 256);
                let k = c[4].read(b);
                let far = long(b, k);
                let far = if far > 120 {
                    far - 120
                } else {
                    let at = |i: usize| NORM[NEAR + (far - 1) * 2 + i] as i8 as isize;
                    (at(0) + at(1) * w as isize).max(1) as usize
                };
                if far > out.len() || out.len() + n > w * h || b.over() {
                    return None;
                }
                for _ in 0..n {
                    let p = out[out.len() - far];
                    keep(&mut seen, p);
                    out.push(p);
                }
            }
            s => out.push(*seen.get(s - 280)?),
        }
    }
    (!b.over()).then_some(out)
}

// ---------- Verlustbehaftet ----------

/// Arithmetischer Decoder
struct Bool<'a> {
    data: &'a [u8],
    at: usize,
    value: u64,
    bits: i32,
    range: u32,
}

impl<'a> Bool<'a> {
    fn new(data: &'a [u8]) -> Bool<'a> {
        Bool { data, at: 0, value: 0, bits: 0, range: 255 }
    }
    #[inline]
    fn get(&mut self, p: u8) -> bool {
        // `value` hält `bits` noch nicht verbrauchte Bits, mindestens acht zum Vergleichen.
        while self.bits < 16 {
            self.value = self.value << 8 | u64::from(self.data.get(self.at).copied().unwrap_or(0));
            self.at += 1;
            self.bits += 8;
        }
        let split = 1 + (((self.range - 1) * u32::from(p)) >> 8);
        let big = u64::from(split) << (self.bits - 8);
        let yes = self.value >= big;
        if yes {
            self.value -= big;
            self.range -= split;
        } else {
            self.range = split;
        }
        let n = self.range.leading_zeros() as i32 - 24;
        self.range <<= n;
        self.bits -= n;
        yes
    }
    fn flag(&mut self) -> bool {
        self.get(128)
    }
    fn num(&mut self, n: u32) -> i32 {
        (0..n).fold(0, |v, _| v << 1 | i32::from(self.flag()))
    }
    fn signed(&mut self, n: u32) -> i32 {
        let v = self.num(n);
        if self.flag() { -v } else { v }
    }
    fn maybe(&mut self, n: u32) -> i32 {
        if self.flag() { self.signed(n) } else { 0 }
    }
}

#[derive(Clone, Copy, Default)]
struct Block {
    level: i32,
    inner: bool,
}

struct Lossy<'a> {
    w: usize,
    h: usize,
    mw: usize,
    mh: usize,
    b: Bool<'a>,
    parts: Vec<Bool<'a>>,
    probs: Vec<u8>,
    segments: bool,
    seg_map: Option<[u8; 3]>,
    /// y1 dc/ac, y2 dc/ac, uv dc/ac je Abschnitt
    quant: [[i32; 6]; 4],
    level: [i32; 4],
    simple: bool,
    sharp: i32,
    delta: Option<(i32, i32)>,
    skip: Option<u8>,
}

/// Bild mit einer Zeile und einer Spalte Rand
struct Plane {
    data: Vec<u8>,
    wide: usize,
}

const ZIGZAG: [usize; 16] = [0, 1, 4, 8, 5, 2, 3, 6, 9, 12, 13, 10, 7, 11, 14, 15];
const BANDS: [usize; 17] = [0, 1, 2, 3, 6, 4, 5, 6, 6, 6, 6, 6, 6, 6, 6, 7, 0];

impl<'a> Lossy<'a> {
    fn open(d: &'a [u8]) -> Option<Lossy<'a>> {
        let tag = le24(d)?;
        if tag & 1 == 1 || d.get(3..6)? != [0x9d, 1, 0x2a] {
            return None;
        }
        let two = |i: usize| Some(usize::from(*d.get(i)?) | usize::from(*d.get(i + 1)? & 0x3f) << 8);
        let (w, h) = (two(6)?, two(8)?);
        if w * h == 0 || w * h > MAX {
            return None;
        }
        let (first, rest) = d.get(10..)?.split_at_checked(tag >> 5)?;
        let mut b = Bool::new(first);
        b.num(2);
        let segments = b.flag();
        let (mut map, mut absolute) = (None, false);
        let (mut sq, mut sl) = ([0; 4], [0; 4]);
        if segments {
            let with = b.flag();
            if b.flag() {
                absolute = b.flag();
                sq = std::array::from_fn(|_| b.maybe(7));
                sl = std::array::from_fn(|_| b.maybe(6));
            }
            if with {
                map = Some(std::array::from_fn(|_| if b.flag() { b.num(8) as u8 } else { 255 }));
            }
        }
        let (simple, base, sharp) = (b.flag(), b.num(6), b.num(3));
        let mut delta = None;
        if b.flag() {
            let mut v = [0; 8];
            if b.flag() {
                v = std::array::from_fn(|_| b.maybe(6));
            }
            delta = Some((v[0], v[4]));
        }
        let count = 1 << b.num(2);
        let q = b.num(7);
        let more: [i32; 5] = std::array::from_fn(|_| b.maybe(4));
        b.flag();
        let level = sl.map(|s| if !segments { base } else if absolute { s } else { base + s }.clamp(0, 63));
        let quant = sq.map(|s| {
            let q = if !segments { q } else if absolute { s } else { q + s };
            let dc = |d: i32| i32::from(NORM[DC + (q + d).clamp(0, 127) as usize]);
            let ac = |d: i32| {
                let i = AC + (q + d).clamp(0, 127) as usize * 2;
                i32::from(NORM[i]) | i32::from(NORM[i + 1]) << 8
            };
            [dc(more[0]), ac(0), dc(more[1]) * 2, (ac(more[2]) * 155 / 100).max(8), dc(more[3]).min(132), ac(more[4])]
        });
        let probs = (0..1056).map(|i| if b.get(NORM[CHANGE + i]) { b.num(8) as u8 } else { NORM[START + i] }).collect();
        let skip = b.flag().then(|| b.num(8) as u8);
        let (sizes, mut body) = rest.split_at_checked(3 * (count - 1))?;
        let mut parts = Vec::new();
        for i in 0..count {
            let n = if i + 1 < count { le24(&sizes[i * 3..])?.min(body.len()) } else { body.len() };
            let (a, more) = body.split_at(n);
            parts.push(Bool::new(a));
            body = more;
        }
        Some(Lossy { w, h, mw: w.div_ceil(16), mh: h.div_ceil(16), b, parts, probs, segments, seg_map: map, quant, level, simple, sharp, delta, skip })
    }

    fn run(mut self) -> Option<Pixmap> {
        let (mw, mh) = (self.mw, self.mh);
        // Am rechten Rand liest die Vorhersage vier Bildpunkte weiter.
        let new = |k: usize| Plane { data: vec![0; (mw * k + 5) * (mh * k + 1)], wide: mw * k + 5 };
        let mut planes = [new(16), new(8), new(8)];
        for (p, k) in planes.iter_mut().zip([16, 8, 8]) {
            p.data[..p.wide].fill(127);
            (1..=mh * k).for_each(|y| p.data[y * p.wide] = 129);
        }
        let mut blocks = vec![Block::default(); mw * mh];
        let mut above = vec![[0u8; 9]; mw];
        let mut above_modes = vec![[0usize; 4]; mw];
        for my in 0..mh {
            let (mut left, mut left_modes) = ([0u8; 9], [0usize; 4]);
            let n = my % self.parts.len();
            if self.b.at > self.b.data.len() + 16 {
                return None;
            }
            for mx in 0..mw {
                let b = &mut self.b;
                let seg = self.seg_map.map_or(0, |p| if b.get(p[0]) { 2 + usize::from(b.get(p[2])) } else { usize::from(b.get(p[1])) });
                let skip = self.skip.is_some_and(|p| b.get(p));
                // 0 DC, 1 TM, 2 senkrecht, 3 waagerecht, 4 einzeln
                let mode = if !b.get(145) { 4 } else if !b.get(156) { if b.get(163) { 2 } else { 0 } } else if b.get(128) { 1 } else { 3 };
                let mut modes = [mode; 16];
                if mode == 4 {
                    for i in 0..16 {
                        let up = if i < 4 { above_modes[mx][i] } else { modes[i - 4] };
                        let side = if i % 4 == 0 { left_modes[i / 4] } else { modes[i - 1] };
                        let p = &NORM[MODES + (up * 10 + side) * 9..][..9];
                        modes[i] = if !b.get(p[0]) { 0 } else if !b.get(p[1]) { 1 } else if !b.get(p[2]) { 2 } else if !b.get(p[3]) {
                            if !b.get(p[4]) { 3 } else if b.get(p[5]) { 6 } else { 5 }
                        } else if !b.get(p[6]) { 4 } else if !b.get(p[7]) { 7 } else if b.get(p[8]) { 9 } else { 8 };
                    }
                }
                above_modes[mx] = std::array::from_fn(|i| modes[12 + i]);
                left_modes = std::array::from_fn(|i| modes[i * 4 + 3]);
                let color = if !b.get(142) { 0 } else if !b.get(114) { 2 } else if b.get(183) { 1 } else { 3 };

                let mut data = [[0i32; 16]; 24];
                let mut any = false;
                if skip {
                    let keep = |c: &mut [u8; 9]| *c = [0, 0, 0, 0, 0, 0, 0, 0, if mode == 4 { c[8] } else { 0 }];
                    keep(&mut above[mx]);
                    keep(&mut left);
                } else {
                    any = tokens(&mut self.parts[n], &self.probs, &self.quant[seg], mode != 4, &mut above[mx], &mut left, &mut data);
                }

                let (p, x, y) = (&mut planes[0], mx * 16 + 1, my * 16 + 1);
                if mode == 4 {
                    let up = (y - 1) * p.wide + x + 16;
                    let corner: [u8; 4] = if my == 0 { [127; 4] } else if mx + 1 == mw { [p.data[up - 1]; 4] } else { std::array::from_fn(|i| p.data[up + i]) };
                    for (i, m) in modes.iter().enumerate() {
                        p.small(x + i % 4 * 4, y + i / 4 * 4, *m, (i % 4 == 3).then_some(corner));
                        p.add(x + i % 4 * 4, y + i / 4 * 4, &data[i]);
                    }
                } else {
                    p.big(x, y, 16, mode, mx > 0, my > 0);
                    (0..16).for_each(|i| p.add(x + i % 4 * 4, y + i / 4 * 4, &data[i]));
                }
                for (k, p) in planes[1..].iter_mut().enumerate() {
                    let (x, y) = (mx * 8 + 1, my * 8 + 1);
                    p.big(x, y, 8, color, mx > 0, my > 0);
                    (0..4).for_each(|i| p.add(x + i % 2 * 4, y + i / 2 * 4, &data[16 + k * 4 + i]));
                }
                let mut level = self.level[if self.segments { seg } else { 0 }];
                if let Some((all, single)) = self.delta {
                    level = (level + all + if mode == 4 { single } else { 0 }).clamp(0, 63);
                }
                blocks[my * mw + mx] = Block { level, inner: any || mode == 4 };
            }
        }
        self.smooth(&mut planes, &blocks);
        Some(self.colors(&planes))
    }

    /// Glättet die Kanten zwischen den Blöcken.
    fn smooth(&self, planes: &mut [Plane; 3], blocks: &[Block]) {
        for (i, b) in blocks.iter().enumerate().filter(|b| b.1.level > 0) {
            let (mx, my) = (i % self.mw, i / self.mw);
            let mut inside = b.level >> if self.sharp > 4 { 2 } else { i32::from(self.sharp > 0) };
            if self.sharp > 0 {
                inside = inside.min(9 - self.sharp);
            }
            let inside = inside.max(1);
            let hot = if b.level >= 40 { 2 } else { i32::from(b.level >= 15) };
            let (outer, inner) = ((b.level + 2) * 2 + inside, b.level * 2 + inside);
            for (n, p) in planes.iter_mut().enumerate().take(if self.simple { 1 } else { 3 }) {
                let k = if n == 0 { 16 } else { 8 };
                let at = (my * k + 1) * p.wide + mx * k + 1;
                for (step, along, edge) in [(1, p.wide, mx > 0), (p.wide, 1, my > 0)] {
                    if edge {
                        (0..k).for_each(|j| filter(&mut p.data, at + j * along, step, outer, inside, hot, true, self.simple));
                    }
                    for e in (4..k).step_by(4).filter(|_| b.inner) {
                        (0..k).for_each(|j| filter(&mut p.data, at + e * step + j * along, step, inner, inside, hot, false, self.simple));
                    }
                }
            }
        }
    }

    fn colors(&self, [y, u, v]: &[Plane; 3]) -> Pixmap {
        let mut out = Pixmap::new(self.w, self.h);
        let (cw, ch) = (self.w.div_ceil(2), self.h.div_ceil(2));
        for (py, row) in out.data.chunks_mut(self.w).enumerate() {
            let near = |i: usize, end: usize| if i % 2 == 0 { (i / 2).saturating_sub(1) } else { (i / 2 + 1).min(end - 1) };
            let (a, b) = ((py / 2 + 1) * u.wide + 1, (near(py, ch) + 1) * u.wide + 1);
            let line = &y.data[(py + 1) * y.wide + 1..];
            for (px, o) in row.iter_mut().enumerate() {
                let (c, d) = (px / 2, near(px, cw));
                let mix = |p: &Plane| (9 * i32::from(p.data[a + c]) + 3 * i32::from(p.data[a + d]) + 3 * i32::from(p.data[b + c]) + i32::from(p.data[b + d]) + 8) >> 4;
                let (l, u, v) = ((i32::from(line[px]) - 16) * 76309, mix(u) - 128, mix(v) - 128);
                let to = |v: i32| ((v + 32768) >> 16).clamp(0, 255) as u8;
                *o = [to(l + 104_597 * v), to(l - 25_675 * u - 53_279 * v), to(l + 132_201 * u), 255];
            }
        }
        out
    }
}

/// Liest alle Werte eines Makroblocks. In `ctx` steht je Spalte oder Zeile: 4 × Helligkeit, 2 × U, 2 × V, Y2.
fn tokens(b: &mut Bool, probs: &[u8], q: &[i32; 6], second: bool, above: &mut [u8; 9], left: &mut [u8; 9], data: &mut [[i32; 16]; 24]) -> bool {
    let mut read = |kind: usize, near: u8, start: usize, dc: i32, ac: i32, out: &mut [i32; 16]| -> usize {
        let at = |i: usize, near: usize| &probs[((kind * 8 + BANDS[i]) * 3 + near) * 11..][..11];
        let mut p = at(start, usize::from(near));
        let mut i = start;
        let mut last = 0;
        while i < 16 {
            if !b.get(p[0]) {
                break;
            }
            while !b.get(p[1]) {
                i += 1;
                if i == 16 {
                    return last;
                }
                p = at(i, 0);
            }
            let v = if !b.get(p[2]) {
                1
            } else if !b.get(p[3]) {
                if !b.get(p[4]) { 2 } else { 3 + i32::from(b.get(p[5])) }
            } else {
                let (base, extra): (i32, &[u8]) = if !b.get(p[6]) {
                    if b.get(p[7]) { (7, &[165, 145]) } else { (5, &[159]) }
                } else if !b.get(p[8]) {
                    if b.get(p[9]) { (19, &[176, 155, 140, 135]) } else { (11, &[173, 148, 140]) }
                } else if b.get(p[10]) {
                    (67, &[254, 254, 243, 230, 196, 177, 153, 140, 133, 130, 129])
                } else {
                    (35, &[180, 157, 141, 134, 130])
                };
                base + extra.iter().fold(0, |v, p| v << 1 | i32::from(b.get(*p)))
            };
            let s = if b.flag() { -v } else { v };
            out[ZIGZAG[i]] = s * if i == 0 { dc } else { ac };
            i += 1;
            last = i;
            p = at(i, if v > 1 { 2 } else { 1 });
        }
        last
    };
    let mut any = false;
    if second {
        let mut t = [0; 16];
        let n = read(1, above[8] + left[8], 0, q[2], q[3], &mut t);
        above[8] = u8::from(n > 0);
        left[8] = above[8];
        any |= n > 0;
        // Umkehrung der Walsh-Hadamard-Umformung
        for i in 0..4 {
            let (a, b, c, d) = (t[i] + t[i + 12], t[i + 4] + t[i + 8], t[i + 4] - t[i + 8], t[i] - t[i + 12]);
            (t[i], t[i + 4], t[i + 8], t[i + 12]) = (a + b, c + d, a - b, d - c);
        }
        for (i, r) in t.chunks(4).enumerate() {
            let (a, b, c, d) = (r[0] + r[3], r[1] + r[2], r[1] - r[2], r[0] - r[3]);
            [a + b, c + d, a - b, d - c].iter().enumerate().for_each(|(k, v)| data[i * 4 + k][0] = (v + 3) >> 3);
        }
    }
    for (i, out) in data.iter_mut().enumerate() {
        let (kind, col, row, dc, ac) = match i {
            0..=15 => (if second { 0 } else { 3 }, i % 4, i / 4, q[0], q[1]),
            _ => (2, 4 + (i - 16) / 4 * 2 + i % 2, 4 + (i - 16) / 4 * 2 + i / 2 % 2, q[4], q[5]),
        };
        let n = read(kind, above[col] + left[row], usize::from(kind == 0), dc, ac, out);
        above[col] = u8::from(n > 0);
        left[row] = above[col];
        any |= n > 0;
    }
    any
}

impl Plane {
    fn big(&mut self, x: usize, y: usize, k: usize, mode: usize, has_left: bool, has_top: bool) {
        let w = self.wide;
        let at = y * w + x;
        match mode {
            0 => {
                let (mut sum, mut n) = (0u32, 0u32);
                if has_top {
                    sum += self.data[at - w..at - w + k].iter().map(|v| u32::from(*v)).sum::<u32>();
                    n += k as u32;
                }
                if has_left {
                    sum += (0..k).map(|i| u32::from(self.data[at + i * w - 1])).sum::<u32>();
                    n += k as u32;
                }
                let v = (sum + n / 2).checked_div(n).unwrap_or(128) as u8;
                (0..k).for_each(|i| self.data[at + i * w..at + i * w + k].fill(v));
            }
            1 => {
                let corner = i32::from(self.data[at - w - 1]);
                for i in 0..k {
                    let side = i32::from(self.data[at + i * w - 1]) - corner;
                    (0..k).for_each(|j| self.data[at + i * w + j] = (side + i32::from(self.data[at - w + j])).clamp(0, 255) as u8);
                }
            }
            2 => (0..k).for_each(|i| self.data.copy_within(at - w..at - w + k, at + i * w)),
            _ => (0..k).for_each(|i| {
                let v = self.data[at + i * w - 1];
                self.data[at + i * w..at + i * w + k].fill(v);
            }),
        }
    }

    /// Vorhersage für 4 × 4 Bildpunkte
    fn small(&mut self, x: usize, y: usize, mode: usize, corner: Option<[u8; 4]>) {
        let w = self.wide;
        let at = y * w + x;
        let t: [i32; 8] = std::array::from_fn(|i| i32::from(match corner { Some(c) if i > 3 => c[i - 4], _ => self.data[at - w + i] }));
        let l: [i32; 4] = std::array::from_fn(|i| i32::from(self.data[at + i * w - 1]));
        let c = i32::from(self.data[at - w - 1]);
        let two = |a: i32, b: i32| (a + b + 1) >> 1;
        let three = |a: i32, b: i32, c: i32| (a + 2 * b + c + 2) >> 2;
        // Rand von unten links über die Ecke nach oben rechts
        let e: [i32; 13] = [l[3], l[2], l[1], l[0], c, t[0], t[1], t[2], t[3], t[4], t[5], t[6], t[7]];
        let m = |i: usize| three(e[i - 1], e[i], e[i + 1]);
        let h = |i: usize| two(e[i], e[i + 1]);
        let f = |r: usize, k: usize| -> i32 {
            match mode {
                0 => (t[..4].iter().sum::<i32>() + l.iter().sum::<i32>() + 4) >> 3,
                1 => (l[r] + t[k] - c).clamp(0, 255),
                2 => m(5 + k),
                3 => match r { 3 => three(l[2], l[3], l[3]), 2 => three(l[1], l[2], l[3]), 1 => three(l[0], l[1], l[2]), _ => three(c, l[0], l[1]) },
                4 => if r + k == 6 { three(t[6], t[7], t[7]) } else { m(6 + r + k) },
                5 => m(4 + k - r),
                6 => match (r, k) {
                    (3, 0) => m(2),
                    (2, 0) => m(3),
                    (0 | 2, _) => h(4 + k - r / 2),
                    _ => m(4 + k - r / 2),
                },
                7 => match (r, k) {
                    (3, 3) => m(11),
                    (2, 3) => m(10),
                    (0 | 2, _) => two(t[k + r / 2], t[k + r / 2 + 1]),
                    _ => m(6 + k + r / 2),
                },
                8 => match (r, k) {
                    (_, 0) => h(3 - r),
                    (_, 1) => m(4 - r),
                    (0, _) => m(3 + k),
                    (1, 2) => h(3),
                    (1, _) => m(4),
                    (2, 2) => h(2),
                    (2, _) => m(3),
                    (_, 2) => h(1),
                    _ => m(2),
                },
                _ => match 2 * r + k {
                    0 => two(l[0], l[1]),
                    1 => three(l[0], l[1], l[2]),
                    2 => two(l[1], l[2]),
                    3 => three(l[1], l[2], l[3]),
                    4 => two(l[2], l[3]),
                    5 => three(l[2], l[3], l[3]),
                    _ => l[3],
                },
            }
        };
        let v: [u8; 16] = std::array::from_fn(|i| f(i / 4, i % 4) as u8);
        (0..4).for_each(|r| self.data[at + r * w..at + r * w + 4].copy_from_slice(&v[r * 4..r * 4 + 4]));
    }

    /// Rechnet die Abweichung aus und addiert sie.
    fn add(&mut self, x: usize, y: usize, d: &[i32; 16]) {
        if d.iter().all(|v| *v == 0) {
            return;
        }
        let (sin, cos) = (|v: i32| (v * 35468) >> 16, |v: i32| v + ((v * 20091) >> 16));
        let turn = |p: [i32; 4]| {
            let (a, b, c, d) = (p[0] + p[2], p[0] - p[2], sin(p[1]) - cos(p[3]), cos(p[1]) + sin(p[3]));
            [a + d, b + c, b - c, a - d]
        };
        let mut t = [0; 16];
        for i in 0..4 {
            turn([d[i], d[i + 4], d[i + 8], d[i + 12]]).iter().enumerate().for_each(|(k, v)| t[i + k * 4] = *v);
        }
        for r in 0..4 {
            let v = turn([t[r * 4], t[r * 4 + 1], t[r * 4 + 2], t[r * 4 + 3]]);
            for (k, v) in v.iter().enumerate() {
                let p = &mut self.data[(y + r) * self.wide + x + k];
                *p = (i32::from(*p) + ((v + 4) >> 3)).clamp(0, 255) as u8;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
#[inline]
fn filter(d: &mut [u8], at: usize, step: usize, limit: i32, inside: i32, hot: i32, big: bool, simple: bool) {
    let v = |i: isize| i32::from(d[at.wrapping_add_signed(i * step as isize)]);
    let (p1, p0, q0, q1) = (v(-2), v(-1), v(0), v(1));
    if (p0 - q0).abs() * 2 + (p1 - q1).abs() / 2 > limit {
        return;
    }
    let c = |v: i32| v.clamp(-128, 127);
    let s = |v: i32| v - 128;
    let u = |v: i32| (c(v) + 128) as u8;
    let common = |outer: bool| {
        let a = c(if outer { c(p1 - q1) } else { 0 } + 3 * (q0 - p0));
        (c(a + 4) >> 3, c(a + 3) >> 3)
    };
    if simple {
        let (f, b) = common(true);
        (d[at], d[at - step]) = (u(s(q0) - f), u(s(p0) + b));
        return;
    }
    let (p3, p2, q2, q3) = (v(-4), v(-3), v(2), v(3));
    if [p3 - p2, p2 - p1, p1 - p0, q1 - q0, q2 - q1, q3 - q2].iter().any(|v| v.abs() > inside) {
        return;
    }
    let sharp = (p1 - p0).abs() > hot || (q1 - q0).abs() > hot;
    if sharp || !big {
        let (f, b) = common(sharp);
        (d[at], d[at - step]) = (u(s(q0) - f), u(s(p0) + b));
        if !sharp {
            let a = (f + 1) >> 1;
            (d[at + step], d[at - 2 * step]) = (u(s(q1) - a), u(s(p1) + a));
        }
        return;
    }
    let w = c(c(p1 - q1) + 3 * (q0 - p0));
    for (k, i, q, p) in [(27, 0, q0, p0), (18, 1, q1, p1), (9, 2, q2, p2)] {
        let a = c((k * w + 63) >> 7);
        (d[at + i * step], d[at - (i + 1) * step]) = (u(s(q) - a), u(s(p) + a));
    }
}

#[cfg(test)]
mod tests {
    /// Vergleicht mit fertig entpackten Bildern (RGBA, vormultipliziert), mit einer kleinen Rundungstoleranz.
    #[test]
    fn matches_reference() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/webp");
        let mut n = 0;
        for f in std::fs::read_dir(dir).unwrap().flatten().filter(|f| f.path().extension().is_some_and(|e| e == "webp")) {
            let p = super::decode(&std::fs::read(f.path()).unwrap()).unwrap_or_else(|| panic!("{:?}", f.path()));
            let want = crate::image::decode(&std::fs::read(f.path().with_extension("png")).unwrap()).unwrap();
            assert_eq!((p.width, p.height), (want.width, want.height));
            let far = p.data.iter().zip(&want.data).map(|(a, b)| (0..4).map(|i| a[i].abs_diff(b[i])).max().unwrap()).max().unwrap();
            assert!(far <= 3, "{:?} weicht um {far} ab", f.path());
            // Kaputte Dateien dürfen nichts zum Absturz bringen.
            let d = std::fs::read(f.path()).unwrap();
            for cut in (0..d.len()).step_by(d.len() / 60 + 1) {
                super::decode(&d[..cut]);
                for x in [0x55, 0x80, 1] {
                    let mut bad = d.clone();
                    bad[cut] ^= x;
                    // Riesige Maße kosten nur Zeit.
                    if cut >= 32 {
                        super::decode(&bad);
                    }
                }
            }
            n += 1;
        }
        assert!(n >= 6);
    }
}
