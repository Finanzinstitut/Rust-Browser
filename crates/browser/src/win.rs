//! Das Windows-Fenster: ein leeres Rechteck ohne fremde Bestandteile. Alles darin zeichnet Oxide selbst.

use crate::ui::{Shell, Wish};
use crate::worker::{ALT, CTRL, SHIFT};
use oxide_engine::raster::Pixmap;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::time::{Duration, Instant};
use windows::core::{w, BOOL, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Threading::{CreateMutexW, Sleep};
use windows::Win32::UI::Controls::Dialogs::*;
use windows::Win32::UI::Controls::{MARGINS, WM_MOUSELEAVE};
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::{ShellExecuteW, SHELLEXECUTEINFOW};
use windows::Win32::UI::WindowsAndMessaging::*;

static WINDOW: AtomicIsize = AtomicIsize::new(0);
static AWAKE: AtomicBool = AtomicBool::new(false);
const WAKE: u32 = WM_APP + 1;
const CLASS: PCWSTR = w!("OxidePurFenster");

/// Weckt das Fenster aus jedem Faden; mehrere Rufe hintereinander werden einer.
pub fn wake() {
    let h = WINDOW.load(Ordering::Relaxed);
    if h != 0 && !AWAKE.swap(true, Ordering::AcqRel) {
        unsafe {
            let _ = PostMessageW(Some(HWND(h as _)), WAKE, WPARAM(0), LPARAM(0));
        }
    }
}

pub fn message_box(text: &str) {
    unsafe { MessageBoxW(None, &HSTRING::from(text), w!("Oxide Pur"), MB_ICONERROR) };
}

pub fn ask(text: &str) -> bool {
    unsafe { MessageBoxW(None, &HSTRING::from(text), w!("Oxide Pur"), MB_YESNO | MB_ICONQUESTION) == IDYES }
}

struct Win {
    hwnd: HWND,
    ui: Shell,
    px: Pixmap,
    /// Dieselben Bildpunkte in der Reihenfolge, die Windows erwartet
    raw: Vec<u32>,
    scale: f32,
    cursor: HCURSOR,
    tracking: bool,
    high: Option<u16>,
    /// Zuletzt gedrückte Taste, falls daraus noch ein Zeichen wird
    code: (&'static str, u16),
    /// Zeichen je Taste, damit das Loslassen dasselbe meldet
    chars: std::collections::HashMap<u16, String>,
    click: (Instant, i32, i32, u8),
    held: Option<Hold>,
    normal: WINDOWPLACEMENT,
    shown: bool,
}

/// Fensterknöpfe, die Windows selbst überwacht (für die Anordnungen von Windows 11)
#[derive(PartialEq)]
enum Hold {
    Max,
}

thread_local! {
    static WIN: RefCell<Option<Win>> = const { RefCell::new(None) };
}

fn with<T>(f: impl FnOnce(&mut Win) -> T) -> Option<T> {
    // Dialoge und Größenänderungen rufen das Fenster mitten in der Arbeit wieder auf.
    WIN.with(|w| w.try_borrow_mut().ok().and_then(|mut w| w.as_mut().map(f)))
}

fn mods() -> u8 {
    let on = |k: VIRTUAL_KEY| unsafe { GetKeyState(i32::from(k.0)) } < 0;
    let gr = on(VK_RMENU) && on(VK_CONTROL);
    let mut m = 0;
    if on(VK_CONTROL) && !gr {
        m |= CTRL;
    }
    if on(VK_SHIFT) {
        m |= SHIFT;
    }
    if on(VK_MENU) && !gr {
        m |= ALT;
    }
    m
}

fn point(l: LPARAM) -> (i32, i32) {
    (i32::from(l.0 as i16), i32::from((l.0 >> 16) as i16))
}

/// Tasten ohne Zeichen
fn named(vk: u16) -> Option<&'static str> {
    Some(match VIRTUAL_KEY(vk) {
        VK_RETURN => "Enter",
        VK_BACK => "Backspace",
        VK_TAB => "Tab",
        VK_ESCAPE => "Escape",
        VK_LEFT => "ArrowLeft",
        VK_RIGHT => "ArrowRight",
        VK_UP => "ArrowUp",
        VK_DOWN => "ArrowDown",
        VK_HOME => "Home",
        VK_END => "End",
        VK_PRIOR => "PageUp",
        VK_NEXT => "PageDown",
        VK_DELETE => "Delete",
        VK_INSERT => "Insert",
        VK_SHIFT => "Shift",
        VK_CONTROL => "Control",
        VK_MENU => "Alt",
        VK_F1 => "F1",
        VK_F2 => "F2",
        VK_F3 => "F3",
        VK_F4 => "F4",
        VK_F5 => "F5",
        VK_F6 => "F6",
        VK_F7 => "F7",
        VK_F8 => "F8",
        VK_F9 => "F9",
        VK_F10 => "F10",
        VK_F11 => "F11",
        VK_F12 => "F12",
        _ => return None,
    })
}

fn code(vk: u16) -> &'static str {
    const L: [&str; 26] = ["KeyA", "KeyB", "KeyC", "KeyD", "KeyE", "KeyF", "KeyG", "KeyH", "KeyI", "KeyJ", "KeyK", "KeyL", "KeyM", "KeyN", "KeyO", "KeyP", "KeyQ", "KeyR", "KeyS", "KeyT", "KeyU", "KeyV", "KeyW", "KeyX", "KeyY", "KeyZ"];
    const D: [&str; 10] = ["Digit0", "Digit1", "Digit2", "Digit3", "Digit4", "Digit5", "Digit6", "Digit7", "Digit8", "Digit9"];
    match vk {
        0x41..=0x5a => L[usize::from(vk - 0x41)],
        0x30..=0x39 => D[usize::from(vk - 0x30)],
        0x20 => "Space",
        v => named(v).unwrap_or(""),
    }
}

