use crate::legacy::LiveWindow;
use slat_core::{
    MaximizeWindowDisposition, OPEN_PANEL_IDENTIFIER, SAVE_PANEL_IDENTIFIER,
    WindowClassificationFacts,
};

impl From<&LiveWindow> for WindowClassificationFacts {
    fn from(live: &LiveWindow) -> Self {
        Self {
            layer: live.layer(),
            is_on_screen: live.is_on_screen(),
            subrole: live.subrole.clone(),
        }
    }
}

/// Whether a window the Known Spaces do not manage is a sheet, dialog, file
/// panel, menu or tooltip: the class Monocle's target rule freezes on, as
/// opposed to an ordinary standard window it clears the target for. The panel
/// identifiers are checked first for the same reason the parking disposition
/// does: those panels can report either subrole.
pub fn is_non_standard_window(live: &LiveWindow) -> bool {
    if live.identifier.as_deref().is_some_and(|identifier| {
        identifier.eq_ignore_ascii_case(OPEN_PANEL_IDENTIFIER)
            || identifier.eq_ignore_ascii_case(SAVE_PANEL_IDENTIFIER)
    }) {
        return true;
    }
    !live.is_standard_window()
}

/// Classify a still-managed window for Maximize parking. This lives in the
/// domain so the daemon never has to re-encode AX subrole or identifier strings.
/// The Open/Save panel identifiers are checked first because those panels can
/// report either a sheet/dialog subrole or a standard-window subrole depending
/// on how the app presents them. A window that cannot receive a layout write is
/// left alone so Maximize never turns a transient AX read gap into a park.
pub fn maximize_window_disposition(live: &LiveWindow) -> MaximizeWindowDisposition {
    if !live.is_layout_writable_ignoring_on_screen() {
        return MaximizeWindowDisposition::LeaveVisible;
    }
    if live.identifier.as_deref().is_some_and(|identifier| {
        identifier.eq_ignore_ascii_case(OPEN_PANEL_IDENTIFIER)
            || identifier.eq_ignore_ascii_case(SAVE_PANEL_IDENTIFIER)
    }) {
        return MaximizeWindowDisposition::LeaveVisible;
    }
    if live.is_standard_window() {
        MaximizeWindowDisposition::Offscreen
    } else {
        MaximizeWindowDisposition::LeaveVisible
    }
}
