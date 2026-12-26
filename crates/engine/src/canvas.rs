//! Zeichenfläche `<canvas>` (2D). Die Seite sammelt Pfade in Bildpunkten der Fläche, gezeichnet wird hier.

use crate::dom::Id;
use crate::font::{outline, Fonts};
use crate::js::{Res, Val, Vm};
use crate::page::Picture;
use crate::raster::{premultiply, Clip, Mask, Matrix, Path, Pixmap, Rect};
use crate::svg;
use crate::value::Color;
use std::rc::Rc;

const MAX: usize = 40_000_000;

fn name(id: Id) -> String {
    format!("canvas:{id}")
}

fn nums(vm: &mut Vm, v: &Val) -> Res<Vec<f32>> {
    vm.elems(v)?.iter().map(|n| vm.to_num(n).map(|n| n as f32)).collect()
}

/// Befehle hintereinander: 0 x y = hin, 1 x y = Linie, 2 mit sechs Zahlen = Kurve, 3 = schließen
fn path(n: &[f32]) -> (Path, Vec<bool>) {
    let (mut p, mut closed) = (Path::default(), Vec::new());
    let mut i = 0;
    while i < n.len() {
        let at = |k: usize| n.get(i + k).copied().filter(|v| v.is_finite()).unwrap_or(0.0).clamp(-1e6, 1e6);
        i += match n[i] as i32 {
            0 => { p.move_to(at(1), at(2)); 3 }
            1 => { p.line_to(at(1), at(2)); 3 }
            2 => { p.cubic_to(at(1), at(2), at(3), at(4), at(5), at(6)); 7 }
            _ => {
                closed.resize(p.lines.len(), false);
                if let Some(c) = closed.last_mut() { *c = true; }
                p.close();
                1
            }
        };
    }
    closed.resize(p.lines.len(), false);
    (p, closed)
}

/// Zerlegt Linien in Striche und Lücken.
fn dashed(p: &Path, dash: &[f32], shift: f32) -> Path {
    let all: f32 = dash.iter().sum();
    if dash.is_empty() || all <= 0.01 {
        return p.clone();
    }
    let mut out = Vec::new();
    for l in &p.lines {
        let (mut i, mut left) = (0, shift.rem_euclid(all * 2.0));
        while left >= dash[i % dash.len()] {
            left -= dash[i % dash.len()];
            i += 1;
        }
        let mut rest = dash[i % dash.len()] - left;
        let mut now = vec![l[0]];
        for w in l.windows(2) {
            let ((mut a, b), mut len) = ((w[0], w[1]), (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1));
            while len > rest && out.len() < 20_000 {
                let t = rest / len;
                a = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
                now.push(a);
                if i % 2 == 0 { out.push(std::mem::take(&mut now)); }
                now = vec![a];
                len -= rest;
                i += 1;
                rest = dash[i % dash.len()].max(0.01);
            }
            rest -= len;
            now.push(b);
        }
        if i % 2 == 0 && now.len() > 1 { out.push(now); }
    }
    Path::of(out)
}

type Shade = Box<dyn Fn(f32, f32) -> [u8; 4]>;

struct State {
    alpha: f32,
    op: String,
    width: f32,
    round: bool,
    m: Matrix,
    even: bool,
    clip: Clip,
    shadow: Option<(Color, f32, f32, f32)>,
    dash: (Vec<f32>, f32),
}

fn state(vm: &mut Vm, v: &Val, area: &Rect) -> Res<State> {
    let l = vm.elems(v)?;
    let mut n = [0f32; 14];
    for (i, v) in l.iter().take(14).enumerate() {
        n[i] = vm.to_num(v)? as f32;
    }
    let at = |i: usize| l.get(i).cloned().unwrap_or(Val::Undef);
    let mut masks = Vec::new();
    for c in vm.elems(&at(14))? {
        let c = nums(vm, &c)?;
        if let Some((even, c)) = c.split_first() {
            masks.push(Rc::new(Mask::fill(&path(c).0, area, *even > 0.0)));
        }
    }
    let (op, shade, dash) = (vm.string(&at(15))?, vm.string(&at(16))?, nums(vm, &at(17))?);
    let shadow = Color::parse(&shade).filter(|c| c.3 > 0 && (n[10] > 0.0 || n[11] != 0.0 || n[12] != 0.0)).map(|c| (c, n[10], n[11], n[12]));
    Ok(State { alpha: n[0], op, width: n[1], round: n[2] > 0.0, m: Matrix([n[3], n[4], n[5], n[6], n[7], n[8]]), even: n[9] > 0.0, clip: Clip { rect: *area, masks }, shadow, dash: (dash, n[13]) })
}

