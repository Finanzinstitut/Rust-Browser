//! Liest Bilder: PNG, JPEG, GIF, BMP und ICO; WebP in `webp.rs`. SVG steht in `svg.rs`.

use crate::inflate::zlib;
use crate::raster::{premultiply, Pixmap};
use crate::value::Color;

/// Mehr Bildpunkte nimmt kein Bild ein.
const MAX: usize = 60_000_000;

pub fn decode(d: &[u8]) -> Option<Pixmap> {
    match d {
        [0x89, b'P', b'N', b'G', ..] => png(d),
        [0xff, 0xd8, ..] => jpeg(d),
        [b'G', b'I', b'F', ..] => gif(d),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => crate::webp::decode(d),
        [b'B', b'M', ..] => bmp(d.get(14..)?, d.get(u32::from_le_bytes(d.get(10..14)?.try_into().ok()?) as usize..)?, false),
        [0, 0, 1 | 2, 0, ..] => ico(d),
        _ => None,
    }
}

fn be32(d: &[u8], i: usize) -> Option<usize> {
    Some(u32::from_be_bytes(d.get(i..i + 4)?.try_into().ok()?) as usize)
}
fn le16(d: &[u8], i: usize) -> Option<usize> {
    Some(usize::from(u16::from_le_bytes(d.get(i..i + 2)?.try_into().ok()?)))
}
fn le32(d: &[u8], i: usize) -> Option<usize> {
    Some(u32::from_le_bytes(d.get(i..i + 4)?.try_into().ok()?) as usize)
}

fn png(d: &[u8]) -> Option<Pixmap> {
    let (w, h) = (be32(d, 16)?, be32(d, 20)?);
    let (depth, kind, woven) = (*d.get(24)? as usize, *d.get(25)?, *d.get(28)? == 1);
    if w == 0 || h == 0 || w.checked_mul(h)? > MAX {
        return None;
    }
    let (mut palette, mut alpha, mut packed) = (Vec::new(), Vec::new(), Vec::new());
    let mut at = 8;
    while let (Some(n), Some(name)) = (be32(d, at), d.get(at + 4..at + 8)) {
        let end = at.checked_add(8)?.checked_add(n)?;
        let body = d.get(at + 8..end.min(d.len()))?;
        match name {
            b"PLTE" => palette = body.to_vec(),
            b"tRNS" => alpha = body.to_vec(),
            b"IDAT" => packed.extend_from_slice(body),
            b"IEND" => break,
            _ => {}
        }
        at = end + 4;
    }
    let raw = zlib(&packed)?;
    let channels = match kind {
        0 | 3 => 1,
        2 => 3,
        4 => 2,
        6 => 4,
        _ => return None,
    };
    if !matches!(depth, 1 | 2 | 4 | 8 | 16) {
        return None;
    }
    let bpp = (channels * depth).div_ceil(8);
    let mut out = Pixmap::new(w, h);
    let mut at = 0;
    let passes: &[(usize, usize, usize, usize)] = if woven { &[(0, 0, 8, 8), (4, 0, 8, 8), (0, 4, 4, 8), (2, 0, 4, 4), (0, 2, 2, 4), (1, 0, 2, 2), (0, 1, 1, 2)] } else { &[(0, 0, 1, 1)] };
    for &(x0, y0, dx, dy) in passes {
        let (pw, ph) = (w.saturating_sub(x0).div_ceil(dx), h.saturating_sub(y0).div_ceil(dy));
        if pw == 0 || ph == 0 {
            continue;
        }
        let stride = (pw * channels * depth).div_ceil(8);
        let mut prev = vec![0u8; stride];
        for row in 0..ph {
            let Some(filter) = raw.get(at) else { return Some(out) };
            let Some(line) = raw.get(at + 1..at + 1 + stride) else { return Some(out) };
            let mut line = line.to_vec();
            at += 1 + stride;
            for i in 0..stride {
                let a = if i >= bpp { line[i - bpp] } else { 0 };
                let b = prev[i];
                let c = if i >= bpp { prev[i - bpp] } else { 0 };
                let add = match filter {
                    1 => a,
                    2 => b,
                    3 => ((u16::from(a) + u16::from(b)) / 2) as u8,
                    4 => {
                        let (ia, ib, ic) = (i32::from(a), i32::from(b), i32::from(c));
                        let p = ia + ib - ic;
                        let (pa, pb, pc) = ((p - ia).abs(), (p - ib).abs(), (p - ic).abs());
                        if pa <= pb && pa <= pc { a } else if pb <= pc { b } else { c }
                    }
                    _ => 0,
                };
                line[i] = line[i].wrapping_add(add);
            }
            let value = |i: usize| -> usize {
                match depth {
                    8 => line[i] as usize,
                    16 => line[i * 2] as usize,
                    _ => (line[i * depth / 8] as usize >> (8 - depth - i * depth % 8)) & ((1 << depth) - 1),
                }
            };
            let grey = |v: usize| (v * 255 / ((1usize << depth.min(8)) - 1)) as u8;
            let key = |i: usize| alpha.get(i * 2 + if depth == 16 { 0 } else { 1 }).map(|v| *v as usize);
            for x in 0..pw {
                let i = x * channels;
                let c = match kind {
                    0 => Color(grey(value(i)), grey(value(i)), grey(value(i)), if key(0) == Some(value(i)) { 0 } else { 255 }),
                    2 => {
                        let v = [value(i), value(i + 1), value(i + 2)];
                        let clear = (0..3).all(|k| key(k) == Some(v[k]));
                        Color(v[0] as u8, v[1] as u8, v[2] as u8, if clear { 0 } else { 255 })
                    }
                    3 => {
                        let v = value(i);
                        let p = palette.get(v * 3..v * 3 + 3).unwrap_or(&[0, 0, 0]);
                        Color(p[0], p[1], p[2], alpha.get(v).copied().unwrap_or(255))
                    }
                    4 => Color(value(i) as u8, value(i) as u8, value(i) as u8, value(i + 1) as u8),
                    _ => Color(value(i) as u8, value(i + 1) as u8, value(i + 2) as u8, value(i + 3) as u8),
                };
                out.data[(y0 + row * dy) * w + x0 + x * dx] = premultiply(c);
            }
            prev = line;
        }
    }
    Some(out)
}

