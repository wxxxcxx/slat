//! macOS visual presentation specs consumed by the implementation package.
//!
//! The cross-OS semantic DTOs live in `slat-platform-api`; the concrete
//! material, window-level, colour, geometry, Toast and stand-in tokens live
//! here as explicit implementation-owned specs.

mod backdrop;
mod primitives;
mod standin;
#[cfg(test)]
mod tests;
pub(crate) mod toast;

pub use backdrop::{
    BACKDROP_BACKGROUND_ALPHA, BACKDROP_BAND_WINDOW_LEVEL, BACKDROP_FOCUSED_BACKGROUND_ALPHA,
    BACKDROP_FOCUSED_BORDER_ALPHA, BACKDROP_FOCUSED_BORDER_WIDTH,
    BACKDROP_FOCUSED_TRANSITION_DURATION_MS, BACKDROP_MAXIMIZED_BORDER_ALPHA,
    BACKDROP_MAXIMIZED_BORDER_WIDTH, BACKDROP_MAXIMIZED_GLOW_OPACITY,
    BACKDROP_MAXIMIZED_GLOW_RADIUS, BackdropOverlayPaint, BackdropPaint, BackdropPresentationSpec,
    BackdropStateStyle, BackdropStyle, SWAP_BADGE, SwapBadgePaint,
};
pub use primitives::{
    PresentationBlending, PresentationCollectionBehavior, PresentationMaterial, PresentationState,
    PresentationWindowLevel,
};
pub use standin::{
    BAND_VEIL_PLATEAU_TRANSITION, STANDIN_FLIGHT_EASING_CONTROL_POINTS, STANDIN_SHEEN_STOP_COUNT,
    StandInControlsPresentationSpec, StandInPresentationSpec, StandInResidentChromeLayout,
    StandInResidentChromeSpec, StandInSheenStop, standin_resident_chrome_layout,
};
pub(crate) use toast::from_semantic;
pub use toast::{
    TOAST_APPEAR_DURATION_MS, TOAST_BACKGROUND_ALPHA, TOAST_CORNER_RADIUS, TOAST_DETAIL_FONT_SIZE,
    TOAST_EDGE_INSET, TOAST_FADE_DURATION_MS, TOAST_FONT_SIZE_RATIO, TOAST_ICON_BADGE_SIZE,
    TOAST_ICON_TEXT_GAP, TOAST_LINE_HEIGHT_RATIO, TOAST_MAX_STACK, TOAST_MAX_WIDTH,
    TOAST_MIN_FONT_SIZE, TOAST_MIN_WIDTH, TOAST_PADDING_X, TOAST_PADDING_Y, TOAST_SHADOW_COLOR,
    TOAST_SHADOW_OFFSET_Y, TOAST_SHADOW_OPACITY, TOAST_SHADOW_RADIUS, TOAST_SINGLE_LINE_HEIGHT,
    TOAST_SLIDE_DISTANCE_RATIO, TOAST_SLIDE_TRAVEL, TOAST_STACK_GAP, TOAST_STROKE_COLOR,
    TOAST_STROKE_WIDTH_OFF, TOAST_TITLE_FONT_SIZE, TOAST_TOP_INSET, TOAST_TWO_LINE_HEIGHT,
    TOAST_WIDTH_RATIO, ToastEasing, ToastPresentationSpec, ToastShadowSpec, ToastStrokeSpec,
    ToastWindowPresentationSpec,
};