fn fade(p: [u8; 4], a: f32) -> [u8; 4] {
    if a >= 1.0 { p } else { p.map(|v| (f32::from(v) * a + 0.5) as u8) }
}

/// Farbe, Verlauf oder Muster
fn shade(vm: &mut Vm, v: &Val, s: &State) -> Res<Shade> {
    let none: Shade = Box::new(|_, _| [0; 4]);
    if v.obj().is_none() {
        let c = vm.string(v)?;
        let p = fade(premultiply(Color::parse(c.trim()).unwrap_or(Color(0, 0, 0, 255))), s.alpha);
        return Ok(Box::new(move |_, _| p));
    }
    let l = vm.elems(v)?;
    let (Some(kind), Some(inv)) = (l.first().cloned(), s.m.invert()) else { return Ok(none) };
    let kind = vm.string(&kind)?;
    if kind == "bild" {
        let Some(img) = source(vm, &l[1]) else { return Ok(none) };
        let how = vm.string(&l[2])?;
        let (rx, ry, a) = (how != "repeat-y" && how != "no-repeat", how != "repeat-x" && how != "no-repeat", s.alpha);
        return Ok(Box::new(move |x, y| {
            let (x, y) = inv.at(x, y);
            let (w, h) = (img.width as f32, img.height as f32);
            let (x, y) = (if rx { x.rem_euclid(w) } else { x }, if ry { y.rem_euclid(h) } else { y });
            if x < 0.0 || y < 0.0 || x >= w || y >= h { [0; 4] } else { fade(img.sample(x, y), a) }
        }));
    }
    let g = nums(vm, &l[1])?;
    let mut stops = Vec::new();
    for s in vm.elems(&l[2])? {
        let s = vm.elems(&s)?;
        let (at, c) = (vm.to_num(&s[0])? as f32, vm.string(&s[1])?);
        stops.push((at, Color::parse(c.trim()).unwrap_or(Color::CLEAR)));
    }
    if stops.is_empty() || g.len() < 6 {
        return Ok(none);
    }
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    let table: Vec<[u8; 4]> = (0..512).map(|i| fade(premultiply(svg::at(&stops, i as f32 / 511.0)), s.alpha)).collect();
    let pick = move |t: f32| table[(t.clamp(0.0, 1.0) * 511.0) as usize];
    Ok(match kind.as_str() {
        "linie" => {
            let (dx, dy) = (g[2] - g[0], g[3] - g[1]);
            let len = dx * dx + dy * dy;
            if len == 0.0 { return Ok(none); }
            Box::new(move |x, y| {
                let (x, y) = inv.at(x, y);
                pick(((x - g[0]) * dx + (y - g[1]) * dy) / len)
            })
        }
        "kegel" => Box::new(move |x, y| {
            let (x, y) = inv.at(x, y);
            pick(((y - g[1]).atan2(x - g[0]) - g[2]).rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU)
        }),
        _ => Box::new(move |x, y| {
            // Größtes t, dessen Kreis zwischen den beiden den Punkt berührt
            let (x, y) = inv.at(x, y);
            let (cx, cy, cr) = (g[3] - g[0], g[4] - g[1], g[5] - g[2]);
            let (px, py) = (x - g[0], y - g[1]);
            let (a, b, c) = (cx * cx + cy * cy - cr * cr, px * cx + py * cy + g[2] * cr, px * px + py * py - g[2] * g[2]);
            let t = if a.abs() < 1e-6 {
                if b == 0.0 { return [0; 4]; }
                c / (2.0 * b)
            } else {
                let d = b * b - a * c;
                if d < 0.0 { return [0; 4]; }
                let d = d.sqrt();
                let (u, v) = ((b + d) / a, (b - d) / a);
                let (u, v) = (u.max(v), u.min(v));
                if g[2] + u * cr >= 0.0 { u } else { v }
            };
            if g[2] + t * cr < 0.0 { [0; 4] } else { pick(t) }
        }),
    })
}

/// Bild eines `<img>` oder einer anderen Fläche
fn source(vm: &Vm, v: &Val) -> Option<Rc<Pixmap>> {
    let id = crate::web::node(vm, v)?;
    let p = if vm.page.dom.tag(id) == "canvas" { vm.page.images.get(&name(id)) } else { vm.page.dom.picture(id).and_then(|u| vm.page.images.get(u)) };
    p?.as_ref().map(|p| p.pixels.clone())
}

