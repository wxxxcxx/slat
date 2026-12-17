//! Pure three-state layout selection and the injected layout pass.

mod apply;
mod containment;
mod effect;
mod interactive;
mod maximize;
mod maximize_handoff;
mod reconcile;
mod report;
mod settled;
#[cfg(test)]
mod tests;
mod transitions;

pub use containment::{
    ORIGIN_TOLERANCE, PlannedWindowWrite, SIZE_TOLERANCE, WindowTileState, accommodates,
    calculate_offscreen_rect, evaluate_window_state, evaluate_window_state_with_frame,
    planned_window_write, rectangles_within_tolerance,
};
pub use effect::{LayoutEffect, classify_settle_write_axes};
#[cfg(test)]
pub(crate) use interactive::apply_interactive_preview_with_transitions;
pub use interactive::{
    InteractivePreview, InteractivePreviewEntry, apply_interactive_layout_with_presentation,
    preview_interactive_layout,
};
pub use maximize::{
    MaximizeExitPlacement, MaximizeLayoutContext, apply_maximize_exit_placements,
    apply_maximize_layout, constrained_maximize_target_rect, maximize_target_rect,
};
pub use maximize_handoff::{MaximizeHandoffContext, apply_maximize_handoff};
pub use reconcile::LayoutMemory;
#[cfg(test)]
use reconcile::{CLAMPED_RETRY_LIMIT, MismatchProgress};
pub use report::{
    LayoutPassReport, LayoutWindowReason, LayoutWindowReport, LayoutWindowStatus,
    StandInCoverFlight,
};
#[cfg(test)]
pub use settled::{SettledDiffAction, SettledPreview, SettledPreviewEntry, preview_settled_layout};
pub use settled::{apply_settled_layout_with_transitions, apply_settled_preview_with_transitions};
pub use transitions::{
    FrameTransition, InterruptibleLayoutPresentation, LAYOUT_TRANSITION_ECHO_EXEMPTION,
    TransitionInterruption, TransitionKind, cover_transition, land_transition_window,
    land_transition_window_off_space,
};
