//! Zeichenwerkzeug der Oberfläche: Text, Symbole, Verläufe und Milchglas, alles auf der eigenen Leinwand.

use oxide_engine::font::{Fonts, Glyph, Pick};
use oxide_engine::raster::{Clip, Mask, Matrix, Path, Pixmap, Rect};
use oxide_engine::svg;
use oxide_engine::value::Color;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

pub fn alpha(c: Color, a: f32) -> Color {
    Color(c.0, c.1, c.2, (f32::from(c.3) * a.clamp(0.0, 1.0)) as u8)
}

pub fn mix(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    let m = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
    Color(m(a.0, b.0), m(a.1, b.1), m(a.2, b.2), m(a.3, b.3))
}

type Line = (Rc<Vec<Glyph>>, f32);

/// Schriften und fertig gerechnete Formen zwischen zwei Bildern
pub struct Kit {
    pub fonts: Fonts,
    picks: RefCell<HashMap<u16, Rc<Vec<Pick>>>>,
    lines: RefCell<HashMap<(String, u32, u16), Line>>,
    icons: RefCell<HashMap<(&'static str, u32, u32), Rc<Path>>>,
    shadows: RefCell<HashMap<[i32; 4], Rc<Mask>>>,
}

impl Kit {
    pub fn new() -> Kit {
        Kit { fonts: Fonts::new(crate::worker::faces()), picks: RefCell::default(), lines: RefCell::default(), icons: RefCell::default(), shadows: RefCell::default() }
    }

    /// Platzhalter ohne Schriften
    pub fn new_empty() -> Kit {
        Kit { fonts: Fonts::new(Vec::new()), picks: RefCell::default(), lines: RefCell::default(), icons: RefCell::default(), shadows: RefCell::default() }
    }

    fn picks(&self, weight: u16) -> Rc<Vec<Pick>> {
        let names = ["segoe ui", "inter", "roboto", "noto sans", "sans-serif"].map(String::from);
        self.picks.borrow_mut().entry(weight).or_insert_with(|| Rc::new(self.fonts.pick(&names, weight, false))).clone()
    }

    pub fn line(&self, text: &str, size: f32, weight: u16) -> Line {
        let key = (text.to_string(), size.to_bits(), weight);
        if let Some(l) = self.lines.borrow().get(&key) {
            return l.clone();
        }
        let (g, w) = self.fonts.shape(text, &self.picks(weight), size, 0.0, 0.0);
        let l = (Rc::new(g), w);
        let mut all = self.lines.borrow_mut();
        if all.len() > 3000 {
            all.clear();
        }
        all.insert(key, l.clone());
        l
    }
}

/// Eine Leinwand in Einheiten der Oberfläche; `s` rechnet sie in Bildpunkte um.
pub struct Canvas<'a> {
    pub px: &'a mut Pixmap,
    pub kit: &'a Kit,
    pub s: f32,
    pub clip: Clip,
    /// Deckkraft für alles Folgende
    pub fade: f32,
}

