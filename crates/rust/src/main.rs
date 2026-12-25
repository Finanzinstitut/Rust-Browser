//! Oxide auf der Rust-Engine Servo: Oberfläche und Seiten zeichnet dieses Programm selbst.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[path = "../../desktop/src/app.rs"]
mod app;
mod cookies;
mod engine;
mod keys;
#[path = "../../desktop/src/release.rs"]
mod release;
#[cfg(windows)]
#[allow(dead_code)] // Eingerichtet wird aus `setup`; hier braucht es nur `install`.
#[path = "../../desktop/src/update.rs"]
mod update;
#[path = "../../desktop/src/version.rs"]
mod version;
#[cfg(windows)]
mod win;

use app::{App, Event};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};
use tao::event::{Event as TaoEvent, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};

/// Wie in `setup`.
#[cfg(windows)]
pub const PLACE: &str = "Oxide Rust";

fn main() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let event_loop = EventLoopBuilder::<Event>::with_user_event().build();
    let app = match App::new(&event_loop, event_loop.create_proxy()) {
        Ok(app) => app,
        Err(e) => {
            #[cfg(windows)]
            win::message_box(&e);
            return eprintln!("{e}");
        }
    };
    // Im Option, damit Servo beim Beenden abgebaut wird und Cookies sichert.
    let mut app = Some(Rc::new(RefCell::new(app)));
    if let Some(a) = &app {
        a.borrow_mut().me = Rc::downgrade(a);
    }
    event_loop.run(move |event, _, flow| {
        let Some(shared) = app.clone() else { return *flow = ControlFlow::Exit };
        let mut a = shared.borrow_mut();
        let mut force = false;
        match event {
            TaoEvent::UserEvent(e) => a.handle(e),
            TaoEvent::WindowEvent { event, .. } => match event {
                WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                    a.relayout();
                    force = true;
                }
                WindowEvent::CloseRequested => a.quit = true,
                other => a.input(&other),
            },
            TaoEvent::RedrawRequested(_) => force = true,
            _ => {}
        }
        if a.quit {
            a.save_session();
            drop(a);
            drop(shared);
            let dir = app.take().map(|a| a.borrow().engine.dir.clone());
            // `app` ist fort, Servo hat gespeichert.
            if let Some(dir) = dir {
                cookies::Keeper::done(&dir);
            }
            *flow = ControlFlow::Exit;
            return;
        }
        a.engine.paint(force);
        // Zustandsänderungen gebündelt an die Oberfläche geben.
        let late = a.engine.catch_up();
        *flow = match a.flush().into_iter().chain(late).min() {
            Some(wait) => ControlFlow::WaitUntil(Instant::now() + wait.min(Duration::from_millis(500))),
            None => ControlFlow::Wait,
        };
    });
}
