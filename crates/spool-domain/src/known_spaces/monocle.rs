//! Monocle target selection (ADR-0023 2026-12-06 Amendment).
//!
//! Monocle is the per-Known-Space display mode a Maximize press toggles: while
//! it is on, the Space shows only the tiling window the focus event trace names.
//! The decision below is pure so the four branches of the ADR's target rule stay
//! one table instead of an if-cascade spread over the daemon.

use crate::WindowId;

/// What the focus event trace names, resolved against the Known Space being
/// evaluated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MonocleFocusFact {
    /// This Space's tiling window.
    Tiled(WindowId),
    /// A floating window, an unmanaged standard window, or no focus at all:
    /// the Space has no Monocle target while this is what the user looks at.
    Displaced,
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
    /// window, or a displaced focus with nothing maximized).
    Keep,
    /// Target := none: restore any active maximize to the ordinary layout,
    /// without maximizing the newly focused window. Monocle stays on.
    Restore,
    /// Maximize this tiling window (a no-op when it already is the target).
    Maximize(WindowId),
}

impl MonocleDecision {
    /// The target this decision leaves the Space with, `None` when the
    /// decision does not touch the active maximize.
    pub const fn maximized_target(self) -> Option<WindowId> {
        match self {
            Self::Maximize(window_id) => Some(window_id),
            Self::Off | Self::Keep | Self::Restore => None,
        }
    }
}

/// Resolve one Space's Monocle target from the focus event trace.
///
/// The ordering follows the ADR exactly: a tiling focus always wins, a
/// displaced focus always clears the target (never maximizes it), and
/// non-standard focus, another Space's window and an unreadable focus freeze
/// the current target so the layout does not twitch.
pub fn monocle_decision(
    monocle: bool,
    maximize_target: Option<WindowId>,
    focus: MonocleFocusFact,
) -> MonocleDecision {
    if !monocle {
        return MonocleDecision::Off;
    }
    match focus {
        MonocleFocusFact::Tiled(window_id) => {
            if maximize_target == Some(window_id) {
                MonocleDecision::Keep
            } else {
                MonocleDecision::Maximize(window_id)
            }
        }
        MonocleFocusFact::Displaced => {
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
