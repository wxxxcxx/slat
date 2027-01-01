//! The per-Space Window Chain and Slot Profile.

mod profile;
mod spine;
mod window_chain;

pub use profile::{DEFAULT_SLOT_RATIO, SlotProfile};
pub use spine::{
    spine_leaf_id, spine_slot_for_split_id, spine_split_id, spine_split_orientation, spine_tree,
};
pub use window_chain::{WindowChain, WindowChainEntry};
