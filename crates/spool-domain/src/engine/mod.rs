//! The engine command entry and the engine-level facts around [`crate::KnownSpaces`].

mod layout;
mod spaces;
mod state;
#[cfg(test)]
mod tests;
mod types;

pub use state::EngineState;
pub use types::{
    ContainerSwapOutcome, ContainerSwapRejection, EngineCommand, EngineCommandResult,
    MaximizeOutcome, PauseReason,
};
