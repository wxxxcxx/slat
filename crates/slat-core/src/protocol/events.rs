//! Semantic input events delivered from the platform layer to the pure core.
//!
//! The platform layer guarantees five invariants on this event stream
//! (ADR-0048): stable identity, self-consistent facts, eventual consistency
//! without regression, echo suppression, and temporal convergence.

use crate::{
    DisplayId, DisplayInfo, LogicalWindowId, ProcessId, Rect, SpaceId, SpaceInfo, WindowLayer,
};

/// Self-consistent display topology snapshot delivered by the platform layer.
///
/// Unlike the legacy `DisplayInfo` read-port type whose `spaces` field is
/// `Option<Vec<SpaceInfo>>` to represent read failures, `DisplayTopology`
/// carries a complete `Vec<SpaceInfo>` under Platform Guarantee #2 (ADR-0048):
/// unreadable inventories are absorbed below the semantic boundary.
#[derive(Debug, Clone, PartialEq)]
pub struct DisplayTopology {
    pub id: DisplayId,
    pub frame: Rect,
    pub visible_frame: Rect,
    pub menu_bar_height: f64,
    pub spaces: Vec<SpaceInfo>,
    pub current_space: Option<SpaceId>,
    pub name: String,
    pub is_active: bool,
}

impl DisplayTopology {
    pub fn to_display_info(&self) -> DisplayInfo {
        DisplayInfo {
            id: self.id.clone(),
            frame: self.frame,
            visible_frame: self.visible_frame,
            menu_bar_height: self.menu_bar_height,
            spaces: Some(self.spaces.clone()),
            current_space: self.current_space,
            name: self.name.clone(),
            is_active: self.is_active,
        }
    }
}

/// Self-consistent window facts reported by the platform layer.
///
/// This type intentionally excludes `WindowLimits` and live window frames:
/// three-state rendering (`Normal` / `Centered` / `Snapshot Proxy`), size
/// constraint evaluation, and frame readback belong strictly below the
/// semantic boundary in the platform layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowFacts {
    pub id: LogicalWindowId,
    pub pid: ProcessId,
    pub space: SpaceId,
    pub bundle_id: Option<String>,
    pub app_name: Option<String>,
    pub title: Option<String>,
    /// Opaque platform subrole string preserved solely for user window-rule
    /// matching. Core layout decisions must use `is_standard` and never branch
    /// on platform subrole literals.
    pub subrole: Option<String>,
    pub layer: WindowLayer,
    /// True for ordinary standard windows; false for sheets, dialogs, file
    /// panels, and other auxiliary windows.
    pub is_standard: bool,
    pub is_resizable: bool,
    pub has_titlebar: bool,
    pub is_minimized: bool,
    pub is_full_screen: bool,
    pub is_hidden: bool,
}

impl WindowFacts {
    /// Whether the window is eligible to participate in layout management.
    pub const fn is_manageable(&self) -> bool {
        matches!(self.layer, WindowLayer::Normal)
            && !self.is_minimized
            && !self.is_full_screen
            && !self.is_hidden
    }

    /// Whether the window qualifies for the Window Chain by default (before
    /// user overrides or window rules).
    pub const fn is_tiling_eligible(&self) -> bool {
        self.is_manageable() && self.is_standard && self.is_resizable && self.has_titlebar
    }

    /// Whether the window can enter per-window Maximize (standard, manageable,
    /// and resizable). Non-standard sheets, dialogs, and fixed-size windows
    /// are rejected at the semantic boundary.
    pub const fn is_maximizable(&self) -> bool {
        self.is_manageable() && self.is_standard && self.is_resizable
    }
}

/// Semantic system facts pushed into the pure core state machine.
#[derive(Debug, Clone, PartialEq)]
pub enum CoreEvent {
    /// A window appeared on a Space with self-consistent facts.
    WindowAppeared { facts: WindowFacts },
    /// A window closed or left the managed session.
    WindowClosed { id: LogicalWindowId },
    /// A window's self-consistent facts changed (attributes or Space).
    WindowFactsChanged { facts: WindowFacts },
    /// System keyboard focus moved to a window, or became absent/unmanaged.
    FocusChanged { focused: Option<LogicalWindowId> },
    /// Display and Space topology updated.
    TopologyChanged {
        displays: Vec<DisplayTopology>,
        active_display: Option<DisplayId>,
    },
    /// The set of currently visible Spaces across displays changed.
    VisibleSpacesChanged {
        visible_spaces: Vec<SpaceId>,
        active_space: Option<SpaceId>,
    },
}
