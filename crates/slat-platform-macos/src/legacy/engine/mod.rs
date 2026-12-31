//! The engine-level facts and command interpreter around [`crate::legacy::KnownSpaces`].

mod facts;
#[cfg(test)]
mod tests;
mod types;

pub use facts::EngineFacts;
pub use types::{
    CloseWindowOutcome, ContainerSwapOutcome, ContainerSwapRejection, EngineCommand,
    EngineCommandResult, FullscreenOutcome, MaximizeOutcome, PauseReason, QuitAppOutcome,
};
