use crate::window::{LiveWindow, WindowLimits};
use slat_core::{ProcessId, Rect, Size, WindowId};

/// The application the user is looking at, as AppKit reports it.
///
/// `bundle_identifier` is `None` when the application has no bundle id
/// (a bare executable); a read that could not establish the fact is `Err`,
/// never a fabricated `None`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrontmostApplication {
    pub pid: i32,
    pub bundle_identifier: Option<String>,
    /// The running executable's file name, e.g. `SlatApp`. A bare Mach-O
    /// has no bundle identifier, so this is the one fact that still names it.
    pub executable_name: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PermissionStatus {
    pub accessibility_granted: bool,
    pub screen_capture_granted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindowFact {
    pub frame: Option<Rect>,
    pub is_full_screen: bool,
}

/// The two Accessibility facts a dispatched minimize or fullscreen action
/// confirms against.
///
/// This is deliberately smaller than [`crate::LiveWindow`]: the action only
/// needs the end state, and reading it must be cheap enough for the engine
/// loop to take it once after a bounded delay rather than waiting on the
/// write's own path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowControlState {
    pub is_minimized: bool,
    pub is_full_screen: bool,
}

/// One named window's facts and size limits, read directly rather than from a
/// snapshot generation. See [`super::WindowReading::live_window_read_now`].
/// One named window's facts and size limits, read directly rather than from a
/// snapshot generation. See [`super::WindowReading::live_window_read_now`].
#[derive(Debug, Clone, PartialEq)]
pub struct LiveWindowRead {
    pub live: LiveWindow,
    pub limits: WindowLimits,
}

/// Core Accessibility facts for one window on a non-active Space, read
/// through the bounded off-Space remote-token locator.
#[derive(Debug, Clone, PartialEq)]
pub struct OffSpaceWindowFacts {
    pub role: Option<String>,
    pub subrole: Option<String>,
    pub min_size: Option<Size>,
    pub max_size: Option<Size>,
    pub title: Option<String>,
    pub frame: Option<Rect>,
    pub has_titlebar: bool,
    pub is_resizable: bool,
    pub is_minimized: bool,
    pub is_full_screen: bool,
}

impl OffSpaceWindowFacts {
    /// The Window Chain's standard-window whitelist, matching
    /// [`crate::LiveWindow::is_standard_window`].
    pub fn is_standard_window(&self) -> bool {
        self.role.as_deref() == Some("AXWindow")
            && self.subrole.as_deref() == Some(["AX", "StandardWindow"].concat().as_str())
    }

    /// The same tiling admission predicate foreground windows use, over the
    /// facts an off-Space read can establish.
    pub fn is_tiling_eligible(&self) -> bool {
        self.is_standard_window()
            && self.has_titlebar
            && self.is_resizable
            && !self.is_minimized
            && !self.is_full_screen
    }
}

/// Which snapshot generation read one window's Accessibility facts.
///
/// A generation is the snapshot's own monotonic publish sequence
/// (`WindowSnapshot::request_id`). `Current` means this generation re-read the
/// facts; `Retained` means `AXWindows` did not enumerate the window this
/// generation, so the facts come from an older one. Accessibility only
/// enumerates windows WindowServer reports on-screen on the displayed Spaces,
/// so a window on another Space, minimized or hidden keeps its last facts —
/// and must say how old they are instead of passing them off as current.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowFactAge {
    Current { generation: u64 },
    Retained { generation: u64 },
}

impl WindowFactAge {
    /// The generation the facts were read in, current or retained.
    pub const fn generation(self) -> u64 {
        match self {
            Self::Current { generation } | Self::Retained { generation } => generation,
        }
    }

    /// Whether this generation did not re-read the facts.
    pub const fn is_retained(self) -> bool {
        matches!(self, Self::Retained { .. })
    }
}

/// Last published facts about a window, retained independently of the full
/// snapshot generation. Read-only diagnostics use this instead of a live AX
/// read, so it can answer while a newer snapshot is still pending.
///
/// The first four fields come from the current WindowServer inventory and
/// AppKit and are refreshed every generation; the last three are Accessibility
/// facts and may be retained, which `facts_age` states. `is_on_screen` is
/// never retained: it is the field that made `dump` report a window on another
/// Space as on-screen.
#[derive(Debug, Clone, PartialEq)]
pub struct RecentWindowSnapshot {
    pub pid: ProcessId,
    pub app_name: Option<String>,
    pub title: Option<String>,
    pub frame: Option<Rect>,
    pub is_on_screen: bool,
    pub is_minimized: bool,
    pub is_hidden: bool,
    pub facts_age: WindowFactAge,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadError {
    AccessibilityDenied,
    ScreenCaptureDenied,
    Timeout(String),
    Unavailable(String),
    Platform(String),
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AccessibilityDenied => {
                write!(formatter, "Accessibility permission is not granted")
            }
            Self::ScreenCaptureDenied => {
                write!(formatter, "Screen Recording permission is not granted")
            }
            Self::Timeout(operation) => write!(formatter, "{operation} timed out"),
            Self::Unavailable(operation) => write!(formatter, "{operation} is unavailable"),
            Self::Platform(message) => formatter.write_str(message),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum WindowWriteError {
    AccessibilityDenied,
    WindowNotFound(WindowId),
    Platform(String),
}

impl std::fmt::Display for WindowWriteError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AccessibilityDenied => {
                write!(formatter, "Accessibility permission is not granted")
            }
            Self::WindowNotFound(window_id) => {
                write!(formatter, "window #{} no longer exists", window_id.0)
            }
            Self::Platform(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for WindowWriteError {}
