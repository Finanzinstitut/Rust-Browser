//! Zeichnet Flächen mit weichen Kanten in ein Bild.

use crate::value::Color;

/// Bild mit vormultiplizierter Deckkraft, Reihenfolge Rot, Grün, Blau, Deckkraft.
#[derive(Clone, Debug, Default)]
pub struct Pixmap {
    pub width: usize,
    pub height: usize,
    pub data: Vec<[u8; 4]>,
}

/// Rechteck in Bildpunkten: links, oben, rechts, unten.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x0: x, y0: y, x1: x + w, y1: y + h }
    }
    pub fn w(&self) -> f32 {
        self.x1 - self.x0
    }
    pub fn h(&self) -> f32 {
        self.y1 - self.y0
    }
    pub fn is_empty(&self) -> bool {
        self.x1 <= self.x0 || self.y1 <= self.y0
    }
    pub fn cut(&self, o: &Rect) -> Rect {
        Rect { x0: self.x0.max(o.x0), y0: self.y0.max(o.y0), x1: self.x1.min(o.x1), y1: self.y1.min(o.y1) }
    }
    pub fn join(&self, o: &Rect) -> Rect {
        Rect { x0: self.x0.min(o.x0), y0: self.y0.min(o.y0), x1: self.x1.max(o.x1), y1: self.y1.max(o.y1) }
    }
    pub fn has(&self, x: f32, y: f32) -> bool {
        x >= self.x0 && x < self.x1 && y >= self.y0 && y < self.y1
    }
    pub fn grow(&self, by: f32) -> Rect {
        Rect { x0: self.x0 - by, y0: self.y0 - by, x1: self.x1 + by, y1: self.y1 + by }
    }
    pub fn shift(&self, x: f32, y: f32) -> Rect {
        Rect { x0: self.x0 + x, y0: self.y0 + y, x1: self.x1 + x, y1: self.y1 + y }
    }
}

/// `x' = a·x + c·y + e`, `y' = b·x + d·y + f`
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Matrix(pub [f32; 6]);

