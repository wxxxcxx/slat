//! Monocle target selection (ADR-0023 2026-12-06 Amendment).
//!
//! Monocle is the per-Known-Space display mode a Maximize press toggles: while
//! it is on, the Space shows only the standard window the focus event trace
//! names. The decision below is pure so the four branches of the ADR's target
//! rule stay one table instead of an if-cascade spread over the daemon.

use crate::LogicalWindowId;

/// What the focus event trace names, resolved against the Known Space being
/// evaluated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MonocleFocusFact {
    /// This Space's Window Chain window. The chain's entry whitelist already
    /// requires the standard-window subrole, so this is a standard window.
    Tiled(LogicalWindowId),
    /// A standard, layout-writable window that is not in this Space's Window
    /// Chain: a Floating Layer window, or a standard window no Space manages
    /// yet. It can carry Monocle, so it becomes the target.
    FloatingStandard(LogicalWindowId),
    /// A standard window the engine cannot maximize: its frame is unreadable
    /// or it refuses a layout write. There is no target to name, so the active
    /// maximize is restored (Monocle itself stays on).
    Unmaximizable,
    /// A sheet, dialog, save panel, menu or tooltip. The existing standard
    /// window classification decides this; the layout must not move.
    NonStandard,
    /// A window another Known Space owns: this Space does not evaluate.
    OtherSpace,
    /// The focus window's facts could not be read. Freezing is the only
    /// fail-closed answer: an unreadable fact is not evidence of a change.
    Unknown,
}

/// What one Monocle evaluation asks the engine to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MonocleDecision {
    /// The Space is not in Monocle; every existing layout rule applies.
    Off,
    /// Leave the layout exactly as it is (non-standard focus, another Space's
    /// window, or an unreadable focus).
    Keep,
    /// Target := none: restore any active maximize to the ordinary layout,
    /// without maximizing the newly focused window. Monocle stays on.
    Restore,
    /// Maximize this standard window (a no-op when it already is the target).
    Maximize(LogicalWindowId),
}

/// Resolve one Space's Monocle target from the focus event trace.
///
/// The ordering follows the 2026-12-06 second Amendment exactly: the standard
/// window classification decides first, so a sheet, save panel or dialog
/// freezes the layout even when it sits in the Floating Layer. Only a standard
/// window reaches the layer branches, where both the Window Chain and the
/// Floating Layer become targets; another Space's window and an unreadable
/// focus still freeze.
pub fn monocle_decision(
    monocle: bool,
    maximize_target: Option<LogicalWindowId>,
    focus: MonocleFocusFact,
) -> MonocleDecision {
    if !monocle {
        return MonocleDecision::Off;
    }
    match focus {
        MonocleFocusFact::Tiled(window_id) | MonocleFocusFact::FloatingStandard(window_id) => {
            if maximize_target == Some(window_id) {
                MonocleDecision::Keep
            } else {
                MonocleDecision::Maximize(window_id)
            }
        }
        MonocleFocusFact::Unmaximizable => {
            if maximize_target.is_some() {
                MonocleDecision::Restore
            } else {
                MonocleDecision::Keep
            }
        }
        MonocleFocusFact::NonStandard
        | MonocleFocusFact::OtherSpace
        | MonocleFocusFact::Unknown => MonocleDecision::Keep,
    }
}
