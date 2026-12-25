//! Übersetzt Tasten und Mauszeiger zwischen tao und Servo.

use keyboard_types::{Code, Key, KeyState, KeyboardEvent, Location, Modifiers, NamedKey};
use servo::{ClipboardAction, Cursor};
use tao::event::{ElementState, KeyEvent};
use tao::keyboard::{Key as TaoKey, KeyLocation, ModifiersState};
use tao::window::CursorIcon;

pub fn modifiers(m: ModifiersState) -> Modifiers {
    let mut out = Modifiers::empty();
    out.set(Modifiers::CONTROL, m.control_key());
    out.set(Modifiers::SHIFT, m.shift_key());
    out.set(Modifiers::ALT, m.alt_key());
    out.set(Modifiers::META, m.super_key());
    out
}

/// Der tatsächlich entstehende Text, auch nach toten Tasten (^ + e) und mit AltGr (@, €, {).
fn typed(e: &KeyEvent) -> Option<&str> {
    e.text.filter(|t| !t.is_empty() && !t.chars().any(char::is_control))
}

pub fn keyboard(e: &KeyEvent, m: ModifiersState) -> Option<KeyboardEvent> {
    let mut mods = modifiers(m);
    let key = match (&e.logical_key, typed(e)) {
        (_, Some(text)) => {
            // AltGr meldet Windows als Strg+Alt; für die Seite ist es ein gewöhnliches Zeichen.
            if m.control_key() && m.alt_key() {
                mods.remove(Modifiers::CONTROL | Modifiers::ALT);
            }
            Key::Character(text.into())
        }
        (TaoKey::Character(c), _) => Key::Character((*c).into()),
        (TaoKey::Space, _) => Key::Character(" ".into()),
        (TaoKey::Dead(_), _) => Key::Named(NamedKey::Dead),
        (TaoKey::Unidentified(_), _) => Key::Named(NamedKey::Unidentified),
        // Die übrigen Namen stammen in beiden Bibliotheken aus derselben W3C-Liste.
        (named, _) => Key::Named(format!("{named:?}").parse().ok()?),
    };
    Some(KeyboardEvent {
        state: if e.state == ElementState::Pressed { KeyState::Down } else { KeyState::Up },
        key,
        code: format!("{:?}", e.physical_key).parse().unwrap_or(Code::Unidentified),
        location: match e.location {
            KeyLocation::Left => Location::Left,
            KeyLocation::Right => Location::Right,
            KeyLocation::Numpad => Location::Numpad,
            _ => Location::Standard,
        },
        modifiers: mods,
        repeat: e.repeat,
        is_composing: false,
    })
}

fn letter(e: &KeyEvent) -> String {
    match e.key_without_modifiers() {
        TaoKey::Character(c) => c.to_lowercase(),
        _ => String::new(),
    }
}

pub fn clipboard(e: &KeyEvent, m: ModifiersState) -> Option<ClipboardAction> {
    if !m.control_key() || m.alt_key() || m.shift_key() {
        return None;
    }
    match letter(e).as_str() {
        "c" => Some(ClipboardAction::Copy),
        "x" => Some(ClipboardAction::Cut),
        "v" => Some(ClipboardAction::Paste),
        _ => None,
    }
}

/// Tastenkürzel, während die Seite den Fokus hat. Gegenstück zu `keymap` in `ui/app.js`.
pub fn shortcut(e: &KeyEvent, m: ModifiersState) -> Option<&'static str> {
    let (ctrl, shift, alt) = (m.control_key(), m.shift_key(), m.alt_key());
    Some(match &e.logical_key {
        TaoKey::F11 => "fullscreen",
        TaoKey::F5 => "reload",
        TaoKey::ArrowLeft if alt => "back",
        TaoKey::ArrowRight if alt => "forward",
        _ if !ctrl || alt => return None,
        TaoKey::Tab if shift => "prev_tab",
        TaoKey::Tab => "next_tab",
        _ => match (letter(e).as_str(), shift) {
            ("t", true) => "reopen",
            ("o", true) => "bookmarks",
            ("+" | "=", _) => "zoom_in",
            (_, true) => return None,
            ("t", _) => "new_tab",
            ("w", _) => "close_tab",
            ("l" | "k", _) => "address",
            ("f", _) => "find",
            ("d", _) => "star",
            ("h", _) => "history",
            ("j", _) => "downloads",
            ("r", _) => "reload",
            ("p", _) => "print",
            ("-", _) => "zoom_out",
            ("0", _) => "zoom_reset",
            _ => return None,
        },
    })
}

pub fn cursor(c: Cursor) -> CursorIcon {
    match c {
        Cursor::None | Cursor::Default => CursorIcon::Default,
        Cursor::Pointer => CursorIcon::Hand,
        Cursor::ContextMenu => CursorIcon::ContextMenu,
        Cursor::Help => CursorIcon::Help,
        Cursor::Progress => CursorIcon::Progress,
        Cursor::Wait => CursorIcon::Wait,
        Cursor::Cell => CursorIcon::Cell,
        Cursor::Crosshair => CursorIcon::Crosshair,
        Cursor::Text => CursorIcon::Text,
        Cursor::VerticalText => CursorIcon::VerticalText,
        Cursor::Alias => CursorIcon::Alias,
        Cursor::Copy => CursorIcon::Copy,
        Cursor::Move => CursorIcon::Move,
        Cursor::NoDrop => CursorIcon::NoDrop,
        Cursor::NotAllowed => CursorIcon::NotAllowed,
        Cursor::Grab => CursorIcon::Grab,
        Cursor::Grabbing => CursorIcon::Grabbing,
        Cursor::EResize => CursorIcon::EResize,
        Cursor::NResize => CursorIcon::NResize,
        Cursor::NeResize => CursorIcon::NeResize,
        Cursor::NwResize => CursorIcon::NwResize,
        Cursor::SResize => CursorIcon::SResize,
        Cursor::SeResize => CursorIcon::SeResize,
        Cursor::SwResize => CursorIcon::SwResize,
        Cursor::WResize => CursorIcon::WResize,
        Cursor::EwResize => CursorIcon::EwResize,
        Cursor::NsResize => CursorIcon::NsResize,
        Cursor::NeswResize => CursorIcon::NeswResize,
        Cursor::NwseResize => CursorIcon::NwseResize,
        Cursor::ColResize => CursorIcon::ColResize,
        Cursor::RowResize => CursorIcon::RowResize,
        Cursor::AllScroll => CursorIcon::AllScroll,
        Cursor::ZoomIn => CursorIcon::ZoomIn,
        Cursor::ZoomOut => CursorIcon::ZoomOut,
    }
}
