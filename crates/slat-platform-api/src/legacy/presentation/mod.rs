//! Cross-OS presentation values shared by configuration and the platform API.
//!
//! Platform-specific visual specs (material, window level, Toast plate,
//! stand-in controls, backdrop styles) live in `slat-platform-macos`; this
//! module keeps only the semantic colour, lift timing and frame-animation
//! values that other API layers consume.

mod color;
mod frame_animation;
mod frame_rate;
mod interaction;
mod lift;
#[cfg(test)]
mod tests;

pub use color::{BackdropColor, PresentationColor};
pub use frame_animation::{
    FRAME_ANIMATION_DEFAULT_HZ, FRAME_ANIMATION_GUARD_MARGIN, FrameAnimationSpec, ease_out_cubic,
    ease_standin_flight, frame_write_axes, frame_write_budget, frame_write_operations,
    interpolate_frame, interpolate_opacity, is_layout_animation_enabled, landing_write_axes,
};
pub use frame_rate::{
    FRAME_RATE_MAX_HZ, FRAME_RATE_MIN_HZ, REFRESH_RATE_SANITY_MAX_HZ, sane_refresh_rate_hz,
};
pub use interaction::{
    InteractionPresentationSpec, SLOT_DRAG_HANDLE_ENTER_DELAY, SLOT_DRAG_HANDLE_EXIT_DELAY,
    SPLIT_DIVIDER_EXIT_DELAY, SlotDragHandlePresentationSpec, SplitDividerPresentationSpec,
};
pub use lift::SlotDragLiftSpec;

/// Width of the prominent maximized-state Underlay border, in points. It sits
/// in the padding ring between the maximized window and `visibleFrame`.
pub const BACKDROP_MAXIMIZED_BORDER_WIDTH: f64 = 4.0;
