//! Zeichnet SVG: Pfade, Formen, Gruppen, Verläufe und `use`.

use crate::css::{declarations, split};
use crate::dom::{Dom, Id, ROOT};
use crate::raster::{premultiply, Clip, Mask, Matrix, Path, Pixmap, Rect};
use crate::value::{angle, number, Color};
use std::collections::HashMap;

#[derive(Clone)]
struct Look {
    fill: String,
    stroke: String,
    width: f32,
    opacity: f32,
    fill_opacity: f32,
    stroke_opacity: f32,
    even_odd: bool,
    round: bool,
    color: Color,
}

struct Draw<'a> {
    dom: &'a Dom,
    ids: HashMap<&'a str, Id>,
    /// Regeln aus `<style>` für Klassen, in einfacher Form
    rules: Vec<(crate::css::Selector, std::rc::Rc<Vec<crate::css::Decl>>)>,
    out: Pixmap,
    clip: Clip,
}

/// Ein eigenständiges SVG-Bild; liefert seine natürliche Größe.
pub fn size(dom: &Dom) -> Option<(f32, f32)> {
    let svg = dom.find("svg")?;
    let view = numbers(dom.attr(svg, "viewbox").unwrap_or(""));
    let side = |n: &str, i: usize| {
        let own = dom.attr(svg, n).filter(|v| !v.ends_with('%')).and_then(|v| v.trim_end_matches("px").trim_end_matches("pt").parse::<f32>().ok());
        own.or(view.get(i).copied())
    };
    let (w, h) = (side("width", 2), side("height", 3));
    // Fehlt eine Seite, folgt sie aus dem Verhältnis des Ausschnitts.
    match (w, h, view.as_slice()) {
        (Some(w), Some(h), _) if w > 0.0 && h > 0.0 => Some((w, h)),
        _ => Some((300.0, 150.0)),
    }
}

pub fn render(dom: &Dom, svg: Id, w: usize, h: usize, color: Color) -> Pixmap {
    let out = Pixmap::new(w, h);
    let clip = out.clip();
    let ids = dom.descendants(ROOT).filter_map(|n| dom.attr(n, "id").map(|i| (i, n))).collect();
    let mut rules = Vec::new();
    for s in dom.descendants(svg).filter(|n| dom.tag(*n) == "style") {
        rules.extend(crate::css::parse(&dom.text(s)).rules.into_iter().map(|r| (r.selector, r.decls)));
    }
    rules.sort_by_key(|r| r.0.weight);
    let mut d = Draw { dom, ids, rules, out, clip };
    let look = Look { fill: "black".into(), stroke: "none".into(), width: 1.0, opacity: 1.0, fill_opacity: 1.0, stroke_opacity: 1.0, even_odd: false, round: false, color };
    let m = d.view(svg, w as f32, h as f32);
    let look = d.look(svg, &look);
    for &c in &dom.node(svg).children {
        d.element(c, &m, &look, 0);
    }
    d.out
}

fn numbers(s: &str) -> Vec<f32> {
    let mut out = Vec::new();
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match number_at(b, i) {
            Some((n, e)) => {
                out.push(n);
                i = e;
            }
            None => i += 1,
        }
    }
    out
}

fn number_at(b: &[u8], mut i: usize) -> Option<(f32, usize)> {
    let start = i;
    if matches!(b.get(i), Some(b'+' | b'-')) {
        i += 1;
    }
    let (mut dot, mut digits) = (false, 0);
    while let Some(c) = b.get(i) {
        match c {
            b'0'..=b'9' => digits += 1,
            b'.' if !dot => dot = true,
            b'e' | b'E' if digits > 0 && b.get(i + 1).is_some_and(|c| c.is_ascii_digit() || (matches!(c, b'-' | b'+') && b.get(i + 2).is_some_and(u8::is_ascii_digit))) => {
                i += 2;
                while b.get(i).is_some_and(u8::is_ascii_digit) {
                    i += 1;
                }
                break;
            }
            _ => break,
        }
        i += 1;
    }
    if digits == 0 {
        return None;
    }
    std::str::from_utf8(&b[start..i]).ok()?.parse().ok().map(|n| (n, i))
}

