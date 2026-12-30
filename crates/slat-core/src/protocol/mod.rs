//! Semantic dual-entry core protocol (`CoreEvent`, `CoreCommand`, `Effect`,
//! `CommandOutcome`) and the pure state machine skeleton (`CoreMachine`).
//!
//! See ADR-0048 for the core hard invariants, the five platform event
//! guarantees, and full-target effect diff semantics.

mod commands;
mod effects;
mod events;
mod layout;
mod machine;
mod tiling_commands;

#[cfg(test)]
mod tests;

pub use commands::{
    ChainEdge, CommandKind, CommandOutcome, CommandRejection, CoreCommand, FocusSnapshot,
    FullscreenAction, LayoutRatioAction,
};
pub use effects::{Effect, Notification, NotificationLevel};
pub use events::{CoreEvent, DisplayTopology, WindowFacts};
pub use layout::{
    CoreLayoutParams, DEFAULT_CONTAINER_PADDING, compute_slot_rects, directional_chain_neighbour,
};
pub use machine::CoreMachine;
