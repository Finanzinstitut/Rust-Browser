//! WOFF2: Brotli über allen Tabellen, die Umrisse sind zusätzlich umgeordnet.

const NAMES: &str = "cmapheadhheahmtxmaxpnameOS/2postcvt fpgmglyflocaprepCFF VORGEBDTEBLCgasphdmxkernLTSHPCLTVDMXvheavmtxBASEGDEFGPOSGSUBEBSCJSTFMATHCBDTCBLCCOLRCPALSVG sbixacntavarbdatblocbslncvarfdscfeatfmtxfvargvarhstyjustlcarmortmorxopbdproptrakZapfSilfGlatGlocFeatSill";

struct Read<'a> {
    d: &'a [u8],
}

impl<'a> Read<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.d.split_at_checked(n)?;
        self.d = b;
        Some(a)
    }
    fn u8(&mut self) -> Option<usize> {
        Some(usize::from(self.take(1)?[0]))
    }
    fn u16(&mut self) -> Option<usize> {
        Some(self.u8()? << 8 | self.u8()?)
    }
    fn i16(&mut self) -> Option<i32> {
        Some(i32::from(self.u16()? as u16 as i16))
    }
    fn u32(&mut self) -> Option<usize> {
        Some(self.u16()? << 16 | self.u16()?)
    }
    fn long(&mut self) -> Option<usize> {
        let mut v = 0usize;
        for _ in 0..5 {
            let b = self.u8()?;
            v = v << 7 | b & 127;
            if b < 128 {
                return Some(v);
            }
        }
        None
    }
    fn short(&mut self) -> Option<usize> {
        Some(match self.u8()? {
            253 => self.u16()?,
            254 => self.u8()? + 506,
            255 => self.u8()? + 253,
            n => n,
        })
    }
}

fn put(out: &mut Vec<u8>, v: i32) {
    out.extend((v as i16).to_be_bytes());
}

/// Baut aus den umgeordneten Strömen wieder `glyf` und `loca`; dazu die linken Kanten für `hmtx`.
fn glyf(d: &[u8]) -> Option<(Vec<u8>, Vec<u8>, Vec<i32>)> {
    let mut h = Read { d };
    h.take(4)?;
    let n = h.u16()?;
    h.take(2)?;
    let mut sizes = [0; 7];
    for s in &mut sizes {
        *s = h.u32()?;
    }
    let mut streams = Vec::new();
    for s in sizes {
        streams.push(Read { d: h.take(s)? });
    }
    let [contours, points, flags, glyphs, composites, boxes, code] = &mut streams[..] else { return None };
    let bits = boxes.take(n.div_ceil(32) * 4)?;
    let (mut out, mut loca, mut left) = (Vec::new(), Vec::new(), Vec::new());
    for g in 0..n {
        loca.extend((out.len() as u32).to_be_bytes());
        let count = contours.i16()?;
        let boxed = bits[g / 8] >> (7 - g % 8) & 1 == 1;
        if count == 0 {
            left.push(0);
            continue;
        }
        if count < 0 {
            let edge = boxes.take(8)?;
            left.push(i32::from(i16::from_be_bytes([edge[0], edge[1]])));
            out.extend([255, 255]);
            out.extend(edge);
            let mut hints = false;
            loop {
                let f = composites.u16()?;
                out.extend((f as u16).to_be_bytes());
                let size = 2 + if f & 1 > 0 { 4 } else { 2 } + if f & 8 > 0 { 2 } else if f & 64 > 0 { 4 } else if f & 128 > 0 { 8 } else { 0 };
                out.extend(composites.take(size)?);
                hints |= f & 256 > 0;
                if f & 32 == 0 {
                    break;
                }
            }
            if hints {
                let k = glyphs.short()?;
                out.extend((k as u16).to_be_bytes());
                out.extend(code.take(k)?);
            }
        } else {
            let (mut ends, mut total) = (Vec::new(), 0);
            for _ in 0..count {
                total += points.short()?;
                ends.push(total.checked_sub(1)?);
            }
            let (mut on, mut moves) = (Vec::with_capacity(total), Vec::with_capacity(total));
            let (mut x, mut y, mut b) = (0, 0, [i32::MAX, i32::MAX, i32::MIN, i32::MIN]);
            for _ in 0..total {
                let f = flags.u8()?;
                on.push(u8::from(f < 128));
                let f = f as i32 & 127;
                let mut v = || glyphs.u8().map(|v| v as i32);
                let sign = |k: i32, v: i32| if k & 1 == 1 { v } else { -v };
                let (dx, dy) = match f {
                    0..=9 => (0, sign(f, ((f & 14) << 7) + v()?)),
                    10..=19 => (sign(f, (((f - 10) & 14) << 7) + v()?), 0),
                    20..=83 => {
                        let (k, b) = (f - 20, v()?);
                        (sign(f, 1 + (k & 0x30) + (b >> 4)), sign(f >> 1, 1 + ((k & 12) << 2) + (b & 15)))
                    }
                    84..=119 => {
                        let k = f - 84;
                        (sign(f, 1 + ((k / 12) << 8) + v()?), sign(f >> 1, 1 + (((k % 12) >> 2) << 8) + v()?))
                    }
                    120..=123 => {
                        let (a, b, c) = (v()?, v()?, v()?);
                        (sign(f, (a << 4) + (b >> 4)), sign(f >> 1, ((b & 15) << 8) + c))
                    }
                    _ => (sign(f, (v()? << 8) + v()?), sign(f >> 1, (v()? << 8) + v()?)),
                };
                (x, y) = (x + dx, y + dy);
                b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
                moves.push((dx, dy));
            }
            let k = glyphs.short()?;
            put(&mut out, count);
            if boxed {
                let edge = boxes.take(8)?;
                b[0] = i32::from(i16::from_be_bytes([edge[0], edge[1]]));
                out.extend(edge);
            } else {
                b.iter().for_each(|v| put(&mut out, if total > 0 { *v } else { 0 }));
            }
            left.push(if total > 0 { b[0] } else { 0 });
            ends.iter().for_each(|e| put(&mut out, *e as i32));
            out.extend((k as u16).to_be_bytes());
            out.extend(code.take(k)?);
            // Einfachste erlaubte Form: jeder Schritt mit zwei Byte
            out.extend(&on);
            moves.iter().for_each(|m| put(&mut out, m.0));
            moves.iter().for_each(|m| put(&mut out, m.1));
        }
        out.resize(out.len().next_multiple_of(4), 0);
    }
    loca.extend((out.len() as u32).to_be_bytes());
    Some((out, loca, left))
}

