//! Slot Drag snapshots and target resolution.
//!
//! Slot Drag is separate from native window dragging. A gesture begins only
//! from the Spool-owned handle on the tiled Slot the pointer hovers (falling
//! back to the focused one), then resolves targets exclusively against the
//! candidate slots frozen at MouseDown.

mod hover;
mod occlusion;
mod placement;
mod state;
#[cfg(test)]
mod tests;

pub use hover::hovered_tiled_window;
pub use occlusion::visible_rect_difference;
pub use placement::{SlotDragContext, SlotDragHandlePlacement, SlotDragTarget, SlotDragWindowRect};
pub use state::SlotDragState;
