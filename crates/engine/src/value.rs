//! Einzelne CSS-Werte: Längen, Farben, Zahlen.

use crate::css::{split, words};

/// Woran sich relative Einheiten messen.
#[derive(Clone, Copy, Debug)]
pub struct Units {
    pub em: f32,
    pub rem: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Len {
    Auto,
    /// Fester Anteil in Pixeln und Anteil der Bezugsgröße (1 = 100 %).
    Of(f32, f32),
    Min(Vec<Len>),
    Max(Vec<Len>),
    /// Summe mit Faktoren, für `calc` rund um `min` und `max`
    Sum(Vec<(f32, Len)>),
    MinContent,
    MaxContent,
    FitContent,
}

impl Len {
    pub const ZERO: Len = Len::Of(0.0, 0.0);

    pub fn px(v: f32) -> Len {
        Len::Of(v, 0.0)
    }

    pub fn is_auto(&self) -> bool {
        !matches!(self, Len::Of(..) | Len::Min(_) | Len::Max(_) | Len::Sum(_))
    }

    pub fn has_percent(&self) -> bool {
        match self {
            Len::Of(_, p) => *p != 0.0,
            Len::Min(l) | Len::Max(l) => l.iter().any(Len::has_percent),
            Len::Sum(l) => l.iter().any(|x| x.1.has_percent()),
            _ => false,
        }
    }

    pub fn resolve(&self, base: f32) -> f32 {
        match self {
            Len::Of(px, pct) => px + if *pct == 0.0 { 0.0 } else { pct * base },
            Len::Min(l) => l.iter().map(|x| x.resolve(base)).fold(f32::INFINITY, f32::min),
            Len::Max(l) => l.iter().map(|x| x.resolve(base)).fold(f32::NEG_INFINITY, f32::max),
            Len::Sum(l) => l.iter().map(|x| x.0 * x.1.resolve(base)).sum(),
            _ => 0.0,
        }
    }

    /// Nichts bei `auto` oder wenn ein Prozentwert keine Bezugsgröße hat.
    pub fn get(&self, base: Option<f32>) -> Option<f32> {
        if self.is_auto() || (base.is_none() && self.has_percent()) { None } else { Some(self.resolve(base.unwrap_or(0.0))) }
    }

