use crate::{LiveWindow, WindowLayer};

pub(super) const STANDARD_WINDOW_SUBROLE: &str = concat!("AX", "StandardWindow");
pub(super) const DIALOG_SUBROLE: &str = concat!("AX", "Dialog");
pub(super) const SYSTEM_DIALOG_SUBROLE: &str = concat!("AX", "SystemDialog");
const OPEN_PANEL_IDENTIFIER: &str = "open-panel";
const SAVE_PANEL_IDENTIFIER: &str = "save-panel";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowClass {
    Ignored,
    Tiled,
    Floating,
}

impl WindowClass {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ignored => "ignored",
            Self::Tiled => "tiled",
            Self::Floating => "floating",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowFacts {
    pub layer: WindowLayer,
    pub is_on_screen: bool,
    pub subrole: Option<String>,
}

impl From<&LiveWindow> for WindowFacts {
    fn from(live: &LiveWindow) -> Self {
        Self {
            layer: live.layer(),
            is_on_screen: live.is_on_screen(),
            subrole: live.subrole.clone(),
        }
    }
}

pub struct WindowClassifier;

impl WindowClassifier {
    pub fn local_classify(facts: WindowFacts) -> Option<WindowClass> {
        if facts.layer != WindowLayer::Normal || !facts.is_on_screen {
            return Some(WindowClass::Ignored);
        }
        match facts.subrole.as_deref() {
            Some(STANDARD_WINDOW_SUBROLE) | None | Some("") => None,
            Some(DIALOG_SUBROLE | SYSTEM_DIALOG_SUBROLE) => Some(WindowClass::Floating),
            Some(_) => Some(WindowClass::Floating),
        }
    }

    pub fn resolve(facts: WindowFacts, size_is_settable: bool) -> WindowClass {
        if let Some(settled) = Self::local_classify(facts.clone()) {
            return settled;
        }
        if facts.subrole.as_deref() == Some(STANDARD_WINDOW_SUBROLE) && size_is_settable {
            WindowClass::Tiled
        } else {
            WindowClass::Floating
        }
    }

    pub fn needs_size_probe(facts: WindowFacts) -> bool {
        Self::local_classify(facts).is_none()
    }
}

/// What Maximize does with a managed window that is not the maximized target.
/// Ordinary standard windows are parked at the configured offscreen corner;
/// sheets, dialogs, system dialogs and file panels stay where the user can
/// interact with them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaximizeWindowDisposition {
    Park,
    LeaveVisible,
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
        MaximizeWindowDisposition::Park
    } else {
        MaximizeWindowDisposition::LeaveVisible
    }
}