fn is_zoomed(h: HWND) -> bool {
    unsafe { IsZoomed(h).as_bool() }
}

impl Win {
    fn size(&mut self) {
        let mut r = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut r);
            self.scale = GetDpiForWindow(self.hwnd).max(96) as f32 / 96.0;
        }
        let (w, h) = (r.right.max(0) as usize, r.bottom.max(0) as usize);
        if w == 0 || h == 0 {
            return;
        }
        self.ui.max = is_zoomed(self.hwnd);
        if (self.px.width, self.px.height) != (w, h) {
            self.px = Pixmap::new(w, h);
            self.raw = vec![0; w * h];
        }
        self.ui.resize(w, h, self.scale);
    }

    fn draw(&mut self) {
        if self.px.width == 0 || !self.shown {
            self.ui.pump();
            return;
        }
        if self.ui.frame(&mut self.px) {
            for (d, p) in self.raw.iter_mut().zip(&self.px.data) {
                *d = u32::from(p[2]) | u32::from(p[1]) << 8 | u32::from(p[0]) << 16 | 0xff00_0000;
            }
            unsafe {
                let dc = GetDC(Some(self.hwnd));
                self.blit(dc);
                ReleaseDC(Some(self.hwnd), dc);
            }
        }
    }

    unsafe fn blit(&self, dc: HDC) {
        let (w, h) = (self.px.width as i32, self.px.height as i32);
        let info = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() }, ..Default::default() };
        if w > 0 && h > 0 && self.raw.len() == (w * h) as usize {
            unsafe { SetDIBitsToDevice(dc, 0, 0, w as u32, h as u32, 0, 0, 0, h as u32, self.raw.as_ptr().cast(), &info, DIB_RGB_COLORS) };
        }
    }

    fn mouse(&mut self, kind: &'static str, l: LPARAM, button: u8, clicks: u8) {
        let (x, y) = point(l);
        self.ui.pointer_at(kind, x as f32, y as f32, button, mods(), clicks);
    }

    fn press(&mut self, l: LPARAM, button: u8) {
        let (x, y) = point(l);
        let near = (x - self.click.1).abs() < 5 && (y - self.click.2).abs() < 5 && self.click.0.elapsed() < Duration::from_millis(u64::from(unsafe { GetDoubleClickTime() }));
        let n = if near && button == 0 { self.click.3 % 3 + 1 } else { 1 };
        self.click = (Instant::now(), x, y, n);
        unsafe { SetCapture(self.hwnd) };
        self.mouse("down", l, button, n);
    }

    fn save_place(&mut self) {
        if self.ui.full {
            return;
        }
        let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        if unsafe { GetWindowPlacement(self.hwnd, &mut p) }.is_ok() {
            let r = p.rcNormalPosition;
            self.ui.set("pur_window", json!([r.left, r.top, r.right - r.left, r.bottom - r.top, is_zoomed(self.hwnd)]));
        }
    }
}

