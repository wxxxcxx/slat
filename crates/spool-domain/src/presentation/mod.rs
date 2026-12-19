//! Product presentation values consumed by generic Apple window adapters.
//!
//! AppKit objects stay in `spool-platform`; visual choices such as material,
//! color, level, and proportions live here as explicit engine-owned specs.

mod backdrop;
mod focus_ring;
mod frame_animation;
mod frame_rate;
mod interaction;
mod primitives;
mod standin;
#[cfg(test)]
mod tests;
mod toast;

pub use backdrop::{
    BACKDROP_BACKGROUND_ALPHA, BACKDROP_BAND_WINDOW_LEVEL, BACKDROP_MAXIMIZED_BORDER_ALPHA,
    BACKDROP_MAXIMIZED_BORDER_WIDTH, BACKDROP_MAXIMIZED_GLOW_OPACITY,
    BACKDROP_MAXIMIZED_GLOW_RADIUS, BackdropColor, BackdropOverlayPaint, BackdropPaint,
    BackdropPresentationSpec, BackdropState, BackdropStateStyle, BackdropStyle, SWAP_BADGE,
    SlotDragLiftSpec, SwapBadgePaint,
};
pub use focus_ring::{
    FOCUS_RING_ALPHA, FOCUS_RING_MAX_CONCURRENT, FOCUS_RING_PEAK_OPACITY,
    FOCUS_RING_PULSE_BAND_FRACTION, FOCUS_RING_PULSE_TROUGH_OPACITY, FocusRingAnimation,
    FocusRingEasing, FocusRingKeyframe, FocusRingPresentationSpec,
};
pub use frame_animation::{
    FRAME_ANIMATION_DEFAULT_HZ, FRAME_ANIMATION_GUARD_MARGIN, FrameAnimationSpec, ease_out_cubic,
    frame_hz_after, frame_write_axes, frame_write_budget, frame_write_operations,
    interpolate_frame, is_layout_animation_enabled, landing_write_axes,
};
pub use frame_rate::{
    FRAME_RATE_MAX_HZ, FRAME_RATE_MIN_HZ, REFRESH_RATE_SANITY_MAX_HZ, frame_rate_ceiling_hz,
    sane_refresh_rate_hz,
};
pub use interaction::{
    InteractionPresentationSpec, SLOT_DRAG_HANDLE_ENTER_DELAY, SLOT_DRAG_HANDLE_EXIT_DELAY,
    SPLIT_DIVIDER_EXIT_DELAY, SlotDragHandlePresentationSpec, SplitDividerPresentationSpec,
};
pub use primitives::{
    PresentationBlending, PresentationCollectionBehavior, PresentationColor, PresentationMaterial,
    PresentationState, PresentationWindowLevel,
};
pub use standin::{
    BAND_VEIL_PLATEAU_TRANSITION, STANDIN_FLIGHT_EASING_CONTROL_POINTS, STANDIN_SHEEN_STOP_COUNT,
    StandInControlsPresentationSpec, StandInPresentationSpec, StandInResidentChromeLayout,
    StandInResidentChromeSpec, StandInSheenStop, standin_resident_chrome_layout,
};
pub use toast::{
    TOAST_APPEAR_DURATION_MS, TOAST_BACKGROUND_ALPHA, TOAST_CORNER_RADIUS, TOAST_FADE_DURATION_MS,
    TOAST_FLOATING, TOAST_FONT_SIZE_RATIO, TOAST_LINE_HEIGHT_RATIO, TOAST_MAXIMIZE_OFF,
    TOAST_MAXIMIZE_ON, TOAST_MIN_FONT_SIZE, TOAST_PADDING_X, TOAST_PADDING_Y,
    TOAST_REASON_STAGE_MANAGER, TOAST_SHADOW_COLOR, TOAST_SHADOW_OFFSET_Y, TOAST_SHADOW_OPACITY,
    TOAST_SHADOW_RADIUS, TOAST_SHARE_DECIMALS, TOAST_SLIDE_DISTANCE_RATIO, TOAST_STROKE_COLOR,
    TOAST_STROKE_WIDTH_OFF, TOAST_TILING, TOAST_TILING_OFF, TOAST_TILING_ON, TOAST_TILING_PAUSED,
    TOAST_TOP_INSET, TOAST_WIDTH_RATIO, ToastPresentationSpec, ToastShadowSpec, ToastStrokeSpec,
    ToastText, ToastWindowPresentationSpec,
};
