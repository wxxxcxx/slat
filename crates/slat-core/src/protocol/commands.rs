//! Semantic commands, live focus snapshots, and synchronous command outcomes.

use crate::{
    DestroySpaceTarget, DisplayId, DisplayTarget, FocusCommand, FocusDirection, LogicalWindowId,
    MoveSpaceTarget, ProcessId, SpaceTarget,
};

/// Authoritative live focus snapshot refreshed by the platform layer at
/// command entry.
///
/// The core never caches authoritative focus truth; it only maintains
/// per-Space MRU history for fallback ordering. Commands that require a
/// focused window fail closed when `window` is `None`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FocusSnapshot {
    /// Currently focused logical window, if readable and live.
    pub window: Option<LogicalWindowId>,
    /// Frontmost application PID, if readable.
    pub frontmost_pid: Option<ProcessId>,
    /// Frontmost application bundle ID, if readable.
    pub frontmost_bundle_id: Option<String>,
    /// Frontmost application executable name, if readable.
    pub frontmost_executable_name: Option<String>,
    /// Live fullscreen state of `window` when refreshed directly at command
    /// entry (covers unmanaged windows absent from `CoreMachine::windows`).
    pub focused_is_full_screen: Option<bool>,
    /// Active display reported by the system, if readable.
    pub active_display: Option<DisplayId>,
}

/// A user-visible edge of the Window Chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChainEdge {
    First,
    Last,
}

/// Focused-window ratio adjustment action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutRatioAction {
    Cycle,
    Grow,
    Shrink,
}

impl LayoutRatioAction {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cycle => "cycle",
            Self::Grow => "grow",
            Self::Shrink => "shrink",
        }
    }
}

/// Native fullscreen command intent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FullscreenAction {
    Enter,
    Exit,
    Toggle,
}

/// Semantic command payload dispatched into [`crate::CoreMachine::handle_command`].
#[derive(Debug, Clone, PartialEq)]
pub enum CommandKind {
    // Layout & Window Chain
    Swap(FocusDirection),
    SwapSlots {
        slot_a: usize,
        slot_b: usize,
    },
    InsertFocused(ChainEdge),
    InsertWindow {
        window_id: LogicalWindowId,
        slot: usize,
    },
    AdjustLayoutRatio(LayoutRatioAction),
    SetSlotProfileRatio {
        slot: usize,
        ratio: f64,
    },
    ResetSlotProfile,
    UndoSlotProfileReset,

    // Focus & navigation
    Focus(FocusCommand),
    FocusDisplay(DisplayTarget),

    // Layer & mode toggles
    ToggleFloating,
    Maximize,
    ToggleTiling,

    // Window & application actions
    Fullscreen(FullscreenAction),
    Minimize,
    CloseWindow,
    QuitApp,

    // Space & display operations
    SwitchSpace(SpaceTarget),
    MoveToSpace {
        target: SpaceTarget,
        follow: bool,
    },
    MoveToDisplay {
        target: DisplayTarget,
        follow: bool,
    },
    CreateSpace,
    DestroySpace(DestroySpaceTarget),
    MoveSpace(MoveSpaceTarget),
}

impl CommandKind {
    /// Whether this command requires tiling to be enabled.
    pub const fn requires_tiling_enabled(&self) -> bool {
        matches!(
            self,
            Self::Swap(_)
                | Self::SwapSlots { .. }
                | Self::InsertFocused(_)
                | Self::InsertWindow { .. }
                | Self::AdjustLayoutRatio(_)
                | Self::SetSlotProfileRatio { .. }
                | Self::ResetSlotProfile
                | Self::UndoSlotProfileReset
                | Self::ToggleFloating
                | Self::Maximize
        )
    }

    /// Whether this command is blocked while the active Space is in Maximize.
    pub const fn is_blocked_by_maximize(&self) -> bool {
        matches!(
            self,
            Self::Swap(_)
                | Self::SwapSlots { .. }
                | Self::InsertFocused(_)
                | Self::InsertWindow { .. }
                | Self::AdjustLayoutRatio(_)
                | Self::SetSlotProfileRatio { .. }
                | Self::ResetSlotProfile
                | Self::UndoSlotProfileReset
                | Self::Focus(_)
        )
    }

    /// Whether this command requires a readable live focused window
    /// (fail-closed when `FocusSnapshot::window` is `None`).
    pub const fn requires_focused_window(&self) -> bool {
        matches!(
            self,
            Self::Swap(_)
                | Self::InsertFocused(_)
                | Self::AdjustLayoutRatio(_)
                | Self::ToggleFloating
                | Self::Maximize
                | Self::Fullscreen(_)
                | Self::Minimize
                | Self::CloseWindow
                | Self::MoveToSpace { .. }
                | Self::MoveToDisplay { .. }
        )
    }
}

/// Synchronous command envelope combining semantic intent with the live focus
/// snapshot refreshed by the platform layer at entry.
#[derive(Debug, Clone, PartialEq)]
pub struct CoreCommand {
    pub kind: CommandKind,
    pub focus: FocusSnapshot,
}

impl CoreCommand {
    pub const fn new(kind: CommandKind, focus: FocusSnapshot) -> Self {
        Self { kind, focus }
    }
}

/// Synchronous domain outcome returned by [`crate::CoreMachine::handle_command`]
/// for IPC/CLI replies and rejection toasts.
///
/// This type carries domain outcomes only; platform execution failures never
/// surface as `Result` errors in the core interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandOutcome {
    /// Command was accepted by the core.
    Applied {
        /// Whether core state actually changed.
        changed: bool,
    },
    /// Command was rejected by a domain precondition or rule.
    Rejected(CommandRejection),
}

/// Domain-level reason a [`CoreCommand`] was rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandRejection {
    /// Tiling is disabled or paused.
    Disabled,
    /// No active Space is known for the command.
    NoActiveSpace,
    /// Live focus snapshot had no readable or managed focused window
    /// (fail-closed).
    NoFocusedWindow,
    /// Command requires a tiled window.
    RequiresTiledWindow,
    /// No neighbour exists in the requested direction or split boundary.
    NoNeighbour,
    /// Target window, slot, Space, or display is invalid or unknown.
    InvalidTarget,
    /// Command is blocked while Maximize is active.
    BlockedByMaximize,
    /// Target window or application does not support the command.
    Unsupported,
    /// Target is already in the requested state.
    AlreadyInState,
    /// No frontmost application is active to receive the command.
    NoFrontmostApp,
    /// Target application is protected from termination (Finder or Slat).
    Protected,
    /// Space lifecycle prevents destroying the last remaining Space.
    CannotDestroyLastSpace,
}

impl CommandRejection {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::NoActiveSpace => "noActiveSpace",
            Self::NoFocusedWindow => "noFocusedWindow",
            Self::RequiresTiledWindow => "requiresTiledWindow",
            Self::NoNeighbour => "noNeighbour",
            Self::InvalidTarget => "invalidTarget",
            Self::BlockedByMaximize => "blockedByMaximize",
            Self::Unsupported => "unsupported",
            Self::AlreadyInState => "alreadyInState",
            Self::NoFrontmostApp => "noFrontmostApp",
            Self::Protected => "protected",
            Self::CannotDestroyLastSpace => "cannotDestroyLastSpace",
        }
    }
}
