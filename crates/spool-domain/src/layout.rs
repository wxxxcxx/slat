//! Pure three-state layout selection and the injected layout pass.

mod containment;
mod effect;
mod interactive;
mod maximize;
mod reconcile;
mod report;
mod settled;
#[cfg(test)]
mod tests;
mod transitions;

pub use containment::{
    ORIGIN_TOLERANCE, PlannedWindowWrite, SIZE_TOLERANCE, WindowTileState,
    calculate_offscreen_rect, evaluate_window_state, evaluate_window_state_with_frame,
    planned_window_write, rectangles_within_tolerance,
};
pub use effect::LayoutEffect;
#[cfg(test)]
pub use interactive::apply_interactive_preview_with_transitions;
pub use interactive::{
    InteractivePreview, InteractivePreviewEntry, apply_interactive_layout,
    apply_interactive_layout_with_policy, apply_interactive_layout_with_presentation,
    preview_interactive_layout,
};
pub use maximize::{
    MaximizeExitPlacement, MaximizeLayoutContext, apply_maximize_exit_placements,
    apply_maximize_layout, apply_window_state, maximize_target_rect,
};
pub use reconcile::LayoutMemory;
#[cfg(test)]
use reconcile::{CLAMPED_RETRY_LIMIT, MismatchProgress};
pub use report::{LayoutPassReport, LayoutWindowReason, LayoutWindowReport, LayoutWindowStatus};
pub use settled::{
    LayoutPass, apply_settled_layout_with_transitions, apply_settled_preview_with_transitions,
};
#[cfg(test)]
pub use settled::{SettledDiffAction, SettledPreview, SettledPreviewEntry, preview_settled_layout};
pub use transitions::{
    FrameTransition, InstantTransition, InterruptibleLayoutPresentation,
    LAYOUT_TRANSITION_ECHO_EXEMPTION, OnScreenTransitionPolicy, TransitionBegin, TransitionHold,
    TransitionInterruption, TransitionKind, TransitionPolicy, land_transition_window,
    land_transition_window_off_space, transition_decision,
};