impl Matrix {
    pub const ID: Matrix = Matrix([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    pub fn shift(x: f32, y: f32) -> Matrix {
        Matrix([1.0, 0.0, 0.0, 1.0, x, y])
    }
    pub fn scale(x: f32, y: f32) -> Matrix {
        Matrix([x, 0.0, 0.0, y, 0.0, 0.0])
    }
    pub fn turn(deg: f32) -> Matrix {
        let (s, c) = deg.to_radians().sin_cos();
        Matrix([c, s, -s, c, 0.0, 0.0])
    }
    /// Erst `o`, dann `self`.
    pub fn then(&self, o: &Matrix) -> Matrix {
        let (m, n) = (&self.0, &o.0);
        Matrix([
            m[0] * n[0] + m[2] * n[1],
            m[1] * n[0] + m[3] * n[1],
            m[0] * n[2] + m[2] * n[3],
            m[1] * n[2] + m[3] * n[3],
            m[0] * n[4] + m[2] * n[5] + m[4],
            m[1] * n[4] + m[3] * n[5] + m[5],
        ])
    }
    pub fn at(&self, x: f32, y: f32) -> (f32, f32) {
        let m = &self.0;
        (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
    }
    pub fn invert(&self) -> Option<Matrix> {
        let m = &self.0;
        let d = m[0] * m[3] - m[1] * m[2];
        if d.abs() < 1e-9 || !d.is_finite() {
            return None;
        }
        Some(Matrix([m[3] / d, -m[1] / d, -m[2] / d, m[0] / d, (m[2] * m[5] - m[3] * m[4]) / d, (m[1] * m[4] - m[0] * m[5]) / d]))
    }
    pub fn is_shift(&self) -> bool {
        self.0[..4] == [1.0, 0.0, 0.0, 1.0]
    }
    pub fn rect(&self, r: &Rect) -> Rect {
        let p = [self.at(r.x0, r.y0), self.at(r.x1, r.y0), self.at(r.x0, r.y1), self.at(r.x1, r.y1)];
        let f = |g: fn(f32, f32) -> f32, i: usize| p.iter().map(|q| if i == 0 { q.0 } else { q.1 }).reduce(g).unwrap_or(0.0);
        Rect { x0: f(f32::min, 0), y0: f(f32::min, 1), x1: f(f32::max, 0), y1: f(f32::max, 1) }
    }
    /// Mittlere Vergrößerung
    pub fn zoom(&self) -> f32 {
        (self.0[0] * self.0[3] - self.0[1] * self.0[2]).abs().sqrt()
    }
}

/// Halbmesser der Ecken, waagerecht und senkrecht: oben links, oben rechts, unten rechts, unten links.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Round {
    pub x: [f32; 4],
    pub y: [f32; 4],
}

impl Round {
    pub fn is_none(&self) -> bool {
        self.x.iter().zip(&self.y).all(|(x, y)| *x <= 0.0 || *y <= 0.0)
    }
    /// Verändert runde Ecken um `by(Ecke)`; eckige bleiben eckig.
    pub fn grow(&self, by: impl Fn(usize) -> (f32, f32)) -> Round {
        let f = |i: usize, v: f32, d: f32| if self.x[i] > 0.0 && self.y[i] > 0.0 { (v + d).max(0.0) } else { 0.0 };
        Round { x: std::array::from_fn(|i| f(i, self.x[i], by(i).0)), y: std::array::from_fn(|i| f(i, self.y[i], by(i).1)) }
    }
}

impl From<&[f32; 4]> for Round {
    fn from(r: &[f32; 4]) -> Round {
        Round { x: *r, y: *r }
    }
}

impl From<&Round> for Round {
    fn from(r: &Round) -> Round {
        *r
    }
}

/// Geschlossene Linienzüge; Kurven sind schon in Strecken zerlegt.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Path {
    pub lines: Vec<Vec<(f32, f32)>>,
    /// Wie stark der Umriss später vergrößert wird; danach richtet sich, wie fein Kurven zerlegt werden. 0 heißt gar nicht.
    pub fine: f32,
}

impl Path {
    pub fn of(lines: Vec<Vec<(f32, f32)>>) -> Path {
        Path { lines, fine: 0.0 }
    }
    fn steps(&self, bend: f32) -> usize {
        steps(if self.fine > 0.0 { bend * self.fine } else { bend })
    }
    pub fn move_to(&mut self, x: f32, y: f32) {
        self.lines.push(vec![(x, y)]);
    }
    fn last(&self) -> (f32, f32) {
        self.lines.last().and_then(|l| l.last()).copied().unwrap_or((0.0, 0.0))
    }
    pub fn line_to(&mut self, x: f32, y: f32) {
        match self.lines.last_mut() {
            Some(l) => l.push((x, y)),
            None => self.move_to(x, y),
        }
    }
    pub fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let (sx, sy) = self.last();
        let n = self.steps((sx - 2.0 * cx + x).hypot(sy - 2.0 * cy + y));
        for i in 1..=n {
            let t = i as f32 / n as f32;
            let k = 1.0 - t;
            self.line_to(k * k * sx + 2.0 * k * t * cx + t * t * x, k * k * sy + 2.0 * k * t * cy + t * t * y);
        }
    }
    pub fn cubic_to(&mut self, ax: f32, ay: f32, bx: f32, by: f32, x: f32, y: f32) {
        let (sx, sy) = self.last();
        let n = self.steps(((sx - 2.0 * ax + bx).hypot(sy - 2.0 * ay + by)).max((ax - 2.0 * bx + x).hypot(ay - 2.0 * by + y)) * 3.0);
        for i in 1..=n {
            let t = i as f32 / n as f32;
            let k = 1.0 - t;
            let (p, q, r, s) = (k * k * k, 3.0 * k * k * t, 3.0 * k * t * t, t * t * t);
            self.line_to(p * sx + q * ax + r * bx + s * x, p * sy + q * ay + r * by + s * y);
        }
    }
    pub fn close(&mut self) {
        if let Some(p) = self.lines.last().and_then(|l| l.first()).copied() {
            self.line_to(p.0, p.1);
        }
    }
    pub fn apply(&self, m: &Matrix) -> Path {
        Path { lines: self.lines.iter().map(|l| l.iter().map(|p| m.at(p.0, p.1)).collect()).collect(), fine: self.fine }
    }
    pub fn rect(r: &Rect) -> Path {
        Path::of(vec![vec![(r.x0, r.y0), (r.x1, r.y0), (r.x1, r.y1), (r.x0, r.y1)]])
    }
    pub fn rounded(r: &Rect, round: impl Into<Round>) -> Path {
        let round: Round = round.into();
        if round.is_none() {
            return Path::rect(r);
        }
        // Zu große Halbmesser schrumpfen gemeinsam.
        let fit = |a: f32, b: f32, len: f32| if a + b > len { (len / (a + b)).max(0.0) } else { 1.0 };
        let ([a, b, c, d], [e, f, g, h]) = (round.x, round.y);
        let k = fit(a, b, r.w()).min(fit(d, c, r.w())).min(fit(e, h, r.h())).min(fit(f, g, r.h()));
        let ([a, b, c, d], [e, f, g, h]) = (round.x.map(|v| v * k), round.y.map(|v| v * k));
        const K: f32 = 0.447_715;
        let mut p = Path::default();
        p.move_to(r.x0 + a, r.y0);
        p.line_to(r.x1 - b, r.y0);
        p.cubic_to(r.x1 - b * K, r.y0, r.x1, r.y0 + f * K, r.x1, r.y0 + f);
        p.line_to(r.x1, r.y1 - g);
        p.cubic_to(r.x1, r.y1 - g * K, r.x1 - c * K, r.y1, r.x1 - c, r.y1);
        p.line_to(r.x0 + d, r.y1);
        p.cubic_to(r.x0 + d * K, r.y1, r.x0, r.y1 - h * K, r.x0, r.y1 - h);
        p.line_to(r.x0, r.y0 + e);
        p.cubic_to(r.x0, r.y0 + e * K, r.x0 + a * K, r.y0, r.x0 + a, r.y0);
        p
    }
    /// Dreht die Laufrichtung um; innen in einem anderen Pfad ergibt das ein Loch.
    pub fn reversed(mut self) -> Path {
        self.lines.iter_mut().for_each(|l| l.reverse());
        self
    }
    pub fn and(mut self, other: Path) -> Path {
        self.lines.extend(other.lines);
        self
    }
    pub fn bounds(&self) -> Rect {
        let mut r = Rect { x0: f32::MAX, y0: f32::MAX, x1: f32::MIN, y1: f32::MIN };
        for p in self.lines.iter().flatten() {
            r = Rect { x0: r.x0.min(p.0), y0: r.y0.min(p.1), x1: r.x1.max(p.0), y1: r.y1.max(p.1) };
        }
        r
    }
    /// Umriss einer Linie der Breite `w`. `round` rundet Enden und Ecken, sonst sind sie gerade und spitz.
    pub fn stroke(&self, w: f32, round: bool) -> Path {
        let mut out = Path::default();
        let h = w / 2.0;
        for l in &self.lines {
            let mut p: Vec<(f32, f32)> = Vec::with_capacity(l.len());
            for &q in l {
                if p.last().is_none_or(|o| (o.0 - q.0).hypot(o.1 - q.1) > 1e-3) {
                    p.push(q);
                }
            }
            if p.len() < 2 {
                // Ein einzelner Punkt mit runden Enden ist ein Kreis.
                if let (true, Some(c), true) = (round, p.first(), l.len() > 1) {
                    let mut dot = Vec::new();
                    turn(&mut dot, *c, h, 0.0, std::f32::consts::TAU);
                    out.lines.push(dot);
                }
                continue;
            }
            let closed = p.len() > 2 && l.len() > 2 && l.first() == l.last();
            if closed && p.first() == p.last() {
                p.pop();
            }
            if closed {
                out.lines.push(side(&p, h, round, true));
                p.reverse();
                out.lines.push(side(&p, h, round, true));
                continue;
            }
            let mut ring = side(&p, h, round, false);
            let cap = |ring: &mut Vec<(f32, f32)>, a: (f32, f32), b: (f32, f32)| {
                if round {
                    let from = (b.0 - a.0).atan2(a.1 - b.1) + std::f32::consts::PI;
                    turn(ring, b, h, from, std::f32::consts::PI);
                }
            };
            cap(&mut ring, p[p.len() - 2], p[p.len() - 1]);
            p.reverse();
            ring.extend(side(&p, h, round, false));
            cap(&mut ring, p[p.len() - 2], p[p.len() - 1]);
            out.lines.push(ring);
        }
        out
    }
}

