//! Alles, was direkt mit WebView2 und der Windows-Oberfläche spricht.

use crate::app::Event;
use oxide_core::adblock::Verdict;
use oxide_core::Core;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use tao::event_loop::EventLoopProxy;
use tao::platform::windows::WindowExtWindows;
use tao::window::Window;
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    take_pwstr, AcceleratorKeyPressedEventHandler, AddScriptToExecuteOnDocumentCreatedCompletedHandler,
    CapturePreviewCompletedHandler, ContainsFullScreenElementChangedEventHandler, FaviconChangedEventHandler,
    HistoryChangedEventHandler, NavigationStartingEventHandler, NewWindowRequestedEventHandler, SourceChangedEventHandler,
    WebResourceRequestedEventHandler, WindowCloseRequestedEventHandler,
};
use windows::core::{Interface, Result, BOOL, HSTRING, PWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND};
use windows::Win32::Graphics::Gdi::{CombineRgn, CreateRectRgn, CreateRoundRectRgn, DeleteObject, SetWindowRgn, RGN_DIFF, RGN_OR};
use windows::Win32::System::Com::{IStream, STATFLAG_NONAME, STREAM_SEEK_SET};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, MessageBoxW, SetWindowPos, HWND_BOTTOM, HWND_TOP, IDYES, MB_ICONERROR, MB_ICONQUESTION, MB_YESNO, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
};
use wry::{WebView, WebViewExtWindows};

type Proxy = EventLoopProxy<Event>;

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

/// Legt die Oberfläche unter die Seite oder, solange etwas über ihr schweben soll, darüber: Dann
/// bekommt sie ein Loch in Form der Seite, in dem nur die Rechtecke `floats` stehen bleiben.
pub fn float(ui: &WebView, page: wry::Rect, radius: i32, floats: &[[f64; 4]], scale: f64) {
    let hwnd = ui.hwnd();
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
    unsafe {
        if floats.is_empty() {
            let _ = SetWindowPos(hwnd, Some(HWND_BOTTOM), 0, 0, 0, 0, flags);
            SetWindowRgn(hwnd, None, true);
            return;
        }
        let at = page.position.to_physical::<i32>(scale);
        let size = page.size.to_physical::<i32>(scale);
        let region = CreateRectRgn(0, 0, 32000, 32000);
        let cut = |x: i32, y: i32, w: i32, h: i32, r: i32, mode| {
            let part = CreateRoundRectRgn(x, y, x + w + 1, y + h + 1, r * 2, r * 2);
            CombineRgn(Some(region), Some(region), Some(part), mode);
            let _ = DeleteObject(part.into());
        };
        cut(at.x, at.y, size.width, size.height, radius, RGN_DIFF);
        for f in floats {
            let [x, y, w, h] = f.map(|v| (v * scale).round() as i32);
            cut(x, y, w, h, (18.0 * scale) as i32, RGN_OR);
        }
        SetWindowRgn(hwnd, Some(region), true);
        let _ = SetWindowPos(hwnd, Some(HWND_TOP), 0, 0, 0, 0, flags);
    }
}

/// Rundet die Ecken der Seitenfläche ab (0 = eckig).
pub fn round(view: &WebView, radius: i32) {
    let hwnd = view.hwnd();
    let mut r = Default::default();
    unsafe {
        if radius == 0 {
            SetWindowRgn(hwnd, None, true);
        } else if GetClientRect(hwnd, &mut r).is_ok() {
            // Die Region geht mit dem Aufruf in den Besitz des Systems über.
            SetWindowRgn(hwnd, Some(CreateRoundRectRgn(0, 0, r.right + 1, r.bottom + 1, radius * 2, radius * 2)), true);
        }
    }
}

unsafe fn string(f: impl FnOnce(*mut PWSTR) -> Result<()>) -> Result<String> {
    let mut s = PWSTR::null();
    f(&mut s)?;
    Ok(take_pwstr(s))
}

