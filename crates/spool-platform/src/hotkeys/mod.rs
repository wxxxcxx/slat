//! Session-wide global hotkeys backed by a consuming `CGEventTap`.

mod manager;
mod system;
#[cfg(test)]
mod tests;
mod types;

pub use manager::GlobalHotkeyManager;
pub use types::{HotkeyRecoveryStatus, HotkeyStartReport, ModifierSnapshot};