/// Erfüllt die Wünsche der Oberfläche. Läuft außerhalb der Ausleihe, weil Dialoge das Fenster weiter bedienen.
fn serve(hwnd: HWND) {
    let list = with(|w| std::mem::take(&mut w.ui.wishes)).unwrap_or_default();
    for wish in list {
        unsafe {
            match wish {
                Wish::Minimize => drop(ShowWindow(hwnd, SW_MINIMIZE)),
                Wish::Maximize => drop(ShowWindow(hwnd, if is_zoomed(hwnd) { SW_RESTORE } else { SW_MAXIMIZE })),
                Wish::Close => drop(PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0))),
                Wish::Cursor(c) => {
                    let id = match &*c {
                        "pointer" => IDC_HAND,
                        "text" | "vertical-text" => IDC_IBEAM,
                        "move" | "all-scroll" => IDC_SIZEALL,
                        "wait" => IDC_WAIT,
                        "progress" => IDC_APPSTARTING,
                        "help" => IDC_HELP,
                        "crosshair" => IDC_CROSS,
                        "not-allowed" | "no-drop" => IDC_NO,
                        "ew-resize" | "col-resize" | "e-resize" | "w-resize" => IDC_SIZEWE,
                        "ns-resize" | "row-resize" | "n-resize" | "s-resize" => IDC_SIZENS,
                        "nwse-resize" => IDC_SIZENWSE,
                        "nesw-resize" => IDC_SIZENESW,
                        _ => IDC_ARROW,
                    };
                    let c = LoadCursorW(None, id).unwrap_or_default();
                    with(|w| {
                        if w.cursor != c {
                            w.cursor = c;
                            SetCursor(Some(c));
                        }
                    });
                }
                Wish::Copy(s) => copy(hwnd, &s),
                Wish::Paste => {
                    if let Some(s) = clipboard(hwnd) {
                        with(|w| w.ui.paste(&s));
                    }
                }
                Wish::Open(p) => open(&p),
                Wish::Folder(p) => {
                    let _ = std::process::Command::new("explorer").arg("/select,").arg(&p).spawn();
                }
                Wish::Full(on) => full(hwnd, on),
                Wish::Pick(tab, call) => {
                    let data = pick(hwnd).map(|p| read(&p));
                    with(|w| w.ui.picked(tab, call, data));
                }
                Wish::Install(b) => match crate::update::install(&b) {
                    // Die neue Fassung bittet dieses Fenster, sich zu schließen.
                    Ok(()) => {}
                    Err(e) => message_box(&format!("Das Update ließ sich nicht starten.\n\n{e}")),
                },
            }
        }
    }
}

fn read(p: &Path) -> Result<Vec<u8>, String> {
    if std::fs::metadata(p).is_ok_and(|m| m.len() > 512 << 20) {
        return Err("file_too_large".into());
    }
    std::fs::read(p).map_err(|e| e.to_string())
}

/// Öffnet geladene Dateien mit ihrem Programm; Programme selbst startet Windows erst nach seiner Rückfrage.
fn open(p: &Path) {
    unsafe {
        let _ = ShellExecuteW(None, w!("open"), &HSTRING::from(p), None, None, SW_SHOWNORMAL);
    }
    let _ = size_of::<SHELLEXECUTEINFOW>();
}

