//! The per-Space Window Chain and Slot Profile.

mod profile;
mod window_chain;

pub use profile::{DEFAULT_SLOT_RATIO, SlotProfile};
pub use window_chain::{WindowChain, WindowChainEntry};