fn ico(d: &[u8]) -> Option<Pixmap> {
    // Der größte Eintrag sieht am besten aus.
    let n = le16(d, 4)?;
    let size = |i: usize| d.get(6 + i * 16).map(|w| if *w == 0 { 256 } else { *w as usize });
    let best = (0..n).max_by_key(|i| size(*i))?;
    let (len, at) = (le32(d, 6 + best * 16 + 8)?, le32(d, 6 + best * 16 + 12)?);
    let body = d.get(at..at.checked_add(len)?.min(d.len()))?;
    if body.starts_with(&[0x89, b'P']) {
        return png(body);
    }
    let (head, bits) = (le32(body, 0)?, le16(body, 14)?);
    let colors = if bits <= 8 { le32(body, 32).filter(|c| *c != 0).unwrap_or(1 << bits) } else { 0 };
    bmp(body, body.get(head + colors * 4..)?, true)
}

fn bmp(info: &[u8], pixels: &[u8], icon: bool) -> Option<Pixmap> {
    let head = le32(info, 0)?;
    let (w, h) = (le32(info, 4)?, le32(info, 8)? as i32);
    let (flip, h) = (h > 0, h.unsigned_abs() as usize / if icon { 2 } else { 1 });
    let bits = le16(info, 14)?;
    if w == 0 || h == 0 || w.checked_mul(h)? > MAX || !matches!(bits, 1 | 4 | 8 | 24 | 32) || !matches!(le32(info, 16)?, 0 | 3) {
        return None;
    }
    let stride = (w * bits).div_ceil(32) * 4;
    let mut out = Pixmap::new(w, h);
    let opaque = bits == 32 && !(0..w * h).any(|i| pixels.get(i * 4 + 3).is_some_and(|a| *a != 0));
    let mask = stride * h;
    let mask_stride = w.div_ceil(32) * 4;
    for y in 0..h {
        let row = if flip { h - 1 - y } else { y };
        for x in 0..w {
            let at = row * stride + x * bits / 8;
            let mut c = match bits {
                32 => {
                    let p = pixels.get(at..at + 4)?;
                    Color(p[2], p[1], p[0], if opaque { 255 } else { p[3] })
                }
                24 => {
                    let p = pixels.get(at..at + 3)?;
                    Color(p[2], p[1], p[0], 255)
                }
                _ => {
                    let v = (*pixels.get(at)? as usize >> (8 - bits - x * bits % 8)) & ((1 << bits) - 1);
                    let p = info.get(head + v * 4..head + v * 4 + 3)?;
                    Color(p[2], p[1], p[0], 255)
                }
            };
            if icon && bits < 32 && pixels.get(mask + row * mask_stride + x / 8).is_some_and(|m| m >> (7 - x % 8) & 1 == 1) {
                c.3 = 0;
            }
            out.data[y * w + x] = premultiply(c);
        }
    }
    Some(out)
}

