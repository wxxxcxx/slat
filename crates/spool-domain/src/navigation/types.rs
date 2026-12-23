use crate::{DisplayId, DisplayInfo, FocusDirection, SpaceId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SpaceStep {
    Next,
    Prev,
}

impl SpaceStep {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "next" => Some(Self::Next),
            "prev" => Some(Self::Prev),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Next => "next",
            Self::Prev => "prev",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SpaceTarget {
    /// Relative step (`next`/`prev`) without wrapping past the strip ends
    /// (default for `alt+[` / `alt+]`).
    Step(SpaceStep),
    /// Relative step (`next`/`prev`) with wrap-around across the strip ends
    /// (`wrap = true`).
    StepWrap(SpaceStep),
    Id(SpaceId),
    /// The display's own Nth Space, 1-based. Unlike `Id`, this is an ordinal in
    /// the display's Space order, not a macOS Space identifier.
    Index(usize),
}

impl SpaceTarget {
    pub const fn step(step: SpaceStep, wrap: bool) -> Self {
        if wrap {
            Self::StepWrap(step)
        } else {
            Self::Step(step)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum DisplayTarget {
    Direction(FocusDirection),
    Id(DisplayId),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedSpaceTarget {
    pub display: DisplayInfo,
    pub space: SpaceId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayFocusOutcome {
    Focused,
    Noop,
    NoNeighbour,
    Failed,
}

impl DisplayFocusOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Focused => "focused",
            Self::Noop => "noop",
            Self::NoNeighbour => "noNeighbour",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerMoveOutcome {
    Moved,
    MovedFollowFailed,
    Noop,
    NoFocusedContainer,
    NoNeighbour,
    RequiresTilingContainer,
    /// The target display is showing a native fullscreen Space, so the move
    /// is refused before any write (multi-display spec §6.3, Q11). Ticket 07
    /// reuses this name for the fullscreen-and-multi-display case.
    TargetSpaceFullscreen,
    Unsupported,
    Failed,
    Partial,
}

impl ContainerMoveOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Moved => "moved",
            Self::MovedFollowFailed => "movedFollowFailed",
            Self::Noop => "noop",
            Self::NoFocusedContainer => "noFocusedContainer",
            Self::NoNeighbour => "noNeighbour",
            Self::RequiresTilingContainer => "requiresTilingContainer",
            Self::TargetSpaceFullscreen => "targetSpaceFullscreen",
            Self::Unsupported => "unsupported",
            Self::Failed => "failed",
            Self::Partial => "partial",
        }
    }
}
