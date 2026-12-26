//! Entpackt Deflate, zlib und gzip (für PNG, WOFF und Webseiten).

struct Bits<'a> {
    data: &'a [u8],
    at: usize,
    buf: u32,
    n: u32,
}

impl Bits<'_> {
    fn get(&mut self, n: u32) -> Option<u32> {
        while self.n < n {
            self.buf |= u32::from(*self.data.get(self.at)?) << self.n;
            self.at += 1;
            self.n += 8;
        }
        let v = self.buf & ((1 << n) - 1);
        self.buf >>= n;
        self.n -= n;
        Some(v)
    }
}

struct Huffman {
    counts: [u16; 16],
    symbols: Vec<u16>,
}

impl Huffman {
    fn new(lengths: &[u8]) -> Huffman {
        let mut counts = [0u16; 16];
        lengths.iter().for_each(|l| counts[*l as usize] += 1);
        counts[0] = 0;
        let mut next = [0u16; 16];
        for i in 1..16 {
            next[i] = next[i - 1] + counts[i - 1];
        }
        let mut symbols = vec![0; lengths.len()];
        for (s, l) in lengths.iter().enumerate().filter(|x| *x.1 != 0) {
            symbols[next[*l as usize] as usize] = s as u16;
            next[*l as usize] += 1;
        }
        Huffman { counts, symbols }
    }

    fn read(&self, b: &mut Bits) -> Option<u16> {
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for len in 1..16 {
            code |= b.get(1)? as i32;
            let count = i32::from(self.counts[len]);
            if code - count < first {
                return self.symbols.get((index + code - first) as usize).copied();
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        None
    }
}

/// Höchstens so viel wird entpackt, damit eine Seite nicht den Speicher füllt.
const MAX: usize = 256 << 20;

pub fn inflate(data: &[u8]) -> Option<Vec<u8>> {
    const LEN: [u16; 29] = [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
    const DIST: [u16; 30] = [1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577];
    let mut b = Bits { data, at: 0, buf: 0, n: 0 };
    let mut out: Vec<u8> = Vec::with_capacity(data.len() * 3);
    loop {
        let last = b.get(1)?;
        let (lit, dist) = match b.get(2)? {
            0 => {
                (b.buf, b.n) = (0, 0);
                let n = usize::from(*data.get(b.at)?) | usize::from(*data.get(b.at + 1)?) << 8;
                out.extend(data.get(b.at + 4..b.at + 4 + n)?);
                b.at += 4 + n;
                if last == 1 {
                    return Some(out);
                }
                continue;
            }
            1 => {
                let l: Vec<u8> = (0..288).map(|i| if i < 144 { 8 } else if i < 256 { 9 } else if i < 280 { 7 } else { 8 }).collect();
                (Huffman::new(&l), Huffman::new(&[5; 30]))
            }
            2 => {
                let (nl, nd, nc) = (b.get(5)? as usize + 257, b.get(5)? as usize + 1, b.get(4)? as usize + 4);
                let mut c = [0u8; 19];
                for i in [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15].into_iter().take(nc) {
                    c[i] = b.get(3)? as u8;
                }
                let codes = Huffman::new(&c);
                let mut l: Vec<u8> = Vec::with_capacity(nl + nd);
                while l.len() < nl + nd {
                    let (v, n) = match codes.read(&mut b)? {
                        16 => (*l.last()?, 3 + b.get(2)?),
                        17 => (0, 3 + b.get(3)?),
                        18 => (0, 11 + b.get(7)?),
                        s => (s as u8, 1),
                    };
                    l.extend(std::iter::repeat_n(v, n as usize));
                }
                (Huffman::new(&l[..nl]), Huffman::new(l.get(nl..nl + nd)?))
            }
            _ => return None,
        };
        loop {
            let s = lit.read(&mut b)? as usize;
            if s < 256 {
                out.push(s as u8);
            } else if s == 256 {
                break;
            } else {
                let i = s - 257;
                let extra = if !(8..28).contains(&i) { 0 } else { (i as u32 - 4) / 4 };
                let len = usize::from(*LEN.get(i)?) + b.get(extra)? as usize;
                let d = dist.read(&mut b)? as usize;
                let extra = if d < 4 { 0 } else { (d as u32 - 2) / 2 };
                let back = usize::from(*DIST.get(d)?) + b.get(extra)? as usize;
                let from = out.len().checked_sub(back)?;
                if out.len() > MAX {
                    return None;
                }
                (0..len).for_each(|k| out.push(out[from + k]));
            }
        }
        if last == 1 {
            return Some(out);
        }
    }
}

pub fn zlib(data: &[u8]) -> Option<Vec<u8>> {
    inflate(data.get(2..)?)
}

pub fn gzip(data: &[u8]) -> Option<Vec<u8>> {
    if !data.starts_with(&[0x1f, 0x8b, 8]) {
        return None;
    }
    let flags = *data.get(3)?;
    let mut at = 10;
    if flags & 4 != 0 {
        at += 2 + usize::from(*data.get(at)?) + usize::from(*data.get(at + 1)?) * 256;
    }
    for bit in [8, 16] {
        if flags & bit != 0 {
            at += data.get(at..)?.iter().position(|b| *b == 0)? + 1;
        }
    }
    inflate(data.get(at + if flags & 2 != 0 { 2 } else { 0 }..)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unpacks_stored_fixed_and_dynamic_blocks() {
        assert_eq!(inflate(&[1, 3, 0, 252, 255, b'a', b'b', b'c']).unwrap(), b"abc");
        // Python: zlib.compress(b"Hallo Hallo Hallo Hallo")
        assert_eq!(zlib(&[120, 156, 243, 72, 204, 201, 201, 87, 240, 64, 39, 1, 96, 51, 8, 33]).unwrap(), b"Hallo Hallo Hallo Hallo");
        let long = zlib(include_bytes!("test.zz")).unwrap();
        assert_eq!((long.len(), &long[..20]), (1837, &b"zwei Baum eins drei "[..]));
        assert!(inflate(&[7, 1, 2]).is_none() && inflate(&[]).is_none() && gzip(b"x").is_none());
    }
}