/// Bogen um `c`, ab dem Winkel `from`
fn turn(out: &mut Vec<(f32, f32)>, c: (f32, f32), r: f32, from: f32, by: f32) {
    let n = ((by.abs() * (r.max(0.5) * 4.0).sqrt() * 1.6).ceil() as usize).max(2);
    out.extend((0..=n).map(|i| (from + by * i as f32 / n as f32).sin_cos()).map(|(s, k)| (c.0 + r * k, c.1 + r * s)));
}

/// Parallele rechts neben einem Linienzug im Abstand `h`
fn side(p: &[(f32, f32)], h: f32, round: bool, closed: bool) -> Vec<(f32, f32)> {
    let n = p.len();
    let normal = |a: (f32, f32), b: (f32, f32)| {
        let len = (b.0 - a.0).hypot(b.1 - a.1).max(1e-6);
        ((b.1 - a.1) / len, (a.0 - b.0) / len)
    };
    let mut out = Vec::with_capacity(n * 2);
    for i in 0..n {
        let q = p[i];
        if !closed && (i == 0 || i == n - 1) {
            let m = if i == 0 { normal(q, p[1]) } else { normal(p[i - 1], q) };
            out.push((q.0 + m.0 * h, q.1 + m.1 * h));
            continue;
        }
        let (a, b) = (normal(p[(i + n - 1) % n], q), normal(q, p[(i + 1) % n]));
        let (dot, cross) = (a.0 * b.0 + a.1 * b.1, a.0 * b.1 - a.1 * b.0);
        let at = |m: (f32, f32), k: f32| (q.0 + m.0 * k, q.1 + m.1 * k);
        let peak = || ((a.0 + b.0) / (1.0 + dot), (a.1 + b.1) / (1.0 + dot));
        if dot > 0.8 {
            out.push(at(peak(), h));
        } else if cross < 0.0 {
            // Innenseite der Ecke
            out.extend([at(a, h), q, at(b, h)]);
        } else if round {
            turn(&mut out, q, h, a.1.atan2(a.0), cross.atan2(dot));
        } else if dot > -0.875 {
            out.push(at(peak(), h));
        } else {
            out.extend([at(a, h), at(b, h)]);
        }
    }
    out
}

