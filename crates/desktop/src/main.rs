//! Oxide für Windows 11. Unter Linux lauffähig als Entwicklungsvorschau (ohne Netzwerkfilter).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod release;
#[cfg(all(windows, target_env = "gnu"))]
mod loader;
#[cfg(windows)]
mod update;
mod version;
#[cfg(windows)]
mod win;

use app::{App, Event};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};
use tao::event::{Event as TaoEvent, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};

/// Ordner unter `Programs` und Name der Verknüpfung.
#[cfg(windows)]
pub const PLACE: &str = "Oxide";

fn main() {
    #[cfg(all(windows, not(debug_assertions)))]
    match update::run() {
        Ok(true) => return,
        Ok(false) => {}
        Err(e) => win::message_box(&format!("Oxide konnte nicht aktualisiert werden.\n\n{e}")),
    }
    let event_loop = EventLoopBuilder::<Event>::with_user_event().build();
    let app = match App::new(&event_loop, event_loop.create_proxy()) {
        Ok(app) => app,
        Err(e) => return fatal(&e),
    };
    let app = Rc::new(RefCell::new(app));
    app.borrow_mut().me = Rc::downgrade(&app);

    event_loop.run(move |event, _, flow| {
        let mut a = app.borrow_mut();
        match event {
            TaoEvent::UserEvent(e) => a.handle(e),
            TaoEvent::WindowEvent { event: WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. }, .. } => a.relayout(),
            TaoEvent::WindowEvent { event: WindowEvent::CloseRequested, .. } => a.quit = true,
            _ => {}
        }
        if a.quit {
            a.save_session();
            *flow = ControlFlow::Exit;
            return;
        }
        // Zustandsänderungen gebündelt an die Oberfläche geben.
        *flow = match a.flush() {
            Some(wait) => ControlFlow::WaitUntil(Instant::now() + wait.min(Duration::from_millis(500))),
            None => ControlFlow::Wait,
        };
    });
}

fn fatal(message: &str) {
    #[cfg(windows)]
    win::message_box(message);
    eprintln!("{message}");
}
