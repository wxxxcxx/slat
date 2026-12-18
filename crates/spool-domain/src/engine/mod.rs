//! The engine-level facts and command interpreter around [`crate::KnownSpaces`].

mod facts;
#[cfg(test)]
mod tests;
mod types;

pub use facts::EngineFacts;
pub use types::{
    ContainerSwapOutcome, ContainerSwapRejection, EngineCommand, EngineCommandResult,
    FullscreenOutcome, MaximizeOutcome, PauseReason,
};