fn hmtx(d: &[u8], wide: usize, left: &[i32]) -> Option<Vec<u8>> {
    let mut r = Read { d };
    let f = r.u8()?;
    let steps = r.take(wide * 2)?;
    let mut edge = |from: std::ops::Range<usize>, given: bool| -> Option<Vec<i32>> {
        from.map(|i| if given { r.i16() } else { left.get(i).copied() }).collect()
    };
    let first = edge(0..wide, f & 1 == 0)?;
    let rest = edge(wide..left.len().max(wide), f & 2 == 0)?;
    let mut out = Vec::new();
    for (s, e) in steps.chunks(2).zip(first) {
        out.extend(s);
        put(&mut out, e);
    }
    rest.iter().for_each(|e| put(&mut out, *e));
    Some(out)
}

/// Macht aus WOFF2 eine gewöhnliche TrueType-Datei.
pub fn unpack(d: &[u8]) -> Option<Vec<u8>> {
    let mut r = Read { d: d.get(4..)? };
    let flavor = r.take(4)?;
    // Sammlungen kommen im Netz nicht vor.
    if flavor == b"ttcf" {
        return None;
    }
    r.take(4)?;
    let n = r.u16()?;
    r.take(6)?;
    let packed = r.u32()?;
    r.take(24)?;
    let mut dir = Vec::new();
    for _ in 0..n {
        let f = r.u8()?;
        let name: [u8; 4] = if f & 63 == 63 { r.take(4)? } else { NAMES.as_bytes().get((f & 63) * 4..(f & 63) * 4 + 4)? }.try_into().ok()?;
        let full = r.long()?;
        let changed = if matches!(&name, b"glyf" | b"loca") { f >> 6 != 3 } else { f >> 6 != 0 };
        dir.push((name, if changed { r.long()? } else { full }, changed));
    }
    let data = crate::brotli::decode(r.take(packed)?)?;
    let mut r = Read { d: &data };
    let mut tables: Vec<([u8; 4], Vec<u8>, bool)> = Vec::new();
    for (name, size, changed) in dir {
        tables.push((name, r.take(size)?.to_vec(), changed));
    }
    let find = |t: &[([u8; 4], Vec<u8>, bool)], n: &[u8; 4]| t.iter().position(|t| t.0 == *n);
    let mut left = Vec::new();
    if let Some(g) = find(&tables, b"glyf").filter(|g| tables[*g].2) {
        let (a, b, c) = glyf(&tables[g].1)?;
        left = c;
        tables[g].1 = a;
        let l = find(&tables, b"loca")?;
        tables[l].1 = b;
        let h = find(&tables, b"head")?;
        tables[h].1.get_mut(50..52)?.copy_from_slice(&[0, 1]);
    }
    if let Some(m) = find(&tables, b"hmtx").filter(|m| tables[*m].2) {
        let h = &tables[find(&tables, b"hhea")?].1;
        let wide = usize::from(*h.get(34)?) << 8 | usize::from(*h.get(35)?);
        tables[m].1 = hmtx(&tables[m].1, wide, &left)?;
    }
    let mut out = flavor.to_vec();
    out.extend((n as u16).to_be_bytes());
    out.extend([0; 6]);
    let mut at = 12 + n * 16;
    for (name, t, _) in &tables {
        out.extend(name);
        out.extend([0; 4]);
        out.extend((at as u32).to_be_bytes());
        out.extend((t.len() as u32).to_be_bytes());
        at += t.len().next_multiple_of(4);
    }
    for (_, t, _) in &tables {
        out.extend(t);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use crate::font::Font;

    /// Dieselbe Schrift einmal als TrueType und einmal als WOFF2 ergibt dieselben Umrisse.
    #[test]
    fn matches_the_plain_font() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/schrift/");
        let read = |n: &str| std::fs::read(format!("{dir}{n}")).unwrap();
        let packed = read("klein.woff2");
        let (a, b) = (Font::new(read("klein.ttf"), 0).unwrap(), Font::new(packed.clone(), 0).unwrap());
        for c in "ABCabcäöüß019,.;–€&".chars() {
            let (x, y) = (a.glyph(c), b.glyph(c));
            assert!(x > 0 && x == y, "{c}");
            assert_eq!(a.advance(x), b.advance(y), "{c}");
            assert_eq!(format!("{:?}", a.outline(x)), format!("{:?}", b.outline(y)), "{c}");
        }
        for i in 0..200 {
            let mut bad = packed.clone();
            bad[i * packed.len() / 200] ^= 0x41;
            super::unpack(&bad);
        }
    }
}
