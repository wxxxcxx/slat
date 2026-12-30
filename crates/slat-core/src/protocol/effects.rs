//! Semantic output effects emitted by the pure core state machine.
//!
//! Layout visibility intents express only `Place` and `Hide`. Platform write
//! mechanics (`Park`, `Unpark`, `Reach`, clamping, axes, interactive flags,
//! stand-in flights, and fallback chains) live strictly below this boundary.

use crate::{DisplayId, LogicalWindowId, Point, ProcessId, Rect, SpaceId};

/// Semantic severity of a user-facing notification emitted by the core.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotificationLevel {
    Info,
    Warning,
}

/// Pure data payload for a user-facing toast or status notification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
    pub level: NotificationLevel,
    pub title: String,
    pub detail: Option<String>,
}

impl Notification {
    pub fn info(title: impl Into<String>) -> Self {
        Self {
            level: NotificationLevel::Info,
            title: title.into(),
            detail: None,
        }
    }

    pub fn warning(title: impl Into<String>) -> Self {
        Self {
            level: NotificationLevel::Warning,
            title: title.into(),
            detail: None,
        }
    }
}

/// Declarative intent emitted by the pure core for the platform layer to
/// execute.
///
/// Layout effects (`Place` and `Hide`) declare the full target visibility set
/// for affected windows on each pass. `Place.frame` is the core-computed
/// attained placement; `Place.slot` is the container slot frame used by
/// daemon geometry (backdrop/divider/slot drag handle) and never by the
/// convergence engine. The platform layer diffs against its previous state,
/// skips unchanged targets, and selects its own presentation carrier.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// Place a managed window at its core-computed attained frame.
    Place {
        id: LogicalWindowId,
        frame: Rect,
        /// Container slot frame for daemon presentation geometry; Engine uses
        /// only `frame`.
        slot: Rect,
    },
    /// Hide a managed window from the active view (e.g. background windows
    /// during Maximize or future tag hiding).
    Hide { id: LogicalWindowId },
    /// Transfer system keyboard focus to a window.
    Focus { id: LogicalWindowId },
    /// Raise a window in the z-order without implying focus transfer.
    Raise { id: LogicalWindowId },
    /// Move a window to a target Space.
    MoveToSpace { id: LogicalWindowId, space: SpaceId },
    /// Switch a display to a target Space.
    SwitchSpace { display: DisplayId, target: SpaceId },
    /// Create a new Space on a display.
    CreateSpace { display: DisplayId },
    /// Destroy a Space.
    DestroySpace { space: SpaceId },
    /// Reorder a Space to a target index within its display's Space strip.
    MoveSpace { space: SpaceId, target_index: usize },
    /// Minimize a window.
    Minimize { id: LogicalWindowId },
    /// Close a window.
    Close { id: LogicalWindowId },
    /// Enter or exit native fullscreen for a window.
    Fullscreen { id: LogicalWindowId, enter: bool },
    /// Request termination of an application process.
    QuitApp { pid: ProcessId },
    /// Warp the pointer to a screen coordinate.
    WarpPointer { point: Point },
    /// Emit a user-facing notification (e.g. mode change or command rejection).
    Notify(Notification),
}