impl<'a> Canvas<'a> {
    pub fn new(px: &'a mut Pixmap, kit: &'a Kit, s: f32) -> Canvas<'a> {
        let clip = px.clip();
        Canvas { px, kit, s, clip, fade: 1.0 }
    }

    pub fn big(&self, r: &Rect) -> Rect {
        Rect { x0: r.x0 * self.s, y0: r.y0 * self.s, x1: r.x1 * self.s, y1: r.y1 * self.s }
    }

    /// Zeichnet nur innerhalb eines Rechtecks.
    pub fn within(&mut self, r: &Rect, f: impl FnOnce(&mut Canvas)) {
        let r = self.big(r);
        let old = self.clip.clone();
        self.clip.rect = old.rect.cut(&r);
        f(self);
        self.clip = old;
    }

    /// Wie `within`, mit runden Ecken
    pub fn within_round(&mut self, r: &Rect, radius: f32, f: impl FnOnce(&mut Canvas)) {
        let b = self.big(r);
        let old = self.clip.clone();
        self.clip.rect = old.rect.cut(&b);
        self.clip.masks.push(Rc::new(Mask::fill(&Path::rounded(&b, &[radius * self.s; 4]), &self.clip.rect, false)));
        f(self);
        self.clip = old;
    }

    fn shape(&self, r: &Rect, radius: f32) -> Mask {
        let b = self.big(r);
        Mask::fill(&Path::rounded(&b, &[(radius * self.s).min(b.w() / 2.0).min(b.h() / 2.0).max(0.0); 4]), &self.clip.rect.cut(&self.px.area()), false)
    }

    pub fn rect(&mut self, r: &Rect, radius: f32, c: Color) {
        let c = alpha(c, self.fade);
        if c.3 == 0 || r.is_empty() {
            return;
        }
        if radius == 0.0 {
            let b = self.big(r);
            return self.px.fill_rect(&b, &self.clip, c);
        }
        let m = self.shape(r, radius);
        self.px.fill(&m, &self.clip, c);
    }

    pub fn ring(&mut self, r: &Rect, radius: f32, w: f32, c: Color) {
        let b = self.big(r);
        let (k, w) = (radius * self.s, w * self.s);
        let p = Path::rounded(&b, &[k; 4]).and(Path::rounded(&b.grow(-w), &[(k - w).max(0.0); 4]).reversed());
        self.px.fill_path(&p, &self.clip, alpha(c, self.fade));
    }

    /// Verlauf von links nach rechts durch mehrere Farben
    pub fn sweep(&mut self, r: &Rect, radius: f32, stops: &[Color]) {
        let (b, f) = (self.big(r), self.fade);
        let m = self.shape(r, radius);
        let n = (stops.len() - 1) as f32;
        let line: Vec<[u8; 4]> = (0..=255).map(|i| { let t = i as f32 / 255.0 * n; let k = (t as usize).min(stops.len() - 2); oxide_engine::raster::premultiply(alpha(mix(stops[k], stops[k + 1], t - k as f32), f)) }).collect();
        let (x0, w, y0, h) = (b.x0, b.w().max(1.0), b.y0, b.h().max(1.0));
        self.px.paint(&m, &self.clip, |x, y| line[(((x as f32 - x0) / w * 0.85 + (y as f32 - y0) / h * 0.15).clamp(0.0, 1.0) * 255.0) as usize]);
    }

    pub fn shadow(&mut self, r: &Rect, radius: f32, blur: f32, down: f32, c: Color) {
        let b = self.big(r);
        let key = [b.w().round() as i32, b.h().round() as i32, (radius * self.s) as i32, (blur * self.s) as i32];
        let known = self.kit.shadows.borrow().get(&key).cloned();
        let m = known.unwrap_or_else(|| {
            let shape = Rect::new(0.0, 0.0, key[0] as f32, key[1] as f32);
            let m = Rc::new(Mask::fill(&Path::rounded(&shape, &[radius * self.s; 4]), &shape, false).blur(blur * self.s / 2.0));
            let mut all = self.kit.shadows.borrow_mut();
            if all.len() > 40 {
                all.clear();
            }
            all.insert(key, m.clone());
            m
        });
        let mut at = Mask { x: m.x + b.x0.round() as i32, y: m.y + (b.y0 + down * self.s).round() as i32, ..(*m).clone() };
        // Unter dem Kasten selbst liegt kein Schatten, sonst würde Glas darin schmutzig.
        let inner = self.shape(r, radius);
        for y in inner.y.max(at.y)..(inner.y + inner.height as i32).min(at.y + at.height as i32) {
            let x0 = inner.x.max(at.x);
            let n = ((inner.x + inner.width as i32).min(at.x + at.width as i32) - x0).max(0) as usize;
            let from = (y - inner.y) as usize * inner.width + (x0 - inner.x) as usize;
            let to = (y - at.y) as usize * at.width + (x0 - at.x) as usize;
            for (d, s) in at.data[to..to + n].iter_mut().zip(&inner.data[from..from + n]) {
                *d = (u16::from(*d) * (255 - u16::from(*s)) / 255) as u8;
            }
        }
        self.px.fill(&at, &self.clip, alpha(c, self.fade));
    }

    /// Milchglas: verwischt, was schon da ist, und legt eine Tönung darüber.
    pub fn glass(&mut self, r: &Rect, radius: f32, tint: Color, edge: Color) {
        if self.fade > 0.02 {
            let b = self.big(r).cut(&self.clip.rect).cut(&self.px.area());
            if !b.is_empty() {
                let soft = blurred(self.px, &b, 6);
                let m = self.shape(r, radius);
                let m = Mask { data: m.data.iter().map(|v| (f32::from(*v) * self.fade) as u8).collect(), ..m };
                let (x0, y0) = (b.x0.floor() as i32, b.y0.floor() as i32);
                self.px.paint(&m, &self.clip, |x, y| soft.sample((x - x0) as f32 / 6.0 + 1.5, (y - y0) as f32 / 6.0 + 1.5));
            }
        }
        self.rect(r, radius, tint);
        self.ring(r, radius, 1.0 / self.s.max(1.0) * self.s.round().max(1.0), edge);
    }

    pub fn width(&self, text: &str, size: f32, weight: u16) -> f32 {
        self.kit.line(text, size * self.s, weight).1 / self.s
    }

    /// Text mit senkrechter Mitte `y`; zu lange Zeilen laufen am Ende weich aus. Liefert die Breite.
    pub fn text(&mut self, text: &str, x: f32, y: f32, size: f32, weight: u16, c: Color, max: f32) -> f32 {
        let c = alpha(c, self.fade);
        let (glyphs, w) = self.kit.line(text, size * self.s, weight);
        let base = (y + size * 0.355) * self.s;
        let left = x * self.s;
        let end = (x + max) * self.s;
        let over = w > max * self.s;
        let soft = 20.0 * self.s;
        if c.3 == 0 {
            return w / self.s;
        }
        for g in glyphs.iter() {
            let gx = left + g.x;
            if gx > self.clip.rect.x1 || (over && gx > end) {
                break;
            }
            if gx < self.clip.rect.x0 - size * self.s * 2.0 {
                continue;
            }
            let m = self.kit.fonts.mask(g, size * self.s, gx);
            if m.data.is_empty() {
                continue;
            }
            let at = Mask { x: m.x + gx.floor() as i32, y: m.y + base.round() as i32, ..(*m).clone() };
            if over && gx > end - soft {
                let p = oxide_engine::raster::premultiply(c);
                self.px.paint(&at, &self.clip, |px, _| { let k = ((end - px as f32) / soft).clamp(0.0, 1.0); p.map(|v| (f32::from(v) * k) as u8) });
            } else {
                self.px.fill(&at, &self.clip, c);
            }
        }
        w / self.s
    }

    pub fn centered(&mut self, text: &str, x: f32, y: f32, size: f32, weight: u16, c: Color, max: f32) {
        let w = self.width(text, size, weight).min(max);
        self.text(text, x - w / 2.0, y, size, weight, c, max);
    }

    /// Strichsymbol aus einem 24er Raster
    pub fn icon(&mut self, d: &'static str, x: f32, y: f32, size: f32, c: Color, turn: f32) {
        self.icon_wide(d, x, y, size, 1.8, c, turn);
    }

    pub fn icon_wide(&mut self, d: &'static str, x: f32, y: f32, size: f32, wide: f32, c: Color, turn: f32) {
        let k = size * self.s / 24.0;
        let key = (d, k.to_bits(), wide.to_bits());
        let p = self.kit.icons.borrow_mut().entry(key).or_insert_with(|| Rc::new(svg::path_for(d, k).apply(&Matrix::shift(-12.0, -12.0)).apply(&Matrix::scale(k, k)).stroke(wide * k, true))).clone();
        let m = Matrix::shift(x * self.s, y * self.s).then(&Matrix::turn(turn));
        self.px.fill_path(&p.apply(&m), &self.clip, alpha(c, self.fade));
    }

    pub fn solid(&mut self, d: &'static str, x: f32, y: f32, size: f32, c: Color) {
        let k = size * self.s / 24.0;
        let p = svg::path_for(d, k).apply(&Matrix::shift(-12.0, -12.0)).apply(&Matrix::scale(k, k)).apply(&Matrix::shift(x * self.s, y * self.s));
        self.px.fill_path(&p, &self.clip, alpha(c, self.fade));
    }

    pub fn image(&mut self, img: &Pixmap, r: &Rect, radius: f32) {
        if img.width == 0 || img.height == 0 {
            return;
        }
        let b = self.big(r);
        let (w, h) = (b.w().round() as usize, b.h().round() as usize);
        let small = if img.width > w * 2 && w > 0 && h > 0 { Some(img.shrink(w, h)) } else { None };
        let img = small.as_ref().unwrap_or(img);
        let (kx, ky) = (img.width as f32 / b.w(), img.height as f32 / b.h());
        let m = self.shape(r, radius);
        self.px.paint(&m, &self.clip, |x, y| img.sample((x as f32 + 0.5 - b.x0) * kx, (y as f32 + 0.5 - b.y0) * ky));
    }
}