pub fn path(d: &str) -> Path {
    path_for(d, 1.0)
}

/// Wie `path`, für einen Umriss, der danach um `zoom` vergrößert wird
pub fn path_for(d: &str, zoom: f32) -> Path {
    let b = d.as_bytes();
    let mut p = Path { fine: zoom, ..Path::default() };
    let (mut i, mut cmd) = (0, b' ');
    let (mut x, mut y, mut sx, mut sy) = (0f32, 0f32, 0f32, 0f32);
    // Letzter Kontrollpunkt für die glatten Fortsetzungen `S` und `T`
    let mut ctrl: Option<(u8, f32, f32)> = None;
    let skip = |i: &mut usize| {
        while b.get(*i).is_some_and(|c| c.is_ascii_whitespace() || *c == b',') {
            *i += 1;
        }
    };
    loop {
        skip(&mut i);
        let Some(&c) = b.get(i) else { break };
        if c.is_ascii_alphabetic() {
            cmd = c;
            i += 1;
        } else if cmd == b' ' {
            break;
        }
        let n = match cmd.to_ascii_lowercase() {
            b'z' => 0,
            b'h' | b'v' => 1,
            b'm' | b'l' | b't' => 2,
            b's' | b'q' => 4,
            b'c' => 6,
            b'a' => 7,
            _ => break,
        };
        let mut a = [0f32; 7];
        let mut ok = true;
        for (k, v) in a.iter_mut().enumerate().take(n) {
            skip(&mut i);
            // Schalter in Bögen stehen oft ohne Abstand: `a1 1 0 01.5.5`
            if n == 7 && (k == 3 || k == 4) {
                match b.get(i) {
                    Some(c @ (b'0' | b'1')) => {
                        *v = f32::from(c - b'0');
                        i += 1;
                    }
                    _ => ok = false,
                }
                continue;
            }
            match number_at(b, i) {
                Some((f, e)) => {
                    *v = f;
                    i = e;
                }
                None => ok = false,
            }
        }
        if !ok {
            break;
        }
        let rel = cmd.is_ascii_lowercase();
        let (ox, oy) = if rel { (x, y) } else { (0.0, 0.0) };
        let mut next = None;
        match cmd.to_ascii_lowercase() {
            b'z' => {
                p.close();
                (x, y) = (sx, sy);
                cmd = b' ';
            }
            b'm' => {
                (x, y) = (a[0] + ox, a[1] + oy);
                (sx, sy) = (x, y);
                p.move_to(x, y);
                cmd = if rel { b'l' } else { b'L' };
                ctrl = None;
                continue;
            }
            b'h' => x = a[0] + ox,
            b'v' => y = a[0] + oy,
            b'l' => (x, y) = (a[0] + ox, a[1] + oy),
            b'c' | b's' => {
                let smooth = cmd.eq_ignore_ascii_case(&b's');
                let (c1, r) = if smooth {
                    let c = ctrl.filter(|c| c.0 == b'c').map_or((x, y), |c| (2.0 * x - c.1, 2.0 * y - c.2));
                    (c, &a[0..4])
                } else {
                    ((a[0] + ox, a[1] + oy), &a[2..6])
                };
                begin(&mut p, x, y);
                p.cubic_to(c1.0, c1.1, r[0] + ox, r[1] + oy, r[2] + ox, r[3] + oy);
                next = Some((b'c', r[0] + ox, r[1] + oy));
                (x, y) = (r[2] + ox, r[3] + oy);
            }
            b'q' | b't' => {
                let (c, e) = if cmd.eq_ignore_ascii_case(&b't') {
                    (ctrl.filter(|c| c.0 == b'q').map_or((x, y), |c| (2.0 * x - c.1, 2.0 * y - c.2)), (a[0] + ox, a[1] + oy))
                } else {
                    ((a[0] + ox, a[1] + oy), (a[2] + ox, a[3] + oy))
                };
                begin(&mut p, x, y);
                p.quad_to(c.0, c.1, e.0, e.1);
                next = Some((b'q', c.0, c.1));
                (x, y) = e;
            }
            _ => {
                begin(&mut p, x, y);
                arc(&mut p, (x, y), &a, (a[5] + ox, a[6] + oy));
                (x, y) = (a[5] + ox, a[6] + oy);
            }
        }
        if matches!(cmd.to_ascii_lowercase(), b'h' | b'v' | b'l') {
            begin(&mut p, x, y);
            p.line_to(x, y);
        }
        ctrl = next;
    }
    p
}