/// Nur das erste Bild einer Animation.
fn gif(d: &[u8]) -> Option<Pixmap> {
    let (w, h, flags) = (le16(d, 6)?, le16(d, 8)?, *d.get(10)?);
    if w * h == 0 || w * h > MAX {
        return None;
    }
    let mut at = 13;
    let table = |at: &mut usize, flags: u8| -> Option<Vec<u8>> {
        let n = 3 << ((flags & 7) + 1);
        *at += n;
        d.get(*at - n..*at).map(<[u8]>::to_vec)
    };
    let global = if flags & 0x80 != 0 { table(&mut at, flags)? } else { Vec::new() };
    let mut clear = None;
    let mut out = Pixmap::new(w, h);
    let blocks = |at: &mut usize| -> Option<Vec<u8>> {
        let mut v = Vec::new();
        loop {
            let n = *d.get(*at)? as usize;
            *at += 1;
            if n == 0 {
                return Some(v);
            }
            v.extend_from_slice(d.get(*at..(*at + n).min(d.len()))?);
            *at += n;
        }
    };
    loop {
        match *d.get(at)? {
            0x21 => {
                let kind = *d.get(at + 1)?;
                at += 2;
                let b = blocks(&mut at)?;
                if kind == 0xf9 && b.len() >= 4 {
                    clear = (b[0] & 1 == 1).then_some(b[3]);
                }
            }
            0x2c => {
                let (x0, y0, iw, ih, f) = (le16(d, at + 1)?, le16(d, at + 3)?, le16(d, at + 5)?, le16(d, at + 7)?, *d.get(at + 9)?);
                at += 10;
                let local = if f & 0x80 != 0 { table(&mut at, f)? } else { Vec::new() };
                let colors = if local.is_empty() { &global } else { &local };
                let min = u32::from(*d.get(at)?);
                at += 1;
                let data = blocks(&mut at).unwrap_or_else(|| d[at.min(d.len())..].to_vec());
                let pixels = lzw(&data, min, iw * ih)?;
                let rows: Vec<usize> = if f & 0x40 != 0 { [(0, 8), (4, 8), (2, 4), (1, 2)].iter().flat_map(|(s, n)| (*s..ih).step_by(*n)).collect() } else { (0..ih).collect() };
                for (i, y) in rows.into_iter().enumerate() {
                    for x in 0..iw {
                        let Some(v) = pixels.get(i * iw + x) else { break };
                        if x0 + x < w && y0 + y < h && Some(*v) != clear {
                            let p = colors.get(*v as usize * 3..*v as usize * 3 + 3).unwrap_or(&[0, 0, 0]);
                            out.data[(y0 + y) * w + x0 + x] = [p[0], p[1], p[2], 255];
                        }
                    }
                }
                return Some(out);
            }
            _ => return None,
        }
    }
}

fn lzw(d: &[u8], min: u32, want: usize) -> Option<Vec<u8>> {
    if !(1..=11).contains(&min) {
        return None;
    }
    let (clear, end) = (1usize << min, (1usize << min) + 1);
    let mut dict: Vec<(usize, u8, usize)> = Vec::new();
    let reset = |dict: &mut Vec<(usize, u8, usize)>| {
        dict.clear();
        dict.extend((0..end + 1).map(|i| (usize::MAX, i as u8, 1)));
    };
    reset(&mut dict);
    let mut out = Vec::with_capacity(want);
    let (mut buf, mut bits, mut size, mut prev) = (0u32, 0, min + 1, None::<usize>);
    for b in d {
        buf |= u32::from(*b) << bits;
        bits += 8;
        while bits >= size {
            let code = (buf & ((1 << size) - 1)) as usize;
            buf >>= size;
            bits -= size;
            if code == clear {
                reset(&mut dict);
                size = min + 1;
                prev = None;
                continue;
            }
            if code == end || out.len() >= want {
                return Some(out);
            }
            let from = out.len();
            let write = |out: &mut Vec<u8>, mut c: usize| {
                let n = dict[c].2;
                out.resize(from + n, 0);
                for i in (0..n).rev() {
                    out[from + i] = dict[c].1;
                    c = dict[c].0;
                }
            };
            match prev {
                _ if code < dict.len() => write(&mut out, code),
                Some(p) if code == dict.len() => {
                    write(&mut out, p);
                    out.push(out[from]);
                }
                _ => return Some(out),
            }
            if let Some(p) = prev.filter(|_| dict.len() < 4096) {
                dict.push((p, out[from], dict[p].2 + 1));
                if dict.len() == 1 << size && size < 12 {
                    size += 1;
                }
            }
            prev = Some(code);
        }
    }
    Some(out)
}

