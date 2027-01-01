//! Slot Drag presentation adapters: hover resolution and the handle placement
//! DTO wrapper over the pure `slat-core` Slot Drag state and geometry.

mod hover;
mod occlusion;
mod placement;
#[cfg(test)]
mod tests;

pub use hover::hovered_tiled_window;
pub use occlusion::visible_rect_difference;
pub use placement::{SlotDragHandlePlacement, SlotDragStateExt};