fn layer(out: &mut Pixmap, mask: &Mask, s: &State, paint: &dyn Fn(f32, f32) -> [u8; 4]) {
    if s.op == "source-over" {
        return out.paint(mask, &s.clip, |x, y| paint(x as f32 + 0.5, y as f32 + 0.5));
    }
    // Anteile von Neuem und Altem je nach Deckkraft des anderen
    let part = |a: f32, b: f32| match s.op.as_str() {
        "source-in" => (b, 0.0),
        "source-out" => (1.0 - b, 0.0),
        "source-atop" => (b, 1.0 - a),
        "destination-over" => (1.0 - b, 1.0),
        "destination-in" => (0.0, a),
        "destination-out" => (0.0, 1.0 - a),
        "destination-atop" => (1.0 - b, a),
        "lighter" => (1.0, 1.0),
        "copy" => (1.0, 0.0),
        "xor" => (1.0 - b, 1.0 - a),
        _ => (1.0, 1.0 - a),
    };
    // Diese Arten verändern auch, was außerhalb der Form liegt.
    let wide = matches!(s.op.as_str(), "copy" | "source-in" | "source-out" | "destination-in" | "destination-atop");
    let (w, h) = (out.width as i32, out.height as i32);
    let (x0, y0, x1, y1) = if wide { (0, 0, w, h) } else { (mask.x.max(0), mask.y.max(0), (mask.x + mask.width as i32).min(w), (mask.y + mask.height as i32).min(h)) };
    for y in y0..y1 {
        for x in x0..x1 {
            let c = s.clip.masks.iter().fold(1.0, |c, m| c * f32::from(m.at(x, y)) / 255.0);
            if c == 0.0 { continue; }
            let k = f32::from(mask.at(x, y)) / 255.0;
            let new = if k > 0.0 { paint(x as f32 + 0.5, y as f32 + 0.5).map(|v| f32::from(v) * k) } else { [0.0; 4] };
            let d = &mut out.data[(y * w + x) as usize];
            let old = d.map(f32::from);
            let (a, b) = part(new[3] / 255.0, old[3] / 255.0);
            *d = std::array::from_fn(|i| (old[i] * (1.0 - c) + (new[i] * a + old[i] * b).min(255.0) * c + 0.5) as u8);
        }
    }
}

fn shape(out: &mut Pixmap, p: &Path, s: &State, paint: &dyn Fn(f32, f32) -> [u8; 4]) {
    if let Some((c, blur, x, y)) = s.shadow {
        let far = s.clip.rect.grow(blur * 2.0 + x.abs().max(y.abs()));
        let mut m = Mask::fill(&p.apply(&Matrix::shift(x, y)), &far, s.even);
        if blur > 0.0 { m = m.blur(blur / 2.0); }
        let c = fade(premultiply(c), s.alpha);
        layer(out, &m, s, &|_, _| c);
    }
    layer(out, &Mask::fill(p, &s.clip.rect, s.even), s, paint);
}

/// Schreibt PNG ohne Verdichtung; klein genug für alles, was Seiten damit tun.
pub fn png(p: &Pixmap) -> Vec<u8> {
    let table: Vec<u32> = (0..256u32).map(|n| (0..8).fold(n, |c, _| if c & 1 == 1 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 })).collect();
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8], body: &[u8]| {
        out.extend((body.len() as u32).to_be_bytes());
        let crc = kind.iter().chain(body).fold(!0u32, |c, b| table[((c ^ u32::from(*b)) & 255) as usize] ^ (c >> 8));
        out.extend(kind);
        out.extend(body);
        out.extend((!crc).to_be_bytes());
    };
    let head = [&(p.width as u32).to_be_bytes()[..], &(p.height as u32).to_be_bytes(), &[8, 6, 0, 0, 0]].concat();
    chunk(b"IHDR", &head);
    let raw: Vec<u8> = p.data.chunks(p.width.max(1)).flat_map(|r| std::iter::once(0).chain(r.iter().flat_map(|p| plain(*p)))).collect();
    let mut z = vec![0x78, 1];
    let n = raw.chunks(65535).count();
    for (i, c) in raw.chunks(65535).enumerate() {
        z.push(u8::from(i + 1 == n));
        z.extend((c.len() as u16).to_le_bytes());
        z.extend((!(c.len() as u16)).to_le_bytes());
        z.extend(c);
    }
    let (a, b) = raw.iter().fold((1u32, 0u32), |(a, b), v| { let a = (a + u32::from(*v)) % 65521; (a, (b + a) % 65521) });
    z.extend((b << 16 | a).to_be_bytes());
    chunk(b"IDAT", &z);
    chunk(b"IEND", b"");
    out
}