fn begin(p: &mut Path, x: f32, y: f32) {
    // Nach `z` geht es am Anfangspunkt weiter.
    if p.lines.last().is_none_or(|l| l.len() > 1 && l.first() == l.last()) {
        p.move_to(x, y);
    }
}

fn arc(p: &mut Path, (x0, y0): (f32, f32), a: &[f32; 7], (x1, y1): (f32, f32)) {
    let (mut rx, mut ry) = (a[0].abs(), a[1].abs());
    if rx == 0.0 || ry == 0.0 || (x0 == x1 && y0 == y1) {
        return p.line_to(x1, y1);
    }
    let (s, c) = a[2].to_radians().sin_cos();
    let (dx, dy) = ((x0 - x1) / 2.0, (y0 - y1) / 2.0);
    let (px, py) = (c * dx + s * dy, -s * dx + c * dy);
    let l = (px / rx).powi(2) + (py / ry).powi(2);
    if l > 1.0 {
        rx *= l.sqrt();
        ry *= l.sqrt();
    }
    let k = ((rx * ry).powi(2) - (rx * py).powi(2) - (ry * px).powi(2)) / ((rx * py).powi(2) + (ry * px).powi(2));
    let k = k.max(0.0).sqrt() * if a[3] == a[4] { -1.0 } else { 1.0 };
    let (qx, qy) = (k * rx * py / ry, -k * ry * px / rx);
    let (cx, cy) = (c * qx - s * qy + (x0 + x1) / 2.0, s * qx + c * qy + (y0 + y1) / 2.0);
    let from = ((py - qy) / ry).atan2((px - qx) / rx);
    let mut turn = ((-py - qy) / ry).atan2((-px - qx) / rx) - from;
    let full = std::f32::consts::TAU;
    if a[4] == 0.0 && turn > 0.0 {
        turn -= full;
    } else if a[4] != 0.0 && turn < 0.0 {
        turn += full;
    }
    let n = ((turn.abs() * 8.0).ceil() as usize).clamp(4, 48);
    for i in 1..n {
        let (st, ct) = (from + turn * i as f32 / n as f32).sin_cos();
        p.line_to(cx + rx * ct * c - ry * st * s, cy + rx * ct * s + ry * st * c);
    }
    p.line_to(x1, y1);
}

pub fn transform(s: &str) -> Matrix {
    let mut m = Matrix::ID;
    for f in s.split(')') {
        let Some((name, args)) = f.split_once('(') else { continue };
        let a = numbers(args);
        let g = |i: usize| a.get(i).copied().unwrap_or(0.0);
        let t = match name.trim_matches(|c: char| c.is_whitespace() || c == ',') {
            "translate" => Matrix::shift(g(0), g(1)),
            "scale" => Matrix::scale(g(0), a.get(1).copied().unwrap_or(g(0))),
            "rotate" => Matrix::shift(g(1), g(2)).then(&Matrix::turn(g(0))).then(&Matrix::shift(-g(1), -g(2))),
            "matrix" if a.len() >= 6 => Matrix([a[0], a[1], a[2], a[3], a[4], a[5]]),
            "skewX" => Matrix([1.0, 0.0, g(0).to_radians().tan(), 1.0, 0.0, 0.0]),
            "skewY" => Matrix([1.0, g(0).to_radians().tan(), 0.0, 1.0, 0.0, 0.0]),
            _ => continue,
        };
        m = m.then(&t);
    }
    m
}

