use crate::legacy::{
    FocusCommand, FocusDirection, FocusOwner, LayoutRatioAction, LogicalWindowId,
    SlotProfileEditOutcome, WindowClass, WindowInsertError,
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EngineCommand {
    Maximize,
    EnterFullscreen,
    ExitFullscreen,
    ToggleFullscreen,
    CloseWindow,
    QuitApp,
    Toggle,
    ToggleFloating,
    Focus {
        command: FocusCommand,
        floating_entry: Option<LogicalWindowId>,
    },
    Swap(FocusDirection),
    SwapContainers {
        container_a: crate::legacy::ContainerId,
        container_b: crate::legacy::ContainerId,
    },
    Insert {
        window_id: LogicalWindowId,
        slot: usize,
    },
    InsertFocused(crate::legacy::ChainEdge),
    SetSlotProfileRatio {
        slot: usize,
        ratio: f64,
    },
    /// Adjusts the focused window's share of its innermost split.
    AdjustLayoutRatio(LayoutRatioAction),
    ResetSlotProfile,
    UndoSlotProfileReset,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PauseReason {
    StageManager,
}

impl PauseReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::StageManager => "stageManager",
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
        container_a: crate::legacy::NodeId,
        container_b: crate::legacy::NodeId,
    },
    Rejected(ContainerSwapRejection),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineCommandResult {
    Maximized {
        outcome: MaximizeOutcome,
    },
    Paused {
        reason: PauseReason,
    },
    Toggled {
        tiling_enabled: bool,
    },
    ToggledFloating {
        layer: Option<WindowClass>,
    },
    Focused {
        command: FocusCommand,
        owner: FocusOwner,
        focused_window: Option<LogicalWindowId>,
        changed: bool,
    },
    Swapped {
        outcome: ContainerSwapOutcome,
    },
    Inserted {
        outcome: Result<usize, WindowInsertError>,
    },
    SlotProfileEdited {
        outcome: SlotProfileEditOutcome,
    },
    Fullscreen {
        outcome: FullscreenOutcome,
    },
    CloseWindow {
        outcome: CloseWindowOutcome,
    },
    QuitApp {
        outcome: QuitAppOutcome,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseWindowOutcome {
    Closed,
    NoFocusedWindow,
    Unsupported,
}

impl CloseWindowOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Closed => "closed",
            Self::NoFocusedWindow => "noFocusedWindow",
            Self::Unsupported => "unsupported",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuitAppOutcome {
    Terminated,
    NoFrontmostApp,
    Protected,
    Unsupported,
}

impl QuitAppOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Terminated => "terminated",
            Self::NoFrontmostApp => "noFrontmostApp",
            Self::Protected => "protected",
            Self::Unsupported => "unsupported",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaximizeOutcome {
    Entered,
    Exited,
    NoFocusedWindow,
    Unsupported,
}

impl MaximizeOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Entered => "entered",
            Self::Exited => "exited",
            Self::NoFocusedWindow => "noFocusedWindow",
            Self::Unsupported => "unsupported",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FullscreenOutcome {
    Entered,
    Exited,
    AlreadyFullscreen,
    NotFullscreen,
    NoFocusedWindow,
    Unsupported,
}

impl FullscreenOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Entered => "entered",
            Self::Exited => "exited",
            Self::AlreadyFullscreen => "alreadyFullscreen",
            Self::NotFullscreen => "notFullscreen",
            Self::NoFocusedWindow => "noFocusedWindow",
            Self::Unsupported => "unsupported",
        }
    }
}