/// Farbe ohne eingerechnete Deckkraft
fn plain(p: [u8; 4]) -> [u8; 4] {
    let a = u32::from(p[3]);
    if a == 0 || a == 255 { return if a == 0 { [0; 4] } else { p }; }
    let f = |v: u8| ((u32::from(v) * 255 + a / 2) / a).min(255) as u8;
    [f(p[0]), f(p[1]), f(p[2]), p[3]]
}

struct Text {
    path: Path,
    wide: f32,
    /// Höhe über und unter der Grundlinie laut Schrift und laut Umriss
    edge: [f32; 4],
}

/// Text ab der Grundlinie bei 0; `font` ist Größe, Stärke, schräg
fn text(fonts: &Fonts, t: &str, font: &[f32], families: &str) -> Text {
    let list: Vec<String> = families.split(',').map(|f| f.trim().trim_matches(['"', '\'']).to_lowercase()).filter(|f| !f.is_empty()).collect();
    let size = font[0].clamp(0.0, 2000.0);
    let picks = fonts.pick(&list, font[1] as u16, font[2] > 0.0);
    let (glyphs, wide) = fonts.shape(t, &picks, size, 0.0, 0.0);
    let path = glyphs.iter().fold(Path::default(), |p, g| p.and(outline(g, size).apply(&Matrix::shift(g.x, 0.0))));
    let b = if path.lines.is_empty() { Rect::default() } else { path.bounds() };
    let (a, d) = picks.first().map_or((0.9, 0.2), |p| (p.font.ascent, p.font.descent));
    Text { path, wide, edge: [a * size, d * size, -b.y0, b.y1] }
}

fn ready(vm: &mut Vm, id: Id) -> Rc<Pixmap> {
    let size = |vm: &Vm, n: &str, d: usize| vm.page.dom.attr(id, n).and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(d);
    let (w, h) = (size(vm, "width", 300), size(vm, "height", 150));
    let (w, h) = if w.saturating_mul(h) > MAX { (0, 0) } else { (w, h) };
    // Herausnehmen, damit beim Ändern keine Kopie entsteht
    match vm.page.images.remove(&name(id)).flatten().map(|p| p.pixels) {
        Some(p) if (p.width, p.height) == (w, h) => p,
        _ => Rc::new(Pixmap::new(w, h)),
    }
}

/// `paint(Fläche, Art, Daten, Farbe, Zustand, Quelle)`
pub fn call(vm: &mut Vm, a: &[Val]) -> Res {
    let at = |i: usize| a.get(i).cloned().unwrap_or(Val::Undef);
    let kind = vm.string(&at(1))?;
    if kind == "messen" {
        let (t, font, fam) = (vm.string(&at(2))?, nums(vm, &at(3))?, vm.string(&at(4))?);
        let fonts = vm.web.fonts.clone();
        let t = text(&fonts, &t, &font, &fam);
        let l = [t.wide, t.edge[0], t.edge[1], t.edge[2], t.edge[3]].iter().map(|v| Val::Num(f64::from(*v))).collect();
        return Ok(vm.array(l));
    }
    let Some(id) = crate::web::node(vm, &at(0)) else { return Ok(Val::Undef) };
    // Eine Fläche kann auch auf sich selbst gezeichnet werden.
    let from = source(vm, &at(5));
    let mut held = ready(vm, id);
    let done = work(vm, &kind, &at, &mut held, from);
    let size = (held.width as f32, held.height as f32);
    vm.page.images.insert(name(id), Some(Picture { pixels: held, size }));
    if !matches!(kind.as_str(), "lesen" | "png") {
        vm.page.renewed.insert(name(id));
        vm.page.touched = true;
    }
    done
}

