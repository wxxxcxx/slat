//! The current Known Space and every Known Space's complete engine state.

mod spaces;
mod state;
#[cfg(test)]
mod tests;
mod types;
mod view;

pub use spaces::KnownSpaces;
pub use state::KnownSpaceState;
pub use types::{
    ActiveSpaceOutcome, ChainEdge, ContainerSpaceMoveOutcome, ContainerSpaceMoveRejection,
    KnownSpaceSwitchOutcome, LayoutRatioAction, LiveWindowReconcileOutcome, MaximizeExit,
    MaximizeLayer, MaximizeState, SlotProfileEditOutcome, SpaceCreationOutcome, WindowInsertError,
};
pub use view::KnownSpaceView;
