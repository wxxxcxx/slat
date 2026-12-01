use spool_domain::{KeyBinding, KeyBindingTable, KeyModifiers};
use std::rc::Rc;

/// Returns whether the matched event was consumed. `false` leaves the original
/// event untouched for the foreground application.
pub(super) type ActionCallback = Rc<dyn Fn(KeyBinding) -> bool>;

/// What happened when the daemon requested global-hotkey registration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotkeyStartReport {
    pub tap_created: bool,
    pub local_monitor_active: bool,
    pub tap_error: Option<String>,
    pub local_monitor_error: Option<String>,
}

/// Observable recovery state for the real CGEventTap probe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HotkeyRecoveryStatus {
    pub enabled: bool,
    pub recovery_count: u32,
}

/// Platform-neutral modifier flags captured by the real hotkey probe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModifierSnapshot(pub u8);

impl ModifierSnapshot {
    pub const COMMAND: u8 = 1 << 0;
    pub const OPTION: u8 = 1 << 1;
    pub const CONTROL: u8 = 1 << 2;
    pub const SHIFT: u8 = 1 << 3;

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub const fn from_key_modifiers(modifiers: KeyModifiers) -> Self {
        let mut bits = 0;
        if modifiers.contains(KeyModifiers::COMMAND) {
            bits |= Self::COMMAND;
        }
        if modifiers.contains(KeyModifiers::OPTION) {
            bits |= Self::OPTION;
        }
        if modifiers.contains(KeyModifiers::CONTROL) {
            bits |= Self::CONTROL;
        }
        if modifiers.contains(KeyModifiers::SHIFT) {
            bits |= Self::SHIFT;
        }
        Self(bits)
    }
}

pub(super) trait SessionTapBackend {
    fn start(&mut self, table: KeyBindingTable, on_action: ActionCallback) -> Result<(), String>;
    fn stop(&mut self);
    fn is_enabled(&self) -> bool;
    fn disable_for_probe(&mut self);
    fn recover_if_disabled(&mut self) -> bool;
    fn recovery_count(&self) -> u32;
}

pub(super) trait LocalMonitorBackend {
    fn start(&mut self, table: KeyBindingTable, on_action: ActionCallback) -> Result<(), String>;
    fn stop(&mut self);
}
