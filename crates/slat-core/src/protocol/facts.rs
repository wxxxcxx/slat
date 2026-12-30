//! Semantic world-fact snapshot types delivered from the platform layer to the
//! pure core (`CoreMachine::apply_facts`).
//!
//! The platform layer guarantees five invariants on this snapshot boundary
//! (ADR-0048): stable identity, self-consistent facts, eventual consistency
//! without regression, echo absorption, and temporal convergence.

use crate::{
    DisplayId, DisplayInfo, LogicalWindowId, ProcessId, Rect, SizeConstraints, SpaceId, SpaceInfo,
    WindowLayer,
};

/// Self-consistent display and Space topology snapshot delivered by the
/// platform layer.
///
/// Unlike the legacy `DisplayInfo` read-port type whose `spaces` field is
/// `Option<Vec<SpaceInfo>>` to represent read failures, `DisplaySpaces`
/// carries a complete `Vec<SpaceInfo>` under Platform Guarantee #2 (ADR-0048):
/// unreadable inventories are absorbed below the semantic boundary.
#[derive(Debug, Clone, PartialEq)]
pub struct DisplaySpaces {
    pub id: DisplayId,
    pub frame: Rect,
    pub visible_frame: Rect,
    pub menu_bar_height: f64,
    pub spaces: Vec<SpaceInfo>,
    pub current_space: Option<SpaceId>,
    pub name: String,
    pub is_active: bool,
}

impl DisplaySpaces {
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

/// Platform-supplied origin annotation for a window in [`WorldFacts`].
///
/// The platform layer annotates how a window entered the current snapshot so
/// the pure core can choose insertion semantics (new windows insert after
/// focus; migrated windows append; restored windows reclaim their departure
/// slot). Already-present windows are marked [`WindowOrigin::Existing`] on
/// subsequent snapshots.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WindowOrigin {
    /// Newly created or newly discovered window (uses insert-after-focus).
    Appeared,
    /// Window migrated from another Space or display.
    Migrated,
    /// Window restored (e.g. unminimized or restored to a Space).
    Restored,
    /// Window already present in previous snapshots.
    #[default]
    Existing,
}

/// Self-consistent window facts reported by the platform layer.
///
/// This type carries only binding size constraints (`None` = unknown/unbounded)
/// and no live frame or presentation state: platform measurement, carrier
/// selection, and frame readback belong strictly below the semantic boundary.
#[derive(Debug, Clone, PartialEq)]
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
    /// How this window entered the snapshot, set by the platform layer.
    pub origin: WindowOrigin,
    /// Binding size constraints reported by the platform; jitter within
    /// tolerance is not a fact change.
    pub constraints: SizeConstraints,
}

const CONSTRAINT_TOLERANCE: f64 = 2.0;

fn constraints_close(lhs: SizeConstraints, rhs: SizeConstraints) -> bool {
    fn option_size_close(lhs: Option<crate::Size>, rhs: Option<crate::Size>) -> bool {
        match (lhs, rhs) {
            (None, None) => true,
            (Some(lhs), Some(rhs)) => {
                (lhs.width - rhs.width).abs() <= CONSTRAINT_TOLERANCE
                    && (lhs.height - rhs.height).abs() <= CONSTRAINT_TOLERANCE
            }
            _ => false,
        }
    }
    option_size_close(lhs.min, rhs.min) && option_size_close(lhs.max, rhs.max)
}

impl WindowFacts {
    /// Whether two `WindowFacts` values have identical window attributes
    /// (ignoring transient snapshot [`WindowOrigin`] annotations).
    pub fn same_attributes(&self, other: &Self) -> bool {
        self.id == other.id
            && self.pid == other.pid
            && self.space == other.space
            && self.bundle_id == other.bundle_id
            && self.app_name == other.app_name
            && self.title == other.title
            && self.subrole == other.subrole
            && self.layer == other.layer
            && self.is_standard == other.is_standard
            && self.is_resizable == other.is_resizable
            && self.has_titlebar == other.has_titlebar
            && self.is_minimized == other.is_minimized
            && self.is_full_screen == other.is_full_screen
            && self.is_hidden == other.is_hidden
            && constraints_close(self.constraints, other.constraints)
    }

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

/// Complete self-consistent world-fact snapshot pushed into
/// [`super::CoreMachine::apply_facts`].
///
/// Repeating the same `WorldFacts` is idempotent and produces zero [`Effect`]s.
/// Slat's own surfaces (stand-ins, toasts, overlays) are filtered out by the
/// platform layer before constructing `WorldFacts`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WorldFacts {
    /// All currently managed windows with self-consistent facts.
    pub windows: Vec<WindowFacts>,
    /// Current system keyboard focus observed by the platform layer (distinct
    /// from the live command-time `FocusSnapshot`).
    pub focus: Option<LogicalWindowId>,
    /// Display and Space topology including each display's currently visible
    /// Space.
    pub displays: Vec<DisplaySpaces>,
}
