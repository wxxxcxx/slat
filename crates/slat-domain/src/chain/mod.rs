//! The per-Space Window Chain, Slot Profile, and their temporary Spine Tree.
//!
//! Window order and slot ratios are the tiling truth. A [`crate::ContainerTree`] is
//! rebuilt from these facts only when geometry is needed, so tree node IDs and
//! tree edits never survive between layout passes.

mod profile;
mod spine;
#[cfg(test)]
mod tests;
mod window_chain;

pub use profile::{DEFAULT_SLOT_RATIO, SlotProfile};
pub use spine::{
    spine_leaf_id, spine_slot_for_split_id, spine_split_id, spine_split_orientation, spine_tree,
};
pub use window_chain::{WindowChain, WindowChainEntry};
