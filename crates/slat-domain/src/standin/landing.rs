use crate::{
    DisplayInfo, LiveWindow, Rect, SpaceId, owner_display_for_any, restore::frame_is_visible,
    visible_space_for_window,
};

/// What a finished stand-in presentation owes the screen.
///
/// A stand-in may only be withdrawn (`Hide`) when every fact says the real
/// window can be shown at the target. Any "no", and any unreadable fact, keeps
/// the cover up (`KeepShown`): a desktop hole is worse than a stale cover.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StandInLanding {
    /// The real window is visibly at the target; take the proxy off screen.
    Hide,
    /// The real window cannot be shown there (or that cannot be proven);
    /// keep the proxy on screen.
    KeepShown,
}

/// Whether the layout pass's write landed.
///
/// Mirrors the three outcomes of [`crate::LayoutWindowStatus`] that matter for
/// the landing decision. Anything else (a skipped or unreadable pass) counts
/// as a refusal: it is not evidence that the real window moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StandInWrite {
    /// The write request returned success. The live frame still has to agree.
    Written,
    /// The write failed, or this pass issued none.
    Rejected,
    /// The application kept answering the same different frame.
    ApplicationClamped,
}

impl StandInWrite {
    /// Map one window's layout result onto the write outcome.
    pub fn from_layout_status(status: &crate::LayoutWindowStatus) -> Self {
        use crate::LayoutWindowStatus;
        match status {
            LayoutWindowStatus::Written(_) => Self::Written,
            LayoutWindowStatus::Skipped(crate::LayoutWindowReason::ApplicationClamped) => {
                Self::ApplicationClamped
            }
            LayoutWindowStatus::Skipped(_) | LayoutWindowStatus::Rejected { .. } => Self::Rejected,
        }
    }
}

/// Every fact one landing decision reads.
///
/// Each read is `Option`: `None` means the read failed or answered nothing, and
/// the decision treats it as "cannot show", never as success.
#[derive(Debug, Clone, Copy)]
pub struct StandInLandingFacts<'a> {
    /// The live window read (`WindowReading::live_window`).
    pub live: Option<&'a LiveWindow>,
    /// The frame this presentation targeted and asked the real window to take.
    pub target: Rect,
    /// `DisplayAndSpaceReading::spaces_of_window` (`Ok(None)` is also `None`).
    pub window_spaces: Option<&'a [SpaceId]>,
    /// The display inventory; `None` when it could not be read.
    pub displays: Option<&'a [DisplayInfo]>,
    /// The write outcome from the layout pass.
    pub write: StandInWrite,
}

/// Decide whether a finished presentation may withdraw its stand-in.
///
/// Rules, in order (ADR-0038 §5):
/// 1. the write landed and was not clamped;
/// 2. the live window was read, is neither minimized nor hidden, and its live
///    frame agrees with the target;
/// 3. the target frame fits the owner display's `visible_frame`;
/// 4. at least one of the window's Spaces is currently visible.
///
/// Every check must pass for [`StandInLanding::Hide`]. The first failure —
/// including an unreadable fact — returns [`StandInLanding::KeepShown`].
pub fn stand_in_landing(facts: &StandInLandingFacts<'_>) -> StandInLanding {
    use crate::layout::rectangles_within_tolerance;

    if facts.write != StandInWrite::Written {
        return StandInLanding::KeepShown;
    }
    let Some(live) = facts.live else {
        return StandInLanding::KeepShown;
    };
    if live.is_minimized || live.is_hidden {
        return StandInLanding::KeepShown;
    }
    let Some(live_frame) = live.frame else {
        return StandInLanding::KeepShown;
    };
    // A clamped write lands somewhere else; the target is not where the window
    // is, so the cover still has to stand in for it.
    if !rectangles_within_tolerance(facts.target, live_frame) {
        return StandInLanding::KeepShown;
    }
    let (Some(displays), Some(spaces)) = (facts.displays, facts.window_spaces) else {
        return StandInLanding::KeepShown;
    };
    let Some(owner) = owner_display_for_any(displays, spaces) else {
        return StandInLanding::KeepShown;
    };
    if !frame_is_visible(facts.target, &[owner.visible_frame]) {
        return StandInLanding::KeepShown;
    }
    if visible_space_for_window(displays, spaces).is_none() {
        return StandInLanding::KeepShown;
    }
    StandInLanding::Hide
}