// ---------- JPEG ----------

struct Code {
    /// Je Länge: erster Code, Anzahl, Anfang der Werte
    max: [i32; 17],
    offset: [i32; 17],
    values: Vec<u8>,
}

struct Part {
    id: u8,
    h: usize,
    v: usize,
    quant: usize,
    wide: usize,
    high: usize,
    blocks: Vec<[i16; 64]>,
    dc: usize,
    ac: usize,
    last: i32,
}

struct Reader<'a> {
    d: &'a [u8],
    at: usize,
    buf: u32,
    n: u32,
}

impl Reader<'_> {
    fn bit(&mut self) -> i32 {
        if self.n == 0 {
            let b = self.d.get(self.at).copied().unwrap_or(0);
            if b == 0xff {
                // Nach 0xff folgt 0 oder eine Marke; an der Marke kommen nur noch Nullen.
                if self.d.get(self.at + 1) == Some(&0) {
                    self.at += 2;
                    self.buf = 0xff;
                } else {
                    self.buf = 0;
                }
            } else {
                self.at += 1;
                self.buf = u32::from(b);
            }
            self.n = 8;
        }
        self.n -= 1;
        (self.buf >> self.n & 1) as i32
    }
    fn bits(&mut self, n: u8) -> i32 {
        (0..n).fold(0, |v, _| v << 1 | self.bit())
    }
    fn signed(&mut self, n: u8) -> i32 {
        if n == 0 {
            return 0;
        }
        let v = self.bits(n);
        if v < 1 << (n - 1) { v - (1 << n) + 1 } else { v }
    }
    fn code(&mut self, c: &Code) -> u8 {
        let mut v = 0;
        for len in 1..=16 {
            v = v << 1 | self.bit();
            if v < c.max[len] {
                return c.values.get((v + c.offset[len]) as usize).copied().unwrap_or(0);
            }
        }
        0
    }
}

const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31,
    39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

