//! Rechnet aus Regeln die fertigen Werte jedes Elements.

use crate::css::{self, media, split, unquote, words, Decl, Env, Key, Rule, Sheet, Sieve, Spread};
use crate::dom::{Dom, Id};
use crate::value::{angle, number, Color, Len, Units};
use crate::motion::Timing;
use std::cell::OnceCell;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::rc::Rc;

/// Eigenschaften, die Oxide auswertet (auch für `@supports`).
pub const KNOWN: &[&str] = &[
    "display", "position", "top", "right", "bottom", "left", "inset", "float", "clear", "width", "height", "min-width", "min-height", "max-width", "max-height", "margin", "padding", "border",
    "color-scheme", "scrollbar-width", "clip-path", "clip", "border-radius", "box-sizing", "overflow", "overflow-x", "overflow-y", "color", "background", "background-color", "background-image", "background-size", "font", "font-size", "font-weight",
    "font-family", "line-height", "text-align", "text-decoration", "text-transform", "letter-spacing", "white-space", "text-overflow", "vertical-align", "opacity", "visibility", "z-index",
    "transform", "box-shadow", "text-shadow", "flex", "flex-direction", "flex-wrap", "order", "align-items", "align-self", "align-content", "justify-content", "gap", "row-gap", "column-gap", "grid",
    "grid-template-columns", "grid-template-rows", "grid-template-areas", "grid-area", "grid-column", "grid-row", "object-fit", "aspect-ratio", "-webkit-line-clamp", "outline", "transition", "animation", "translate", "rotate", "scale", "mask", "mask-image", "mask-size", "mask-position", "mask-repeat", "pointer-events", "cursor", "object-position", "word-break", "overflow-wrap", "font-style", "list-style", "content", "flex-grow", "flex-shrink", "flex-basis", "justify-items", "justify-self", "place-items", "place-content", "background-position", "background-repeat", "background-clip", "transform-origin", "margin-top", "margin-bottom", "margin-left", "margin-right", "padding-top", "padding-bottom", "padding-left", "padding-right", "margin-inline", "margin-block", "padding-inline", "padding-block", "inset-inline", "inset-block",
];