/// Verkleinert einen Ausschnitt auf ein Sechstel und wischt ihn weich; ein Rand von einem Punkt gehört dazu.
fn blurred(px: &Pixmap, r: &Rect, k: usize) -> Pixmap {
    let (x0, y0, x1, y1) = (r.x0.floor() as usize, r.y0.floor() as usize, r.x1.ceil() as usize, r.y1.ceil() as usize);
    let (x1, y1) = (x1.min(px.width), y1.min(px.height));
    let (w, h) = ((x1 - x0).div_ceil(k) + 3, (y1 - y0).div_ceil(k) + 3);
    let mut a = Pixmap::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let sx = (x0 + (x.max(1) - 1) * k).min(x1.saturating_sub(1));
            let sy = (y0 + (y.max(1) - 1) * k).min(y1.saturating_sub(1));
            let mut sum = [0u32; 4];
            let mut n = 0;
            for yy in (sy..(sy + k).min(y1)).step_by(2) {
                for p in px.data[yy * px.width + sx..yy * px.width + (sx + k).min(x1)].iter().step_by(2) {
                    (0..4).for_each(|i| sum[i] += u32::from(p[i]));
                    n += 1;
                }
            }
            a.data[y * w + x] = sum.map(|v| (v / n.max(1)) as u8);
        }
    }
    let mut b = Pixmap::new(w, h);
    for _ in 0..3 {
        for (dx, dy) in [(1, 0), (0, 1)] {
            for y in 0..h as i32 {
                for x in 0..w as i32 {
                    let mut sum = [0u32; 4];
                    for i in -2..=2 {
                        let p = a.data[(y + i * dy).clamp(0, h as i32 - 1) as usize * w + (x + i * dx).clamp(0, w as i32 - 1) as usize];
                        (0..4).for_each(|c| sum[c] += u32::from(p[c]));
                    }
                    b.data[y as usize * w + x as usize] = sum.map(|v| (v / 5) as u8);
                }
            }
            std::mem::swap(&mut a, &mut b);
        }
    }
    a
}