fn pick(hwnd: HWND) -> Option<PathBuf> {
    let mut name = [0u16; 2048];
    let filter: Vec<u16> = "Exportierte Daten\0*.csv;*.html;*.htm;*.json;*.zip;*.sqlite\0Alle Dateien\0*.*\0\0".encode_utf16().collect();
    let mut o = OPENFILENAMEW { lStructSize: size_of::<OPENFILENAMEW>() as u32, hwndOwner: hwnd, lpstrFilter: PCWSTR(filter.as_ptr()), lpstrFile: PWSTR(name.as_mut_ptr()), nMaxFile: name.len() as u32, Flags: OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR | OFN_EXPLORER, ..Default::default() };
    let ok = unsafe { GetOpenFileNameW(&mut o) }.as_bool();
    ok.then(|| PathBuf::from(String::from_utf16_lossy(&name[..name.iter().position(|c| *c == 0).unwrap_or(0)])))
}

fn copy(hwnd: HWND, s: &str) {
    let text: Vec<u16> = s.replace("\r\n", "\n").replace('\n', "\r\n").encode_utf16().chain([0]).collect();
    unsafe {
        if OpenClipboard(Some(hwnd)).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(m) = GlobalAlloc(GMEM_MOVEABLE, text.len() * 2) {
            let p = GlobalLock(m).cast::<u16>();
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(text.as_ptr(), p, text.len());
                let _ = GlobalUnlock(m);
                let _ = SetClipboardData(13, Some(HANDLE(m.0)));
            }
        }
        let _ = CloseClipboard();
    }
}

fn clipboard(hwnd: HWND) -> Option<String> {
    unsafe {
        OpenClipboard(Some(hwnd)).ok()?;
        let out = GetClipboardData(13).ok().and_then(|h| {
            let m = HGLOBAL(h.0);
            let p = GlobalLock(m).cast::<u16>();
            if p.is_null() {
                return None;
            }
            let max = GlobalSize(m) / 2;
            let s = std::slice::from_raw_parts(p, max);
            let n = s.iter().position(|c| *c == 0).unwrap_or(max);
            let t = String::from_utf16_lossy(&s[..n]).replace("\r\n", "\n");
            let _ = GlobalUnlock(m);
            Some(t)
        });
        let _ = CloseClipboard();
        out
    }
}

fn full(hwnd: HWND, on: bool) {
    unsafe {
        if on {
            let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
            let _ = GetWindowPlacement(hwnd, &mut p);
            with(|w| w.normal = p);
            let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut i);
            let r = i.rcMonitor;
            SetWindowLongPtrW(hwnd, GWL_STYLE, (WS_POPUP | WS_VISIBLE).0 as isize);
            let _ = SetWindowPos(hwnd, Some(HWND_TOP), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_FRAMECHANGED);
        } else {
            SetWindowLongPtrW(hwnd, GWL_STYLE, (WS_OVERLAPPEDWINDOW | WS_VISIBLE).0 as isize);
            let p = with(|w| w.normal).unwrap_or_default();
            let _ = SetWindowPlacement(hwnd, &p);
            let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER);
        }
    }
}

