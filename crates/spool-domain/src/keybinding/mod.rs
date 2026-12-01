//! Pure hotkey values and parsing shared by configuration and the event adapter.

mod action;
mod chord;
mod command;
mod parse;
mod table;
#[cfg(test)]
mod tests;

pub use action::HotkeyAction;
pub use chord::{KeyChord, KeyChordError, KeyModifiers};
pub use command::{HotkeyCommand, HotkeyCommandError};
pub use table::{KeyBinding, KeyBindingTable};
