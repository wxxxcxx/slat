mod cover;
mod landing;
mod policy;
mod resident;

pub(in crate::layout) use cover::cover_and_park;
pub(in crate::layout) use resident::{resident_proxy_begin, route_input_limits};

pub use landing::{land_transition_window, land_transition_window_off_space};
pub use policy::{
    FrameTransition, InterruptibleLayoutPresentation, LAYOUT_TRANSITION_ECHO_EXEMPTION,
    TransitionInterruption, TransitionKind, write_transition_kind,
};
