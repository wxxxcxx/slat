mod cover;
mod landing;
mod policy;
mod resident;

pub use cover::cover_transition;
pub(in crate::layout) use cover::{
    cover_and_park, cover_transition_parts, park_at_for_effect, report_park_refused,
    snapshot_target_for, write_park,
};
pub(in crate::layout) use resident::{
    apply_proxy_placement, report_retained_standin, resident_proxy_begin, route_input_limits,
};

pub(in crate::layout) use landing::apply_already_parked_effect;
pub use landing::{land_transition_window, land_transition_window_off_space};
pub use policy::{
    FrameTransition, InterruptibleLayoutPresentation, LAYOUT_TRANSITION_ECHO_EXEMPTION,
    TransitionInterruption, TransitionKind, write_transition_kind,
};
