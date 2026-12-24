use crate::{DisplayId, Rect, SpaceId, SpaceType};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpaceInfo {
    pub id: SpaceId,
    pub kind: SpaceType,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DisplayInfo {
    pub id: DisplayId,
    pub frame: Rect,
    pub visible_frame: Rect,
    pub menu_bar_height: f64,
    /// `None` means the Space inventory could not be read. `Some(vec![])`
    /// is a real empty result and must remain distinguishable from failure.
    pub spaces: Option<Vec<SpaceInfo>>,
    pub current_space: Option<SpaceId>,
    pub name: String,
    pub is_active: bool,
}

/// Which tier of the ownership rule named the display.
///
/// The `dump` reports this so a reader can tell a live "the display is showing
/// this Space" answer from a weaker "no display shows it, so inventory order
/// decides" one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnerRule {
    /// A display is showing the Space (or one of a window's Spaces), and no
    /// active-display tie-break was needed.
    Showing,
    /// Several displays are showing the Space; the active one owns it.
    ActiveShowing,
    /// No display is showing the Space; the first display listing it owns it.
    ListedOnly,
}

/// An owner display together with the rule tier that selected it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OwnedDisplay<'a> {
    pub display: &'a DisplayInfo,
    pub rule: OwnerRule,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpaceSwitchOutcome {
    Switched,
    Noop,
    Unsupported,
    Failed,
    /// The switch's readback was cut short because a newer Space-switch
    /// request arrived (ADR-0039 third revision): the gesture was posted —
    /// possibly a zero-step wait toward a target already in flight — and the
    /// readback did not run to its own settle. Neither `Switched` nor
    /// `Failed`; the superseding switch owns the visible outcome and its
    /// delta is computed from this switch's target.
    Superseded,
}

impl SpaceSwitchOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Switched => "switched",
            Self::Noop => "noop",
            Self::Unsupported => "unsupported",
            Self::Failed => "failed",
            Self::Superseded => "superseded",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpaceSwitchCommandOutcome {
    Switched,
    SwitchedFocusFailed,
    Noop,
    Unsupported,
    Failed,
    Superseded,
}

impl SpaceSwitchCommandOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Switched => "switched",
            Self::SwitchedFocusFailed => "switchedFocusFailed",
            Self::Noop => "noop",
            Self::Unsupported => "unsupported",
            Self::Failed => "failed",
            Self::Superseded => "superseded",
        }
    }
}

impl From<SpaceSwitchOutcome> for SpaceSwitchCommandOutcome {
    fn from(outcome: SpaceSwitchOutcome) -> Self {
        match outcome {
            SpaceSwitchOutcome::Switched => Self::Switched,
            SpaceSwitchOutcome::Noop => Self::Noop,
            SpaceSwitchOutcome::Unsupported => Self::Unsupported,
            SpaceSwitchOutcome::Failed => Self::Failed,
            SpaceSwitchOutcome::Superseded => Self::Superseded,
        }
    }
}
