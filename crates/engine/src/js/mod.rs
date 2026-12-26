//! Die eigene JavaScript-Maschine von Oxide.

mod ast;
mod compile;
mod date;
pub mod lib;
mod names;
mod parse;
mod regex;
mod text;
pub mod vm;

pub use names::{Names, PropKey};
pub use text::{number_text, parse_number, Text};
pub use vm::*;

#[cfg(test)]
mod tests;