fn read_stream(stream: &IStream) -> Result<Vec<u8>> {
    unsafe {
        let mut stat = Default::default();
        stream.Stat(&mut stat, STATFLAG_NONAME)?;
        stream.Seek(0, STREAM_SEEK_SET, None)?;
        let mut data = vec![0u8; stat.cbSize as usize];
        let mut read = 0;
        stream.Read(data.as_mut_ptr().cast(), data.len() as u32, Some(&mut read)).ok()?;
        data.truncate(read as usize);
        Ok(data)
    }
}

/// Fotografiert die Seite; das Bild dient der Oberfläche als Hintergrund für echtes Milchglas.
pub fn snapshot(view: &WebView, proxy: Proxy) -> Result<()> {
    unsafe {
        let stream = SHCreateMemStream(None).ok_or_else(windows::core::Error::from_thread)?;
        let target = stream.clone();
        let done = CapturePreviewCompletedHandler::create(Box::new(move |result| {
            let data = result.and_then(|_| read_stream(&stream)).ok();
            let _ = proxy.send_event(Event::Snapshot(data));
            Ok(())
        }));
        view.webview().CapturePreview(COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_JPEG, &target, &done)
    }
}

type Scripts = Rc<RefCell<HashMap<String, Option<String>>>>;

/// An eine Webview gebundene Filter- und Statuslogik.
pub struct Hooks {
    view: ICoreWebView2,
    core: Arc<Core>,
    /// Host → Kennung des dafür registrierten Filterskripts.
    scripts: Scripts,
}

/// Registriert das Filterskript für den Host von `url`, bevor das Dokument entsteht.
fn prepare(view: &ICoreWebView2, core: &Core, scripts: &Scripts, url: &str) {
    let Some(host) = oxide_core::vault::host(url).filter(|_| url.starts_with("http")) else { return };
    if scripts.borrow().contains_key(&host) {
        return;
    }
    let script = core.shield.page_script(url);
    if script.is_empty() {
        return;
    }
    scripts.borrow_mut().insert(host.clone(), None);
    let name = serde_json::json!(host);
    // Nur das oberste Dokument kann über die Nachrichtenbrücke generische Regeln nachladen.
    let guarded = format!(
        r#"if(location.hostname==={name}){{(()=>{{
const wv=window===top&&window.chrome?.webview;let __oxq;
if(wv){{const post=wv.postMessage.bind(wv),str=JSON.stringify;let cb;
const k="ox"+crypto.getRandomValues(new Uint32Array(2)).join("");
Object.defineProperty(window,k,{{value:css=>cb?.(css),enumerable:false}});
__oxq=(c,i,x,f)=>{{cb=f;post(str({{t:"css",c,i,x,k}}));}};}}
{script}
}})();}}"#
    );
    let ids = scripts.clone();
    let done = AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(move |result, id| {
        if result.is_ok() {
            ids.borrow_mut().insert(host, Some(id));
        }
        Ok(())
    }));
    let _ = unsafe { view.AddScriptToExecuteOnDocumentCreated(&HSTRING::from(guarded), &done) };
}

impl Hooks {
    pub fn prepare(&self, url: &str) {
        prepare(&self.view, &self.core, &self.scripts, url);
    }

    /// Verwirft alle Filterskripte, z. B. nach Umschalten des Schutzes; neue entstehen beim Navigieren.
    pub fn reset(&self) {
        for id in self.scripts.borrow_mut().drain().filter_map(|(_, id)| id) {
            let _ = unsafe { self.view.RemoveScriptToExecuteOnDocumentCreated(&HSTRING::from(id)) };
        }
    }

