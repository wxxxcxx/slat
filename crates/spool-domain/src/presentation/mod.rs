//! Product presentation values consumed by generic Apple window adapters.
//!
//! AppKit objects stay in `spool-platform`; visual choices such as material,
//! color, level, and proportions live here as explicit engine-owned specs.

mod backdrop;
mod interaction;
mod primitives;
mod standin;
#[cfg(test)]
mod tests;

pub use backdrop::{
    BACKDROP_BACKGROUND_ALPHA, BACKDROP_BAND_WINDOW_LEVEL, BackdropColor, BackdropOverlayPaint,
    BackdropPaint, BackdropPresentationSpec, BackdropState, BackdropStateStyle, BackdropStyle,
};
pub use interaction::{
    InteractionPresentationSpec, SLOT_DRAG_HANDLE_ENTER_DELAY, SLOT_DRAG_HANDLE_EXIT_DELAY,
    SPLIT_DIVIDER_ENTER_DELAY, SPLIT_DIVIDER_EXIT_DELAY, SlotDragHandlePresentationSpec,
    SplitDividerPresentationSpec,
};
pub use primitives::{
    PresentationBlending, PresentationCollectionBehavior, PresentationColor, PresentationMaterial,
    PresentationState, PresentationWindowLevel,
};
pub use standin::{
    BAND_VEIL_PLATEAU_TRANSITION, StandInControlsPresentationSpec, StandInPresentationSpec,
};
