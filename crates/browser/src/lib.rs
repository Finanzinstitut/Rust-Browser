//! Oxide Pur: ein Browser, der alles selbst macht. Seiten liest, rechnet und zeichnet `oxide-engine`;
//! hier wohnen Netz, Tabs, Oberfläche und das Windows-Fenster.

pub mod alt;
pub mod draw;
pub mod field;
pub mod jar;
pub mod net;
pub mod pages;
pub mod release;
pub mod store;
pub mod ui;
#[cfg(windows)]
pub mod update;
pub mod version;
#[cfg(windows)]
pub mod win;
pub mod worker;
