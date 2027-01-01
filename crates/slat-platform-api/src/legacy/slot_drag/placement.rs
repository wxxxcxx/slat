//! Presentation adaptation over the pure core Slot Drag handle geometry.

use crate::legacy::{
    FocusOwner, InteractionPresentationSpec, LogicalWindowId, Rect, Size, SpaceId,
};
use slat_core::ContainerTree;
use slat_core::SlotDragState;

pub use slat_platform_api::SlotDragHandlePlacement;

/// API handle placement surface: resolves the handle's pure geometry on the
/// Slot under the pointer (falling back to the focused Slot) and wraps it in
/// the presentation DTO the platform speaks.
pub trait SlotDragStateExt {
    fn handle_placement(
        space_id: SpaceId,
        tree: &ContainerTree,
        focus_owner: FocusOwner,
        screen_bounds: Rect,
        presentation: InteractionPresentationSpec,
    ) -> Option<SlotDragHandlePlacement>;

    /// Place the handle on the Slot under the pointer, falling back to the
    /// focused Slot.
    ///
    /// `hovered` is the tiled window the pointer currently hovers, as resolved
    /// by the daemon from the WindowServer hit-test order. It wins over
    /// `focus_owner` because the handle belongs to the window the user points
    /// at (ADR-0043 §5): hovering a non-focused tiled window must show that
    /// window's handle without moving focus first.
    fn handle_placement_for(
        space_id: SpaceId,
        tree: &ContainerTree,
        hovered: Option<LogicalWindowId>,
        focus_owner: FocusOwner,
        screen_bounds: Rect,
        presentation: InteractionPresentationSpec,
    ) -> Option<SlotDragHandlePlacement>;
}

impl SlotDragStateExt for SlotDragState {
    fn handle_placement(
        space_id: SpaceId,
        tree: &ContainerTree,
        focus_owner: FocusOwner,
        screen_bounds: Rect,
        presentation: InteractionPresentationSpec,
    ) -> Option<SlotDragHandlePlacement> {
        Self::handle_placement_for(
            space_id,
            tree,
            None,
            focus_owner,
            screen_bounds,
            presentation,
        )
    }

    fn handle_placement_for(
        space_id: SpaceId,
        tree: &ContainerTree,
        hovered: Option<LogicalWindowId>,
        focus_owner: FocusOwner,
        screen_bounds: Rect,
        presentation: InteractionPresentationSpec,
    ) -> Option<SlotDragHandlePlacement> {
        let (hit_width, hit_height) = presentation.slot_drag_handle.hit_size;
        let geometry = SlotDragState::handle_geometry_for(
            tree,
            hovered,
            focus_owner,
            screen_bounds,
            Size::new(hit_width, hit_height),
        )?;
        Some(SlotDragHandlePlacement {
            space_id,
            source_slot: geometry.source_slot,
            source_window: geometry.source_window,
            slot_rect: geometry.slot_rect,
            handle_rect: geometry.handle_rect,
            // The raw geometry placement carries no occlusion knowledge; the
            // daemon computes the difference and the reveal verdict before
            // delivering it (ADR-0043 §2/§5).
            visible_rects: Vec::new(),
            revealed: false,
        })
    }
}
