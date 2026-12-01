mod cover;
mod landing;
mod policy;

pub(in crate::layout) use cover::cover_and_park;

pub use landing::{land_transition_window, land_transition_window_off_space};
pub use policy::{
    FrameTransition, InterruptibleLayoutPresentation, LAYOUT_TRANSITION_ECHO_EXEMPTION,
    TransitionInterruption, TransitionKind,
};