    pub fn parse(s: &str, u: &Units) -> Option<Len> {
        match s {
            "auto" | "none" | "normal" => return Some(Len::Auto),
            "min-content" | "-webkit-min-content" => return Some(Len::MinContent),
            "max-content" | "-webkit-max-content" | "-moz-max-content" => return Some(Len::MaxContent),
            "fit-content" | "-webkit-fit-content" | "-moz-fit-content" => return Some(Len::FitContent),
            "-webkit-fill-available" | "stretch" => return Some(Len::Of(0.0, 1.0)),
            _ => {}
        }
        match calc(s, u)? {
            Num::Len(l) => Some(l),
            Num::Plain(0.0) => Some(Len::ZERO),
            Num::Plain(_) => None,
        }
    }
}

/// Ein Zwischenergebnis in `calc`: reine Zahl oder Länge.
#[derive(Clone, Debug)]
enum Num {
    Plain(f32),
    Len(Len),
}

pub fn number(s: &str) -> Option<f32> {
    let s = s.trim();
    if let Some(p) = s.strip_suffix('%') {
        return p.parse::<f32>().ok().map(|n| n / 100.0);
    }
    if s.contains('(') {
        let u = Units { em: 16.0, rem: 16.0, width: 0.0, height: 0.0 };
        return match calc(s, &u)? {
            Num::Plain(n) => Some(n),
            Num::Len(_) => None,
        };
    }
    s.parse().ok().filter(|n: &f32| n.is_finite())
}

fn atom(s: &str, u: &Units) -> Option<Num> {
    let cut = s.char_indices().find(|(i, c)| !(c.is_ascii_digit() || *c == '.' || (*i == 0 && "+-".contains(*c)) || (matches!(c, 'e' | 'E') && s[i + 1..].starts_with(|n: char| n.is_ascii_digit() || n == '-')) || (*c == '-' && s[..*i].ends_with(['e', 'E'])))).map_or(s.len(), |c| c.0);
    let n: f32 = s[..cut].parse().ok().filter(|n: &f32| n.is_finite())?;
    let px = match s[cut..].to_ascii_lowercase().as_str() {
        "" => return Some(Num::Plain(n)),
        "%" => return Some(Num::Len(Len::Of(0.0, n / 100.0))),
        "px" => n,
        "em" => n * u.em,
        "rem" => n * u.rem,
        "vw" | "svw" | "dvw" | "lvw" | "vi" | "cqw" | "cqi" => n * u.width / 100.0,
        "vh" | "svh" | "dvh" | "lvh" | "vb" | "cqh" => n * u.height / 100.0,
        "vmin" => n * u.width.min(u.height) / 100.0,
        "vmax" => n * u.width.max(u.height) / 100.0,
        "ch" | "ex" => n * u.em * 0.5,
        "lh" => n * u.em * 1.2,
        "pt" => n * 4.0 / 3.0,
        "pc" => n * 16.0,
        "in" => n * 96.0,
        "cm" => n * 96.0 / 2.54,
        "mm" => n * 96.0 / 25.4,
        _ => return None,
    };
    Some(Num::Len(Len::Of(px, 0.0)))
}

fn calc(s: &str, u: &Units) -> Option<Num> {
    let s = s.trim();
    let Some(open) = s.find('(').filter(|_| s.ends_with(')')) else { return atom(s, u) };
    let (name, inner) = (s[..open].to_ascii_lowercase(), &s[open + 1..s.len() - 1]);
    let args = || split(inner, b',').into_iter().map(|a| sum(a, u)).collect::<Option<Vec<Num>>>();
    let pick = |v: Vec<Num>, max: bool| -> Option<Num> {
        if let Some(n) = v.iter().map(|n| if let Num::Plain(n) = n { Some(*n) } else { None }).collect::<Option<Vec<f32>>>() {
            return n.into_iter().reduce(|a, b| if max { a.max(b) } else { a.min(b) }).map(Num::Plain);
        }
        let l: Vec<Len> = v.into_iter().map(as_len).collect::<Option<_>>()?;
        let l = if max { Len::Max(l) } else { Len::Min(l) };
        Some(Num::Len(if l.has_percent() { l } else { Len::px(l.resolve(0.0)) }))
    };
    match name.as_str() {
        "calc" | "-webkit-calc" | "" => sum(inner, u),
        "min" => pick(args()?, false),
        "max" => pick(args()?, true),
        "clamp" => {
            let mut a = args()?.into_iter();
            let (lo, mid, hi) = (a.next()?, a.next()?, a.next()?);
            pick(vec![lo, pick(vec![mid, hi], false)?], true)
        }
        // Sichere Ränder gibt es am Bildschirm nicht.
        "env" => split(inner, b',').get(1).map_or(Some(Num::Len(Len::ZERO)), |d| sum(d, u)),
        _ => None,
    }
}

fn as_len(n: Num) -> Option<Len> {
    match n {
        Num::Len(l) => Some(l),
        Num::Plain(0.0) => Some(Len::ZERO),
        Num::Plain(_) => None,
    }
}

fn add(a: Num, b: Num, sign: f32) -> Option<Num> {
    match (a, b) {
        (Num::Plain(a), Num::Plain(b)) => Some(Num::Plain(a + sign * b)),
        (a, b) => Some(Num::Len(match (as_len(a)?, as_len(b)?) {
            (Len::Of(a, x), Len::Of(b, y)) => Len::Of(a + sign * b, x + sign * y),
            (a, b) => Len::Sum(vec![(1.0, a), (sign, b)]),
        })),
    }
}

fn scale(l: Len, f: f32) -> Len {
    match l {
        Len::Of(a, b) => Len::Of(a * f, b * f),
        l => Len::Sum(vec![(f, l)]),
    }
}

fn sum(s: &str, u: &Units) -> Option<Num> {
    // `+` und `-` stehen immer zwischen Leerzeichen, `*` und `/` nicht unbedingt.
    let w = words(s);
    let mut total: Option<Num> = None;
    let (mut from, mut sign) = (0, 1.0);
    for i in 0..=w.len() {
        if i == w.len() || ((w[i] == "+" || w[i] == "-") && i > from) {
            let term = product(&w[from..i].join(" "), u)?;
            total = Some(match total {
                None => term,
                Some(t) => add(t, term, sign)?,
            });
            if i < w.len() {
                sign = if w[i] == "-" { -1.0 } else { 1.0 };
            }
            from = i + 1;
        }
    }
    total
}

fn product(s: &str, u: &Units) -> Option<Num> {
    let mut total: Option<Num> = None;
    for (i, m) in split(s, b'*').into_iter().enumerate() {
        for (j, d) in split(m, b'/').into_iter().enumerate() {
            let v = calc(d, u)?;
            total = Some(match (total, v) {
                (None, v) => v,
                (Some(t), v) if j > 0 => {
                    let Num::Plain(d) = v else { return None };
                    if d == 0.0 {
                        return None;
                    }
                    match t {
                        Num::Plain(a) => Num::Plain(a / d),
                        Num::Len(l) => Num::Len(scale(l, 1.0 / d)),
                    }
                }
                (Some(Num::Plain(a)), Num::Plain(b)) => Num::Plain(a * b),
                (Some(Num::Len(l)), Num::Plain(f)) | (Some(Num::Plain(f)), Num::Len(l)) => Num::Len(scale(l, f)),
                _ => return None,
            });
        }
        debug_assert!(i < 1000);
    }
    total
}

/// Winkel in Grad.
pub fn angle(s: &str) -> Option<f32> {
    let s = s.trim();
    for (unit, f) in [("deg", 1.0), ("grad", 0.9), ("rad", 57.295_78), ("turn", 360.0)] {
        if let Some(n) = s.strip_suffix(unit) {
            return n.trim().parse::<f32>().ok().map(|n| n * f);
        }
    }
    (s == "0").then_some(0.0)
}

/// Sekunden.
pub fn time(s: &str) -> Option<f32> {
    let s = s.trim();
    s.strip_suffix("ms").and_then(|n| n.parse::<f32>().ok()).map(|n| n / 1000.0).or_else(|| s.strip_suffix('s').and_then(|n| n.parse().ok()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[derive(Hash)]
pub struct Color(pub u8, pub u8, pub u8, pub u8);

impl Color {
    pub const BLACK: Color = Color(0, 0, 0, 255);
    pub const WHITE: Color = Color(255, 255, 255, 255);
    pub const CLEAR: Color = Color(0, 0, 0, 0);

    /// `None` auch bei `currentcolor`; das löst der Aufrufer auf.
    pub fn parse(s: &str) -> Option<Color> {
        let s = s.trim().to_ascii_lowercase();
        if let Some(h) = s.strip_prefix('#') {
            let d: Vec<u8> = h.chars().map(|c| c.to_digit(16).map(|d| d as u8)).collect::<Option<_>>()?;
            return match d.len() {
                3 | 4 => Some(Color(d[0] * 17, d[1] * 17, d[2] * 17, d.get(3).map_or(255, |a| a * 17))),
                6 | 8 => Some(Color(d[0] * 16 + d[1], d[2] * 16 + d[3], d[4] * 16 + d[5], if d.len() == 8 { d[6] * 16 + d[7] } else { 255 })),
                _ => None,
            };
        }
        let Some(open) = s.find('(') else { return name(&s) };
        let inner = s[open + 1..].strip_suffix(')')?;
        if s.starts_with("color-mix") {
            let a = split(inner, b',');
            let part = |s: &str| {
                let w = words(s);
                let p = w.iter().find_map(|w| w.strip_suffix('%').and_then(|n| n.parse::<f32>().ok()));
                w.iter().find_map(|w| Color::parse(w)).map(|c| (c, p))
            };
            let ((c, p), (d, q)) = (part(a.get(1)?)?, part(a.get(2)?)?);
            let p = p.or(q.map(|q| 100.0 - q)).unwrap_or(50.0) / 100.0;
            return Some(d.mix(c, p));
        }
        let norm = inner.replace([',', '/'], " ");
        let v = words(&norm);
        if v.len() < 3 {
            return None;
        }
        // Prozentwerte beziehen sich je nach Farbraum auf einen anderen Höchstwert.
        let n = |i: usize, full: f32| -> Option<f32> {
            match v[i] {
                "none" => Some(0.0),
                x if x.ends_with('%') => number(x).map(|p| p * full),
                x => number(x),
            }
        };
        let hue = |i: usize| angle(v[i]).or_else(|| number(v[i]));
        let alpha = if v.len() > 3 { n(3, 1.0)?.clamp(0.0, 1.0) } else { 1.0 };
        let make = |c: [f32; 3]| Color(byte(c[0]), byte(c[1]), byte(c[2]), byte(alpha));
        match &s[..open] {
            "rgb" | "rgba" => Some(make([n(0, 255.0)? / 255.0, n(1, 255.0)? / 255.0, n(2, 255.0)? / 255.0])),
            "hsl" | "hsla" => {
                let (h, sat, l) = (hue(0)?.rem_euclid(360.0), n(1, 1.0)?, n(2, 1.0)?);
                let (sat, l) = (if v[1].ends_with('%') { sat } else { sat / 100.0 }, if v[2].ends_with('%') { l } else { l / 100.0 });
                let f = |k: f32| {
                    let k = (k + h / 30.0) % 12.0;
                    l - sat * l.min(1.0 - l) * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
                };
                Some(make([f(0.0), f(8.0), f(4.0)]))
            }
            "oklab" | "oklch" => {
                let l = n(0, 1.0)?;
                let (a, b) = if s.starts_with("oklch") {
                    let (c, h) = (n(1, 0.4)?, hue(2)?.to_radians());
                    (c * h.cos(), c * h.sin())
                } else {
                    (n(1, 0.4)?, n(2, 0.4)?)
                };
                let (x, y, z) = (l + 0.396_337_78 * a + 0.215_803_76 * b, l - 0.105_561_346 * a - 0.063_854_17 * b, l - 0.089_484_18 * a - 1.291_485_5 * b);
                let (x, y, z) = (x * x * x, y * y * y, z * z * z);
                let g = |v: f32| if v <= 0.003_130_8 { 12.92 * v } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
                Some(make([
                    g(4.076_741_7 * x - 3.307_711_6 * y + 0.230_969_94 * z),
                    g(-1.268_438 * x + 2.609_757_4 * y - 0.341_319_38 * z),
                    g(-0.004_196_086_3 * x - 0.703_418_6 * y + 1.707_614_7 * z),
                ]))
            }
            _ => None,
        }
    }

    /// Mischt `p` (0 bis 1) von `other` hinein.
    pub fn mix(self, other: Color, p: f32) -> Color {
        let f = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * p).round().clamp(0.0, 255.0) as u8;
        // Durchsichtiges bringt seine Farbe nicht mit ein.
        let (a, b) = match (self.3, other.3) {
            (0, _) => (Color(other.0, other.1, other.2, 0), other),
            (_, 0) => (self, Color(self.0, self.1, self.2, 0)),
            _ => (self, other),
        };
        Color(f(a.0, b.0), f(a.1, b.1), f(a.2, b.2), f(a.3, b.3))
    }
}

fn byte(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn name(s: &str) -> Option<Color> {
    const NAMES: &str = "aliceblue f0f8ff antiquewhite faebd7 aqua 00ffff aquamarine 7fffd4 azure f0ffff beige f5f5dc bisque ffe4c4 black 000000 blanchedalmond ffebcd blue 0000ff blueviolet 8a2be2 brown a52a2a burlywood deb887 cadetblue 5f9ea0 chartreuse 7fff00 chocolate d2691e coral ff7f50 cornflowerblue 6495ed cornsilk fff8dc crimson dc143c cyan 00ffff darkblue 00008b darkcyan 008b8b darkgoldenrod b8860b darkgray a9a9a9 darkgreen 006400 darkgrey a9a9a9 darkkhaki bdb76b darkmagenta 8b008b darkolivegreen 556b2f darkorange ff8c00 darkorchid 9932cc darkred 8b0000 darksalmon e9967a darkseagreen 8fbc8f darkslateblue 483d8b darkslategray 2f4f4f darkslategrey 2f4f4f darkturquoise 00ced1 darkviolet 9400d3 deeppink ff1493 deepskyblue 00bfff dimgray 696969 dimgrey 696969 dodgerblue 1e90ff firebrick b22222 floralwhite fffaf0 forestgreen 228b22 fuchsia ff00ff gainsboro dcdcdc ghostwhite f8f8ff gold ffd700 goldenrod daa520 gray 808080 green 008000 greenyellow adff2f grey 808080 honeydew f0fff0 hotpink ff69b4 indianred cd5c5c indigo 4b0082 ivory fffff0 khaki f0e68c lavender e6e6fa lavenderblush fff0f5 lawngreen 7cfc00 lemonchiffon fffacd lightblue add8e6 lightcoral f08080 lightcyan e0ffff lightgoldenrodyellow fafad2 lightgray d3d3d3 lightgreen 90ee90 lightgrey d3d3d3 lightpink ffb6c1 lightsalmon ffa07a lightseagreen 20b2aa lightskyblue 87cefa lightslategray 778899 lightslategrey 778899 lightsteelblue b0c4de lightyellow ffffe0 lime 00ff00 limegreen 32cd32 linen faf0e6 magenta ff00ff maroon 800000 mediumaquamarine 66cdaa mediumblue 0000cd mediumorchid ba55d3 mediumpurple 9370db mediumseagreen 3cb371 mediumslateblue 7b68ee mediumspringgreen 00fa9a mediumturquoise 48d1cc mediumvioletred c71585 midnightblue 191970 mintcream f5fffa mistyrose ffe4e1 moccasin ffe4b5 navajowhite ffdead navy 000080 oldlace fdf5e6 olive 808000 olivedrab 6b8e23 orange ffa500 orangered ff4500 orchid da70d6 palegoldenrod eee8aa palegreen 98fb98 paleturquoise afeeee palevioletred db7093 papayawhip ffefd5 peachpuff ffdab9 peru cd853f pink ffc0cb plum dda0dd powderblue b0e0e6 purple 800080 rebeccapurple 663399 red ff0000 rosybrown bc8f8f royalblue 4169e1 saddlebrown 8b4513 salmon fa8072 sandybrown f4a460 seagreen 2e8b57 seashell fff5ee sienna a0522d silver c0c0c0 skyblue 87ceeb slateblue 6a5acd slategray 708090 slategrey 708090 snow fffafa springgreen 00ff7f steelblue 4682b4 tan d2b48c teal 008080 thistle d8bfd8 tomato ff6347 turquoise 40e0d0 violet ee82ee wheat f5deb3 white ffffff whitesmoke f5f5f5 yellow ffff00 yellowgreen 9acd32 canvas ffffff canvastext 000000 linktext 0000ee buttonface efefef buttontext 000000 field ffffff fieldtext 000000 graytext 808080 highlight 3367d1 highlighttext ffffff";
    if s == "transparent" {
        return Some(Color::CLEAR);
    }
    let mut it = NAMES.split(' ');
    while let (Some(n), Some(hex)) = (it.next(), it.next()) {
        if n == s {
            return Color::parse(&format!("#{hex}"));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_with_units_and_calc() {
        let u = Units { em: 20.0, rem: 16.0, width: 1000.0, height: 500.0 };
        for (s, want) in [
            ("12px", 12.0), ("1.5em", 30.0), ("-.5rem", -8.0), ("50%", 100.0), ("10vw", 100.0), ("0", 0.0), ("1e1px", 10.0), ("calc(100% - 2 * 10px)", 180.0),
            ("calc((100% + 20px)/2)", 110.0), ("min(50%, 300px)", 100.0), ("clamp(10px, 5vw, 40px)", 40.0), ("calc(1px - -2px)", 3.0), ("calc(min(50%, 80px) + 1em)", 100.0),
            ("max(1rem, 2em)", 40.0), ("calc(-1 * 5px)", -5.0), ("env(safe-area-inset-top, 4px)", 4.0),
        ] {
            assert_eq!(Len::parse(s, &u).map(|l| l.resolve(200.0)), Some(want), "{s}");
        }
        assert!(["5", "x", "12parsec", "calc(1px * 1px)", "", "calc(1px +)"].iter().all(|s| Len::parse(s, &u).is_none()));
        assert_eq!(Len::parse("50%", &u).unwrap().get(None), None);
    }

    #[test]
    fn colors_in_every_notation() {
        for (s, want) in [
            ("#fff", Color::WHITE), ("#11223344", Color(17, 34, 51, 68)), ("Red", Color(255, 0, 0, 255)), ("rgb(1, 2, 3)", Color(1, 2, 3, 255)), ("rgb(100% 0% 0% / 50%)", Color(255, 0, 0, 128)),
            ("rgba(0,0,0,.5)", Color(0, 0, 0, 128)), ("hsl(120, 100%, 50%)", Color(0, 255, 0, 255)), ("hsl(210deg 50% 40% / .25)", Color(51, 102, 153, 64)), ("transparent", Color::CLEAR),
            ("oklch(1 0 0)", Color::WHITE), ("oklch(62.8% 0.2577 29.23)", Color(255, 0, 0, 255)), ("color-mix(in srgb, red 25%, blue)", Color(64, 0, 191, 255)),
        ] {
            assert_eq!(Color::parse(s), Some(want), "{s}");
        }
        assert!(["#12", "currentcolor", "rgb(1,2)", "blau", "#äöü"].iter().all(|s| Color::parse(s).is_none()));
    }
}
