//! Slot Drag snapshots and pure handle geometry.
//!
//! Slot Drag is separate from native window dragging. A gesture begins only
//! from the Slat-owned handle on the tiled Slot the pointer hovers (falling
//! back to the focused one), then resolves targets exclusively against the
//! candidate slots frozen at MouseDown.
//!
//! Core knows only the pure state and geometry: the handle's hit size is
//! supplied by the caller (`handle_hit_size`), never a presentation spec.

mod placement;
mod state;
#[cfg(test)]
mod tests;

pub use placement::{
    SlotDragHandleGeometry, SlotDragTarget, SlotDragWindowRect, handle_rect, source_slot_placement,
};
pub use state::{SlotDragContext, SlotDragState};
