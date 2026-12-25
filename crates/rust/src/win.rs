//! Was direkt mit Windows spricht.

use tao::platform::windows::WindowExtWindows;
use tao::window::Window;
use windows::core::HSTRING;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND};
use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, IDYES, MB_ICONERROR, MB_ICONQUESTION, MB_YESNO};

pub fn message_box(text: &str) {
    unsafe { MessageBoxW(None, &HSTRING::from(text), windows::core::w!("Oxide"), MB_ICONERROR) };
}

pub fn ask(text: &str) -> bool {
    unsafe { MessageBoxW(None, &HSTRING::from(text), windows::core::w!("Oxide"), MB_YESNO | MB_ICONQUESTION) == IDYES }
}

/// Runde Fensterecken von Windows 11.
pub fn round_window(window: &Window) {
    let corners = DWMWCP_ROUND;
    unsafe {
        let _ = DwmSetWindowAttribute(
            HWND(window.hwnd() as _),
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&raw const corners).cast(),
            size_of_val(&corners) as u32,
        );
    }
}