fn system_dark() -> bool {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let (mut v, mut n) = (1u32, 4u32);
    unsafe {
        let _ = RegGetValueW(HKEY_CURRENT_USER, w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"), w!("AppsUseLightTheme"), RRF_RT_REG_DWORD, None, Some((&raw mut v).cast()), Some(&mut n));
    }
    v == 0
}

unsafe extern "system" fn handle(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let zero = LRESULT(0);
    let r = unsafe { inner(hwnd, msg, wp, lp) };
    let r = r.unwrap_or(zero);
    serve(hwnd);
    r
}

unsafe fn inner(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    let default = || Some(unsafe { DefWindowProcW(hwnd, msg, wp, lp) });
    unsafe {
        match msg {
            WM_NCCALCSIZE if wp.0 != 0 => {
                // Kein Rahmen: Das ganze Fenster gehört der Oberfläche.
                if is_zoomed(hwnd) && GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & WS_CAPTION.0 == WS_CAPTION.0 {
                    let p = &mut *(lp.0 as *mut NCCALCSIZE_PARAMS);
                    let dpi = GetDpiForWindow(hwnd);
                    let (x, y) = (GetSystemMetricsForDpi(SM_CXFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi), GetSystemMetricsForDpi(SM_CYFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi));
                    p.rgrc[0].left += x;
                    p.rgrc[0].right -= x;
                    p.rgrc[0].top += y;
                    p.rgrc[0].bottom -= y;
                }
                None
            }
            WM_NCACTIVATE => Some(LRESULT(1)),
            WM_NCPAINT => None,
            WM_NCHITTEST => {
                let (sx, sy) = point(lp);
                let mut p = POINT { x: sx, y: sy };
                let _ = ScreenToClient(hwnd, &mut p);
                let mut r = RECT::default();
                let _ = GetClientRect(hwnd, &mut r);
                let full = with(|w| w.ui.full).unwrap_or(false);
                if !is_zoomed(hwnd) && !full {
                    let m = (6.0 * GetDpiForWindow(hwnd) as f32 / 96.0) as i32;
                    let (l, t, ri, b) = (p.x < m, p.y < m, p.x >= r.right - m, p.y >= r.bottom - m);
                    let hit = match (l, t, ri, b) {
                        (true, true, ..) => HTTOPLEFT,
                        (_, true, true, _) => HTTOPRIGHT,
                        (true, _, _, true) => HTBOTTOMLEFT,
                        (_, _, true, true) => HTBOTTOMRIGHT,
                        (true, ..) => HTLEFT,
                        (_, _, true, _) => HTRIGHT,
                        (_, true, ..) => HTTOP,
                        (_, _, _, true) => HTBOTTOM,
                        _ => HTNOWHERE,
                    };
                    if hit != HTNOWHERE {
                        return Some(LRESULT(hit as isize));
                    }
                }
                let hit = with(|w| if w.ui.is_max(p.x as f32, p.y as f32) { HTMAXBUTTON } else if w.ui.is_drag(p.x as f32, p.y as f32) { HTCAPTION } else { HTCLIENT });
                Some(LRESULT(hit.unwrap_or(HTCLIENT) as isize))
            }
            // Der Vergrößern-Knopf gehört für Windows zum Rahmen; nur so zeigt Windows 11 seine Anordnungen.
            WM_NCMOUSEMOVE | WM_NCLBUTTONDOWN | WM_NCLBUTTONUP | WM_NCLBUTTONDBLCLK if wp.0 == HTMAXBUTTON as usize => {
                let (sx, sy) = point(lp);
                let mut p = POINT { x: sx, y: sy };
                let _ = ScreenToClient(hwnd, &mut p);
                with(|w| {
                    w.ui.pointer_at("move", p.x as f32, p.y as f32, 0, 0, 0);
                    if msg == WM_NCLBUTTONDOWN {
                        w.held = Some(Hold::Max);
                    }
                    if msg == WM_NCLBUTTONUP && w.held.take() == Some(Hold::Max) {
                        w.ui.wishes.push(Wish::Maximize);
                    }
                    if !w.tracking {
                        w.tracking = true;
                        let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE | TME_NONCLIENT, hwndTrack: hwnd, dwHoverTime: 0 };
                        let _ = TrackMouseEvent(&mut t);
                    }
                });
                None
            }
            WM_NCMOUSEMOVE => {
                with(|w| w.ui.pointer_at("leave", -1.0, -1.0, 0, 0, 0));
                default()
            }
            WM_ERASEBKGND => Some(LRESULT(1)),
            WM_PAINT => {
                let mut p = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut p);
                with(|w| w.blit(dc));
                let _ = EndPaint(hwnd, &p);
                None
            }
            WM_SIZE => {
                with(|w| {
                    w.shown = wp.0 != SIZE_MINIMIZED as usize;
                    if w.shown {
                        w.size();
                        w.draw();
                    }
                });
                None
            }
            WM_DPICHANGED => {
                let r = &*(lp.0 as *const RECT);
                let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                with(Win::size);
                None
            }
            WM_GETMINMAXINFO => {
                let i = &mut *(lp.0 as *mut MINMAXINFO);
                let k = GetDpiForWindow(hwnd).max(96) as i32;
                i.ptMinTrackSize = POINT { x: 560 * k / 96, y: 380 * k / 96 };
                None
            }
            WM_SETTINGCHANGE => {
                with(|w| {
                    w.ui.system_dark = system_dark();
                    w.ui.theme();
                });
                default()
            }
            WAKE => {
                AWAKE.store(false, Ordering::Release);
                with(|w| {
                    w.ui.pump();
                    // Auch während das Fenster gezogen wird, läuft die Seite weiter.
                    w.draw();
                });
                None
            }
            WM_ENTERSIZEMOVE => {
                SetTimer(Some(hwnd), 1, 15, None);
                None
            }
            WM_EXITSIZEMOVE => {
                let _ = KillTimer(Some(hwnd), 1);
                with(Win::save_place);
                None
            }
            WM_TIMER => {
                with(Win::draw);
                None
            }
            WM_MOUSEMOVE => {
                with(|w| {
                    if !w.tracking {
                        w.tracking = true;
                        let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                        let _ = TrackMouseEvent(&mut t);
                    }
                    w.mouse("move", lp, 0, 0);
                });
                None
            }
            WM_MOUSELEAVE | WM_NCMOUSELEAVE => {
                with(|w| {
                    w.tracking = false;
                    w.held = None;
                    w.ui.pointer_at("leave", -1.0, -1.0, 0, 0, 0);
                });
                None
            }
            WM_LBUTTONDOWN | WM_MBUTTONDOWN => {
                with(|w| w.press(lp, u8::from(msg == WM_MBUTTONDOWN)));
                None
            }
            WM_LBUTTONUP | WM_MBUTTONUP => {
                let _ = ReleaseCapture();
                with(|w| w.mouse("up", lp, u8::from(msg == WM_MBUTTONUP), 1));
                None
            }
            WM_RBUTTONDOWN => {
                with(|w| w.press(lp, 2));
                None
            }
            WM_RBUTTONUP => {
                let _ = ReleaseCapture();
                with(|w| {
                    w.mouse("up", lp, 2, 1);
                    w.mouse("menu", lp, 2, 1);
                });
                None
            }
            WM_XBUTTONUP => {
                let b = if (wp.0 >> 16) as u16 == 1 { 3 } else { 4 };
                with(|w| w.mouse("up", lp, b, 1));
                Some(LRESULT(1))
            }
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                let (sx, sy) = point(lp);
                let mut p = POINT { x: sx, y: sy };
                let _ = ScreenToClient(hwnd, &mut p);
                let d = f32::from((wp.0 >> 16) as i16) / 120.0;
                with(|w| {
                    let far = d * 110.0 * w.scale;
                    let m = mods();
                    let (dx, dy) = if msg == WM_MOUSEHWHEEL { (far, 0.0) } else if m & SHIFT != 0 { (-far, 0.0) } else { (0.0, -far) };
                    w.ui.wheel(p.x as f32, p.y as f32, dx, dy, m);
                });
                None
            }
            WM_SETCURSOR if (lp.0 & 0xffff) as u32 == HTCLIENT => {
                with(|w| SetCursor(Some(w.cursor)));
                Some(LRESULT(1))
            }
            // Alt+Leertaste: Das Menü öffnen wir selbst, sonst hält Windows nach Esc die Tasten weiter fest.
            WM_SYSCOMMAND if wp.0 & 0xfff0 == SC_KEYMENU as usize => {
                if lp.0 == 0x20 {
                    let zoomed = is_zoomed(hwnd);
                    let menu = GetSystemMenu(hwnd, false);
                    for (id, on) in [(SC_RESTORE, zoomed), (SC_MOVE, !zoomed), (SC_SIZE, !zoomed), (SC_MAXIMIZE, !zoomed)] {
                        let _ = EnableMenuItem(menu, id, if on { MF_ENABLED } else { MF_GRAYED });
                    }
                    let mut r = RECT::default();
                    let _ = GetWindowRect(hwnd, &mut r);
                    let k = GetDpiForWindow(hwnd) as i32;
                    let id = TrackPopupMenu(menu, TPM_RETURNCMD, r.left + 8 * k / 96, r.top + 40 * k / 96, None, hwnd, None);
                    if id.0 != 0 {
                        let _ = PostMessageW(Some(hwnd), WM_SYSCOMMAND, WPARAM(id.0 as usize), LPARAM(0));
                    }
                }
                Some(LRESULT(0))
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let vk = wp.0 as u16;
                let repeat = lp.0 & (1 << 30) != 0;
                if vk == VK_F4.0 && msg == WM_SYSKEYDOWN {
                    return default();
                }
                with(|w| {
                    w.code = (code(vk), vk);
                    let m = mods();
                    if let Some(k) = named(vk) {
                        w.ui.key(true, k, code(vk), m, repeat);
                    } else if m & (CTRL | ALT) != 0 {
                        // Mit Strg kommt kein brauchbares Zeichen; also das der Taste selbst.
                        let c = MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_CHAR) & 0xffff;
                        if let Some(c) = char::from_u32(c).filter(|c| !c.is_control()) {
                            let s: String = c.to_lowercase().collect();
                            w.ui.key(true, &s, code(vk), m, repeat);
                            w.chars.insert(vk, s);
                        }
                    }
                });
                if msg == WM_SYSKEYDOWN && !matches!(VIRTUAL_KEY(vk), VK_LEFT | VK_RIGHT | VK_F10 | VK_MENU) { default() } else { None }
            }
            WM_KEYUP | WM_SYSKEYUP => {
                let vk = wp.0 as u16;
                with(|w| {
                    let k = named(vk).map(str::to_string).or_else(|| w.chars.remove(&vk));
                    if let Some(k) = k {
                        w.ui.key(false, &k, code(vk), mods(), false);
                    }
                });
                None
            }
            WM_CHAR => {
                let u = wp.0 as u16;
                with(|w| {
                    if mods() & CTRL != 0 {
                        return;
                    }
                    let s = match (w.high.take(), u) {
                        (_, 0xd800..=0xdbff) => {
                            w.high = Some(u);
                            return;
                        }
                        (Some(h), _) => String::from_utf16_lossy(&[h, u]),
                        _ => String::from_utf16_lossy(&[u]),
                    };
                    if s.chars().any(char::is_control) {
                        return;
                    }
                    let (c, vk) = w.code;
                    w.ui.key(true, &s, c, mods(), lp.0 & (1 << 30) != 0);
                    w.chars.insert(vk, s);
                });
                None
            }
            WM_CLOSE => {
                with(Win::save_place);
                let _ = DestroyWindow(hwnd);
                None
            }
            WM_DESTROY => {
                WINDOW.store(0, Ordering::Relaxed);
                with(|w| w.ui.finish());
                PostQuitMessage(0);
                None
            }
            WM_QUERYENDSESSION => {
                with(|w| {
                    w.save_place();
                    w.ui.finish();
                });
                Some(LRESULT(1))
            }
            WM_COPYDATA => {
                // Eine zweite Oxide.exe reicht ihre Adresse herüber.
                let c = &*(lp.0 as *const COPYDATASTRUCT);
                if c.dwData == 0x0f1d && c.cbData < 1 << 16 {
                    let s = String::from_utf8_lossy(std::slice::from_raw_parts(c.lpData.cast::<u8>(), c.cbData as usize)).into_owned();
                    with(|w| {
                        if s.starts_with("http") {
                            w.ui.open(&s, true);
                        }
                    });
                }
                Some(LRESULT(1))
            }
            _ => default(),
        }
    }
}

