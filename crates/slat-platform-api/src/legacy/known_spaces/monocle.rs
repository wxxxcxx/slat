//! Per-window Maximize focus response (ADR-0023 2026-12-19 Amendment).
//!
//! Maximize binds to the one window that was focused when Alt+Enter was
//! pressed. Once active, the only automatic exit the focus trace causes is the
//! user activating another managed window of the same Space: that window was
//! parked behind the maximized one, so focusing it ends Maximize and restores
//! the ordinary layout. Non-standard windows, other Spaces and unreadable
//! facts freeze the layout, and nothing auto-maximizes a different window.

use crate::legacy::LogicalWindowId;

/// What the focus event trace names, resolved against the Known Space being
/// evaluated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MonocleFocusFact {
    /// This Space's Window Chain window.
    Tiled(LogicalWindowId),
    /// A standard, layout-writable Floating Layer window of this Space.
    FloatingStandard(LogicalWindowId),
    /// A standard window of this Space the engine cannot maximize: its frame is
    /// unreadable or it refuses a layout write. The active maximize exits.
    Unmaximizable,
    /// A sheet, dialog, save panel, menu or tooltip. The layout must not move.
    NonStandard,
    /// A standard window no Known Space manages. The layout freezes.
    Unmanaged,
    /// A window another Known Space owns: this Space does not evaluate.
    OtherSpace,
    /// The focus window's facts could not be read. Freezing is the only
    /// fail-closed answer: an unreadable fact is not evidence of a change.
    Unknown,
}

/// What one Maximize focus evaluation asks the engine to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MonocleDecision {
    /// Leave Maximize and the layout exactly as they are.
    Keep,
    /// End Maximize and restore the ordinary layout (the parked neighbours
    /// come back in their Window Chain order).
    Restore,
}

/// Resolve the focus response for one maximizing Space.
///
/// Focus on the maximized target, a non-standard window, an unmanaged window,
/// another Space or an unreadable fact keeps Maximize active. Focusing another
/// managed window of the same Space (tiled or standard floating), or one that
/// cannot take a maximize write, ends it and restores the parked neighbours.
pub fn monocle_decision(
    maximize_target: Option<LogicalWindowId>,
    focus: MonocleFocusFact,
) -> MonocleDecision {
    let Some(target) = maximize_target else {
        return MonocleDecision::Keep;
    };
    match focus {
        MonocleFocusFact::Tiled(window_id) | MonocleFocusFact::FloatingStandard(window_id) => {
            if window_id == target {
                MonocleDecision::Keep
            } else {
                MonocleDecision::Restore
            }
        }
        MonocleFocusFact::Unmaximizable => MonocleDecision::Restore,
        MonocleFocusFact::NonStandard
        | MonocleFocusFact::Unmanaged
        | MonocleFocusFact::OtherSpace
        | MonocleFocusFact::Unknown => MonocleDecision::Keep,
    }
}