impl Draw<'_> {
    /// Passt den Ausschnitt mittig in die Fläche ein.
    fn view(&self, svg: Id, w: f32, h: f32) -> Matrix {
        let v = numbers(self.dom.attr(svg, "viewbox").unwrap_or(""));
        if v.len() < 4 || v[2] <= 0.0 || v[3] <= 0.0 {
            // Ohne Ausschnitt gilt die angegebene Größe.
            let side = |n: &str| self.dom.attr(svg, n).and_then(|v| v.trim_end_matches("px").parse::<f32>().ok()).filter(|v| *v > 0.0);
            return match (side("width"), side("height")) {
                (Some(x), Some(y)) => Matrix::scale(w / x, h / y),
                _ => Matrix::ID,
            };
        }
        let (sx, sy) = (w / v[2], h / v[3]);
        let how = self.dom.attr(svg, "preserveaspectratio").unwrap_or("");
        if how.starts_with("none") {
            return Matrix::scale(sx, sy).then(&Matrix::shift(-v[0], -v[1]));
        }
        let s = if how.contains("slice") { sx.max(sy) } else { sx.min(sy) };
        let at = |min: &str, max: &str, room: f32| if how.contains(min) { 0.0 } else if how.contains(max) { room } else { room / 2.0 };
        Matrix::shift(at("xMin", "xMax", w - v[2] * s), at("YMin", "YMax", h - v[3] * s)).then(&Matrix::scale(s, s)).then(&Matrix::shift(-v[0], -v[1]))
    }

    fn look(&self, id: Id, from: &Look) -> Look {
        let mut l = from.clone();
        l.opacity = 1.0;
        let mut set = |n: &str, v: &str| {
            let v = v.trim();
            if v == "inherit" {
                return;
            }
            match n {
                "fill" => l.fill = v.into(),
                "stroke" => l.stroke = v.into(),
                "stroke-width" => l.width = numbers(v).first().copied().unwrap_or(l.width),
                "opacity" => l.opacity = number(v).unwrap_or(1.0),
                "fill-opacity" => l.fill_opacity = number(v).unwrap_or(1.0),
                "stroke-opacity" => l.stroke_opacity = number(v).unwrap_or(1.0),
                "fill-rule" => l.even_odd = v == "evenodd",
                "stroke-linecap" => l.round = v == "round",
                "color" => l.color = Color::parse(v).unwrap_or(l.color),
                _ => {}
            }
        };
        for n in ["color", "fill", "stroke", "stroke-width", "opacity", "fill-opacity", "stroke-opacity", "fill-rule", "stroke-linecap"] {
            self.dom.attr(id, n).into_iter().for_each(|v| set(n, v));
        }
        let env = crate::css::Env::default();
        for (s, decls) in &self.rules {
            if s.matches(self.dom, id, &env) {
                decls.iter().for_each(|d| set(&d.name, &d.value));
            }
        }
        for d in self.dom.attr(id, "style").map(declarations).unwrap_or_default() {
            set(&d.name, &d.value);
        }
        l
    }

    fn element(&mut self, id: Id, m: &Matrix, from: &Look, depth: usize) {
        let dom = self.dom;
        if depth > 40 || !dom.is_element(id) || dom.attr(id, "display") == Some("none") || dom.attr(id, "style").is_some_and(|s| s.replace(' ', "").contains("display:none")) {
            return;
        }
        let tag = dom.tag(id);
        let m = &dom.attr(id, "transform").map_or(*m, |t| m.then(&transform(t)));
        let look = self.look(id, from);
        if look.opacity <= 0.0 {
            return;
        }
        // Halb durchsichtige Gruppen entstehen erst für sich und werden dann als Ganzes gemischt.
        if look.opacity < 1.0 && !dom.node(id).children.is_empty() {
            let (w, h) = (self.out.width, self.out.height);
            let below = std::mem::replace(&mut self.out, Pixmap::new(w, h));
            self.inside(id, tag, m, &Look { opacity: 1.0, ..look.clone() }, depth);
            let layer = std::mem::replace(&mut self.out, below);
            self.out.blend(&layer, 0, 0, look.opacity, &self.clip.clone());
            return;
        }
        self.inside(id, tag, m, &look, depth);
    }

    fn inside(&mut self, id: Id, tag: &str, m: &Matrix, look: &Look, depth: usize) {
        let dom = self.dom;
        let num = |n: &str| dom.attr(id, n).and_then(|v| numbers(v).first().copied()).unwrap_or(0.0);
        let shape = match tag {
            "g" | "a" | "svg" | "switch" => {
                let mut m = *m;
                if tag == "svg" {
                    m = m.then(&Matrix::shift(num("x"), num("y")));
                    let (w, h) = (num("width"), num("height"));
                    if w > 0.0 && h > 0.0 {
                        m = m.then(&self.view(id, w, h));
                    }
                }
                for &c in &dom.node(id).children {
                    self.element(c, &m, look, depth + 1);
                }
                return;
            }
            "use" => {
                let to = dom.attr(id, "href").or(dom.attr(id, "xlink:href")).and_then(|h| h.strip_prefix('#')).and_then(|h| self.ids.get(h)).copied();
                let Some(to) = to else { return };
                let mut m = m.then(&Matrix::shift(num("x"), num("y")));
                if dom.tag(to) == "symbol" {
                    let v = numbers(dom.attr(to, "viewbox").unwrap_or(""));
                    let side = |n: &str, i: usize| if num(n) > 0.0 { num(n) } else { v.get(i).copied().unwrap_or(0.0) };
                    // Ohne eigene Größe füllt das Symbol das ganze Bild.
                    let (mut w, mut h) = (side("width", 2), side("height", 3));
                    if num("width") == 0.0 {
                        if let Some(i) = m.invert() {
                            let r = i.rect(&self.out.area());
                            (w, h) = (r.w(), r.h());
                        }
                    }
                    m = m.then(&self.view(to, w, h));
                    let look = self.look(to, look);
                    for &c in &dom.node(to).children {
                        self.element(c, &m, &look, depth + 1);
                    }
                    return;
                }
                return self.element(to, &m, look, depth + 1);
            }
            "path" => path_for(dom.attr(id, "d").unwrap_or(""), m.zoom().max(1.0)),
            "rect" => {
                let r = Rect::new(num("x"), num("y"), num("width"), num("height"));
                let round = if num("rx") > 0.0 { num("rx") } else { num("ry") };
                let mut p = Path::rounded(&r, &[round.min(r.w() / 2.0).min(r.h() / 2.0); 4]);
                p.close();
                p
            }
            "circle" | "ellipse" => {
                let (rx, ry) = if tag == "circle" { (num("r"), num("r")) } else { (num("rx"), num("ry")) };
                let (cx, cy) = (num("cx"), num("cy"));
                let mut p = Path::default();
                p.lines.push((0..=48).map(|i| (i as f32 / 48.0 * std::f32::consts::TAU).sin_cos()).map(|(s, c)| (cx + rx * c, cy + ry * s)).collect());
                p
            }
            "line" => Path::of(vec![vec![(num("x1"), num("y1")), (num("x2"), num("y2"))]]),
            "polygon" | "polyline" => {
                let n = numbers(dom.attr(id, "points").unwrap_or(""));
                let mut p = Path::of(vec![n.chunks_exact(2).map(|c| (c[0], c[1])).collect()]);
                if tag == "polygon" {
                    p.close();
                }
                p
            }
            _ => return,
        };
        if shape.lines.iter().all(|l| l.len() < 2) {
            return;
        }
        if tag != "line" {
            let mask = Mask::fill(&shape.apply(m), &self.out.area(), look.even_odd);
            self.ink(&mask, &look.fill, look.opacity * look.fill_opacity, look.color, &shape, m);
        }
        if look.stroke != "none" && look.width > 0.0 {
            // Erst vergrößern, dann umranden: So bleiben auch feine Linien rund.
            let mask = Mask::fill(&shape.apply(m).stroke(look.width * m.zoom(), look.round), &self.out.area(), false);
            self.ink(&mask, &look.stroke, look.opacity * look.stroke_opacity, look.color, &shape, m);
        }
    }

    fn ink(&mut self, mask: &Mask, paint: &str, opacity: f32, current: Color, shape: &Path, m: &Matrix) {
        let fade = |c: Color| Color(c.0, c.1, c.2, (f32::from(c.3) * opacity.clamp(0.0, 1.0)).round() as u8);
        let clip = self.clip.clone();
        if let Some(r) = paint.strip_prefix("url(") {
            let (name, rest) = r.split_once(')').unwrap_or((r, ""));
            let name = name.trim_matches(|c| c == '"' || c == '\'').trim_start_matches('#');
            if let Some(&g) = self.ids.get(name) {
                if let Some((stops, place)) = self.gradient(g, shape, m, 0) {
                    let table: Vec<[u8; 4]> = (0..256).map(|i| premultiply(fade(at(&stops, i as f32 / 255.0)))).collect();
                    self.out.paint(mask, &clip, |x, y| table[(place(x as f32 + 0.5, y as f32 + 0.5).clamp(0.0, 1.0) * 255.0) as usize]);
                    return;
                }
            }
            return if !rest.trim().is_empty() { self.ink(mask, rest.trim(), opacity, current, shape, m) };
        }
        let c = match paint {
            "none" | "transparent" => return,
            "currentcolor" | "currentColor" => current,
            p => Color::parse(p).unwrap_or(Color::BLACK),
        };
        self.out.fill(mask, &clip, fade(c));
    }

    #[allow(clippy::type_complexity)]
    fn gradient(&self, id: Id, shape: &Path, m: &Matrix, depth: usize) -> Option<(Vec<(f32, Color)>, Box<dyn Fn(f32, f32) -> f32>)> {
        let dom = self.dom;
        let radial = dom.tag(id) == "radialgradient";
        if (!radial && dom.tag(id) != "lineargradient") || depth > 4 {
            return None;
        }
        let part = |v: &str| number(v).unwrap_or(0.0);
        let mut stops: Vec<(f32, Color)> = Vec::new();
        for &s in dom.node(id).children.iter().filter(|s| dom.tag(**s) == "stop") {
            let style = dom.attr(s, "style").map(declarations).unwrap_or_default();
            let get = |n: &str| style.iter().find(|d| d.name == n).map(|d| d.value.clone()).or_else(|| dom.attr(s, n).map(str::to_string));
            let c = get("stop-color").and_then(|c| Color::parse(&c)).unwrap_or(Color::BLACK);
            let o = get("stop-opacity").and_then(|o| number(&o)).unwrap_or(1.0);
            stops.push((part(dom.attr(s, "offset").unwrap_or("0")), Color(c.0, c.1, c.2, (f32::from(c.3) * o) as u8)));
        }
        let link = dom.attr(id, "href").or(dom.attr(id, "xlink:href")).and_then(|h| self.ids.get(h.trim_start_matches('#'))).copied();
        if stops.is_empty() {
            stops = self.gradient(link?, shape, m, depth + 1)?.0;
        }
        let user = dom.attr(id, "gradientunits") == Some("userSpaceOnUse");
        let mut to = *m;
        if !user {
            let b = shape.bounds();
            to = to.then(&Matrix([b.w().max(1e-3), 0.0, 0.0, b.h().max(1e-3), b.x0, b.y0]));
        }
        if let Some(t) = dom.attr(id, "gradienttransform") {
            to = to.then(&transform(t));
        }
        let inv = to.invert()?;
        let num = |n: &str, d: f32| dom.attr(id, n).map_or(d, part);
        let place: Box<dyn Fn(f32, f32) -> f32> = if radial {
            let (cx, cy, r) = (num("cx", 0.5), num("cy", 0.5), num("r", 0.5).max(1e-4));
            Box::new(move |x, y| {
                let p = inv.at(x, y);
                (p.0 - cx).hypot(p.1 - cy) / r
            })
        } else {
            let (x1, y1, x2, y2) = (num("x1", 0.0), num("y1", 0.0), num("x2", 1.0), num("y2", 0.0));
            let (dx, dy) = (x2 - x1, y2 - y1);
            let l = (dx * dx + dy * dy).max(1e-9);
            Box::new(move |x, y| {
                let p = inv.at(x, y);
                ((p.0 - x1) * dx + (p.1 - y1) * dy) / l
            })
        };
        Some((stops, place))
    }
}