/// Feder mit leichtem Überschwingen; `step` liefert, ob sie sich noch bewegt.
#[derive(Clone, Copy, Debug)]
pub struct Spring {
    pub x: f32,
    pub v: f32,
    pub to: f32,
    stiff: f32,
    damp: f32,
}

impl Spring {
    pub fn new(x: f32) -> Spring {
        Spring { x, v: 0.0, to: x, stiff: 420.0, damp: 30.0 }
    }

    pub fn soft(x: f32) -> Spring {
        Spring { stiff: 260.0, damp: 30.0, ..Spring::new(x) }
    }

    pub fn jump(&mut self, x: f32) {
        (self.x, self.to, self.v) = (x, x, 0.0);
    }

    pub fn step(&mut self, dt: f32) -> bool {
        let n = (dt / 0.004).ceil().max(1.0);
        for _ in 0..n as usize {
            self.v += ((self.to - self.x) * self.stiff - self.v * self.damp) * dt / n;
            self.x += self.v * dt / n;
        }
        if (self.to - self.x).abs() < 0.002 * self.to.abs().max(1.0) && self.v.abs() < 0.05 * self.to.abs().max(1.0) {
            let moved = self.x != self.to;
            self.jump(self.to);
            return moved;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn springs_come_to_rest() {
        let mut s = Spring::new(0.0);
        s.to = 100.0;
        let (mut n, mut top) = (0, 0f32);
        while s.step(0.016) {
            top = top.max(s.x);
            n += 1;
            assert!(n < 200);
        }
        assert!(s.x == 100.0 && top > 100.5 && top < 125.0, "{top}");
    }

    #[test]
    fn glass_softens_what_lies_below() {
        let kit = Kit::new();
        let mut p = Pixmap::new(200, 100);
        for (i, d) in p.data.iter_mut().enumerate() {
            *d = if i % 200 < 100 { [0, 0, 0, 255] } else { [255; 4] };
        }
        Canvas::new(&mut p, &kit, 1.0).glass(&Rect::new(20.0, 20.0, 160.0, 60.0), 12.0, Color(0, 0, 0, 0), Color(0, 0, 0, 0));
        let at = |x: usize| p.data[50 * 200 + x][0];
        assert!(at(10) == 0 && at(30) < 30 && (60..200).contains(&at(100)) && at(170) > 220, "{} {} {}", at(30), at(100), at(170));
    }
}