fn steps(bend: f32) -> usize {
    ((bend.max(0.0) * 1.5).sqrt().ceil() as usize).clamp(1, 64)
}

/// Deckung einer Fläche, 0 bis 255 je Bildpunkt.
#[derive(Clone, Debug, Default)]
pub struct Mask {
    pub x: i32,
    pub y: i32,
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
}

impl Mask {
    /// Sammelt je Zeile, wie viel Fläche rechts jeder Kante liegt, und summiert dann auf.
    pub fn fill(path: &Path, clip: &Rect, even_odd: bool) -> Mask {
        let b = path.bounds().cut(clip);
        if b.is_empty() || !b.w().is_finite() || !b.h().is_finite() {
            return Mask::default();
        }
        let (x, y) = (b.x0.floor() as i32, b.y0.floor() as i32);
        let (w, h) = ((b.x1.ceil() as i32 - x) as usize, (b.y1.ceil() as i32 - y) as usize);
        if even_odd && path.lines.len() > 1 {
            // Jeden Zug einzeln füllen und verrechnen.
            let mut out = vec![0u8; w * h];
            for l in &path.lines {
                let one = Mask::fill(&Path::of(vec![l.clone()]), clip, false);
                for r in 0..one.height {
                    for c in 0..one.width {
                        let i = ((one.y - y) as usize + r) * w + (one.x - x) as usize + c;
                        if let Some(o) = out.get_mut(i) {
                            let (a, b) = (u32::from(*o), u32::from(one.data[r * one.width + c]));
                            *o = (a + b - 2 * a * b / 255).min(255) as u8;
                        }
                    }
                }
            }
            return Mask { x, y, width: w, height: h, data: out };
        }
        let mut acc = vec![0f32; (w + 2) * h];
        for l in &path.lines {
            for i in 0..l.len() {
                let (p, q) = (l[i], l[(i + 1) % l.len()]);
                edge(&mut acc, w, h, (p.0 - x as f32, p.1 - y as f32), (q.0 - x as f32, q.1 - y as f32));
            }
        }
        let mut data = Vec::with_capacity(w * h);
        for row in acc.chunks_exact(w + 2) {
            let mut sum = 0.0;
            data.extend(row[..w].iter().map(|v| {
                sum += v;
                (sum.abs().min(1.0) * 255.0 + 0.5) as u8
            }));
        }
        Mask { x, y, width: w, height: h, data }
    }