    pub fn attach(wry_view: &WebView, id: u32, core: Arc<Core>, proxy: Proxy, gesture: Rc<Cell<bool>>) -> Result<Hooks> {
        let view = wry_view.webview();
        let env = wry_view.environment();
        let scripts = Scripts::default();
        let page = Rc::new(RefCell::new(String::new()));
        let send = {
            let proxy = proxy.clone();
            move |e| {
                let _ = proxy.send_event(e);
            }
        };
        let mut token = 0;
        unsafe {
            // Alle Anfragen inklusive derer von iframes und Workern sehen.
            let all = HSTRING::from("*");
            match view.cast::<ICoreWebView2_22>() {
                Ok(v) => v.AddWebResourceRequestedFilterWithRequestSourceKinds(
                    &all,
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                    COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
                )?,
                Err(_) => view.AddWebResourceRequestedFilter(&all, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)?,
            }

            let (c, p, s) = (core.clone(), page.clone(), send.clone());
            view.add_WebResourceRequested(
                &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    let request = args.Request()?;
                    let url = string(|p| request.Uri(p))?;
                    if !url.starts_with("http") {
                        return Ok(());
                    }
                    let mut context = COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL;
                    args.ResourceContext(&mut context)?;
                    let page = p.borrow().clone();
                    let kind = match context {
                        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT if url == page || page.is_empty() => "document",
                        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT => "subdocument",
                        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET => "stylesheet",
                        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE => "image",
                        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_TEXT_TRACK => "media",
                        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT => "font",
                        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT => "script",
                        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST
                        | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH
                        | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_EVENT_SOURCE => "xmlhttprequest",
                        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_WEBSOCKET => "websocket",
                        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_CSP_VIOLATION_REPORT => "ping",
                        _ => "other",
                    };
                    if kind == "document" {
                        // Die vom Nutzer angesteuerte Seite selbst nie sperren.
                        return Ok(());
                    }
                    let method = string(|p| request.Method(p))?;
                    let (body, code, reason, headers) = match c.shield.check(&url, &page, kind, &method) {
                        Verdict::Allow => return Ok(()),
                        Verdict::Block => (Vec::new(), 403, "Blocked", String::new()),
                        Verdict::Replace { mime, body } => {
                            (body, 200, "OK", format!("Content-Type: {mime}\nAccess-Control-Allow-Origin: *"))
                        }
                        Verdict::Rewrite(to) => (Vec::new(), 307, "Temporary Redirect", format!("Location: {to}\nAccess-Control-Allow-Origin: *")),
                    };
                    let stream = SHCreateMemStream(Some(&body));
                    let response = env.CreateWebResourceResponse(stream.as_ref(), code, &HSTRING::from(reason), &HSTRING::from(headers))?;
                    args.SetResponse(&response)?;
                    s(Event::Blocked(id));
                    Ok(())
                })),
                &mut token,
            )?;

            let (c, p, ids, v) = (core.clone(), page.clone(), scripts.clone(), view.clone());
            view.add_NavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    let url = string(|p| args.Uri(p))?;
                    // Tracking-Parameter (utm_…, fbclid …) schon vor dem Laden entfernen.
                    let mut redirected = BOOL::default();
                    args.IsRedirected(&mut redirected)?;
                    if let (false, Verdict::Rewrite(clean)) = (redirected.as_bool(), c.shield.check(&url, &url, "document", "GET")) {
                        args.SetCancel(true)?;
                        return v.Navigate(&HSTRING::from(clean));
                    }
                    prepare(&v, &c, &ids, &url);
                    *p.borrow_mut() = url;
                    Ok(())
                })),
                &mut token,
            )?;

            let (c, ids, v) = (core.clone(), scripts.clone(), view.clone());
            view.add_FrameNavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                    if let Some(args) = args {
                        prepare(&v, &c, &ids, &string(|p| args.Uri(p))?);
                    }
                    Ok(())
                })),
                &mut token,
            )?;

            let (p, s) = (page.clone(), send.clone());
            view.add_SourceChanged(
                &SourceChangedEventHandler::create(Box::new(move |view, _| {
                    if let Some(view) = view {
                        let url = string(|p| view.Source(p))?;
                        *p.borrow_mut() = url.clone();
                        s(Event::Url(id, url));
                    }
                    Ok(())
                })),
                &mut token,
            )?;

            let s = send.clone();
            view.add_HistoryChanged(
                &HistoryChangedEventHandler::create(Box::new(move |view, _| {
                    if let Some(view) = view {
                        let (mut back, mut fwd) = (BOOL::default(), BOOL::default());
                        view.CanGoBack(&mut back)?;
                        view.CanGoForward(&mut fwd)?;
                        s(Event::History(id, back.as_bool(), fwd.as_bool()));
                    }
                    Ok(())
                })),
                &mut token,
            )?;

            let s = send.clone();
            view.add_ContainsFullScreenElementChanged(
                &ContainsFullScreenElementChangedEventHandler::create(Box::new(move |view, _| {
                    if let Some(view) = view {
                        let mut on = BOOL::default();
                        view.ContainsFullScreenElement(&mut on)?;
                        s(Event::Fullscreen(on.as_bool()));
                    }
                    Ok(())
                })),
                &mut token,
            )?;

            let s = send.clone();
            view.add_WindowCloseRequested(
                &WindowCloseRequestedEventHandler::create(Box::new(move |_, _| {
                    s(Event::CloseTab(id));
                    Ok(())
                })),
                &mut token,
            )?;

            // wry ruft seinen eigenen Handler verzögert auf; bis dahin steht hier, ob geklickt wurde.
            view.add_NewWindowRequested(
                &NewWindowRequestedEventHandler::create(Box::new(move |_, args| {
                    if let Some(args) = args {
                        let mut user = BOOL::default();
                        args.IsUserInitiated(&mut user)?;
                        gesture.set(user.as_bool());
                    }
                    Ok(())
                })),
                &mut token,
            )?;

            if let Ok(v) = view.cast::<ICoreWebView2_15>() {
                let s = send.clone();
                v.add_FaviconChanged(
                    &FaviconChangedEventHandler::create(Box::new(move |view, _| {
                        if let Some(v) = view.and_then(|v| v.cast::<ICoreWebView2_15>().ok()) {
                            s(Event::Icon(id, string(|p| v.FaviconUri(p))?));
                        }
                        Ok(())
                    })),
                    &mut token,
                )?;
            }

            let s = send.clone();
            wry_view.controller().add_AcceleratorKeyPressed(
                &AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    let mut event = COREWEBVIEW2_KEY_EVENT_KIND::default();
                    args.KeyEventKind(&mut event)?;
                    if event != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN && event != COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN {
                        return Ok(());
                    }
                    let mut key = 0;
                    args.VirtualKey(&mut key)?;
                    if let Some(action) = shortcut(VIRTUAL_KEY(key as u16)) {
                        args.SetHandled(true)?;
                        s(Event::Key(action));
                    }
                    Ok(())
                })),
                &mut token,
            )?;
        }
        Ok(Hooks { view, core, scripts })
    }
}

/// Tastenkürzel, während die Seite den Fokus hat. Gegenstück zu `keymap` in `ui/app.js`.
fn shortcut(key: VIRTUAL_KEY) -> Option<&'static str> {
    let down = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) } < 0;
    let (ctrl, shift, alt) = (down(VK_CONTROL), down(VK_SHIFT), down(VK_MENU));
    Some(match key {
        VK_F11 => "fullscreen",
        VK_F5 => "reload",
        VK_LEFT if alt => "back",
        VK_RIGHT if alt => "forward",
        _ if !ctrl || alt => return None,
        VK_TAB if shift => "prev_tab",
        VK_TAB => "next_tab",
        VK_T if shift => "reopen",
        VK_O if shift => "bookmarks",
        _ if shift => return None,
        VK_T => "new_tab",
        VK_W => "close_tab",
        VK_L | VK_K => "address",
        VK_F => "find",
        VK_D => "star",
        VK_H => "history",
        VK_J => "downloads",
        VK_R => "reload",
        VK_P => "print",
        VK_OEM_PLUS | VK_ADD => "zoom_in",
        VK_OEM_MINUS | VK_SUBTRACT => "zoom_out",
        VK_0 => "zoom_reset",
        _ => return None,
    })
}