fn jpeg(d: &[u8]) -> Option<Pixmap> {
    let be16 = |i: usize| d.get(i..i + 2).map(|b| usize::from(b[0]) << 8 | usize::from(b[1]));
    let mut quant = [[1u16; 64]; 4];
    let mut codes: [Option<Code>; 8] = Default::default();
    let mut parts: Vec<Part> = Vec::new();
    let (mut w, mut h, mut progressive, mut restart, mut adobe) = (0, 0, false, 0usize, None);
    let (mut hm, mut vm) = (1, 1);
    let mut at = 2;
    loop {
        // Marken suchen; Füllbytes überspringen
        while at + 1 < d.len() && !(d[at] == 0xff && !matches!(d[at + 1], 0 | 0xff)) {
            at += 1;
        }
        let Some(&m) = d.get(at + 1) else { break };
        at += 2;
        if m == 0xd9 {
            break;
        }
        if matches!(m, 0xd0..=0xd8 | 1) {
            continue;
        }
        let Some(len) = be16(at) else { break };
        let Some(body) = d.get(at + 2..at + len) else { break };
        at += len;
        match m {
            0xdb => {
                let mut b = body;
                while let Some(&t) = b.first() {
                    let wide = if t >> 4 != 0 { 2 } else { 1 };
                    let v = b.get(1..1 + 64 * wide)?;
                    for i in 0..64 {
                        quant[(t & 3) as usize][ZIGZAG[i]] = if wide == 2 { u16::from(v[i * 2]) << 8 | u16::from(v[i * 2 + 1]) } else { u16::from(v[i]) };
                    }
                    b = &b[1 + 64 * wide..];
                }
            }
            0xc4 => {
                let mut b = body;
                while b.len() > 17 {
                    let n: usize = b[1..17].iter().map(|c| *c as usize).sum();
                    let mut c = Code { max: [0; 17], offset: [0; 17], values: b.get(17..17 + n)?.to_vec() };
                    let (mut code, mut index) = (0i32, 0i32);
                    for l in 1..=16 {
                        c.offset[l] = index - code;
                        code += i32::from(b[l]);
                        index += i32::from(b[l]);
                        c.max[l] = code;
                        code <<= 1;
                    }
                    codes[(b[0] >> 4 & 1) as usize * 4 + (b[0] & 3) as usize] = Some(c);
                    b = &b[17 + n..];
                }
            }
            0xc0..=0xc2 => {
                progressive = m == 0xc2;
                (h, w) = (usize::from(*body.get(1)?) << 8 | usize::from(*body.get(2)?), usize::from(*body.get(3)?) << 8 | usize::from(*body.get(4)?));
                if w == 0 || h == 0 || w * h > MAX || body[0] != 8 || !parts.is_empty() {
                    return None;
                }
                for c in body.get(6..)?.chunks_exact(3).take(body[5] as usize) {
                    parts.push(Part { id: c[0], h: (c[1] >> 4) as usize, v: (c[1] & 15) as usize, quant: (c[2] & 3) as usize, wide: 0, high: 0, blocks: Vec::new(), dc: 0, ac: 0, last: 0 });
                }
                if parts.is_empty() || parts.iter().any(|p| !(1..=4).contains(&p.h) || !(1..=4).contains(&p.v)) {
                    return None;
                }
                hm = parts.iter().map(|p| p.h).max()?;
                vm = parts.iter().map(|p| p.v).max()?;
                let (mx, my) = (w.div_ceil(8 * hm), h.div_ceil(8 * vm));
                for p in &mut parts {
                    (p.wide, p.high) = (mx * p.h, my * p.v);
                    p.blocks = vec![[0; 64]; p.wide * p.high];
                }
            }
            0xdd => restart = usize::from(*body.first()?) << 8 | usize::from(*body.get(1)?),
            0xee if body.starts_with(b"Adobe") => adobe = body.get(11).copied(),
            0xda => {
                let n = *body.first()? as usize;
                let mut used = Vec::new();
                for i in 0..n {
                    let (id, t) = (*body.get(1 + i * 2)?, *body.get(2 + i * 2)?);
                    let k = parts.iter().position(|p| p.id == id)?;
                    (parts[k].dc, parts[k].ac, parts[k].last) = ((t >> 4 & 3) as usize, 4 + (t & 3) as usize, 0);
                    used.push(k);
                }
                let (from, to, approx) = (*body.get(1 + n * 2)? as usize, (*body.get(2 + n * 2)? as usize).min(63), *body.get(3 + n * 2)?);
                let (high, low) = (approx >> 4, approx & 15);
                let mut r = Reader { d, at, buf: 0, n: 0 };
                // Eine einzelne Farbe läuft über ihre eigenen Blöcke, mehrere verschränkt.
                let single = used.len() == 1;
                let (mx, my) = if single {
                    let p = parts.get(used[0])?;
                    ((w * p.h).div_ceil(8 * hm), (h * p.v).div_ceil(8 * vm))
                } else {
                    (w.div_ceil(8 * hm), h.div_ceil(8 * vm))
                };
                let mut run = 0i32;
                for unit in 0..mx * my {
                    if restart > 0 && unit > 0 && unit % restart == 0 {
                        r.n = 0;
                        while r.at + 1 < d.len() && !(d[r.at] == 0xff && matches!(d[r.at + 1], 0xd0..=0xd7)) {
                            if d[r.at] == 0xff && !matches!(d[r.at + 1], 0 | 0xff) {
                                break;
                            }
                            r.at += 1;
                        }
                        if d.get(r.at + 1).is_some_and(|m| matches!(m, 0xd0..=0xd7)) {
                            r.at += 2;
                        }
                        run = 0;
                        used.iter().for_each(|k| parts[*k].last = 0);
                    }
                    for &k in &used {
                        let p = &mut parts[k];
                        let (bh, bv) = if single { (1, 1) } else { (p.h, p.v) };
                        for j in 0..bh * bv {
                            let (x, y) = (unit % mx * bh + j % bh, unit / mx * bv + j / bh);
                            let block = &mut p.blocks[y * p.wide + x];
                            if !progressive {
                                let n = r.code(codes[p.dc].as_ref()?);
                                p.last += r.signed(n.min(15));
                                block[0] = p.last as i16;
                                let ac = codes[p.ac].as_ref()?;
                                let mut k = 1;
                                while k < 64 {
                                    let s = r.code(ac);
                                    let (skip, size) = ((s >> 4) as usize, s & 15);
                                    if size == 0 {
                                        if skip < 15 {
                                            break;
                                        }
                                        k += 16;
                                        continue;
                                    }
                                    k += skip;
                                    let v = r.signed(size);
                                    if k < 64 {
                                        block[ZIGZAG[k]] = v as i16;
                                    }
                                    k += 1;
                                }
                            } else if from == 0 {
                                if high == 0 {
                                    let n = r.code(codes[p.dc].as_ref()?);
                                    p.last += r.signed(n.min(15));
                                    block[0] = (p.last << low) as i16;
                                } else if r.bit() == 1 {
                                    block[0] |= 1 << low;
                                }
                            } else if high == 0 {
                                if run > 0 {
                                    run -= 1;
                                    continue;
                                }
                                let ac = codes[p.ac].as_ref()?;
                                let mut k = from;
                                while k <= to {
                                    let s = r.code(ac);
                                    let (skip, size) = (s >> 4, s & 15);
                                    if size == 0 {
                                        if skip < 15 {
                                            run = (1 << skip) - 1 + r.bits(skip);
                                            break;
                                        }
                                        k += 16;
                                        continue;
                                    }
                                    k += skip as usize;
                                    let v = r.signed(size);
                                    if k < 64 {
                                        block[ZIGZAG[k]] = (v << low) as i16;
                                    }
                                    k += 1;
                                }
                            } else {
                                refine(&mut r, block, codes[p.ac].as_ref()?, from, to, 1 << low, &mut run);
                            }
                        }
                    }
                }
                at = r.at;
            }
            _ => {}
        }
    }
    if parts.is_empty() {
        return None;
    }
    let planes: Vec<Vec<u8>> = parts.iter().map(|p| plane(p, &quant[p.quant])).collect();
    let mut out = Pixmap::new(w, h);
    let rgb = adobe == Some(0) && parts.len() == 3;
    // Je Farbe die Lage in ihrer kleineren Fläche, mit weichem Übergang bei halber Auflösung
    let get = |k: usize, x: usize, y: usize| -> i32 {
        let p = &parts[k];
        let (sw, plane) = (p.wide * 8, &planes[k]);
        if p.h == hm && p.v == vm {
            return i32::from(plane[y * sw + x]);
        }
        let axis = |v: usize, s: usize, m: usize, max: usize| {
            let f = ((v as f32 + 0.5) * s as f32 / m as f32 - 0.5).max(0.0);
            (f as usize, (f as usize + 1).min(max - 1), f.fract())
        };
        let (x0, x1, fx) = axis(x, p.h, hm, (w * p.h).div_ceil(hm));
        let (y0, y1, fy) = axis(y, p.v, vm, (h * p.v).div_ceil(vm));
        let g = |x: usize, y: usize| f32::from(plane[y * sw + x]);
        ((g(x0, y0) * (1.0 - fx) + g(x1, y0) * fx) * (1.0 - fy) + (g(x0, y1) * (1.0 - fx) + g(x1, y1) * fx) * fy + 0.5) as i32
    };
    for y in 0..h {
        for x in 0..w {
            let c = |v: i32| v.clamp(0, 255) as u8;
            let a = get(0, x, y);
            out.data[y * w + x] = if parts.len() < 3 {
                [c(a), c(a), c(a), 255]
            } else {
                let (b, r) = (get(1, x, y), get(2, x, y));
                let mut v = if rgb || (parts.len() == 4 && adobe == Some(0)) {
                    [a, b, r]
                } else {
                    let (b, r) = (b - 128, r - 128);
                    [a + ((91881 * r + 32768) >> 16), a - ((22554 * b + 46802 * r - 32768) >> 16), a + ((116130 * b + 32768) >> 16)]
                };
                if parts.len() == 4 {
                    // Vierfarbdruck; Adobe speichert ihn umgekehrt.
                    let k = get(3, x, y);
                    v = v.map(|v| v.clamp(0, 255) * k / 255);
                }
                [c(v[0]), c(v[1]), c(v[2]), 255]
            };
        }
    }
    Some(out)
}

