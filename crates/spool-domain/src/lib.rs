//! Pure Spool domain types, engine commands, and capability ports.

#![forbid(unsafe_code)]

mod config;
mod display;
mod geometry;
mod ids;
mod keybinding;
mod ports;
mod window;

pub use config::{FocusWrapping, LayoutConfig, LayoutPadding, OffscreenCorner};
pub use display::{DisplayInfo, SpaceSwitchOutcome};
pub use geometry::{Point, Rect, Size};
pub use ids::{DisplayId, ProcessId, SpaceId, SpaceType, WindowId, WindowLayer};
pub use keybinding::{HotkeyAction, KeyBinding, KeyChord, KeyChordError, KeyModifiers};
pub use ports::{
    DisplayAndSpaceReading, PermissionReading, PermissionStatus, PointerReading, ReadError,
    SpaceSwitching, WindowReading,
};
pub use window::{
    LiveWindow, Window, WindowFilterOptions, WindowLimits, WindowSnapshot, contains_point,
};