/// Form eines Ausschnitts
#[derive(Clone, Debug, PartialEq)]
pub enum Cut {
    /// Abstände von oben, rechts, unten, links und Eckenradien
    Inset([Len; 4], [Len; 4]),
    /// Radien (fehlend: bis zur nächsten Seite) und Mitte
    Ellipse(bool, Option<(Len, Len)>, (Len, Len)),
    Polygon(bool, Vec<(Len, Len)>),
    Path(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Display {
    None,
    Contents,
    Block,
    Inline,
    InlineBlock,
    ListItem,
    Flex,
    InlineFlex,
    Grid,
    InlineGrid,
    Table,
    InlineTable,
    Rows,
    Row,
    Cell,
    Caption,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Position {
    Static,
    Relative,
    Absolute,
    Fixed,
    Sticky,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Auto,
    Start,
    Center,
    End,
    Stretch,
    Baseline,
    Between,
    Around,
    Evenly,
    Justify,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overflow {
    Visible,
    Hidden,
    Scroll,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    None,
    Left,
    Right,
    Both,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    None,
    Solid,
    Dashed,
    Dotted,
    Double,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum VAlign {
    Baseline,
    Top,
    Middle,
    Bottom,
    Sub,
    Super,
    By(f32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LineHeight {
    Normal,
    Times(f32),
    Px(f32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    Fill,
    Contain,
    Cover,
    None,
    ScaleDown,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Image {
    Url(String),
    /// Winkel in Grad, dann Farben mit Lage
    Linear { angle: f32, stops: Vec<(Color, Option<Len>)>, repeat: bool },
    Radial { at: (Len, Len), circle: bool, stops: Vec<(Color, Option<Len>)> },
    Conic { from: f32, at: (Len, Len), stops: Vec<(Color, Option<Len>)> },
}

#[derive(Clone, Debug, PartialEq)]
pub enum BgSize {
    Auto,
    Cover,
    Contain,
    Of(Len, Len),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Shadow {
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub spread: f32,
    /// `None` = Schriftfarbe
    pub color: Option<Color>,
    pub inset: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Move {
    Translate(Len, Len),
    Scale(f32, f32),
    Rotate(f32),
    Skew(f32, f32),
    Matrix([f32; 6]),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Track {
    Len(Len),
    Fr(f32),
    MinMax(Box<Track>, Box<Track>),
    /// `repeat(auto-fill | auto-fit, …)`
    Auto(bool, Vec<Track>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Span {
    /// 1 ist die erste Linie, negative zählen von hinten, 0 heißt frei.
    pub start: i32,
    pub end: i32,
    pub span: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    Normal,
    None,
    Text(String),
    Url(String),
}

/// Seiten in der Reihenfolge oben, rechts, unten, links.
pub type Sides<T> = [T; 4];

/// Werte der Seite wie `--farbe`. Für den Vergleich zweier Stile zählen nur die fertigen Werte, nicht diese.
#[derive(Clone, Debug, Default)]
pub struct Vars(Rc<HashMap<String, String>>);

impl PartialEq for Vars {
    fn eq(&self, _: &Vars) -> bool {
        true
    }
}

impl Vars {
    fn same(&self, o: &Vars) -> bool {
        Rc::ptr_eq(&self.0, &o.0) || self.0 == o.0
    }
}

impl std::ops::Deref for Vars {
    type Target = HashMap<String, String>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    // Vererbt
    pub color: Color,
    pub font_family: Rc<Vec<String>>,
    pub font_size: f32,
    pub font_weight: u16,
    pub italic: bool,
    pub line_height: LineHeight,
    pub text_align: Align,
    pub text_transform: &'static str,
    pub text_indent: Len,
    pub letter_spacing: f32,
    pub word_spacing: f32,
    /// Umbrechen, Leerraum behalten, Zeilenwechsel behalten
    pub wrap: bool,
    pub keep_space: bool,
    pub keep_lines: bool,
    pub break_word: bool,
    pub list_style: Rc<str>,
    pub visible: bool,
    pub cursor: Rc<str>,
    pub pointer_events: bool,
    pub text_shadow: Rc<Vec<Shadow>>,
    pub border_collapse: bool,
    pub border_spacing: (f32, f32),
    pub fill: Option<Rc<str>>,
    pub stroke: Option<Rc<str>>,
    pub vars: Vars,
    // Eigene
    pub display: Display,
    pub position: Position,
    pub inset: Sides<Len>,
    pub float: Side,
    pub clear: Side,
    pub width: Len,
    pub height: Len,
    pub min_width: Len,
    pub min_height: Len,
    pub max_width: Len,
    pub max_height: Len,
    pub border_box: bool,
    pub margin: Sides<Len>,
    pub padding: Sides<Len>,
    pub border_width: Sides<f32>,
    pub border_style: Sides<Line>,
    /// `None` = Schriftfarbe
    pub border_color: Sides<Option<Color>>,
    /// Ecken: oben links, oben rechts, unten rechts, unten links
    pub radius: Sides<Len>,
    pub outline: (f32, Line, Option<Color>, f32),
    pub overflow_x: Overflow,
    pub overflow_y: Overflow,
    pub background: Color,
    pub images: Vec<Image>,
    pub bg_size: Vec<BgSize>,
    pub bg_position: Vec<(Len, Len)>,
    pub bg_repeat: Vec<(bool, bool)>,
    /// Nur wo dieser Hintergrund deckt, ist der Kasten zu sehen (`mask`).
    pub mask: Option<Rc<Style>>,
    /// Ausgeschnittene Form (`clip-path`, `clip`)
    pub cut: Option<Rc<Cut>>,
    pub bg_text: bool,
    /// Kein sichtbarer Rollbalken
    pub no_bar: bool,
    pub underline: bool,
    pub strike: bool,
    pub decoration_color: Option<Color>,
    pub ellipsis: bool,
    pub line_clamp: u32,
    pub vertical_align: VAlign,
    pub opacity: f32,
    pub z_index: Option<i32>,
    pub transform: Vec<Move>,
    pub transform_origin: (Len, Len),
    pub shadow: Vec<Shadow>,
    pub column: bool,
    pub reverse: bool,
    pub flex_wrap: bool,
    pub grow: f32,
    pub shrink: f32,
    pub basis: Len,
    pub order: i32,
    pub align_items: Align,
    pub align_self: Align,
    pub align_content: Align,
    /// Schaltfläche: Inhalt in der Mitte, nur so breit wie nötig
    pub knob: bool,
    /// `clip: rect(…)` an verankerten Elementen
    pub clip: Option<[Option<f32>; 4]>,
    /// Dunkles Farbschema (`color-scheme`)
    pub dark: bool,
    pub justify_content: Align,
    pub justify_items: Align,
    pub justify_self: Align,
    pub row_gap: Len,
    pub column_gap: Len,
    pub columns: Vec<Track>,
    pub rows: Vec<Track>,
    pub auto_columns: Track,
    pub auto_rows: Track,
    pub areas: Vec<Vec<String>>,
    pub grid_column: Span,
    pub grid_row: Span,
    pub area: Option<String>,
    pub flow_column: bool,
    pub content: Content,
    pub fit: Fit,
    pub object_position: (Len, Len),
    pub ratio: Option<f32>,
    /// `translate`, `rotate` und `scale` als eigene Eigenschaften
    pub translate: Vec<Move>,
    pub rotate: Vec<Move>,
    pub scale: Vec<Move>,
    pub transition: Option<Rc<Timing>>,
    pub animation: Option<Rc<Timing>>,
}

impl Default for Style {
    fn default() -> Style {
        Style::initial()
    }
}

impl Style {
    pub fn initial() -> Style {
        let half = || (Len::Of(0.0, 0.5), Len::Of(0.0, 0.5));
        Style {
            color: Color::BLACK,
            font_family: Rc::new(vec!["serif".into()]),
            font_size: 16.0,
            font_weight: 400,
            italic: false,
            line_height: LineHeight::Normal,
            text_align: Align::Start,
            text_transform: "none",
            text_indent: Len::ZERO,
            letter_spacing: 0.0,
            word_spacing: 0.0,
            wrap: true,
            keep_space: false,
            keep_lines: false,
            break_word: false,
            list_style: "disc".into(),
            visible: true,
            cursor: "auto".into(),
            pointer_events: true,
            text_shadow: Rc::default(),
            border_collapse: false,
            border_spacing: (0.0, 0.0),
            fill: None,
            stroke: None,
            vars: Vars::default(),
            display: Display::Inline,
            position: Position::Static,
            inset: [Len::Auto, Len::Auto, Len::Auto, Len::Auto],
            float: Side::None,
            clear: Side::None,
            width: Len::Auto,
            height: Len::Auto,
            min_width: Len::Auto,
            min_height: Len::Auto,
            max_width: Len::Auto,
            max_height: Len::Auto,
            border_box: false,
            margin: [Len::ZERO, Len::ZERO, Len::ZERO, Len::ZERO],
            padding: [Len::ZERO, Len::ZERO, Len::ZERO, Len::ZERO],
            border_width: [3.0; 4],
            border_style: [Line::None; 4],
            border_color: [None; 4],
            radius: [Len::ZERO, Len::ZERO, Len::ZERO, Len::ZERO],
            outline: (3.0, Line::None, None, 0.0),
            overflow_x: Overflow::Visible,
            overflow_y: Overflow::Visible,
            background: Color::CLEAR,
            images: Vec::new(),
            bg_size: Vec::new(),
            bg_position: Vec::new(),
            bg_repeat: Vec::new(),
            mask: None,
            bg_text: false,
            no_bar: false,
            underline: false,
            strike: false,
            decoration_color: None,
            ellipsis: false,
            line_clamp: 0,
            vertical_align: VAlign::Baseline,
            opacity: 1.0,
            z_index: None,
            transform: Vec::new(),
            transform_origin: half(),
            shadow: Vec::new(),
            column: false,
            reverse: false,
            flex_wrap: false,
            grow: 0.0,
            shrink: 1.0,
            basis: Len::Auto,
            order: 0,
            align_items: Align::Stretch,
            align_self: Align::Auto,
            align_content: Align::Stretch,
            knob: false,
            clip: None,
            cut: None,
            dark: false,
            justify_content: Align::Start,
            justify_items: Align::Stretch,
            justify_self: Align::Auto,
            row_gap: Len::ZERO,
            column_gap: Len::ZERO,
            columns: Vec::new(),
            rows: Vec::new(),
            auto_columns: Track::Len(Len::Auto),
            auto_rows: Track::Len(Len::Auto),
            areas: Vec::new(),
            grid_column: Span::default(),
            grid_row: Span::default(),
            area: None,
            flow_column: false,
            content: Content::Normal,
            fit: Fit::Fill,
            object_position: half(),
            ratio: None,
            translate: Vec::new(),
            rotate: Vec::new(),
            scale: Vec::new(),
            transition: None,
            animation: None,
        }
    }

    /// Was ein Kind ohne eigene Regeln bekommt.
    /// Wirklich gleich, auch in den eigenen Werten der Seite
    pub fn same(&self, o: &Style) -> bool {
        self == o && self.vars.same(&o.vars)
    }

    pub fn child(&self) -> Style {
        Style {
            color: self.color,
            font_family: self.font_family.clone(),
            font_size: self.font_size,
            font_weight: self.font_weight,
            italic: self.italic,
            line_height: self.line_height,
            text_align: self.text_align,
            text_transform: self.text_transform,
            text_indent: self.text_indent.clone(),
            letter_spacing: self.letter_spacing,
            word_spacing: self.word_spacing,
            dark: self.dark,
            wrap: self.wrap,
            keep_space: self.keep_space,
            keep_lines: self.keep_lines,
            break_word: self.break_word,
            list_style: self.list_style.clone(),
            visible: self.visible,
            cursor: self.cursor.clone(),
            pointer_events: self.pointer_events,
            text_shadow: self.text_shadow.clone(),
            border_collapse: self.border_collapse,
            border_spacing: self.border_spacing,
            fill: self.fill.clone(),
            stroke: self.stroke.clone(),
            vars: self.vars.clone(),
            underline: self.underline,
            strike: self.strike,
            decoration_color: self.decoration_color.or((self.underline || self.strike).then_some(self.color)),
            ..Style::initial()
        }
    }

    /// Sichtbare Randbreite: Ohne Linienart gibt es keinen Rand.
    pub fn border(&self, side: usize) -> f32 {
        if self.border_style[side] == Line::None { 0.0 } else { self.border_width[side] }
    }

    /// Alle Verschiebungen in der Reihenfolge, in der sie wirken
    pub fn moves(&self) -> impl Iterator<Item = &Move> {
        self.translate.iter().chain(&self.rotate).chain(&self.scale).chain(&self.transform)
    }

    pub fn is_moved(&self) -> bool {
        self.moves().next().is_some()
    }

    pub fn is_positioned(&self) -> bool {
        self.position != Position::Static
    }

    pub fn is_out_of_flow(&self) -> bool {
        matches!(self.position, Position::Absolute | Position::Fixed)
    }

    fn masked(&mut self) -> &mut Style {
        Rc::make_mut(self.mask.get_or_insert_with(|| Rc::new(Style::initial())))
    }

    pub fn is_masked(&self) -> bool {
        self.mask.as_ref().is_some_and(|m| !m.images.is_empty())
    }

    fn copy(&mut self, name: &str, p: &Style) {
        let side = |n: &str| ["top", "right", "bottom", "left"].iter().position(|s| n.contains(s));
        match name {
            "color" => self.color = p.color,
            "font-family" => self.font_family = p.font_family.clone(),
            "font-size" => self.font_size = p.font_size,
            "font-weight" => self.font_weight = p.font_weight,
            "font-style" => self.italic = p.italic,
            "line-height" => self.line_height = p.line_height,
            "text-align" => self.text_align = p.text_align,
            "text-transform" => self.text_transform = p.text_transform,
            "text-indent" => self.text_indent = p.text_indent.clone(),
            "letter-spacing" => self.letter_spacing = p.letter_spacing,
            "word-spacing" => self.word_spacing = p.word_spacing,
            "white-space" => (self.wrap, self.keep_space, self.keep_lines) = (p.wrap, p.keep_space, p.keep_lines),
            "overflow-wrap" => self.break_word = p.break_word,
            "list-style-type" => self.list_style = p.list_style.clone(),
            "visibility" => self.visible = p.visible,
            "cursor" => self.cursor = p.cursor.clone(),
            "pointer-events" => self.pointer_events = p.pointer_events,
            "text-shadow" => self.text_shadow = p.text_shadow.clone(),
            "border-collapse" => self.border_collapse = p.border_collapse,
            "border-spacing" => self.border_spacing = p.border_spacing,
            "fill" => self.fill = p.fill.clone(),
            "stroke" => self.stroke = p.stroke.clone(),
            "display" => self.display = p.display,
            "position" => self.position = p.position,
            "top" | "right" | "bottom" | "left" => {
                let i = side(name).unwrap_or(0);
                self.inset[i] = p.inset[i].clone();
            }
            "float" => self.float = p.float,
            "clear" => self.clear = p.clear,
            "width" => self.width = p.width.clone(),
            "height" => self.height = p.height.clone(),
            "min-width" => self.min_width = p.min_width.clone(),
            "min-height" => self.min_height = p.min_height.clone(),
            "max-width" => self.max_width = p.max_width.clone(),
            "max-height" => self.max_height = p.max_height.clone(),
            "box-sizing" => self.border_box = p.border_box,
            "overflow-x" => self.overflow_x = p.overflow_x,
            "overflow-y" => self.overflow_y = p.overflow_y,
            "background-color" => self.background = p.background,
            "background-image" => self.images = p.images.clone(),
            "background-size" => self.bg_size = p.bg_size.clone(),
            "background-position" => self.bg_position = p.bg_position.clone(),
            "background-repeat" => self.bg_repeat = p.bg_repeat.clone(),
            "background-clip" => self.bg_text = p.bg_text,
            "scrollbar-width" => self.no_bar = p.no_bar,
            "mask-image" | "mask-size" | "mask-position" | "mask-repeat" => self.masked().copy(&name.replace("mask", "background"), &p.mask.as_deref().cloned().unwrap_or_else(Style::initial)),
            "text-decoration-line" => (self.underline, self.strike) = (p.underline, p.strike),
            "text-decoration-color" => self.decoration_color = p.decoration_color,
            "vertical-align" => self.vertical_align = p.vertical_align,
            "opacity" => self.opacity = p.opacity,
            "z-index" => self.z_index = p.z_index,
            "transform" => self.transform = p.transform.clone(),
            "box-shadow" => self.shadow = p.shadow.clone(),
            "flex-direction" => (self.column, self.reverse) = (p.column, p.reverse),
            "flex-wrap" => self.flex_wrap = p.flex_wrap,
            "flex-grow" => self.grow = p.grow,
            "flex-shrink" => self.shrink = p.shrink,
            "flex-basis" => self.basis = p.basis.clone(),
            "order" => self.order = p.order,
            "align-items" => self.align_items = p.align_items,
            "align-self" => self.align_self = p.align_self,
            "align-content" => self.align_content = p.align_content,
            "clip-path" => self.cut = p.cut.clone(),
            "clip" => self.clip = p.clip,
            "justify-content" => self.justify_content = p.justify_content,
            "justify-items" => self.justify_items = p.justify_items,
            "justify-self" => self.justify_self = p.justify_self,
            "row-gap" => self.row_gap = p.row_gap.clone(),
            "column-gap" => self.column_gap = p.column_gap.clone(),
            "grid-template-columns" => self.columns = p.columns.clone(),
            "grid-template-rows" => self.rows = p.rows.clone(),
            "grid-template-areas" => self.areas = p.areas.clone(),
            "content" => self.content = p.content.clone(),
            "object-fit" => self.fit = p.fit,
            "aspect-ratio" => self.ratio = p.ratio,
            "-webkit-line-clamp" => self.line_clamp = p.line_clamp,
            "text-overflow" => self.ellipsis = p.ellipsis,
            "outline-width" => self.outline.0 = p.outline.0,
            "outline-style" => self.outline.1 = p.outline.1,
            "outline-color" => self.outline.2 = p.outline.2,
            "translate" => self.translate = p.translate.clone(),
            "rotate" => self.rotate = p.rotate.clone(),
            "scale" => self.scale = p.scale.clone(),
            n if n.starts_with("animation") => self.animation = p.animation.clone(),
            n if n.starts_with("transition") => self.transition = p.transition.clone(),
            n if n.starts_with("margin-") => side(n).into_iter().for_each(|i| self.margin[i] = p.margin[i].clone()),
            n if n.starts_with("padding-") => side(n).into_iter().for_each(|i| self.padding[i] = p.padding[i].clone()),
            n if n.ends_with("-radius") => CORNERS.iter().position(|c| n.contains(c)).into_iter().for_each(|i| self.radius[i] = p.radius[i].clone()),
            n if n.starts_with("border-") => {
                let Some(i) = side(n) else { return };
                match n.rsplit('-').next() {
                    Some("width") => self.border_width[i] = p.border_width[i],
                    Some("style") => self.border_style[i] = p.border_style[i],
                    _ => self.border_color[i] = p.border_color[i],
                }
            }
            _ => {}
        }
    }

    fn set(&mut self, name: &str, v: &str, u: &Units, parent: &Style) -> Option<()> {
        let low = v.to_ascii_lowercase();
        let l = low.as_str();
        match l {
            "inherit" => return Some(self.copy(name, parent)),
            "initial" => return Some(self.copy(name, &Style::initial())),
            "unset" | "revert" | "revert-layer" => {
                // Vererbtes kommt vom Elternteil, der Rest fällt auf den Anfangswert.
                return Some(self.copy(name, &parent.child()));
            }
            _ => {}
        }
        let len = || Len::parse(l, u);
        let side = |n: &str| ["top", "right", "bottom", "left"].iter().position(|s| n.contains(s));
        match name {
            "color" => self.color = color(l, parent.color)?,
            "font-family" => self.font_family = Rc::new(split(v, b',').into_iter().map(|f| unquote(f).to_lowercase()).collect()),
            "font-size" => self.font_size = font_size(l, u, parent.font_size)?,
            "font-weight" => {
                self.font_weight = match l {
                    "normal" => 400,
                    "bold" => 700,
                    "bolder" => if parent.font_weight < 600 { 700 } else { 900 },
                    "lighter" => if parent.font_weight < 600 { 100 } else { 400 },
                    _ => number(l).filter(|n| (1.0..=1000.0).contains(n))? as u16,
                }
            }
            "font-style" => self.italic = l.starts_with("italic") || l.starts_with("oblique"),
            "line-height" => {
                self.line_height = match (l, number(l).filter(|_| !l.ends_with('%'))) {
                    ("normal", _) => LineHeight::Normal,
                    (_, Some(n)) => LineHeight::Times(n),
                    _ => LineHeight::Px(len()?.resolve(u.em)),
                }
            }
            "text-align" => self.text_align = align(l)?,
            "text-transform" => self.text_transform = ["none", "uppercase", "lowercase", "capitalize"].into_iter().find(|t| *t == l)?,
            "text-indent" => self.text_indent = len()?,
            "letter-spacing" => self.letter_spacing = len()?.resolve(u.em),
            "word-spacing" => self.word_spacing = len()?.resolve(u.em),
            "white-space" => {
                (self.wrap, self.keep_space, self.keep_lines) = match l {
                    "normal" | "wrap" | "collapse" => (true, false, false),
                    "nowrap" => (false, false, false),
                    "pre" => (false, true, true),
                    "pre-wrap" | "break-spaces" => (true, true, true),
                    "pre-line" => (true, false, true),
                    _ => return None,
                }
            }
            "overflow-wrap" | "word-wrap" | "word-break" => self.break_word = matches!(l, "break-word" | "anywhere" | "break-all") || (name == "word-break" && self.break_word),
            "list-style-type" => self.list_style = unquote(v).into(),
            "visibility" => self.visible = l == "visible",
            "cursor" => self.cursor = split(l, b',').last()?.to_string().into(),
            "pointer-events" => self.pointer_events = l != "none",
            "text-shadow" => self.text_shadow = Rc::new(shadows(l, u)?),
            "border-collapse" => self.border_collapse = l == "collapse",
            "border-spacing" => {
                let w: Vec<f32> = words(l).iter().map(|w| Len::parse(w, u).map(|x| x.resolve(0.0))).collect::<Option<_>>()?;
                self.border_spacing = (*w.first()?, *w.last()?);
            }
            "fill" => self.fill = Some(v.into()),
            "stroke" => self.stroke = Some(v.into()),
            "display" => {
                self.display = match l {
                    "none" => Display::None,
                    "contents" => Display::Contents,
                    "block" | "flow-root" | "-webkit-box" => Display::Block,
                    "inline" | "ruby" | "ruby-text" => Display::Inline,
                    "inline-block" | "-webkit-inline-box" => Display::InlineBlock,
                    "list-item" => Display::ListItem,
                    "flex" | "-webkit-flex" | "-ms-flexbox" => Display::Flex,
                    "inline-flex" | "-webkit-inline-flex" => Display::InlineFlex,
                    "grid" => Display::Grid,
                    "inline-grid" => Display::InlineGrid,
                    "table" => Display::Table,
                    "inline-table" => Display::InlineTable,
                    "table-row-group" | "table-header-group" | "table-footer-group" => Display::Rows,
                    "table-row" => Display::Row,
                    "table-cell" => Display::Cell,
                    "table-caption" => Display::Caption,
                    "table-column" | "table-column-group" => Display::None,
                    _ => return None,
                }
            }
            "position" => {
                self.position = match l {
                    "static" => Position::Static,
                    "relative" => Position::Relative,
                    "absolute" => Position::Absolute,
                    "fixed" => Position::Fixed,
                    "sticky" | "-webkit-sticky" => Position::Sticky,
                    _ => return None,
                }
            }
            "top" | "right" | "bottom" | "left" => self.inset[side(name)?] = len()?,
            "float" | "clear" => {
                let s = match l {
                    "left" | "inline-start" => Side::Left,
                    "right" | "inline-end" => Side::Right,
                    "both" => Side::Both,
                    "none" => Side::None,
                    _ => return None,
                };
                if name == "float" { self.float = s } else { self.clear = s }
            }
            "width" => self.width = len()?,
            "height" => self.height = len()?,
            "min-width" => self.min_width = len()?,
            "min-height" => self.min_height = len()?,
            "max-width" => self.max_width = len()?,
            "max-height" => self.max_height = len()?,
            "box-sizing" => self.border_box = l == "border-box",
            "overflow-x" | "overflow-y" => {
                let o = match l {
                    "visible" => Overflow::Visible,
                    "hidden" | "clip" => Overflow::Hidden,
                    "auto" | "scroll" | "overlay" => Overflow::Scroll,
                    _ => return None,
                };
                if name == "overflow-x" { self.overflow_x = o } else { self.overflow_y = o }
            }
            "background-color" => self.background = color(l, self.color)?,
            "background-image" => self.images = if l == "none" { Vec::new() } else { split(v, b',').iter().filter_map(|i| image(i, u, self.color)).collect() },
            "background-size" => {
                let one = |s: &str| match s {
                    "cover" => Some(BgSize::Cover),
                    "contain" => Some(BgSize::Contain),
                    "auto" | "auto auto" => Some(BgSize::Auto),
                    s => {
                        let w = words(s);
                        Some(BgSize::Of(Len::parse(w.first()?, u)?, w.get(1).map_or(Some(Len::Auto), |x| Len::parse(x, u))?))
                    }
                };
                self.bg_size = split(l, b',').into_iter().map(one).collect::<Option<_>>()?;
            }
            "background-position" => self.bg_position = split(l, b',').into_iter().map(|p| place(p, u)).collect::<Option<_>>()?,
            "background-repeat" => {
                let one = |s: &str| {
                    let w = words(s);
                    match w.as_slice() {
                        ["repeat-x"] => (true, false),
                        ["repeat-y"] => (false, true),
                        [a] => (*a != "no-repeat", *a != "no-repeat"),
                        [a, b, ..] => (*a != "no-repeat", *b != "no-repeat"),
                        [] => (true, true),
                    }
                };
                self.bg_repeat = split(l, b',').into_iter().map(one).collect();
            }
            "mask-image" | "mask-size" | "mask-position" | "mask-repeat" => {
                let color = self.color;
                let m = self.masked();
                m.color = color;
                return m.set(&name.replace("mask", "background"), v, u, parent);
            }
            "background-clip" | "-webkit-background-clip" => self.bg_text = l == "text",
            "scrollbar-width" => self.no_bar = l == "none",
            "-webkit-text-fill-color" => self.color = color(l, self.color)?,
            "text-decoration-line" => (self.underline, self.strike) = (l.contains("underline"), l.contains("line-through")),
            "text-decoration-color" => self.decoration_color = Some(color(l, self.color)?),
            "text-overflow" => self.ellipsis = l.contains("ellipsis"),
            "-webkit-line-clamp" | "line-clamp" => self.line_clamp = l.parse().unwrap_or(0),
            "vertical-align" => {
                self.vertical_align = match l {
                    "baseline" => VAlign::Baseline,
                    "top" | "text-top" => VAlign::Top,
                    "middle" => VAlign::Middle,
                    "bottom" | "text-bottom" => VAlign::Bottom,
                    "sub" => VAlign::Sub,
                    "super" => VAlign::Super,
                    _ => VAlign::By(len()?.resolve(u.em * 1.2)),
                }
            }
            "opacity" => self.opacity = number(l)?.clamp(0.0, 1.0),
            "z-index" => self.z_index = if l == "auto" { None } else { Some(number(l)? as i32) },
            "transform" => self.transform = moves(l, u)?,
            "transform-origin" => self.transform_origin = place(l, u)?,
            "clip-path" => self.cut = if l == "none" || l.starts_with("url(") { None } else { Some(Rc::new(cut(l, v, u)?)) },
            "clip" => self.clip = if l == "auto" { None } else { Some(edges(l, u)?) },
            "box-shadow" => self.shadow = shadows(l, u)?,
            "flex-direction" => (self.column, self.reverse) = (l.starts_with("column"), l.ends_with("reverse")),
            "flex-wrap" => self.flex_wrap = l.starts_with("wrap"),
            "flex-grow" => self.grow = number(l)?.max(0.0),
            "flex-shrink" => self.shrink = number(l)?.max(0.0),
            "flex-basis" => self.basis = if l == "content" { Len::MaxContent } else { len()? },
            "order" => self.order = number(l)? as i32,
            "align-items" => self.align_items = align(l)?,
            "align-self" => self.align_self = align(l)?,
            "align-content" => self.align_content = align(l)?,
            "justify-content" => self.justify_content = align(l)?,
            "justify-items" => self.justify_items = align(l)?,
            "justify-self" => self.justify_self = align(l)?,
            "row-gap" => self.row_gap = if l == "normal" { Len::ZERO } else { len()? },
            "column-gap" => self.column_gap = if l == "normal" { Len::ZERO } else { len()? },
            "grid-template-columns" => self.columns = tracks(l, u)?,
            "grid-template-rows" => self.rows = tracks(l, u)?,
            "grid-auto-columns" => self.auto_columns = tracks(l, u)?.into_iter().next()?,
            "grid-auto-rows" => self.auto_rows = tracks(l, u)?.into_iter().next()?,
            "grid-auto-flow" => self.flow_column = l.contains("column"),
            "grid-template-areas" => {
                let mut areas = Vec::new();
                for (i, row) in v.split(['"', '\'']).enumerate() {
                    if i % 2 == 1 {
                        areas.push(row.split_whitespace().map(String::from).collect());
                    }
                }
                self.areas = areas;
            }
            "grid-area-name" => self.area = Some(v.into()),
            "grid-column-start" | "grid-column-end" | "grid-row-start" | "grid-row-end" => {
                let s = if name.contains("column") { &mut self.grid_column } else { &mut self.grid_row };
                let w = words(l);
                let n = w.iter().find_map(|w| w.parse::<i32>().ok());
                if w.first() == Some(&"span") {
                    s.span = n.unwrap_or(1).max(1) as u32;
                } else if name.ends_with("start") {
                    s.start = n.unwrap_or(0);
                } else {
                    s.end = n.unwrap_or(0);
                }
            }
            "content" => {
                self.content = match l {
                    "normal" => Content::Normal,
                    "none" => Content::None,
                    _ => {
                        let w = words(v);
                        if let Some(u) = w.iter().find_map(|w| url(w)) {
                            Content::Url(u)
                        } else {
                            // Zähler und `attr()` bleiben leer bzw. werden vorher ersetzt.
                            Content::Text(w.iter().take_while(|w| **w != "/").filter(|w| w.starts_with(['"', '\''])).map(|w| unquote(w)).collect())
                        }
                    }
                }
            }
            "object-fit" => {
                self.fit = match l {
                    "fill" => Fit::Fill,
                    "contain" => Fit::Contain,
                    "cover" => Fit::Cover,
                    "none" => Fit::None,
                    "scale-down" => Fit::ScaleDown,
                    _ => return None,
                }
            }
            "object-position" => self.object_position = place(l, u)?,
            "aspect-ratio" => {
                let t = l.replace("auto", "");
                let mut n = t.split('/').map(number);
                self.ratio = match (n.next().flatten(), n.next()) {
                    (Some(w), Some(Some(h))) if h > 0.0 => Some(w / h),
                    (Some(w), None) => Some(w),
                    _ => None,
                }
            }
            "outline-width" => self.outline.0 = thickness(l, u)?,
            "outline-style" => self.outline.1 = line(l)?,
            "outline-color" => self.outline.2 = Some(color(l, self.color)?),
            "outline-offset" => self.outline.3 = len()?.resolve(0.0),
            "translate" | "rotate" | "scale" => {
                let w = words(l);
                let list = if l == "none" { Vec::new() } else {
                    let (a, b) = (*w.first()?, w.get(1).copied());
                    vec![match name {
                        "translate" => Move::Translate(Len::parse(a, u)?, b.map_or(Some(Len::ZERO), |b| Len::parse(b, u))?),
                        "scale" => {
                            let x = number(a)?;
                            Move::Scale(x, b.map_or(Some(x), number)?)
                        }
                        _ => Move::Rotate(angle(w.last()?)?),
                    }]
                };
                match name {
                    "translate" => self.translate = list,
                    "scale" => self.scale = list,
                    _ => self.rotate = list,
                }
            }
            n if n.starts_with("animation") || n.starts_with("transition") => {
                let moves = n.starts_with('t');
                let slot = if moves { &mut self.transition } else { &mut self.animation };
                let mut t = slot.as_deref().cloned().unwrap_or_default();
                t.set(n.split_once('-').map_or("", |x| x.1), v, moves)?;
                // Ohne Namen oder Dauer bewegt sich nichts; das spart Arbeit für jedes Element.
                *slot = Some(Rc::new(t));
            }
            n if n.starts_with("margin-") => self.margin[side(n)?] = len()?,
            n if n.starts_with("padding-") => self.padding[side(n)?] = len()?,
            n if n.starts_with("border-") && n.ends_with("-radius") => self.radius[CORNERS.iter().position(|c| n.contains(c))?] = Len::parse(words(l).first()?, u)?,
            n if n.starts_with("border-") => {
                let i = side(n)?;
                match n.rsplit('-').next()? {
                    "width" => self.border_width[i] = thickness(l, u)?,
                    "style" => self.border_style[i] = line(l)?,
                    "color" => self.border_color[i] = if l == "currentcolor" { None } else { Some(color(l, self.color)?) },
                    _ => return None,
                }
            }
            _ => return None,
        }
        Some(())
    }
}

const CORNERS: [&str; 4] = ["top-left", "top-right", "bottom-right", "bottom-left"];
const SIDES: [&str; 4] = ["top", "right", "bottom", "left"];

fn color(s: &str, current: Color) -> Option<Color> {
    if s == "currentcolor" { Some(current) } else { Color::parse(s) }
}

fn thickness(s: &str, u: &Units) -> Option<f32> {
    match s {
        "thin" => Some(1.0),
        "medium" => Some(3.0),
        "thick" => Some(5.0),
        _ => Len::parse(s, u).filter(|l| !l.is_auto()).map(|l| l.resolve(0.0).max(0.0)),
    }
}

fn line(s: &str) -> Option<Line> {
    Some(match s {
        "none" | "hidden" => Line::None,
        "solid" | "groove" | "ridge" | "inset" | "outset" | "auto" => Line::Solid,
        "dashed" => Line::Dashed,
        "dotted" => Line::Dotted,
        "double" => Line::Double,
        _ => return None,
    })
}

fn align(s: &str) -> Option<Align> {
    let w = words(s);
    Some(match *w.iter().find(|w| !matches!(**w, "safe" | "unsafe" | "first" | "last" | "legacy"))? {
        "auto" => Align::Auto,
        "start" | "flex-start" | "self-start" | "normal" if s != "normal" => Align::Start,
        "normal" | "stretch" => Align::Stretch,
        "center" | "-webkit-center" | "-moz-center" => Align::Center,
        "end" | "flex-end" | "self-end" => Align::End,
        "baseline" => Align::Baseline,
        "space-between" => Align::Between,
        "space-around" => Align::Around,
        "space-evenly" => Align::Evenly,
        "justify" => Align::Justify,
        "left" | "-webkit-left" => Align::Left,
        "right" | "-webkit-right" => Align::Right,
        _ => return None,
    })
}

fn font_size(s: &str, u: &Units, parent: f32) -> Option<f32> {
    Some(match s {
        "xx-small" => 9.0,
        "x-small" => 10.0,
        "small" => 13.0,
        "medium" => 16.0,
        "large" => 18.0,
        "x-large" => 24.0,
        "xx-large" => 32.0,
        "xxx-large" => 48.0,
        "smaller" => parent / 1.2,
        "larger" => parent * 1.2,
        _ => Len::parse(s, &Units { em: parent, ..*u }).filter(|l| !l.is_auto())?.resolve(parent).clamp(0.0, 2000.0),
    })
}

pub fn url(s: &str) -> Option<String> {
    let inner = s.strip_prefix("url(")?.strip_suffix(')')?;
    // `url("a.woff")format("woff")`: Nach der Adresse darf ohne Leerzeichen etwas folgen.
    let inner = match inner.trim_start().chars().next() {
        Some(q @ ('"' | '\'')) => inner.trim_start()[1..].split_once(q).map_or(inner, |x| x.0),
        _ if inner.starts_with("data:") => inner,
        _ => inner.split(')').next().unwrap_or(inner),
    };
    Some(unquote(inner))
}

/// Lage wie `right 10px top 20%`, `center` oder `50% 0`.
fn place(s: &str, u: &Units) -> Option<(Len, Len)> {
    let w = words(s);
    let key = |k: &str| match k {
        "left" | "top" => Some(0.0),
        "center" => Some(0.5),
        "right" | "bottom" => Some(1.0),
        _ => None,
    };
    let (mut x, mut y) = (None, None);
    let mut i = 0;
    while i < w.len() {
        let vertical = matches!(w[i], "top" | "bottom") || (x.is_some() && !matches!(w[i], "left" | "right"));
        let v = match key(w[i]) {
            Some(p) => {
                // Abstand vom genannten Rand
                let more = w.get(i + 1).filter(|_| w.len() > 2 && w[i] != "center").and_then(|n| Len::parse(n, u));
                match more {
                    Some(Len::Of(a, b)) => {
                        i += 1;
                        if p == 1.0 { Len::Of(-a, 1.0 - b) } else { Len::Of(a, b) }
                    }
                    _ => Len::Of(0.0, p),
                }
            }
            None => Len::parse(w[i], u)?,
        };
        if vertical { y = Some(v) } else { x = Some(v) }
        i += 1;
    }
    Some((x.unwrap_or(Len::Of(0.0, 0.5)), y.unwrap_or(Len::Of(0.0, 0.5))))
}

fn stops(args: &[&str], u: &Units, current: Color) -> Option<Vec<(Color, Option<Len>)>> {
    let mut out = Vec::new();
    for a in args {
        let w = words(a);
        let lens: Vec<Len> = w.iter().filter_map(|w| Len::parse(w, u).or_else(|| angle(w).map(|d| Len::Of(0.0, d / 360.0)))).collect();
        let Some(c) = w.iter().find_map(|w| color(w, current)) else { continue };
        if lens.is_empty() {
            out.push((c, None));
        }
        out.extend(lens.into_iter().take(2).map(|l| (c, Some(l))));
    }
    (!out.is_empty()).then_some(out)
}

fn image(s: &str, u: &Units, current: Color) -> Option<Image> {
    let s = s.trim();
    if let Some(u) = url(s) {
        return Some(Image::Url(u));
    }
    let open = s.find('(')?;
    let inner = s[open + 1..].strip_suffix(')')?;
    let name = s[..open].to_ascii_lowercase();
    let low = inner.to_ascii_lowercase();
    let args = split(&low, b',');
    let first = *args.first()?;
    let head = words(first).iter().all(|w| color(w, current).is_none());
    let rest = if head { &args[1..] } else { &args[..] };
    let at = |s: &str| s.split_once("at ").and_then(|p| place(p.1, u)).unwrap_or((Len::Of(0.0, 0.5), Len::Of(0.0, 0.5)));
    if name.ends_with("linear-gradient") {
        let old = name.starts_with('-');
        let a = if !head {
            180.0
        } else if let Some(a) = angle(first) {
            if old { 90.0 - a } else { a }
        } else {
            let t = first.trim_start_matches("to ");
            let has = |d: &str| t.contains(d);
            let a = match (has("top"), has("right"), has("bottom"), has("left")) {
                (true, true, ..) => 45.0,
                (true, _, _, true) => 315.0,
                (_, true, true, _) => 135.0,
                (_, _, true, true) => 225.0,
                (true, ..) => 0.0,
                (_, true, ..) => 90.0,
                (.., true) => 270.0,
                _ => 180.0,
            };
            if old { a + 180.0 } else { a }
        };
        return Some(Image::Linear { angle: a, stops: stops(rest, u, current)?, repeat: name.contains("repeating") });
    }
    if name.ends_with("radial-gradient") {
        let head = if head { first } else { "" };
        return Some(Image::Radial { at: at(head), circle: head.contains("circle"), stops: stops(rest, u, current)? });
    }
    if name.ends_with("conic-gradient") {
        let head = if head { first } else { "" };
        let from = head.strip_prefix("from ").and_then(|f| angle(words(f).first()?)).unwrap_or(0.0);
        return Some(Image::Conic { from, at: at(head), stops: stops(rest, u, current)? });
    }
    if name.ends_with("image-set") {
        let w = words(args.first()?);
        return url(w.first()?).or_else(|| Some(unquote(w.first()?))).map(Image::Url);
    }
    None
}

fn shadows(s: &str, u: &Units) -> Option<Vec<Shadow>> {
    if s == "none" {
        return Some(Vec::new());
    }
    let one = |s: &str| {
        let w = words(s);
        let n: Vec<f32> = w.iter().filter_map(|w| Len::parse(w, u)).map(|l| l.resolve(0.0)).collect();
        let at = |i: usize| n.get(i).copied().unwrap_or(0.0);
        (n.len() >= 2).then(|| Shadow { x: at(0), y: at(1), blur: at(2).max(0.0), spread: at(3), color: w.iter().find_map(|w| Color::parse(w)), inset: w.contains(&"inset") })
    };
    split(s, b',').into_iter().map(one).collect()
}

fn moves(s: &str, u: &Units) -> Option<Vec<Move>> {
    if s == "none" {
        return Some(Vec::new());
    }
    let mut out = Vec::new();
    for f in words(&s.replace(")", ") ")) {
        let (name, inner) = f.split_once('(')?;
        let a = split(inner.trim_end().strip_suffix(')')?, b',');
        let len = |i: usize| a.get(i).map_or(Some(Len::ZERO), |x| Len::parse(x, u));
        let num = |i: usize| a.get(i).and_then(|x| number(x));
        let deg = |i: usize| a.get(i).map_or(Some(0.0), |x| angle(x));
        out.push(match name {
            "translate" | "translate3d" => Move::Translate(len(0)?, len(1)?),
            "translatex" => Move::Translate(len(0)?, Len::ZERO),
            "translatey" => Move::Translate(Len::ZERO, len(0)?),
            "scale" | "scale3d" => Move::Scale(num(0)?, num(1).or(num(0))?),
            "scalex" => Move::Scale(num(0)?, 1.0),
            "scaley" => Move::Scale(1.0, num(0)?),
            "rotate" | "rotatez" => Move::Rotate(deg(0)?),
            "skew" => Move::Skew(deg(0)?, deg(1)?),
            "skewx" => Move::Skew(deg(0)?, 0.0),
            "skewy" => Move::Skew(0.0, deg(0)?),
            "matrix" => {
                let m: Vec<f32> = (0..6).map(num).collect::<Option<_>>()?;
                Move::Matrix([m[0], m[1], m[2], m[3], m[4], m[5]])
            }
            "matrix3d" => Move::Matrix([num(0)?, num(1)?, num(4)?, num(5)?, num(12)?, num(13)?]),
            // Tiefe sieht man in der Fläche nicht.
            "translatez" | "perspective" | "rotatex" | "rotatey" | "rotate3d" | "scalez" => continue,
            _ => return None,
        });
    }
    Some(out)
}

fn tracks(s: &str, u: &Units) -> Option<Vec<Track>> {
    if s == "none" {
        return Some(Vec::new());
    }
    let mut out = Vec::new();
    for w in words(s) {
        // Namen von Linien brauchen wir nicht.
        if w.starts_with('[') {
            continue;
        }
        if let Some(inner) = w.strip_prefix("repeat(").and_then(|r| r.strip_suffix(')')) {
            let (n, list) = inner.split_once(',')?;
            let list = tracks(list.trim(), u)?;
            match n.trim() {
                "auto-fill" => out.push(Track::Auto(false, list)),
                "auto-fit" => out.push(Track::Auto(true, list)),
                n => (0..n.parse::<usize>().ok()?.min(1000)).for_each(|_| out.extend(list.iter().cloned())),
            }
        } else if let Some(inner) = w.strip_prefix("minmax(").and_then(|r| r.strip_suffix(')')) {
            let p = split(inner, b',');
            let (a, b) = (tracks(p.first()?, u)?, tracks(p.get(1)?, u)?);
            out.push(Track::MinMax(Box::new(a.into_iter().next()?), Box::new(b.into_iter().next()?)));
        } else if let Some(n) = w.strip_suffix("fr").and_then(|n| n.parse::<f32>().ok()) {
            out.push(Track::Fr(n));
        } else if w.starts_with("fit-content(") {
            out.push(Track::Len(Len::Auto));
        } else {
            out.push(Track::Len(Len::parse(w, u)?));
        }
    }
    Some(out)
}

/// Zerlegt Kurzschreibweisen in Einzelwerte.
fn expand(name: &str, value: &str, out: &mut Vec<(String, String)>) {
    // Alte Schreibweisen mit Kürzel meinen dasselbe.
    if let Some(n) = name.strip_prefix("-webkit-").or(name.strip_prefix("-moz-")).filter(|n| ["transform", "transition", "animation", "box-shadow", "box-sizing", "flex", "justify-content", "align-", "mask"].iter().any(|p| n.starts_with(p))) {
        return expand(n, value, out);
    }
    if name == "mask" {
        let mut all = Vec::new();
        expand("background", value, &mut all);
        return out.extend(all.into_iter().filter(|a| ["image", "size", "position", "repeat"].iter().any(|n| a.0.ends_with(n))).map(|(n, v)| (n.replace("background", "mask"), v)));
    }
    let mut put = |n: &str, v: &str| out.push((n.into(), v.into()));
    let w = words(value);
    let global = w.len() == 1 && matches!(value.to_ascii_lowercase().as_str(), "inherit" | "initial" | "unset" | "revert" | "revert-layer");
    // 1 bis 4 Werte rundherum
    let four = |i: usize| -> &str {
        match (w.len(), i) {
            (0, _) => "",
            (1, _) => w[0],
            (_, 0) => w[0],
            (_, 1) => w[1],
            (2, 2) => w[0],
            (_, 2) => w[2],
            (4.., _) => w[3],
            _ => w[1],
        }
    };
    let axis = |n: &str| if n.contains("inline") { ["left", "right"] } else { ["top", "bottom"] };
    match name {
        "margin" | "padding" => (0..4).for_each(|i| put(&format!("{name}-{}", SIDES[i]), four(i))),
        "inset" => (0..4).for_each(|i| put(SIDES[i], four(i))),
        "border-width" | "border-style" | "border-color" => (0..4).for_each(|i| put(&format!("border-{}-{}", SIDES[i], &name[7..]), four(i))),
        "border-radius" | "-webkit-border-radius" | "-moz-border-radius" => {
            let w = words(value.split('/').next().unwrap_or(""));
            let at = |i: usize| w.get(i).or(w.get(i % 2)).or(w.first()).copied().unwrap_or("0");
            (0..4).for_each(|i| put(&format!("border-{}-radius", CORNERS[i]), at(i)));
        }
        "margin-inline" | "margin-block" | "padding-inline" | "padding-block" | "inset-inline" | "inset-block" => {
            let base = name.split('-').next().unwrap_or("");
            for (i, s) in axis(name).iter().enumerate() {
                let v = w.get(i).or(w.first()).copied().unwrap_or("");
                put(&if base == "inset" { s.to_string() } else { format!("{base}-{s}") }, v);
            }
        }
        n if (n.starts_with("margin-") || n.starts_with("padding-") || n.starts_with("inset-") || n.starts_with("border-")) && (n.contains("-inline") || n.contains("-block")) => {
            let side = |start: bool| axis(n)[usize::from(!start)];
            let base = n.split('-').next().unwrap_or("");
            let tail = ["-width", "-style", "-color"].into_iter().find(|t| n.ends_with(t)).unwrap_or("");
            let ends: &[bool] = if n.contains("-start") { &[true] } else if n.contains("-end") { &[false] } else { &[true, false] };
            for s in ends {
                let long = if base == "inset" { side(*s).to_string() } else { format!("{base}-{}{tail}", side(*s)) };
                expand(&long, value, out);
            }
        }
        "border-start-start-radius" => put("border-top-left-radius", value),
        "border-start-end-radius" => put("border-top-right-radius", value),
        "border-end-end-radius" => put("border-bottom-right-radius", value),
        "border-end-start-radius" => put("border-bottom-left-radius", value),
        "inline-size" => put("width", value),
        "block-size" => put("height", value),
        "min-inline-size" => put("min-width", value),
        "max-inline-size" => put("max-width", value),
        "min-block-size" => put("min-height", value),
        "max-block-size" => put("max-height", value),
        "border" | "border-top" | "border-right" | "border-bottom" | "border-left" | "outline" => {
            let sides: Vec<String> = if name == "border" { SIDES.iter().map(|s| format!("border-{s}")).collect() } else { vec![name.into()] };
            let (mut width, mut style, mut col) = ("medium", "none", "currentcolor");
            if global {
                (width, style, col) = (value, value, value);
            } else {
                for x in &w {
                    let l = x.to_ascii_lowercase();
                    if line(&l).is_some() {
                        style = x;
                    } else if l == "currentcolor" || Color::parse(&l).is_some() {
                        col = x;
                    } else {
                        width = x;
                    }
                }
            }
            for s in sides {
                put(&format!("{s}-width"), width);
                put(&format!("{s}-style"), style);
                put(&format!("{s}-color"), col);
            }
        }
        "overflow" => {
            put("overflow-x", w.first().unwrap_or(&""));
            put("overflow-y", w.last().unwrap_or(&""));
        }
        "background" if global => ["color", "image", "size", "position", "repeat", "clip"].iter().for_each(|p| put(&format!("background-{p}"), value)),
        "background" => {
            let layers = split(value, b',');
            let (mut img, mut pos, mut size, mut rep, mut col) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), "transparent".to_string());
            let mut clip = "border-box";
            for layer in &layers {
                let spaced = spread_slash(layer);
                let (mut p, mut s, mut r, mut i, mut after) = (Vec::new(), Vec::new(), Vec::new(), "none".to_string(), false);
                for x in words(&spaced) {
                    let l = x.to_ascii_lowercase();
                    match l.as_str() {
                        "/" => after = true,
                        "scroll" | "fixed" | "local" | "border-box" | "padding-box" | "content-box" => {}
                        "text" => clip = "text",
                        l if l.starts_with("repeat") || l == "no-repeat" || l == "round" || l == "space" => r.push(l.to_string()),
                        l if l.contains("gradient(") || l.starts_with("url(") || l.contains("image-set(") => i = x.to_string(),
                        "none" => {}
                        l if l == "currentcolor" || Color::parse(l).is_some() => col = l.to_string(),
                        l if after => s.push(l.to_string()),
                        l => p.push(l.to_string()),
                    }
                }
                let or = |v: Vec<String>, d: &str| if v.is_empty() { d.to_string() } else { v.join(" ") };
                img.push(i);
                pos.push(or(p, "0% 0%"));
                size.push(or(s, "auto"));
                rep.push(or(r, "repeat"));
            }
            put("background-color", &col);
            put("background-image", &if img.iter().all(|i| i == "none") { "none".into() } else { img.join(",") });
            put("background-position", &pos.join(","));
            put("background-size", &size.join(","));
            put("background-repeat", &rep.join(","));
            put("background-clip", clip);
        }
        "font" => {
            if global || w.len() < 2 {
                return if global { ["font-style", "font-weight", "font-size", "line-height", "font-family"].iter().for_each(|n| put(n, value)) };
            }
            let Some(i) = w.iter().position(|x| x.starts_with(|c: char| c.is_ascii_digit() || c == '.') && !x.chars().all(|c| c.is_ascii_digit()) || x.contains("small") && *x != "small-caps" || x.contains("large") || *x == "medium" || x.starts_with("calc(") || x.starts_with("clamp(")) else { return };
            put("font-style", if w[..i].iter().any(|x| *x == "italic" || *x == "oblique") { "italic" } else { "normal" });
            put("font-weight", w[..i].iter().find(|x| matches!(**x, "bold" | "bolder" | "lighter") || x.chars().all(|c| c.is_ascii_digit())).unwrap_or(&"normal"));
            let spaced = spread_slash(&w[i..].join(" "));
            let rest = words(&spaced);
            put("font-size", rest[0]);
            let has = rest.get(1) == Some(&"/");
            put("line-height", if has { rest.get(2).unwrap_or(&"normal") } else { "normal" });
            put("font-family", &rest[if has { 3.min(rest.len()) } else { 1 }..].join(" "));
        }
        "list-style" => {
            let t = w.iter().find(|x| !matches!(**x, "inside" | "outside") && !x.starts_with("url("));
            put("list-style-type", t.unwrap_or(&"disc"));
        }
        "text-decoration" => {
            put("text-decoration-line", value);
            let c = w.iter().find(|x| Color::parse(x).is_some());
            c.into_iter().for_each(|c| put("text-decoration-color", c));
        }
        "flex" => {
            let (g, s, b) = match value {
                _ if global => (value, value, value),
                "none" => ("0", "0", "auto"),
                "auto" => ("1", "1", "auto"),
                _ => {
                    let nums: Vec<&str> = w.iter().filter(|x| x.parse::<f32>().is_ok()).copied().collect();
                    let basis = w.iter().find(|x| x.parse::<f32>().is_err()).copied();
                    let zero = nums.get(2).copied();
                    (nums.first().copied().unwrap_or("1"), nums.get(1).copied().unwrap_or("1"), basis.or(zero).unwrap_or("0%"))
                }
            };
            put("flex-grow", g);
            put("flex-shrink", s);
            put("flex-basis", b);
        }
        "flex-flow" => {
            let dir = w.iter().find(|x| x.starts_with("row") || x.starts_with("column"));
            put("flex-direction", dir.unwrap_or(&"row"));
            put("flex-wrap", w.iter().find(|x| x.contains("wrap")).unwrap_or(&"nowrap"));
        }
        "gap" | "grid-gap" => {
            put("row-gap", w.first().unwrap_or(&""));
            put("column-gap", w.last().unwrap_or(&""));
        }
        "grid-row-gap" => put("row-gap", value),
        "grid-column-gap" => put("column-gap", value),
        "place-items" | "place-content" | "place-self" => {
            put(&format!("align-{}", &name[6..]), w.first().unwrap_or(&""));
            put(&format!("justify-{}", &name[6..]), w.last().unwrap_or(&""));
        }
        "grid-column" | "grid-row" => {
            let p = split(value, b'/');
            put(&format!("{name}-start"), p[0]);
            put(&format!("{name}-end"), p.get(1).unwrap_or(&"auto"));
        }
        "grid-area" => {
            let p = split(value, b'/');
            if p.len() == 1 && p[0].parse::<i32>().is_err() && p[0] != "auto" {
                return put("grid-area-name", p[0]);
            }
            for (i, n) in ["grid-row-start", "grid-column-start", "grid-row-end", "grid-column-end"].iter().enumerate() {
                put(n, p.get(i).unwrap_or(&"auto"));
            }
        }
        "grid-template" | "grid" => {
            if value.contains(['"', '\'']) {
                put("grid-template-areas", value);
                let (rows, cols) = split(value, b'/').split_first().map(|(r, c)| (r.to_string(), c.join(""))).unwrap_or_default();
                let mut sizes = Vec::new();
                let mut open = false;
                for x in words(&rows) {
                    if x.starts_with(['"', '\'']) {
                        if open {
                            sizes.push("auto");
                        }
                        open = true;
                    } else if !x.starts_with('[') {
                        sizes.push(x);
                        open = false;
                    }
                }
                put("grid-template-rows", &sizes.join(" "));
                if !cols.is_empty() {
                    put("grid-template-columns", &cols);
                }
            } else if let [r, c] = split(value, b'/')[..] {
                put("grid-template-rows", r);
                put("grid-template-columns", c);
            }
        }
        _ => put(name.strip_prefix("-webkit-").filter(|n| KNOWN.contains(n)).unwrap_or(name), value),
    }
}

/// Setzt Leerzeichen um `/` außerhalb von Klammern und Anführungszeichen.
fn spread_slash(s: &str) -> String {
    split(s, b'/').join(" / ")
}

/// Ersetzt `var(--x, Ersatz)`. Nichts, wenn eine Variable fehlt oder sich selbst meint.
fn substitute(value: &str, vars: &HashMap<String, String>, depth: usize) -> Option<String> {
    let Some(at) = value.find("var(") else { return Some(value.into()) };
    if depth > 24 || value.len() > 100_000 {
        return None;
    }
    let inner = &value[at + 4..];
    let mut level = 1;
    let end = inner.char_indices().find(|(_, c)| {
        level += match c {
            '(' => 1,
            ')' => -1,
            _ => 0,
        };
        level == 0
    })?;
    let body = &inner[..end.0];
    let (name, fallback) = body.split_once(',').map_or((body, None), |(n, f)| (n, Some(f)));
    let found = vars.get(name.trim()).and_then(|v| substitute(v, vars, depth + 1)).filter(|v| v != "initial");
    let new = found.or_else(|| substitute(fallback?.trim(), vars, depth + 1))?;
    let rest = substitute(&inner[end.0 + 1..], vars, depth)?;
    Some(format!("{}{new}{rest}", &value[..at]))
}

// ---------- Regeln sammeln ----------

/// Einfaches, schnelles Mischen für Namen aus der Seite
#[derive(Default)]
pub struct Quick(u64);

impl Hasher for Quick {
    fn write(&mut self, bytes: &[u8]) {
        for c in bytes.chunks(8) {
            let mut b = [0; 8];
            b[..c.len()].copy_from_slice(c);
            self.write_u64(u64::from_le_bytes(b));
        }
    }
    fn write_u8(&mut self, n: u8) {
        self.write_u64(u64::from(n));
    }
    fn write_u32(&mut self, n: u32) {
        self.write_u64(u64::from(n));
    }
    fn write_usize(&mut self, n: usize) {
        self.write_u64(n as u64);
    }
    fn write_u64(&mut self, n: u64) {
        self.0 = (self.0.rotate_left(5) ^ n).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
    fn finish(&self) -> u64 {
        self.0 ^ self.0 >> 29
    }
}

pub type Fast<K, V> = HashMap<K, V, BuildHasherDefault<Quick>>;

/// Eine Angabe, zerlegt in ihre Einzelwerte
type Longs = Vec<(String, String)>;

struct Entry {
    rule: Rule,
    /// Grundregeln verlieren gegen alles von der Seite.
    page: bool,
    needs: Vec<u32>,
    /// Fertig zerlegt, wo kein `var()` erst am Element aufgelöst werden muss
    longs: OnceCell<Vec<Option<Longs>>>,
}

fn ready(d: &Decl) -> Option<Longs> {
    if d.name.starts_with("--") || d.name == "color-scheme" || d.value.contains("var(") || d.value.contains("light-dark(") {
        return None;
    }
    let mut l = Vec::new();
    expand(&d.name, d.value.trim(), &mut l);
    Some(l)
}

/// Die Regeln, geordnet danach, woran sie am Element hängen
#[derive(Default)]
struct Index {
    id: Fast<String, Vec<u32>>,
    class: Fast<String, Vec<u32>>,
    tag: Fast<String, Vec<u32>>,
    attr: Fast<String, Vec<u32>>,
    any: Vec<u32>,
}

/// Eine Angabe und, falls schon bekannt, ihre Einzelwerte
type Given<'a> = (&'a Decl, Option<&'a Longs>);

#[derive(Default)]
pub struct Styler {
    /// In der Reihenfolge, in der sie sich überstimmen
    entries: Vec<Entry>,
    /// Regeln für Elemente und für Zusätze wie `::before`
    index: [Index; 2],
    pub keyframes: HashMap<String, Vec<(f32, Vec<Decl>)>>,
    pub hover: bool,
    /// Eindeutige Nummer
    pub no: u64,
    spread: OnceCell<Spread>,
    /// Eigenschaften, die irgendwo ausdrücklich `inherit` heißen
    passed: OnceCell<Vec<String>>,
}

impl Styler {
    pub fn new(sheets: &[Rc<Sheet>], env: &Env) -> Styler {
        thread_local!(static BASE: Rc<Sheet> = Rc::new(css::parse(include_str!("grund.css"))));
        thread_local!(static NO: std::cell::Cell<u64> = const { std::cell::Cell::new(0) });
        let mut s = Styler { no: NO.replace(NO.get() + 1), ..Styler::default() };
        BASE.with(|b| s.add(b, env, false));
        for sheet in sheets {
            s.add(sheet, env, true);
        }
        s.entries.sort_by_key(|e| (e.page, e.rule.selector.weight));
        for (i, e) in s.entries.iter().enumerate() {
            let (index, i) = (&mut s.index[usize::from(e.rule.selector.pseudo.is_some())], i as u32);
            match e.rule.selector.key() {
                Key::Id(k) => index.id.entry(k.into()).or_default().push(i),
                Key::Class(k) => index.class.entry(k.into()).or_default().push(i),
                Key::Tag(k) => index.tag.entry(k.into()).or_default().push(i),
                Key::Attr(k) => index.attr.entry(k.into()).or_default().push(i),
                Key::Any => index.any.push(i),
            }
        }
        s
    }

    fn add(&mut self, sheet: &Sheet, env: &Env, page: bool) {
        let mut seen: HashMap<&[String], bool> = HashMap::new();
        for r in &sheet.rules {
            if !*seen.entry(&r.media).or_insert_with(|| r.media.iter().all(|m| media(m, env))) {
                continue;
            }
            self.hover |= page && r.selector.uses_hover();
            self.entries.push(Entry { rule: r.clone(), page, needs: r.selector.needs(), longs: OnceCell::new() });
        }
        self.keyframes.extend(sheet.keyframes.iter().map(|(k, v)| (k.clone(), v.clone())));
    }

    pub fn spread(&self) -> &Spread {
        self.spread.get_or_init(|| {
            let mut out = Spread::default();
            self.entries.iter().for_each(|e| e.rule.selector.spread(0, &mut out));
            out
        })
    }

    /// Sehen Kinder unter beiden Stilen gleich aus?
    pub fn passes_same(&self, a: &Style, b: &Style) -> bool {
        if !a.vars.same(&b.vars) {
            return false;
        }
        let names = self.passed.get_or_init(|| {
            let all = || self.entries.iter().flat_map(|e| e.rule.decls.iter());
            let hidden = all().any(|d| d.name.starts_with("--") && d.value.contains("inherit"));
            let mut l: Vec<String> = all().filter(|d| !d.name.starts_with("--") && (d.value.contains("inherit") || (hidden && d.value.contains("var(")))).flat_map(|d| {
                let mut l = Vec::new();
                expand(&d.name, "inherit", &mut l);
                l
            }).map(|l| l.0).collect();
            l.sort();
            l.dedup();
            l
        });
        let kid = |s: &Style| {
            let mut k = s.child();
            names.iter().for_each(|n| k.copy(n, s));
            k
        };
        kid(a) == kid(b)
    }

    /// Welche Regeln treffen, in der Reihenfolge, in der sie sich überstimmen. `above` siebt nach den Vorfahren.
    /// Kommt eine der Regeln von der Seite und nicht vom Browser?
    pub fn is_page(&self, list: &[u32]) -> bool {
        list.iter().any(|i| self.entries[*i as usize].page)
    }

    pub fn rules(&self, dom: &Dom, id: Id, pseudo: Option<&str>, above: &Sieve, env: &Env) -> Vec<u32> {
        let index = &self.index[usize::from(pseudo.is_some())];
        let mut list: Vec<u32> = Vec::new();
        let mut look = |l: &[u32]| {
            list.extend(l.iter().copied().filter(|i| {
                let e = &self.entries[*i as usize];
                above.may(&e.needs) && e.rule.selector.pseudo.as_deref() == pseudo && e.rule.selector.matches(dom, id, env)
            }));
        };
        look(&index.any);
        if let Some(l) = index.tag.get(dom.tag(id)) {
            look(l);
        }
        if let Some(l) = dom.attr(id, "id").and_then(|i| index.id.get(i)) {
            look(l);
        }
        for c in dom.attr(id, "class").unwrap_or("").split_ascii_whitespace() {
            if let Some(l) = index.class.get(c) {
                look(l);
            }
        }
        if !index.attr.is_empty() {
            for (k, l) in dom.attrs(id).iter().filter_map(|a| index.attr.get_key_value(&a.0)) {
                // `%host` steht nicht am Element.
                debug_assert!(k != "%host");
                look(l);
            }
            if let Some(l) = index.attr.get("%host").filter(|_| dom.shadow(id).is_some()) {
                look(l);
            }
        }
        list.sort_unstable();
        list.dedup();
        list
    }

    /// Die fertigen Werte eines Elements oder eines seiner Zusätze wie `::before`.
    pub fn style(&self, dom: &Dom, id: Id, pseudo: Option<&str>, parent: &Style, root: f32, env: &Env) -> Style {
        let mut above = Sieve::default();
        dom.ancestors(id).for_each(|a| above.add(dom, a));
        self.finish(dom, id, pseudo, &self.rules(dom, id, pseudo, &above, env), &if pseudo.is_none() { hints(dom, id) } else { Vec::new() }, parent, root, env)
    }

    /// Rechnet die Werte aus den passenden Regeln und den Angaben am Element selbst aus.
    pub fn finish(&self, dom: &Dom, id: Id, pseudo: Option<&str>, list: &[u32], hints: &[Decl], parent: &Style, root: f32, env: &Env) -> Style {
        let inline = if pseudo.is_none() { dom.attr(id, "style").map(css::declarations).unwrap_or_default() } else { Vec::new() };
        let split_at = list.iter().position(|i| self.entries[*i as usize].page).unwrap_or(list.len());
        let rules = |r: std::ops::Range<usize>| {
            list[r].iter().flat_map(|i| {
                let e = &self.entries[*i as usize];
                let longs = e.longs.get_or_init(|| e.rule.decls.iter().map(ready).collect());
                e.rule.decls.iter().zip(longs).map(|(d, l)| (d, l.as_ref()))
            })
        };
        fn raw(d: &Decl) -> Given<'_> {
            (d, None)
        }
        let all: Vec<Given> = rules(0..split_at).chain(hints.iter().map(raw)).chain(rules(split_at..list.len())).chain(inline.iter().map(raw)).collect();
        let mut ordered: Vec<Given> = all.iter().filter(|d| !d.0.important).copied().collect();
        ordered.extend(all.iter().filter(|d| d.0.important));
        let mut style = self.apply(&ordered, parent, root, env);
        if pseudo.is_none() && dom.tag(id) == "html" {
            style.position = if style.is_out_of_flow() { Position::Static } else { style.position };
        }
        style
    }

    /// Ein Schritt einer Animation: Werte über dem fertigen Stil, dazu die Namen der gesetzten Eigenschaften
    pub fn patch(&self, base: &Style, decls: &[Decl], parent: &Style, root: f32, env: &Env) -> (Style, Vec<String>) {
        let mut s = base.clone();
        let mut longs = Vec::new();
        for d in decls.iter().filter(|d| !d.name.starts_with("--") && !d.name.contains("animation")) {
            if let Some(v) = substitute(&d.value, &s.vars, 0).map(|v| light_dark(v, s.dark)) {
                expand(&d.name, v.trim(), &mut longs);
            }
        }
        let u = |em: f32| Units { em, rem: root, width: env.width, height: env.height };
        for (n, v) in longs.iter().filter(|l| l.0 == "font-size") {
            s.set(n, v, &u(parent.font_size), parent);
        }
        let u = u(s.font_size);
        for (n, v) in longs.iter().filter(|l| l.0 != "font-size") {
            s.set(n, v, &u, parent);
        }
        (s, longs.into_iter().map(|l| l.0).collect())
    }

    fn apply(&self, decls: &[Given], parent: &Style, root: f32, env: &Env) -> Style {
        let mut s = parent.child();
        if decls.iter().any(|d| d.0.name.starts_with("--")) {
            let vars = Rc::make_mut(&mut s.vars.0);
            for d in decls.iter().map(|d| d.0).filter(|d| d.name.starts_with("--")) {
                match d.value.as_str() {
                    "initial" => drop(vars.remove(&d.name)),
                    "inherit" | "unset" => {
                        if let Some(v) = parent.vars.get(&d.name) {
                            vars.insert(d.name.clone(), v.clone());
                        }
                    }
                    v => drop(vars.insert(d.name.clone(), v.into())),
                }
            }
        }
        for d in decls.iter().map(|d| d.0).filter(|d| d.name == "color-scheme") {
            if let Some(v) = substitute(&d.value, &s.vars, 0) {
                s.dark = scheme(&v, env, parent.dark);
            }
        }
        if s.dark && !parent.dark && s.color == Color(0, 0, 0, 255) {
            s.color = Color(255, 255, 255, 255);
        }
        let late: Vec<Longs> = decls.iter().filter(|d| d.1.is_none()).map(|(d, _)| {
            let mut l = Vec::new();
            if !d.name.starts_with("--") && d.name != "color-scheme" {
                if let Some(v) = substitute(&d.value, &s.vars, 0).map(|v| light_dark(v, s.dark)) {
                    expand(&d.name, v.trim(), &mut l);
                }
            }
            l
        }).collect();
        let mut rest = late.iter();
        let longs: Vec<&(String, String)> = decls.iter().filter_map(|d| d.1.or_else(|| rest.next())).flatten().collect();
        // Schriftgröße und Farbe zuerst: Andere Werte rechnen damit.
        let units = |em: f32| Units { em, rem: root, width: env.width, height: env.height };
        for (n, v) in longs.iter().filter(|l| l.0 == "font-size") {
            s.set(n, v, &units(parent.font_size), parent);
        }
        let u = units(s.font_size);
        for (n, v) in longs.iter().filter(|l| l.0 == "color") {
            s.set(n, v, &u, parent);
        }
        for (n, v) in longs.iter().filter(|l| !matches!(l.0.as_str(), "font-size" | "color")) {
            s.set(n, v, &u, parent);
        }
        // Unterstreichungen reichen nicht in eigenständige Kästen hinein.
        let own = matches!(s.display, Display::InlineBlock | Display::InlineFlex | Display::InlineGrid | Display::InlineTable) || s.is_out_of_flow() || s.float != Side::None;
        if longs.iter().any(|l| l.0 == "text-decoration-line") {
            if !longs.iter().any(|l| l.0 == "text-decoration-color") {
                s.decoration_color = None;
            }
        } else if own {
            (s.underline, s.strike) = (false, false);
        }
        // Angaben, nach denen sich nichts bewegt, kosten sonst bei jedem Element Zeit.
        if s.transition.as_ref().is_some_and(|t| t.names.iter().all(|n| n == "none") && !t.names.is_empty() || t.dur.iter().all(|d| *d <= 0.0) && t.delay.iter().all(|d| *d <= 0.0)) {
            s.transition = None;
        }
        if s.transition.as_ref().is_some_and(|t| t.names.is_empty()) {
            s.transition = s.transition.take().map(|t| Rc::new(Timing { names: vec!["all".into()], ..(*t).clone() }));
        }
        if s.animation.as_ref().is_some_and(|t| t.names.iter().all(|n| n == "none")) {
            s.animation = None;
        }
        // Wer aus dem Fluss genommen ist, steht für sich.
        if s.is_out_of_flow() || s.float != Side::None {
            if s.is_out_of_flow() {
                s.float = Side::None;
            }
            s.display = blockify(s.display);
        }
        // Nur eine Richtung sichtbar zu lassen geht nicht.
        if s.overflow_x == Overflow::Visible && s.overflow_y != Overflow::Visible {
            s.overflow_x = Overflow::Scroll;
        } else if s.overflow_y == Overflow::Visible && s.overflow_x != Overflow::Visible {
            s.overflow_y = Overflow::Scroll;
        }
        s
    }
}

pub fn blockify(d: Display) -> Display {
    match d {
        Display::Inline | Display::InlineBlock | Display::Rows | Display::Row | Display::Cell | Display::Caption => Display::Block,
        Display::InlineFlex => Display::Flex,
        Display::InlineGrid => Display::Grid,
        Display::InlineTable => Display::Table,
        d => d,
    }
}

/// Alte Attribute wie `width` und `bgcolor` zählen als schwächste Regeln der Seite.
/// Alte Attribute wie `width` oder `bgcolor`, die wie Regeln wirken
pub fn hints(dom: &Dom, id: Id) -> Vec<Decl> {
    let mut out = Vec::new();
    let mut put = |n: &str, v: String| out.push(Decl { name: n.into(), value: v, important: false });
    let tag = dom.tag(id);
    let size = |v: &str| {
        let v = v.trim();
        let n = v.trim_end_matches(|c: char| !c.is_ascii_digit());
        n.parse::<f32>().ok().map(|n| format!("{n}{}", if v.ends_with('%') { "%" } else { "px" }))
    };
    let attr = |n: &str| dom.attr(id, n);
    if matches!(tag, "img" | "table" | "td" | "th" | "video" | "canvas" | "iframe" | "embed" | "object" | "hr" | "svg" | "tr" | "input") && (tag != "input" || attr("type") == Some("image")) {
        for n in ["width", "height"] {
            attr(n).and_then(size).into_iter().for_each(|v| put(n, v));
        }
        if let (Some(w), Some(h)) = (attr("width").and_then(|w| w.parse::<f32>().ok()), attr("height").and_then(|h| h.parse::<f32>().ok())) {
            if matches!(tag, "img" | "video") && w > 0.0 && h > 0.0 {
                put("aspect-ratio", format!("{w} / {h}"));
            }
        }
    }
    let old = |v: &str| if v.len() == 6 && v.chars().all(|c| c.is_ascii_hexdigit()) { format!("#{v}") } else { v.to_string() };
    if let Some(c) = attr("bgcolor") {
        put("background-color", old(c));
    }
    if let Some(a) = attr("align") {
        match (tag, a.to_ascii_lowercase().as_str()) {
            ("img" | "table", s @ ("left" | "right")) => put("float", s.into()),
            ("table", "center") => {
                put("margin-left", "auto".into());
                put("margin-right", "auto".into());
            }
            ("img", "middle") => put("vertical-align", "middle".into()),
            (_, s @ ("left" | "right" | "center" | "justify")) => put("text-align", s.into()),
            _ => {}
        }
    }
    if matches!(tag, "td" | "th" | "tr" | "tbody" | "thead") {
        attr("valign").into_iter().for_each(|v| put("vertical-align", v.to_ascii_lowercase()));
        attr("nowrap").into_iter().for_each(|_| put("white-space", "nowrap".into()));
        // Rand und Abstand der Zellen stehen an der Tabelle.
        if matches!(tag, "td" | "th") {
            if let Some(t) = dom.ancestors(id).find(|a| dom.tag(*a) == "table") {
                if let Some(p) = dom.attr(t, "cellpadding").and_then(size) {
                    put("padding", p);
                }
                if dom.attr(t, "border").is_some_and(|b| b != "0") {
                    put("border", "1px solid #808080".into());
                }
            }
        }
    }
    match tag {
        "table" => {
            attr("cellspacing").and_then(size).into_iter().for_each(|v| put("border-spacing", v));
            if let Some(b) = attr("border").filter(|b| *b != "0") {
                put("border", format!("{} solid #808080", size(b).unwrap_or("1px".into())));
            }
        }
        "font" => {
            attr("color").into_iter().for_each(|c| put("color", old(c)));
            attr("face").into_iter().for_each(|f| put("font-family", f.into()));
            if let Some(n) = attr("size").and_then(|s| s.trim_start_matches('+').parse::<i32>().ok().map(|n| if s.starts_with(['+', '-']) { 3 + n } else { n })) {
                put("font-size", ["10px", "13px", "16px", "18px", "24px", "32px", "48px"][(n - 1).clamp(0, 6) as usize].into());
            }
        }
        "body" => {
            attr("text").into_iter().for_each(|c| put("color", old(c)));
            attr("background").into_iter().for_each(|u| put("background-image", format!("url(\"{u}\")")));
        }
        "ol" => {
            if let Some(t) = attr("type").and_then(|t| [("a", "lower-alpha"), ("A", "upper-alpha"), ("i", "lower-roman"), ("I", "upper-roman")].iter().find(|x| x.0 == t)) {
                put("list-style-type", t.1.into());
            }
        }
        "textarea" => {
            attr("cols").and_then(|c| c.parse::<f32>().ok()).into_iter().for_each(|c| put("width", format!("{}px", c * 8.0 + 20.0)));
            attr("rows").and_then(|c| c.parse::<f32>().ok()).into_iter().for_each(|c| put("height", format!("{}px", c * 16.0 + 6.0)));
        }
        "input" => {
            let text = !matches!(attr("type").unwrap_or("text"), "submit" | "button" | "reset" | "checkbox" | "radio" | "image" | "range" | "file" | "color");
            attr("size").filter(|_| text).and_then(|c| c.parse::<f32>().ok()).into_iter().for_each(|c| put("width", format!("calc({}em + 6px)", c * 0.55 + 0.95)));
        }
        _ => {}
    }
    out
}

fn four(l: &[&str], u: &Units) -> Option<[Len; 4]> {
    let v: Vec<Len> = l.iter().map(|w| Len::parse(w, u)).collect::<Option<_>>()?;
    let at = |i: usize| v.get(i).cloned();
    let (a, b) = (at(0)?, at(1).or(at(0))?);
    Some([a.clone(), b.clone(), at(2).unwrap_or(a), at(3).unwrap_or(b)])
}

fn cut(l: &str, v: &str, u: &Units) -> Option<Cut> {
    let i = l.find('(')?;
    let end = l.rfind(')')?;
    let (name, body) = (l[..i].trim(), l.get(i + 1..end)?.trim());
    let w = words(body);
    Some(match name.rsplit(' ').next()? {
        "inset" => {
            let k = w.iter().position(|x| *x == "round").unwrap_or(w.len());
            let round = w.get(k + 1..).unwrap_or(&[]).split(|x| *x == "/").next().unwrap_or(&[]);
            Cut::Inset(four(&w[..k], u)?, if round.is_empty() { std::array::from_fn(|_| Len::ZERO) } else { four(round, u)? })
        }
        k @ ("circle" | "ellipse") => {
            let at = w.iter().position(|x| *x == "at").unwrap_or(w.len());
            let mid = if at < w.len() { place(&w[at + 1..].join(" "), u)? } else { place("50% 50%", u)? };
            let r: Vec<Len> = w[..at].iter().filter(|x| !x.ends_with("-side")).map(|x| Len::parse(x, u)).collect::<Option<_>>()?;
            Cut::Ellipse(k == "circle", r.first().map(|a| (a.clone(), r.get(1).unwrap_or(a).clone())), mid)
        }
        "polygon" => {
            let mut parts = split(body, b',');
            let odd = parts.first() == Some(&"evenodd");
            if odd || parts.first() == Some(&"nonzero") {
                parts.remove(0);
            }
            Cut::Polygon(odd, parts.iter().map(|p| words(p).as_slice().first_chunk::<2>().and_then(|[a, b]| Some((Len::parse(a, u)?, Len::parse(b, u)?)))).collect::<Option<_>>()?)
        }
        "path" => Cut::Path(v.get(i + 1..end)?.split(['"', '\'']).nth(1)?.to_string()),
        _ => return None,
    })
}

/// `rect(oben, rechts, unten, links)`; `auto` heißt: bis zum Rand
fn edges(l: &str, u: &Units) -> Option<[Option<f32>; 4]> {
    let body = l.strip_prefix("rect(")?.strip_suffix(')')?.replace(',', " ");
    let v: Vec<Option<f32>> = words(&body).iter().map(|w| if *w == "auto" { Some(None) } else { Len::parse(w, u).map(|l| Some(l.resolve(0.0))) }).collect::<Option<_>>()?;
    v.try_into().ok()
}

fn scheme(v: &str, env: &Env, parent: bool) -> bool {
    let v = v.to_ascii_lowercase();
    if matches!(v.trim(), "inherit" | "unset") { parent } else { v.contains("dark") && (env.dark || !v.contains("light")) }
}

/// Setzt für jedes `light-dark(a, b)` den Wert ein, der zum Farbschema passt.
fn light_dark(mut v: String, dark: bool) -> String {
    while let Some(i) = v.find("light-dark(") {
        let from = i + 11;
        let (mut depth, mut comma, mut end) = (0, None, v.len());
        for (k, c) in v[from..].char_indices() {
            match c {
                '(' => depth += 1,
                ')' if depth == 0 => {
                    end = from + k;
                    break;
                }
                ')' => depth -= 1,
                ',' if depth == 0 && comma.is_none() => comma = Some(from + k),
                _ => {}
            }
        }
        let c = comma.unwrap_or(end);
        let pick = if dark { v.get(c + 1..end).unwrap_or("") } else { &v[from..c] };
        v = format!("{}{}{}", &v[..i], pick.trim(), v.get(end + 1..).unwrap_or(""));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dom::ROOT;

    fn styled(html: &str, id: &str) -> Style {
        let dom = crate::html::parse(html);
        let env = Env { width: 1000.0, height: 800.0, ..Env::default() };
        let sheets: Vec<Sheet> = dom.descendants(ROOT).filter(|n| dom.tag(*n) == "style").map(|n| css::parse(&dom.text(n))).collect();
        let styler = Styler::new(&sheets.iter().cloned().map(Rc::new).collect::<Vec<_>>(), &env);
        let target = dom.by_id(id).unwrap();
        let mut path: Vec<Id> = dom.ancestors(target).filter(|a| *a != ROOT).collect();
        path.reverse();
        let mut s = Style::initial();
        for n in path.into_iter().chain([target]) {
            s = styler.style(&dom, n, None, &s, 16.0, &env);
        }
        s
    }

    #[test]
    fn cascade_picks_the_strongest_rule() {
        let s = styled("<style>#x{color:red} .a.b{color:blue;margin:1px 2px} p{color:green!important;margin-left:9px;display:flex} div{color:#123;font-size:20px}</style><div><p id=x class='a b' style='padding:1em;color:pink'>", "x");
        assert_eq!((s.color, s.display, s.font_size), (Color(0, 128, 0, 255), Display::Flex, 20.0));
        assert_eq!((s.margin[0].clone(), s.margin[3].clone(), s.padding[1].clone()), (Len::px(1.0), Len::px(2.0), Len::px(20.0)));
        let s = styled("<style>*{margin:0} a{color:inherit;text-decoration:none}</style><p style='color:teal'><a id=x href=/>", "x");
        assert_eq!((s.color, s.underline), (Color(0, 128, 128, 255), false));
        assert_eq!(styled("<h1 id=x>", "x").font_size, 32.0);
        assert_eq!(styled("<table width='50%' bgcolor=ff0000 cellpadding=3><tr><td id=x align=center>", "x").padding[0], Len::px(3.0));
    }

    #[test]
    fn variables_shorthands_and_defaults() {
        let s = styled("<style>:root{--a:10px;--b:calc(var(--a) * 2);--c:var(--c)} #x{width:var(--b);height:var(--fehlt, 5px);top:var(--c);border:var(--a) solid;color:#abc;background:url('a;b.png') no-repeat center / cover, linear-gradient(to right, red, blue 50%) #fff;font:italic 700 12px/1.5 'Segoe UI', Arial;flex:2;border-radius:4px 8px;margin-inline:auto;grid-area:kopf}</style><p id=x>", "x");
        assert_eq!((&s.width, &s.height, &s.inset[0], s.border(2)), (&Len::px(20.0), &Len::px(5.0), &Len::Auto, 10.0));
        assert_eq!((s.border_color[0], s.background, s.images.len()), (None, Color::WHITE, 2));
        assert_eq!((s.images[0].clone(), s.bg_size[0].clone(), s.bg_repeat[0]), (Image::Url("a;b.png".into()), BgSize::Cover, (false, false)));
        assert!(matches!(&s.images[1], Image::Linear { angle: 90.0, stops, .. } if stops[1].1 == Some(Len::Of(0.0, 0.5))));
        assert_eq!((s.font_family[0].as_str(), s.font_size, s.font_weight, s.italic, s.line_height), ("segoe ui", 12.0, 700, true, LineHeight::Times(1.5)));
        assert_eq!((s.grow, s.basis, s.radius[1].clone(), s.radius[2].clone(), s.margin[3].clone()), (2.0, Len::Of(0.0, 0.0), Len::px(8.0), Len::px(4.0), Len::Auto));
        assert_eq!(s.area.as_deref(), Some("kopf"));
        let s = styled("<p id=x style='grid-template-columns:repeat(2, 1fr) minmax(10px, auto);box-shadow:0 1px 2px rgba(0,0,0,.5), inset 1px 1px red;transform:translate(-50%, 2px) rotate(45deg);position:absolute;display:inline;aspect-ratio:16/9;overflow-x:auto'>", "x");
        assert_eq!((s.columns.len(), s.shadow.len(), s.shadow[1].inset, s.transform.len(), s.display), (3, 2, true, 2, Display::Block));
        assert_eq!((s.ratio, s.overflow_y), (Some(16.0 / 9.0), Overflow::Scroll));
    }
}