fn refine(r: &mut Reader, block: &mut [i16; 64], ac: &Code, from: usize, to: usize, bit: i16, run: &mut i32) {
    let mut k = from;
    let more = |r: &mut Reader, v: &mut i16| {
        if r.bit() == 1 && *v & bit == 0 {
            *v += if *v > 0 { bit } else { -bit };
        }
    };
    if *run == 0 {
        while k <= to {
            let s = r.code(ac);
            let (mut skip, size) = (i32::from(s >> 4), s & 15);
            let mut new = 0;
            if size == 0 {
                if skip < 15 {
                    *run = (1 << skip) + r.bits(skip as u8);
                    break;
                }
            } else {
                new = if r.bit() == 1 { bit } else { -bit };
            }
            while k <= to {
                let v = &mut block[ZIGZAG[k]];
                k += 1;
                if *v != 0 {
                    more(r, v);
                } else if skip == 0 {
                    *v = new;
                    break;
                } else {
                    skip -= 1;
                }
            }
        }
    }
    if *run > 0 {
        for z in &ZIGZAG[k.min(64)..=to.max(k.min(63)).min(63)] {
            if block[*z] != 0 && k <= to {
                more(r, &mut block[*z]);
            }
        }
        *run -= 1;
    }
}

/// Rechnet die Blöcke einer Farbe in Helligkeiten um.
fn plane(p: &Part, quant: &[u16; 64]) -> Vec<u8> {
    let cos: [[f32; 8]; 8] = std::array::from_fn(|x| std::array::from_fn(|u| ((2 * x + 1) as f32 * u as f32 * std::f32::consts::PI / 16.0).cos() * if u == 0 { 0.353_553_4 } else { 0.5 }));
    let stride = p.wide * 8;
    let mut out = vec![0u8; stride * p.high * 8];
    for (i, b) in p.blocks.iter().enumerate() {
        let (bx, by) = (i % p.wide * 8, i / p.wide * 8);
        let mut put = |x: usize, y: usize, v: f32| out[(by + y) * stride + bx + x] = (v + 128.5).clamp(0.0, 255.0) as u8;
        if b[1..].iter().all(|v| *v == 0) {
            let v = f32::from(b[0]) * f32::from(quant[0]) / 8.0;
            (0..64).for_each(|k| put(k % 8, k / 8, v));
            continue;
        }
        let mut t = [0f32; 64];
        for v in 0..8 {
            let row: [f32; 8] = std::array::from_fn(|u| f32::from(b[v * 8 + u]) * f32::from(quant[v * 8 + u]));
            if row.iter().all(|r| *r == 0.0) {
                continue;
            }
            for x in 0..8 {
                t[v * 8 + x] = (0..8).map(|u| row[u] * cos[x][u]).sum();
            }
        }
        for x in 0..8 {
            for y in 0..8 {
                put(x, y, (0..8).map(|v| t[v * 8 + x] * cos[y][v]).sum());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Alle Dateien in `tests/bilder` zeigen dasselbe Bild: links rot, rechts blau, unten ein weißer Streifen.
    #[test]
    fn reads_every_format() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/bilder");
        let mut n = 0;
        for f in std::fs::read_dir(dir).unwrap().flatten() {
            let name = f.file_name();
            let d = std::fs::read(f.path()).unwrap();
            let p = decode(&d).unwrap_or_else(|| panic!("{name:?} nicht lesbar"));
            assert_eq!((p.width, p.height), (48, 32), "{name:?}");
            for (x, y, want) in [(6, 6, [255, 0, 0]), (40, 6, [0, 0, 255]), (10, 29, [255; 3]), (44, 29, [255; 3])] {
                let got = p.data[y * 48 + x];
                assert!((0..3).all(|i| got[i].abs_diff(want[i]) < 26), "{name:?} bei {x},{y}: {got:?}");
            }
            for cut in (0..d.len()).step_by(7) {
                decode(&d[..cut]);
                let mut bad = d.clone();
                bad[cut] ^= 0x55;
                decode(&bad);
            }
            n += 1;
        }
        assert!(n >= 10, "nur {n} Bilder");
    }
}
