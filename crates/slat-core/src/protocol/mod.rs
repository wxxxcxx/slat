//! Semantic dual-entry core protocol (`WorldFacts`, `CoreCommand`, `Effect`,
//! `CommandOutcome`) and the pure state machine (`CoreMachine`).
//!
//! See ADR-0048 for the core hard invariants, the five platform guarantees,
//! and full-target effect diff semantics.

mod action_commands;
mod commands;
mod effects;
mod facts;
mod floating_and_rules;
mod focus_commands;
mod layout;
mod machine;
mod maximize_commands;
mod space_commands;
mod tiling_commands;
mod world_diff;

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
mod test_support;
#[cfg(test)]
mod tests;

pub use commands::{
    ChainEdge, CommandKind, CommandOutcome, CommandRejection, CoreCommand, FocusSnapshot,
    FullscreenAction, LayoutRatioAction,
};
pub use effects::{Effect, Notification, NotificationLevel};
pub use facts::{DisplaySpaces, WindowFacts, WindowOrigin, WorldFacts};
pub(crate) use layout::MINIMUM_SIZE_SHRINK_SLACK;
pub use layout::{
    CoreLayoutParams, DEFAULT_CONTAINER_PADDING, compute_placement, compute_slot_rects,
    directional_chain_neighbour, directional_chain_neighbour_with_wrapping,
};
pub use machine::CoreMachine;