/// `true`, wenn schon ein Oxide Pur mit denselben Daten läuft; es übernimmt dann die Adresse.
pub fn hand_over(key: &str, url: Option<&str>) -> bool {
    unsafe {
        let name = HSTRING::from(format!("OxidePur-{key}"));
        let m = CreateMutexW(None, true, &name);
        let taken = GetLastError() == ERROR_ALREADY_EXISTS;
        std::mem::forget(m);
        if !taken {
            return false;
        }
        for _ in 0..20 {
            if let Ok(h) = FindWindowW(CLASS, None) {
                let s = url.unwrap_or("");
                let c = COPYDATASTRUCT { dwData: 0x0f1d, cbData: s.len() as u32, lpData: s.as_ptr() as *mut _ };
                if IsIconic(h).as_bool() {
                    let _ = ShowWindow(h, SW_RESTORE);
                }
                let _ = SetForegroundWindow(h);
                SendMessageW(h, WM_COPYDATA, None, Some(LPARAM(&raw const c as isize)));
                return true;
            }
            Sleep(100);
        }
        false
    }
}

pub fn run(ui: Shell) -> Result<(), String> {
    let err = |e: windows::core::Error| e.to_string();
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let module: HINSTANCE = GetModuleHandleW(None).map_err(err)?.into();
        let icon = LoadIconW(Some(module), PCWSTR(1 as _)).unwrap_or_default();
        let c = WNDCLASSW { lpfnWndProc: Some(handle), hInstance: module, lpszClassName: CLASS, hIcon: icon, hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), style: CS_HREDRAW | CS_VREDRAW, ..Default::default() };
        RegisterClassW(&c);
        let place = ui.setting("pur_window");
        let n = |i: usize| place[i].as_i64().map(|v| v as i32);
        let hwnd = CreateWindowExW(WINDOW_EX_STYLE(0), CLASS, w!("Oxide Pur"), WS_OVERLAPPEDWINDOW, CW_USEDEFAULT, CW_USEDEFAULT, 1280, 820, None, None, Some(module), None).map_err(err)?;
        let k = GetDpiForWindow(hwnd).max(96) as i32;
        let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let mut r = match (n(0), n(1), n(2), n(3)) {
            (Some(x), Some(y), Some(w), Some(h)) => RECT { left: x, top: y, right: x + w.max(400), bottom: y + h.max(300) },
            _ => RECT { left: i32::MIN, ..Default::default() },
        };
        let known = r.left != i32::MIN;
        let _ = GetMonitorInfoW(if known { MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST) } else { MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY) }, &mut i);
        let a = i.rcWork;
        let (aw, ah) = (a.right - a.left, a.bottom - a.top);
        if !known {
            let (w, h) = ((1360 * k / 96).min(aw * 92 / 100), (860 * k / 96).min(ah * 92 / 100));
            r = RECT { left: a.left + (aw - w) / 2, top: a.top + (ah - h) / 2, right: 0, bottom: 0 };
            (r.right, r.bottom) = (r.left + w, r.top + h);
        }
        // Nach einem Wechsel des Bildschirms nie außerhalb landen
        let (w, h) = ((r.right - r.left).min(aw), (r.bottom - r.top).min(ah));
        let (x, y) = (r.left.clamp(a.left, a.right - w), r.top.clamp(a.top, a.bottom - h));
        WIN.with(|c| *c.borrow_mut() = Some(Win { hwnd, ui, px: Pixmap::new(0, 0), raw: Vec::new(), scale: 1.0, cursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), tracking: false, high: None, code: ("", 0), chars: Default::default(), click: (Instant::now(), 0, 0, 0), held: None, normal: Default::default(), shown: true }));
        let margin = MARGINS { cxLeftWidth: 0, cxRightWidth: 0, cyTopHeight: 0, cyBottomHeight: 1 };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margin);
        let (corner, dark) = (DWMWCP_ROUND, BOOL(1));
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, (&raw const corner).cast(), 4);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, (&raw const dark).cast(), 4);
        let _ = SetWindowPos(hwnd, None, x, y, w, h, SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOACTIVATE);
        with(|w| {
            w.ui.system_dark = system_dark();
            w.ui.theme();
            w.size();
            w.draw();
        });
        WINDOW.store(hwnd.0 as isize, Ordering::Relaxed);
        let _ = ShowWindow(hwnd, if place[4] == Value::Bool(true) { SW_SHOWMAXIMIZED } else { SW_SHOW });
        let _ = SetForegroundWindow(hwnd);
        let mut msg = MSG::default();
        loop {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    return Ok(());
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let from = Instant::now();
            with(Win::draw);
            serve(hwnd);
            let (busy, wait) = with(|w| (w.ui.busy() && w.shown, w.ui.wait())).unwrap_or((false, Duration::from_millis(50)));
            if busy {
                // Im Takt des Bildschirms; ohne ihn mit der Uhr
                if DwmFlush().is_err() || from.elapsed() < Duration::from_millis(3) {
                    std::thread::sleep(Duration::from_millis(15).saturating_sub(from.elapsed()));
                }
            } else {
                MsgWaitForMultipleObjects(None, false, wait.as_millis().clamp(1, 1000) as u32, QS_ALLINPUT);
            }
        }
    }
}
