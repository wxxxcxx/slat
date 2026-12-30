//! Semantic dual-entry core protocol (`CoreEvent`, `CoreCommand`, `Effect`,
//! `CommandOutcome`) and the pure state machine skeleton (`CoreMachine`).
//!
//! See ADR-0048 for the core hard invariants, the five platform event
//! guarantees, and full-target effect diff semantics.

mod action_commands;
mod commands;
mod effects;
mod events;
mod floating_and_rules;
mod focus_commands;
mod layout;
mod machine;
mod maximize_commands;
mod space_commands;
mod tiling_commands;
mod window_events;

#[cfg(test)]
mod action_tests;
#[cfg(test)]
mod floating_tests;
#[cfg(test)]
mod focus_tests;
#[cfg(test)]
mod maximize_tests;
#[cfg(test)]
mod space_tests;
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
    directional_chain_neighbour_with_wrapping,
};
pub use machine::CoreMachine;
