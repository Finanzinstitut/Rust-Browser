//! JNI-Brücke zwischen der Kotlin-Oberfläche und dem Rust-Kern.
//! Gegenstück: `android/app/src/main/java/dev/oxide/browser/Native.kt`.

use jni::objects::{JByteArray, JClass, JString};
use jni::sys::{jboolean, jint};
use jni::JNIEnv;
use oxide_core::adblock::{guess_kind, Verdict};
use oxide_core::Core;
use serde_json::{json, Value};
use std::fs::File;
use std::io::Read;
use std::os::fd::FromRawFd;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::OnceLock;

static CORE: OnceLock<Core> = OnceLock::new();

fn text(env: &mut JNIEnv, s: &JString) -> String {
    env.get_string(s).map(Into::into).unwrap_or_default()
}

fn out<'a>(env: &JNIEnv<'a>, s: &str) -> JString<'a> {
    env.new_string(s).unwrap_or_default()
}

/// Verpackt ein Ergebnis als `{"ok":…}` bzw. `{"err":…}`. Ein Absturz im Kern darf nicht über die
/// JNI-Grenze laufen (das beendet den Prozess), sondern wird zum Fehler.
fn envelope(work: impl FnOnce() -> Result<Value, String>) -> String {
    let result = catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|_| Err("internal_error".into()));
    match result {
        Ok(v) => json!({ "ok": v }),
        Err(e) => json!({ "err": e }),
    }
    .to_string()
}

fn core() -> Result<&'static Core, String> {
    CORE.get().ok_or_else(|| "not_open".into())
}

#[no_mangle]
pub extern "system" fn Java_dev_oxide_browser_Native_open<'a>(mut env: JNIEnv<'a>, _: JClass, dir: JString) -> JString<'a> {
    let dir = text(&mut env, &dir);
    let r = envelope(|| {
        if CORE.get().is_none() {
            let _ = CORE.set(Core::open(dir.as_ref())?);
        }
        Ok(Value::Null)
    });
    out(&env, &r)
}

#[no_mangle]
pub extern "system" fn Java_dev_oxide_browser_Native_rawCall<'a>(
    mut env: JNIEnv<'a>,
    _: JClass,
    method: JString,
    args: JString,
) -> JString<'a> {
    let (method, args) = (text(&mut env, &method), text(&mut env, &args));
    let r = envelope(|| core()?.call(&method, &serde_json::from_str(&args).map_err(|e| e.to_string())?));
    out(&env, &r)
}

/// Entscheidung zu einer Anfrage: `null` = laden, `[0]` = sperren, `[1, adresse…]` = umschreiben,
/// `[2, mime…, 0, inhalt…]` = durch Ersatzinhalt beantworten.
#[no_mangle]
pub extern "system" fn Java_dev_oxide_browser_Native_check<'a>(
    mut env: JNIEnv<'a>,
    _: JClass,
    url: JString,
    page: JString,
    accept: JString,
    dest: JString,
    method: JString,
) -> JByteArray<'a> {
    let null = || JByteArray::default();
    let Some(core) = CORE.get() else { return null() };
    let [url, page, accept, dest, method] = [url, page, accept, dest, method].map(|s| text(&mut env, &s));
    let verdict = catch_unwind(AssertUnwindSafe(|| {
        let kinds: &[&str] = match dest.as_str() {
            "document" => &["document"],
            "popup" => &["popup", "document"],
            "iframe" | "frame" => &["subdocument"],
            "script" | "worker" | "sharedworker" | "serviceworker" => &["script"],
            "style" => &["stylesheet"],
            "image" => &["image"],
            "font" => &["font"],
            "audio" | "video" | "track" => &["media"],
            "empty" => &["xmlhttprequest"],
            _ => match guess_kind(&url, &accept, false) {
                // Ohne Dateiendung sind Skript und XHR nicht zu unterscheiden; beide Regelarten prüfen.
                "xmlhttprequest" => &["xmlhttprequest", "script"],
                k => &[k][..],
            },
        };
        let mut rewrite = Verdict::Allow;
        for kind in kinds {
            match core.shield.check(&url, &page, kind, &method) {
                Verdict::Allow => {}
                r @ Verdict::Rewrite(_) => rewrite = r,
                v => return v,
            }
        }
        rewrite
    }))
    .unwrap_or(Verdict::Allow);
    let bytes = match verdict {
        Verdict::Allow => return null(),
        Verdict::Block => vec![0],
        Verdict::Rewrite(to) => [&[1], to.as_bytes()].concat(),
        Verdict::Replace { mime, body } => [&[2], mime.as_bytes(), &[0], &body].concat(),
    };
    env.byte_array_from_slice(&bytes).unwrap_or_default()
}

#[no_mangle]
pub extern "system" fn Java_dev_oxide_browser_Native_pageScript<'a>(mut env: JNIEnv<'a>, _: JClass, url: JString) -> JString<'a> {
    let url = text(&mut env, &url);
    let js = catch_unwind(AssertUnwindSafe(|| CORE.get().map(|c| c.shield.page_script(&url)))).ok().flatten();
    out(&env, &js.unwrap_or_default())
}

/// `query` ist `[klassen, ids, ausnahmen]` aus dem Filterskript (nicht vertrauenswürdig).
#[no_mangle]
pub extern "system" fn Java_dev_oxide_browser_Native_genericCss<'a>(mut env: JNIEnv<'a>, _: JClass, query: JString) -> JString<'a> {
    let query = text(&mut env, &query);
    let css = catch_unwind(AssertUnwindSafe(|| {
        let (c, i, x): (Vec<String>, Vec<String>, Vec<String>) = serde_json::from_str(&query).ok()?;
        Some(CORE.get()?.shield.generic_css(&c, &i, &x.into_iter().collect()))
    }));
    out(&env, &css.ok().flatten().unwrap_or_default())
}

#[no_mangle]
pub extern "system" fn Java_dev_oxide_browser_Native_formsScript<'a>(env: JNIEnv<'a>, _: JClass) -> JString<'a> {
    out(&env, oxide_core::FORMS_JS)
}

#[no_mangle]
pub extern "system" fn Java_dev_oxide_browser_Native_rawFill<'a>(mut env: JNIEnv<'a>, _: JClass, id: JString, page: JString) -> JString<'a> {
    let (id, page) = (text(&mut env, &id), text(&mut env, &page));
    let r = envelope(|| Ok(core()?.fill_script(&id, &page)?.into()));
    out(&env, &r)
}

/// Importiert aus einem Dateideskriptor, den Kotlin per `detachFd` abgegeben hat.
#[no_mangle]
pub extern "system" fn Java_dev_oxide_browser_Native_rawImport<'a>(env: JNIEnv<'a>, _: JClass, fd: jint) -> JString<'a> {
    // SAFETY: Der Aufrufer überträgt den Besitz; die Datei wird hier genau einmal geschlossen.
    let mut file = unsafe { File::from_raw_fd(fd) };
    let r = envelope(|| {
        let mut data = Vec::new();
        file.read_to_end(&mut data).map_err(|e| e.to_string())?;
        core()?.import_bytes(&data)
    });
    out(&env, &r)
}

#[no_mangle]
pub extern "system" fn Java_dev_oxide_browser_Native_activeOn(mut env: JNIEnv, _: JClass, url: JString) -> jboolean {
    let url = text(&mut env, &url);
    CORE.get().is_some_and(|c| c.shield.active_on(&url)) as jboolean
}
