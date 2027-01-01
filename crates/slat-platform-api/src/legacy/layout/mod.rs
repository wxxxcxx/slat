//! Pure three-state layout selection and the injected layout pass.

mod apply;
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
    PlannedWindowWrite, accommodates, evaluate_layout_effect, evaluate_placement_with_limits,
    layout_effect_from_placement, placement_label, planned_window_write,
};
pub use effect::{LayoutEffect, classify_settle_write_axes};
#[cfg(test)]
pub(crate) use interactive::apply_interactive_preview_with_transitions;
pub use interactive::{
    InteractivePreview, InteractivePreviewEntry, apply_interactive_layout_with_presentation,
    preview_interactive_layout,
};
pub use maximize::{
    MaximizeExitPlacement, MaximizeExitPlanInput, MaximizeLayoutContext,
    apply_maximize_exit_placements, apply_maximize_layout, constrained_maximize_target_rect,
    maximize_target_rect, maximized_border_rect, plan_maximize_exit_placements,
    push_out_rect_for_sibling,
};
#[cfg(test)]
pub use reconcile::LayoutMemory;
pub use reconcile::LayoutMemoryExt;
#[cfg(test)]
use reconcile::{CLAMPED_RETRY_LIMIT, MismatchProgress};
pub use report::{
    LayoutPassReport, LayoutWindowReason, LayoutWindowReport, LayoutWindowStatus,
    StandInCoverFlight,
};
#[cfg(test)]
pub use settled::{SettledDiffAction, SettledPreview, SettledPreviewEntry, preview_settled_layout};
pub use settled::{
    apply_settled_layout_with_transitions, apply_settled_preview_with_transitions,
    apply_settled_targets_with_transitions,
};
pub use slat_core::{
    ORIGIN_TOLERANCE, SIZE_TOLERANCE, calculate_offscreen_rect, rectangles_within_tolerance,
};
pub use transitions::{
    FrameTransition, InterruptibleLayoutPresentation, TransitionInterruption, cover_transition,
    land_transition_window, land_transition_window_off_space,
};
