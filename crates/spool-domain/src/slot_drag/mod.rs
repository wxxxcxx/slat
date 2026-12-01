//! Slot Drag snapshots and target resolution.
//!
//! Slot Drag is separate from native window dragging. A gesture begins only
//! from the Spool-owned handle on the focused tiled Slot, then resolves targets
//! exclusively against the candidate slots frozen at MouseDown.

mod occlusion;
mod placement;
mod state;
#[cfg(test)]
mod tests;

pub use occlusion::visible_rect_difference;
pub use placement::{
    SlotDragContext, SlotDragHandlePlacement, SlotDragTarget, SlotDragWindowRect,
};
pub use state::SlotDragState;
