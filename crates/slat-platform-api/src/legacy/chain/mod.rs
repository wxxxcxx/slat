//! The per-Space Window Chain, Slot Profile, and their temporary Spine Tree.
//!
//! Window order and slot ratios are the tiling truth. A [`crate::legacy::ContainerTree`] is
//! rebuilt from these facts only when geometry is needed, so tree node IDs and
//! tree edits never survive between layout passes.

mod spine;
#[cfg(test)]
mod tests;

pub use slat_core::{DEFAULT_SLOT_RATIO, SlotProfile, WindowChain, WindowChainEntry};
pub use spine::{
    spine_leaf_id, spine_slot_for_split_id, spine_split_id, spine_split_orientation, spine_tree,
};
