//! Beim Cross-Build mit MinGW lässt sich Microsofts statischer WebView2-Loader nicht linken.
//! Damit trotzdem eine einzelne .exe genügt, steckt die Loader-DLL (Microsoft, BSD-Lizenz) in der
//! Anwendung; die folgenden Funktionen ersetzen den sonst nötigen DLL-Import.

use std::ffi::c_void;
use std::sync::OnceLock;
use windows::core::{HRESULT, HSTRING, PCSTR, PCWSTR, PWSTR};
use windows::Win32::Foundation::{E_FAIL, HMODULE};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

static DLL: &[u8] = include_bytes!("../assets/WebView2Loader.dll");

fn module() -> Option<HMODULE> {
    static MODULE: OnceLock<Option<usize>> = OnceLock::new();
    MODULE
        .get_or_init(|| {
            let dir = dirs::data_local_dir()?.join("Oxide");
            std::fs::create_dir_all(&dir).ok()?;
            let path = dir.join("WebView2Loader.dll");
            // Immer den Inhalt vergleichen, nicht nur die Existenz: nur unsere DLL laden.
            if std::fs::read(&path).ok().as_deref() != Some(DLL) {
                std::fs::write(&path, DLL).ok()?;
            }
            let module = unsafe { LoadLibraryW(&HSTRING::from(path.as_path())) }.ok()?;
            Some(module.0 as usize)
        })
        .map(|m| HMODULE(m as *mut c_void))
}

macro_rules! forward {
    ($name:ident($($arg:ident: $ty:ty),*)) => {
        #[no_mangle]
        #[allow(non_snake_case, clippy::missing_safety_doc)]
        pub unsafe extern "system" fn $name($($arg: $ty),*) -> HRESULT {
            const NAME: PCSTR = PCSTR(concat!(stringify!($name), "\0").as_ptr());
            let Some(f) = module().and_then(|m| GetProcAddress(m, NAME)) else { return E_FAIL };
            let f: unsafe extern "system" fn($($ty),*) -> HRESULT = std::mem::transmute(f);
            f($($arg),*)
        }
    };
}

forward!(CreateCoreWebView2EnvironmentWithOptions(folder: PCWSTR, data: PCWSTR, options: *mut c_void, handler: *mut c_void));
forward!(CreateCoreWebView2Environment(handler: *mut c_void));
forward!(GetAvailableCoreWebView2BrowserVersionString(folder: PCWSTR, version: *mut PWSTR));
forward!(GetAvailableCoreWebView2BrowserVersionStringWithOptions(folder: PCWSTR, options: *mut c_void, version: *mut PWSTR));
forward!(CompareBrowserVersions(a: PCWSTR, b: PCWSTR, result: *mut i32));
