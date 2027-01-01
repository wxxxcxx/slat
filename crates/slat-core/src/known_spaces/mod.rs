//! The current Known Space and every Known Space's complete engine state.

mod monocle;
mod spaces;
mod state;
#[cfg(test)]
mod tests;
mod types;
mod view;

pub use monocle::{MonocleDecision, MonocleFocusFact, monocle_decision};
pub use spaces::KnownSpaces;
pub use state::KnownSpaceState;
pub use types::{
    ActiveSpaceOutcome, ContainerSpaceMoveOutcome, ContainerSpaceMoveRejection,
    ContainerSwapOutcome, ContainerSwapRejection, FocusOutcome, KnownSpaceSwitchOutcome,
    LiveWindowReconcileOutcome, MaximizeExit, MaximizeLayer, MaximizeState, ReconcileWindow,
    ReconcileWindowFacts, SlotProfileEditOutcome, SpaceCreationOutcome, WindowInsertError,
};
pub use view::KnownSpaceView;