    pub fn at(&self, x: i32, y: i32) -> u8 {
        let (x, y) = (x - self.x, y - self.y);
        if x < 0 || y < 0 || x as usize >= self.width || y as usize >= self.height { 0 } else { self.data[y as usize * self.width + x as usize] }
    }

    /// Weichzeichnen durch dreimaliges Mitteln, fast wie eine Gauß-Glocke.
    pub fn blur(&self, sigma: f32) -> Mask {
        let r = (sigma * 1.88 / 2.0).round().max(1.0) as usize;
        let pad = r * 3;
        let (w, h) = (self.width + 2 * pad, self.height + 2 * pad);
        let mut a = vec![0u8; w * h];
        for y in 0..self.height {
            a[(y + pad) * w + pad..][..self.width].copy_from_slice(&self.data[y * self.width..][..self.width]);
        }
        let mut b = vec![0u8; w * h];
        for _ in 0..3 {
            smear(&a, &mut b, w, h, r, false);
            smear(&b, &mut a, w, h, r, true);
        }
        Mask { x: self.x - pad as i32, y: self.y - pad as i32, width: w, height: h, data: a }
    }
}

fn smear(from: &[u8], to: &mut [u8], w: usize, h: usize, r: usize, down: bool) {
    let (outer, inner, step, jump) = if down { (w, h, w, 1) } else { (h, w, 1, w) };
    let n = (2 * r + 1) as u32;
    for o in 0..outer {
        let base = o * jump;
        let mut sum: u32 = (0..r.min(inner)).map(|i| u32::from(from[base + i * step])).sum();
        for i in 0..inner {
            if i + r < inner {
                sum += u32::from(from[base + (i + r) * step]);
            }
            to[base + i * step] = (sum / n) as u8;
            if i >= r {
                sum -= u32::from(from[base + (i - r) * step]);
            }
        }
    }
}

