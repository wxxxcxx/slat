//! Which tiled Slot the pointer hovers right now (ADR-0043 §5).
//!
//! The Slot Drag Handle follows the window under the pointer, not the focused
//! window: pointing at a tiled window shows that window's handle without
//! moving focus first. This module answers only "which Slot", so the daemon
//! keeps the read (the WindowServer hit-test order) and the debounce (the
//! reveal machine) on its side.

use crate::legacy::{
    InteractionPresentationSpec, LogicalWindowId, Point, ProcessId, Rect, Size, Window,
    WindowLayer, ids::legacy_surface_to_logical,
};
use slat_core::ContainerTree;

/// The tiled Slot the pointer hovers, or `None` when it hovers no tiled Slot.
///
/// The window stack decides first: the frontmost on-screen window under the
/// pointer belongs to the hover judgement, and a window that is not a tiled
/// leaf — a floating window, another process's window, a Slat stand-in —
/// means the pointer hovers *that* window, so no Slot Drag Handle may appear.
/// `own_process` windows are skipped because the Overlay panel and the
/// stand-ins cover the whole display without being the thing the user points
/// at.
///
/// With no window under the pointer at all, the pointer can still be inside a
/// Slot's own area (a window mid-animation) or over the strip above a Slot
/// where the handle hangs, so the layout answers by geometry.
pub fn hovered_tiled_window(
    tree: &ContainerTree,
    screen_bounds: Rect,
    presentation: InteractionPresentationSpec,
    point: Point,
    windows_front_to_back: &[Window],
    own_process: ProcessId,
) -> Option<LogicalWindowId> {
    let leaves = tree.all_leaves();
    // Only windows at or above the carrier's layer (BelowNormal) can hide a
    // Slot or take the pointer from it: a Desktop-layer window — the wallpaper,
    // a desktop icon — sits below every window and answers nothing.
    let frontmost = windows_front_to_back
        .iter()
        .filter(|window| window.is_on_screen && window.pid != own_process)
        .filter(|window| window.layer.raw() >= WindowLayer::Normal.raw())
        .find(|window| {
            window
                .cg_bounds
                .is_some_and(|bounds| bounds.contains(point))
        });
    if let Some(window) = frontmost {
        return leaves
            .iter()
            .find(|(_, window_id)| *window_id == legacy_surface_to_logical(window.id))
            .map(|(_, window_id)| *window_id);
    }
    let layouts = tree.compute_layout(screen_bounds);
    let (hit_width, hit_height) = presentation.slot_drag_handle.hit_size;
    let hit_size = Size::new(hit_width, hit_height);
    leaves
        .iter()
        .find(|(node_id, _)| {
            let Some(slot_rect) = layouts.get(node_id) else {
                return false;
            };
            slot_rect.contains(point)
                || slat_core::handle_rect(*slot_rect, screen_bounds.origin.y, hit_size)
                    .contains(point)
        })
        .map(|(_, window_id)| *window_id)
}
