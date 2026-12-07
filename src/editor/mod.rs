//! Text-editing model of the built-in editor: buffer, cursors, undo, commands, find and
//! replace. Pure (no egui): `ui::code_editor` draws a [`Doc`] and feeds it keys.

// Lists of byte ranges (selections, matches, scopes) are meant, never `vec![a..b]` as a
// shorthand for the numbers in the range.
#![allow(clippy::single_range_in_vec_init)]

pub mod buffer;
pub mod command;
pub mod doc;
pub mod find;
pub mod history;
pub mod lang;
pub mod lines;
pub mod motion;
pub mod select;
pub mod typing;
pub mod wrap;

#[cfg(test)]
mod tests;

pub use buffer::{Bias, Buffer, Edit};
pub use command::Cmd;
pub use doc::{Doc, Sel};
pub use motion::Motion;