fn edge(acc: &mut [f32], w: usize, h: usize, a: (f32, f32), b: (f32, f32)) {
    if a.1 == b.1 || !(a.0 + a.1 + b.0 + b.1).is_finite() {
        return;
    }
    let (dir, p, q) = if a.1 < b.1 { (1.0, a, b) } else { (-1.0, b, a) };
    let slope = (q.0 - p.0) / (q.1 - p.1);
    let (top, bottom) = (p.1.max(0.0), q.1.min(h as f32));
    if top >= bottom {
        return;
    }
    let mut x = p.0 + (top - p.1) * slope;
    let max = w as f32;
    for row in top as usize..(bottom.ceil() as usize).min(h) {
        let line = &mut acc[row * (w + 2)..][..w + 2];
        let dy = bottom.min((row + 1) as f32) - top.max(row as f32);
        let next = x + slope * dy;
        let (l, r) = if x < next { (x, next) } else { (next, x) };
        let (l, r) = (l.clamp(0.0, max), r.clamp(0.0, max));
        x = next;
        let d = dy * dir;
        let (li, ri) = (l.floor(), r.ceil());
        let i = li as usize;
        if ri <= li + 1.0 {
            let mid = (l + r) * 0.5 - li;
            line[i] += d * (1.0 - mid);
            line[i + 1] += d * mid;
        } else {
            let s = 1.0 / (r - l);
            let first = 1.0 - (l - li);
            let a0 = 0.5 * s * first * first;
            let last = r - ri + 1.0;
            let am = 0.5 * s * last * last;
            line[i] += d * a0;
            if ri == li + 2.0 {
                line[i + 1] += d * (1.0 - a0 - am);
            } else {
                let a1 = s * (1.5 - (l - li));
                line[i + 1] += d * (a1 - a0);
                let e = ri as usize;
                line[i + 2..e - 1].iter_mut().for_each(|v| *v += d * s);
                let a2 = a1 + (ri - li - 3.0) * s;
                line[e - 1] += d * (1.0 - a2 - am);
            }
            line[ri as usize] += d * am;
        }
    }
}

pub fn premultiply(c: Color) -> [u8; 4] {
    let a = u32::from(c.3);
    let m = |v: u8| ((u32::from(v) * a + 127) / 255) as u8;
    [m(c.0), m(c.1), m(c.2), c.3]
}

fn over(dst: &mut [u8; 4], src: [u8; 4], cover: u32) {
    if cover == 0 || src[3] == 0 {
        return;
    }
    if cover == 255 && src[3] == 255 {
        *dst = src;
        return;
    }
    let keep = 255 - div255(u32::from(src[3]) * cover);
    for (d, s) in dst.iter_mut().zip(src) {
        *d = div255(u32::from(s) * cover + u32::from(*d) * keep).min(255) as u8;
    }
}

fn div255(v: u32) -> u32 {
    (v + 128 + ((v + 128) >> 8)) >> 8
}

/// Ausschnitt, in den gezeichnet werden darf: ein Rechteck und runde oder gedrehte Masken.
#[derive(Clone, Debug)]
pub struct Clip {
    pub rect: Rect,
    pub masks: Vec<std::rc::Rc<Mask>>,
}

impl Clip {
    fn cover(&self, x: i32, y: i32, c: u8) -> u32 {
        self.masks.iter().fold(u32::from(c), |c, m| div255(c * u32::from(m.at(x, y))))
    }
}

impl Pixmap {
    pub fn new(width: usize, height: usize) -> Pixmap {
        Pixmap { width, height, data: vec![[0; 4]; width * height] }
    }

    pub fn area(&self) -> Rect {
        Rect::new(0.0, 0.0, self.width as f32, self.height as f32)
    }

    pub fn clip(&self) -> Clip {
        Clip { rect: self.area(), masks: Vec::new() }
    }

    /// Füllt eine Maske mit der Farbe, die `paint` je Bildpunkt nennt.
    pub fn paint(&mut self, mask: &Mask, clip: &Clip, paint: impl Fn(i32, i32) -> [u8; 4]) {
        let r = clip.rect.cut(&self.area());
        let (x0, x1) = (mask.x.max(r.x0.round() as i32), (mask.x + mask.width as i32).min(r.x1.round() as i32));
        let (y0, y1) = (mask.y.max(r.y0.round() as i32), (mask.y + mask.height as i32).min(r.y1.round() as i32));
        for y in y0..y1 {
            let m = &mask.data[(y - mask.y) as usize * mask.width..][..mask.width];
            let row = &mut self.data[y as usize * self.width..][..self.width];
            for x in x0..x1 {
                let c = m[(x - mask.x) as usize];
                if c != 0 {
                    over(&mut row[x as usize], paint(x, y), if clip.masks.is_empty() { u32::from(c) } else { clip.cover(x, y, c) });
                }
            }
        }
    }

    pub fn fill(&mut self, mask: &Mask, clip: &Clip, color: Color) {
        let c = premultiply(color);
        self.paint(mask, clip, |_, _| c);
    }

