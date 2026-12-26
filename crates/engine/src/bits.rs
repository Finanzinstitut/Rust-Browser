//! Bits von vorn und dazu passende Präfixcodes, gemeinsam für WebP und Brotli.

#[derive(Clone)]
pub struct Bits<'a> {
    data: &'a [u8],
    at: usize,
    hold: u64,
    have: u32,
}

impl<'a> Bits<'a> {
    pub fn new(data: &'a [u8]) -> Bits<'a> {
        Bits { data, at: 0, hold: 0, have: 0 }
    }
    /// Hinter dem Ende folgen Nullen; [`Bits::over`] sagt, ob schon mehr gelesen wurde, als da ist.
    fn fill(&mut self) {
        while self.have <= 56 {
            self.hold |= u64::from(self.data.get(self.at).copied().unwrap_or(0)) << self.have;
            self.at += 1;
            self.have += 8;
        }
    }
    pub fn over(&self) -> bool {
        self.at > self.data.len() + self.have as usize / 8
    }
    pub fn peek(&mut self) -> u32 {
        self.fill();
        self.hold as u32
    }
    pub fn skip(&mut self, n: u32) {
        self.hold >>= n;
        self.have -= n;
    }
    /// Höchstens 32 Bits
    pub fn get(&mut self, n: u32) -> usize {
        self.fill();
        let v = self.hold & ((1u64 << n) - 1);
        self.skip(n);
        v as usize
    }
    pub fn bit(&mut self) -> bool {
        self.get(1) == 1
    }
    /// Überspringt den Rest des Bytes und liest `n` ganze Bytes.
    pub fn bytes(&mut self, n: usize) -> Option<&'a [u8]> {
        self.skip(self.have % 8);
        let from = self.at - self.have as usize / 8;
        (self.hold, self.have, self.at) = (0, 0, from + n);
        self.data.get(from..from + n)
    }
}

const FAST: u32 = 9;

/// Kanonischer Präfixcode mit höchstens 15 Bits je Zeichen
#[derive(Clone, Default)]
pub struct Code {
    /// Zeichen und Länge für die nächsten `FAST` Bits; Länge 0 heißt: länger
    fast: Vec<(u16, u8)>,
    count: [u16; 16],
    order: Vec<u16>,
    only: Option<u16>,
}

impl Code {
    pub fn one(symbol: u16) -> Code {
        Code { only: Some(symbol), ..Code::default() }
    }

    /// Aus den Längen aller Zeichen. Ein einziges Zeichen braucht keine Bits.
    pub fn new(lens: &[u8]) -> Option<Code> {
        let mut used = lens.iter().enumerate().filter(|l| *l.1 > 0);
        let first = used.next()?.0 as u16;
        if used.next().is_none() {
            return Some(Code::one(first));
        }
        let mut c = Code { fast: vec![(0, 0); 1 << FAST], ..Code::default() };
        lens.iter().filter(|l| **l > 0).for_each(|l| c.count[usize::from(*l)] += 1);
        let (mut code, mut next, mut start, mut sum) = (0u32, [0u32; 16], [0usize; 16], 0);
        for l in 1..16 {
            code = (code + if l > 1 { u32::from(c.count[l - 1]) } else { 0 }) << 1;
            next[l] = code;
            start[l] = sum;
            sum += usize::from(c.count[l]);
            if code + u32::from(c.count[l]) > 1 << l {
                return None;
            }
        }
        c.order = vec![0; sum];
        for (s, l) in lens.iter().enumerate().filter(|l| *l.1 > 0) {
            let l = usize::from(*l);
            c.order[start[l]] = s as u16;
            start[l] += 1;
            let v = next[l].reverse_bits() >> (32 - l);
            next[l] += 1;
            if l as u32 <= FAST {
                (v as usize..1 << FAST).step_by(1 << l).for_each(|i| c.fast[i] = (s as u16, l as u8));
            }
        }
        Some(c)
    }

    pub fn read(&self, b: &mut Bits) -> usize {
        if let Some(s) = self.only {
            return usize::from(s);
        }
        let v = b.peek();
        let (s, l) = self.fast[(v & ((1 << FAST) - 1)) as usize];
        if l > 0 {
            b.skip(u32::from(l));
            return usize::from(s);
        }
        let (mut code, mut first, mut at) = (0i32, 0i32, 0i32);
        for l in 1..16 {
            code |= (v >> (l - 1) & 1) as i32;
            let n = i32::from(self.count[l]);
            if code - first < n {
                b.skip(l as u32);
                return usize::from(self.order[(at + code - first) as usize]);
            }
            at += n;
            first = (first + n) << 1;
            code <<= 1;
        }
        b.skip(15);
        0
    }
}
