use crate::{ContainerTree, LogicalWindowId, NodeId, Rect, Size};
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq)]
pub struct SlotDragTarget {
    pub slot: usize,
    pub window_id: LogicalWindowId,
    pub slot_rect: Rect,
    pub interaction_rect: Rect,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlotDragWindowRect {
    pub window_id: LogicalWindowId,
    pub rect: Rect,
}

/// The pure geometry of a Slot Drag Handle: which Slot it belongs to and the
/// hit rect it occupies. Presentation carries the reveal/visibility verdict.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlotDragHandleGeometry {
    pub source_slot: usize,
    pub source_window: LogicalWindowId,
    pub slot_rect: Rect,
    pub handle_rect: Rect,
}

/// Resolve the Slot a Slot Drag Handle belongs to.
///
/// `source_window` is the tiled window the handle follows: the pointer-hovered
/// Slot when the daemon resolved one, the focus owner otherwise. The two
/// differ whenever the pointer rests over a tiled window that is not the
/// focused one, which is exactly when the handle must appear over the window
/// under the pointer (ADR-0043 §5, ticket 142).
pub fn source_slot_placement(
    tree: &ContainerTree,
    source_window: LogicalWindowId,
    layouts: &HashMap<NodeId, Rect>,
    screen_bounds: Rect,
    hit_size: Size,
) -> Option<SlotDragHandleGeometry> {
    let leaves = tree.all_leaves();
    let source_slot = leaves
        .iter()
        .position(|(_, window_id)| *window_id == source_window)?;
    let (source_node, _) = leaves[source_slot];
    let slot_rect = *layouts.get(&source_node)?;
    Some(SlotDragHandleGeometry {
        source_slot,
        source_window,
        slot_rect,
        handle_rect: handle_rect(slot_rect, screen_bounds.origin.y, hit_size),
    })
}

/// Place the Slot Drag Handle in the gap just above the source Slot's top
/// edge, horizontally centered on that Slot, without covering one pixel of
/// the Slot's own content.
///
/// The handle is a horizontal bar riding the top gap (`space_padding +
/// container_padding`, 12pt by default) instead of straddling the Slot's
/// trailing edge: a bar above the window reads as "this window", stays clear
/// of the titlebar traffic lights, and keeps the whole hit rect off the
/// content the user came to click. The carrier is the Floating Interaction
/// Overlay (ADR-0043 §1), so pixels above the window stay clickable from
/// `PointerOrigin::Local` even though the window's own edges moved no closer.
///
/// A narrow gap degrades instead of intruding: when the available room
/// between `ceiling_y` and the Slot's top edge is shorter than the hit height,
/// the bar shrinks to the room available and stops at `ceiling_y`. A Slot
/// wider than the bar centers it; a narrower one clamps the bar to the Slot's
/// width, so the handle never spills sideways over a neighbour.
///
/// `ceiling_y` is the top of the room the bar may use — the Space's own top
/// edge, passed down by the callers as `screen_bounds.origin.y`.
pub fn handle_rect(slot_rect: Rect, ceiling_y: f64, hit_size: Size) -> Rect {
    let slot_width = slot_rect.size.width.max(0.0);
    let width = hit_size.width.max(0.0).min(slot_width);
    let available_gap = (slot_rect.origin.y - ceiling_y).max(0.0);
    let height = hit_size.height.max(0.0).min(available_gap);
    Rect::new(
        slot_rect.origin.x + (slot_width - width) / 2.0,
        slot_rect.origin.y - height,
        width,
        height,
    )
}
