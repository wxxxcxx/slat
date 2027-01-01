//! The engine-level facts and command interpreter around the core Known Spaces
//! state machine.

mod facts;
#[cfg(test)]
mod tests;
mod types;

pub use facts::EngineFacts;
pub use types::{
    CloseWindowOutcome, EngineCommand, EngineCommandResult, FullscreenOutcome, MaximizeOutcome,
    PauseReason, QuitAppOutcome,
};
