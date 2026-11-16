//! Pure Spool domain types, engine commands, and capability ports.

#![forbid(unsafe_code)]

mod config;
mod geometry;
mod keybinding;

pub use config::{FocusWrapping, LayoutConfig, LayoutPadding, OffscreenCorner};
pub use geometry::{Point, Rect, Size};
pub use keybinding::{HotkeyAction, KeyBinding, KeyChord, KeyChordError, KeyModifiers};
