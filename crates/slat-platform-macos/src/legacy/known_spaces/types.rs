use crate::legacy::{LogicalWindowId, Rect, WindowClass};
use std::collections::BTreeMap;

/// Result of [`crate::legacy::KnownSpaces::ensure_space`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpaceCreationOutcome {
    Created,
    AlreadyKnown,
}

/// Result of [`crate::legacy::KnownSpaces::switch_space`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KnownSpaceSwitchOutcome {
    Switched,
    AlreadyCurrent,
    UnknownSpace,
}

/// Result of a write that can only run against the current Known Space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveSpaceOutcome {
    Applied,
    NoActiveSpace,
}

/// Result of editing the current Known Space's Slot Profile through a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotProfileEditOutcome {
    Applied,
    Busy,
    NoActiveSpace,
    InvalidSlot,
    InvalidRatio,
    NoResetSnapshot,
    /// The focused window is not tiled, so there is no split to adjust.
    NoFocusedTilingWindow,
    /// The tiled focus has no adjacent split (the chain holds one window).
    NoRatioNeighbour,
}

impl SlotProfileEditOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Applied => "applied",
            Self::Busy => "busy",
            Self::NoActiveSpace => "noActiveSpace",
            Self::InvalidSlot => "invalidSlot",
            Self::InvalidRatio => "invalidRatio",
            Self::NoResetSnapshot => "noResetSnapshot",
            Self::NoFocusedTilingWindow => "noFocusedTilingWindow",
            Self::NoRatioNeighbour => "noRatioNeighbour",
        }
    }
}

/// One focused-window ratio shortcut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutRatioAction {
    /// Move to the next configured preset share, wrapping at the end.
    Cycle,
    /// Grow the focused share by the configured step, clamped to the bounds.
    Grow,
    /// Shrink the focused share by the configured step, clamped to the bounds.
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

/// Observable result of reconciling one live window into a Known Space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveWindowReconcileOutcome {
    pub window_id: LogicalWindowId,
    pub class: Option<WindowClass>,
    pub restored_slot: Option<usize>,
}

/// Which durable layer a maximized window belongs to. Maximize never moves a
/// window between the Window Chain and Floating Layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaximizeLayer {
    Tiling,
    Floating,
}

/// Transient maximize facts for one Known Space. The target and return frame
/// live here; all durable layout truth stays in the Window Chain, Slot Profile,
/// Floating Layer and `user_floating`.
#[derive(Debug, Clone, PartialEq)]
pub struct MaximizeState {
    pub target: LogicalWindowId,
    pub target_return_frame: Rect,
    pub layer: MaximizeLayer,
    pub target_was_parked: bool,
    pub target_was_proxy: bool,
    pub target_return_state: Option<crate::legacy::WindowTileState>,
    pub parked_return_frames: BTreeMap<LogicalWindowId, Rect>,
    pub parked_return_states: BTreeMap<LogicalWindowId, crate::legacy::WindowTileState>,
    /// The Window Chain when Maximize began. A parkable standard window that
    /// joins the chain later ends Maximize.
    pub chain_at_entry: Vec<LogicalWindowId>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MaximizeExit {
    pub target: LogicalWindowId,
    pub target_return_frame: Rect,
    pub layer: MaximizeLayer,
    pub target_was_parked: bool,
    pub target_was_proxy: bool,
    pub target_return_state: Option<crate::legacy::WindowTileState>,
    pub parked_return_frames: BTreeMap<LogicalWindowId, Rect>,
    pub parked_return_states: BTreeMap<LogicalWindowId, crate::legacy::WindowTileState>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerSpaceMoveOutcome {
    Moved,
    Rejected(ContainerSpaceMoveRejection),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerSpaceMoveRejection {
    SameSpace,
    UnknownSourceSpace,
    UnknownTargetSpace,
    NotFound,
    CrossTree,
    IncompatibleSubtree,
}

/// A user-visible edge of the Window Chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChainEdge {
    First,
    Last,
}

/// Why an explicit or focused Window Chain insert was rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowInsertError {
    Busy,
    NoActiveSpace,
    NoFocusedWindow,
    UnknownWindow,
    InvalidSlot,
}

impl WindowInsertError {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Busy => "busy",
            Self::NoActiveSpace => "noActiveSpace",
            Self::NoFocusedWindow => "noFocusedWindow",
            Self::UnknownWindow => "unknownWindow",
            Self::InvalidSlot => "invalidSlot",
        }
    }
}