/// Farbe an einer Stelle eines Verlaufs.
pub fn at(stops: &[(f32, Color)], t: f32) -> Color {
    let i = stops.iter().position(|s| s.0 > t).unwrap_or(stops.len());
    match (i.checked_sub(1).and_then(|i| stops.get(i)), stops.get(i)) {
        (Some(a), Some(b)) => a.1.mix(b.1, ((t - a.0) / (b.0 - a.0).max(1e-6)).clamp(0.0, 1.0)),
        (Some(a), None) => a.1,
        (None, Some(b)) => b.1,
        _ => Color::CLEAR,
    }
}

/// Für `rotate(1turn)` und ähnliche Angaben in SVG-Stilen.
pub fn degrees(s: &str) -> f32 {
    angle(split(s, b' ').first().copied().unwrap_or("0")).unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw(svg: &str) -> Pixmap {
        let dom = crate::html::parse(svg);
        render(&dom, dom.find("svg").unwrap(), 40, 40, Color(0, 0, 255, 255))
    }

    #[test]
    fn draws_shapes_paths_and_gradients() {
        let p = draw("<svg viewBox='0 0 20 20'><rect width=10 height=10 fill=red /><g transform='translate(10 0)'><path d='M0 0h10v10H0z' fill=currentColor /></g><circle cx=5 cy=15 r=5 /></svg>");
        let px = |p: &Pixmap, x: usize, y: usize| p.data[y * 40 + x];
        assert_eq!((px(&p, 5, 5), px(&p, 30, 5), px(&p, 10, 30), px(&p, 1, 21), px(&p, 30, 30)), ([255, 0, 0, 255], [0, 0, 255, 255], [0, 0, 0, 255], [0; 4], [0; 4]));
        let p = draw("<svg viewBox='0 0 20 20'><defs><linearGradient id=g><stop offset=0 stop-color=red /><stop offset=100% stop-color=blue /></linearGradient><symbol id=s viewBox='0 0 1 1'><path d='M0 0L1 0 1 1 0 1Z'/></symbol></defs><rect width=20 height=10 fill='url(#g)'/><use href='#s' x=0 y=10 width=10 height=10 fill=lime /></svg>");
        assert!(px(&p, 1, 5)[0] > 240 && px(&p, 38, 5)[2] > 240 && (100..150).contains(&px(&p, 20, 5)[0]));
        assert_eq!(px(&p, 10, 30), [0, 255, 0, 255]);
        // Bogen mit zusammengeschriebenen Schaltern: ein voller Kreis
        let c = path("M10 0a10 10 0 010 20 10 10 0 010-20z").bounds();
        assert!((c.x0 - 0.0).abs() < 0.1 && (c.x1 - 20.0).abs() < 0.1 && (c.y1 - 20.0).abs() < 0.1, "{c:?}");
        assert!(path("M0 0 L x 5").lines.len() == 1 && path("abc").lines.is_empty());
    }
}