fn work(vm: &mut Vm, kind: &str, at: &dyn Fn(usize) -> Val, held: &mut Rc<Pixmap>, from: Option<Rc<Pixmap>>) -> Res {
    let area = held.area();
    match kind {
        "neu" => *held = Rc::new(Pixmap::new(held.width, held.height)),
        "png" => return Ok(crate::web::buffer(vm, png(held))),
        "lesen" => {
            let n = nums(vm, &at(2))?;
            let (x, y, w, h) = (n[0] as i64, n[1] as i64, n[2] as usize, n[3] as usize);
            if w.saturating_mul(h) > MAX {
                return vm.type_error("Out of memory at ImageData creation");
            }
            let mut out = Vec::with_capacity(w * h * 4);
            for r in y..y + h as i64 {
                for c in x..x + w as i64 {
                    let inside = r >= 0 && c >= 0 && r < held.height as i64 && c < held.width as i64;
                    out.extend(if inside { plain(held.data[r as usize * held.width + c as usize]) } else { [0; 4] });
                }
            }
            return Ok(crate::web::buffer(vm, out));
        }
        "legen" => {
            let n: Vec<i64> = nums(vm, &at(2))?.iter().map(|v| *v as i64).collect();
            let Some(d) = crate::web::bytes(vm, &at(3)) else { return Ok(Val::Undef) };
            let out = Rc::make_mut(held);
            // Lage, Breite der Daten und der Ausschnitt daraus
            for r in n[4].max(0)..n[4] + n[6] {
                for c in n[3].max(0)..(n[3] + n[5]).min(n[2]) {
                    let (x, y, i) = (n[0] + c, n[1] + r, ((r * n[2] + c) * 4) as usize);
                    if let (Some(p), true) = (d.get(i..i + 4), x >= 0 && y >= 0 && x < out.width as i64 && y < out.height as i64) {
                        out.data[y as usize * out.width + x as usize] = premultiply(Color(p[0], p[1], p[2], p[3]));
                    }
                }
            }
        }
        _ => {
            let s = state(vm, &at(4), &area)?;
            match kind {
                "leeren" => {
                    let p = path(&nums(vm, &at(2))?).0;
                    let s = State { op: "destination-out".into(), alpha: 1.0, shadow: None, ..s };
                    shape(Rc::make_mut(held), &p, &s, &|_, _| [255; 4]);
                }
                "bild" => {
                    let (n, Some(img)) = (nums(vm, &at(2))?, from) else { return Ok(Val::Undef) };
                    let [sx, sy, sw, sh, dx, dy, dw, dh] = n[..] else { return Ok(Val::Undef) };
                    let (Some(inv), true) = (s.m.invert(), dw != 0.0 && dh != 0.0 && sw != 0.0 && sh != 0.0) else { return Ok(Val::Undef) };
                    // Vorab verkleinern, damit nichts flimmert
                    let k = ((dw / sw).abs().max((dh / sh).abs()) * s.m.zoom()).min(1.0);
                    let img = if k < 0.75 { Rc::new(img.shrink(((img.width as f32 * k) as usize).max(1), ((img.height as f32 * k) as usize).max(1))) } else { img };
                    let k = if k < 0.75 { k } else { 1.0 };
                    let p = Path::of(vec![vec![(dx, dy), (dx + dw, dy), (dx + dw, dy + dh), (dx, dy + dh)]]).apply(&s.m);
                    let alpha = s.alpha;
                    shape(Rc::make_mut(held), &p, &s, &|x, y| {
                        let (x, y) = inv.at(x, y);
                        fade(img.sample((sx + (x - dx) / dw * sw) * k, (sy + (y - dy) / dh * sh) * k), alpha)
                    });
                }
                _ => {
                    let paint = shade(vm, &at(3), &s)?;
                    let line = kind == "linie" || kind == "umriss";
                    let mut p = if matches!(kind, "text" | "umriss") {
                        let l = vm.elems(&at(2))?;
                        let (t, font, fam) = (vm.string(&l[0])?, nums(vm, &l[1])?, vm.string(&l[2])?);
                        let place = nums(vm, &l[3])?;
                        let fonts = vm.web.fonts.clone();
                        let t = text(&fonts, &t, &font, &fam);
                        let squeeze = if place[4] > 0.0 && t.wide > place[4] { place[4] / t.wide } else { 1.0 };
                        let x = place[0] - t.wide * squeeze * place[2];
                        let y = place[1] + match place[3] as i32 { 1 => t.edge[0], 2 => (t.edge[0] - t.edge[1]) / 2.0, 3 => -t.edge[1], _ => 0.0 };
                        let p = t.path.apply(&Matrix([squeeze, 0.0, 0.0, 1.0, x, y]));
                        if line { p } else { p.apply(&s.m) }
                    } else {
                        let (mut p, closed) = path(&nums(vm, &at(2))?);
                        if line {
                            for (l, _) in p.lines.iter_mut().zip(closed).filter(|l| l.1) {
                                if l.first() != l.last() { l.push(l[0]); }
                            }
                            match s.m.invert() { Some(i) => p.apply(&i), None => return Ok(Val::Undef) }
                        } else {
                            p
                        }
                    };
                    if line {
                        p = dashed(&p, &s.dash.0, s.dash.1).stroke(s.width, s.round).apply(&s.m);
                    }
                    let s = State { even: s.even && !line, ..s };
                    shape(Rc::make_mut(held), &p, &s, &*paint);
                }
            }
        }
    }
    Ok(Val::Undef)
}
