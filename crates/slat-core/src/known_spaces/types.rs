use crate::{
    FocusOwner, LayoutRecord, LogicalWindowId, Rect, WindowClass, WindowClassificationFacts,
};
use std::collections::BTreeMap;

/// Result of [`crate::KnownSpaces::ensure_space`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpaceCreationOutcome {
    Created,
    AlreadyKnown,
}

/// Result of [`crate::KnownSpaces::switch_space`].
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

/// Observable result of reconciling one live window into a Known Space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveWindowReconcileOutcome {
    pub window_id: LogicalWindowId,
    pub class: Option<WindowClass>,
    pub restored_slot: Option<usize>,
}

/// Pure facts of one live-window reconcile candidate. Platform crates
/// implement [`ReconcileWindow`] over their own window DTO.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReconcileWindowFacts {
    pub window_id: LogicalWindowId,
    pub classification: WindowClassificationFacts,
    pub is_resizable: bool,
    pub is_tiling_eligible: bool,
    pub has_accessibility_facts: bool,
}

/// One live window candidate the reconcile pass classifies. Platform crates
/// implement this over their own window DTO.
pub trait ReconcileWindow {
    fn reconcile_facts(&self) -> ReconcileWindowFacts;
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
pub struct MaximizeState<E: LayoutRecord = Rect> {
    pub target: LogicalWindowId,
    pub target_return_frame: Rect,
    pub layer: MaximizeLayer,
    pub target_return_state: Option<E>,
    pub hidden_return_frames: BTreeMap<LogicalWindowId, Rect>,
    pub hidden_return_states: BTreeMap<LogicalWindowId, E>,
    /// The Window Chain when Maximize began. A standard window that joins the
    /// chain later ends Maximize.
    pub chain_at_entry: Vec<LogicalWindowId>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MaximizeExit<E: LayoutRecord = Rect> {
    pub target: LogicalWindowId,
    pub target_return_frame: Rect,
    pub layer: MaximizeLayer,
    pub target_return_state: Option<E>,
    pub hidden_return_frames: BTreeMap<LogicalWindowId, Rect>,
    pub hidden_return_states: BTreeMap<LogicalWindowId, E>,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerSwapRejection {
    Busy,
    NoFocusedContainer,
    NoNeighbour,
    SameContainer,
    NotFound,
    OverlappingSubtrees,
    CrossTree,
    UnsupportedContainer,
}

impl ContainerSwapRejection {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Busy => "busy",
            Self::NoFocusedContainer => "noFocusedContainer",
            Self::NoNeighbour => "noNeighbour",
            Self::SameContainer => "sameContainer",
            Self::NotFound => "notFound",
            Self::OverlappingSubtrees => "overlappingSubtrees",
            Self::CrossTree => "unsupportedCrossTree",
            Self::UnsupportedContainer => "unsupportedContainer",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerSwapOutcome {
    Swapped {
        container_a: crate::NodeId,
        container_b: crate::NodeId,
    },
    Rejected(ContainerSwapRejection),
}

/// The Focus Owner a focus command resolves to, and whether it moved.
///
/// Commands compute this and then activate the window themselves: the engine
/// never records focus, so the next command re-reads the system and continuous
/// consumers read the `FocusChanged` trace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FocusOutcome {
    pub owner: FocusOwner,
    pub changed: bool,
}