    pub fn fill_path(&mut self, path: &Path, clip: &Clip, color: Color) {
        if color.3 > 0 {
            self.fill(&Mask::fill(path, &clip.rect.cut(&self.area()), false), clip, color);
        }
    }

    /// Gerade Rechtecke auf ganzen Bildpunkten brauchen keine Maske.
    pub fn fill_rect(&mut self, r: &Rect, clip: &Clip, color: Color) {
        if color.3 == 0 {
            return;
        }
        let c = premultiply(color);
        let r = Rect { x0: r.x0.round(), y0: r.y0.round(), x1: r.x1.round(), y1: r.y1.round() }.cut(&clip.rect).cut(&self.area());
        if r.is_empty() {
            return;
        }
        for y in r.y0.round() as usize..r.y1.round() as usize {
            let row = &mut self.data[y * self.width..][r.x0.round() as usize..r.x1.round() as usize];
            if clip.masks.is_empty() && c[3] == 255 {
                row.fill(c);
            } else {
                for (i, d) in row.iter_mut().enumerate() {
                    over(d, c, if clip.masks.is_empty() { 255 } else { clip.cover(r.x0.round() as i32 + i as i32, y as i32, 255) });
                }
            }
        }
    }

    /// Legt eine gleich große Ebene mit Deckkraft darüber.
    pub fn blend(&mut self, layer: &Pixmap, x: i32, y: i32, opacity: f32, clip: &Clip) {
        let o = (opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
        let mask = Mask { x, y, width: layer.width, height: layer.height, data: vec![o; layer.width * layer.height] };
        self.paint(&mask, clip, |px, py| layer.data[(py - y) as usize * layer.width + (px - x) as usize]);
    }

    /// Legt eine gleich große Ebene in einem Ausschnitt darüber.
    pub fn cover(&mut self, layer: &Pixmap, opacity: f32, area: &Rect) {
        let r = area.cut(&self.area()).cut(&layer.area());
        let o = (opacity.clamp(0.0, 1.0) * 256.0).round() as u32;
        for y in r.y0 as usize..r.y1 as usize {
            let row = y * self.width + r.x0 as usize..y * self.width + r.x1 as usize;
            let from = &layer.data[y * layer.width + r.x0 as usize..y * layer.width + r.x1 as usize];
            for (d, s) in self.data[row].iter_mut().zip(from) {
                if s[3] != 0 {
                    let k = 255 - u32::from(s[3]) * o / 256;
                    *d = std::array::from_fn(|i| (u32::from(s[i]) * o / 256 + div255(u32::from(d[i]) * k)).min(255) as u8);
                }
            }
        }
    }

    /// Verschiebt den Inhalt; was frei wird, behält seine alten Farben.
    pub fn slide(&mut self, dx: i32, dy: i32) {
        let (w, h) = (self.width as i32, self.height as i32);
        if dx.abs() >= w || dy.abs() >= h {
            return;
        }
        let (from, to) = ((-dx).max(0) as usize, dx.max(0) as usize);
        let n = (w - dx.abs()) as usize;
        let mut row = |y: i32| {
            let s = (y - dy) as usize * self.width + from;
            self.data.copy_within(s..s + n, y as usize * self.width + to);
        };
        if dy > 0 { (dy..h).rev().for_each(&mut row) } else { (0..h + dy).for_each(&mut row) }
    }

    /// Farbe an einer Stelle zwischen den Bildpunkten.
    pub fn sample(&self, x: f32, y: f32) -> [u8; 4] {
        let (x, y) = (x - 0.5, y - 0.5);
        let (fx, fy) = (x - x.floor(), y - y.floor());
        let get = |dx: i32, dy: i32| {
            let px = (x.floor() as i32 + dx).clamp(0, self.width as i32 - 1) as usize;
            let py = (y.floor() as i32 + dy).clamp(0, self.height as i32 - 1) as usize;
            self.data[py * self.width + px]
        };
        let (a, b, c, d) = (get(0, 0), get(1, 0), get(0, 1), get(1, 1));
        std::array::from_fn(|i| {
            let top = f32::from(a[i]) * (1.0 - fx) + f32::from(b[i]) * fx;
            let low = f32::from(c[i]) * (1.0 - fx) + f32::from(d[i]) * fx;
            (top * (1.0 - fy) + low * fy + 0.5) as u8
        })
    }

    /// Verkleinert durch Mitteln, damit große Bilder nicht flimmern.
    pub fn shrink(&self, w: usize, h: usize) -> Pixmap {
        let mut out = Pixmap::new(w, h);
        for y in 0..h {
            let (y0, y1) = (y * self.height / h, ((y + 1) * self.height).div_ceil(h).min(self.height));
            for x in 0..w {
                let (x0, x1) = (x * self.width / w, ((x + 1) * self.width).div_ceil(w).min(self.width));
                let mut sum = [0u32; 4];
                for sy in y0..y1 {
                    for p in &self.data[sy * self.width + x0..sy * self.width + x1] {
                        (0..4).for_each(|i| sum[i] += u32::from(p[i]));
                    }
                }
                let n = ((y1 - y0) * (x1 - x0)).max(1) as u32;
                out.data[y * w + x] = sum.map(|s| ((s + n / 2) / n) as u8);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_with_exact_coverage() {
        let clip = Rect::new(0.0, 0.0, 10.0, 10.0);
        let m = Mask::fill(&Path::rect(&Rect { x0: 1.5, y0: 1.0, x1: 4.0, y1: 2.25 }), &clip, false);
        assert_eq!((m.at(1, 1), m.at(2, 1), m.at(3, 2), m.at(4, 1), m.at(0, 0)), (128, 255, 64, 0, 0));
        // Dreieck: halbe Fläche des Quadrats
        let m = Mask::fill(&Path::of(vec![vec![(0.0, 0.0), (10.0, 0.0), (0.0, 10.0)]]), &clip, false);
        let sum: f32 = m.data.iter().map(|v| f32::from(*v) / 255.0).sum();
        assert!((sum - 50.0).abs() < 0.5, "{sum}");
        // Kreis und Loch
        let r = Rect::new(0.0, 0.0, 10.0, 10.0);
        let ring = Path::rounded(&r, &[5.0; 4]).and(Path::rounded(&r.grow(-2.0), &[3.0; 4]).reversed());
        let sum: f32 = Mask::fill(&ring, &clip, false).data.iter().map(|v| f32::from(*v) / 255.0).sum();
        assert!((sum - std::f32::consts::PI * 16.0).abs() < 0.8, "{sum}");
        // Über den Rand hinaus bleibt alles richtig.
        let m = Mask::fill(&Path::rect(&Rect { x0: -50.0, y0: -50.0, x1: 50.0, y1: 5.0 }), &clip, false);
        assert_eq!((m.at(0, 0), m.at(9, 4), m.at(9, 5)), (255, 255, 0));
    }

    #[test]
    fn blends_and_transforms() {
        let mut p = Pixmap::new(4, 4);
        let clip = p.clip();
        p.fill_rect(&p.area(), &clip, Color::WHITE);
        p.fill_rect(&Rect::new(1.0, 1.0, 2.0, 2.0), &clip, Color(255, 0, 0, 128));
        assert_eq!((p.data[0], p.data[5]), ([255; 4], [255, 127, 127, 255]));
        let m = Matrix::shift(5.0, 0.0).then(&Matrix::turn(90.0)).then(&Matrix::scale(2.0, 2.0));
        let (x, y) = m.at(1.0, 0.0);
        assert!((x - 5.0).abs() < 1e-4 && (y - 2.0).abs() < 1e-4);
        let (x, y) = m.invert().unwrap().at(x, y);
        assert!((x - 1.0).abs() < 1e-4 && y.abs() < 1e-4);
        let b = Mask::fill(&Path::rect(&Rect::new(20.0, 20.0, 20.0, 20.0)), &Rect::new(0.0, 0.0, 60.0, 60.0), false).blur(4.0);
        assert!(b.at(30, 30) > 240 && (100..156).contains(&b.at(20, 30)) && b.at(12, 30) < 20);
    }
}
