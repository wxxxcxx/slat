//! The handle belongs to the Slot under the pointer, not to the focused Slot
//! (ADR-0043 §5, ticket 142).

use super::super::{SlotDragStateExt, hovered_tiled_window};
use crate::legacy::layout::LayoutMemory;
use crate::legacy::{
    FocusOwner, InteractionPresentationSpec, LogicalWindowId, NodeId, Point, ProcessId, Rect,
    SpaceId, Window, WindowLayer,
};
use slat_core::{ContainerNode, ContainerTree, SlotProfile, SplitOrientation};
use slat_core::{LayoutConfig, Size, SlotDragContext, SlotDragState};

fn tree() -> ContainerTree {
    let root = ContainerNode::split(
        NodeId(10),
        SplitOrientation::Horizontal,
        vec![
            ContainerNode::leaf(NodeId(1), LogicalWindowId(1)),
            ContainerNode::leaf(NodeId(2), LogicalWindowId(2)),
            ContainerNode::leaf(NodeId(3), LogicalWindowId(3)),
        ],
        Some(vec![1.0, 1.0, 1.0]),
    );
    let mut tree = ContainerTree::new(LayoutConfig {
        ..LayoutConfig::default()
    });
    tree.set_root(Some(root));
    tree
}

fn profile() -> SlotProfile {
    SlotProfile::from_ratios(vec![0.4, 0.6]).unwrap()
}

fn bounds() -> Rect {
    Rect::new(0.0, 0.0, 900.0, 600.0)
}

const OWN: ProcessId = ProcessId(4242);

fn tiled(window_id: LogicalWindowId, rect: Rect) -> Window {
    window(window_id, rect, WindowLayer::Normal, ProcessId(7))
}

fn window(window_id: LogicalWindowId, rect: Rect, layer: WindowLayer, pid: ProcessId) -> Window {
    Window {
        id: crate::legacy::ids::legacy_logical_to_surface(window_id),
        pid,
        app_name: None,
        layer,
        is_on_screen: true,
        snapshot: None,
        cg_bounds: Some(rect),
    }
}

/// Slot 2's rect at the default presentation: x in [306, 594), y >= 12.
fn slot_2_rect() -> Rect {
    let tree = tree();
    let layouts = tree.compute_layout(bounds());
    layouts[&NodeId(2)]
}

fn hovered(point: Point, windows: &[Window]) -> Option<LogicalWindowId> {
    hovered_tiled_window(
        &tree(),
        bounds(),
        InteractionPresentationSpec::default(),
        point,
        windows,
        OWN,
    )
}

/// The pointer inside a non-focused tiled window resolves to that window: this
/// is the whole D1 fix — the handle follows the pointer, not the focus owner.
#[test]
fn the_pointer_inside_a_non_focused_tiled_window_hovers_that_window() {
    let target = hovered(
        Point::new(450.0, 300.0),
        &[tiled(LogicalWindowId(2), slot_2_rect())],
    );
    assert_eq!(target, Some(LogicalWindowId(2)));
}

/// A floating window in front of a tiled one owns the pointer: no Slot Drag
/// Handle may appear while the pointer is over a window that is not tiled.
#[test]
fn a_floating_window_in_front_owns_the_pointer() {
    let floating_rect = Rect::new(300.0, 100.0, 300.0, 300.0);
    let target = hovered(
        Point::new(450.0, 300.0),
        &[
            window(
                LogicalWindowId(9),
                floating_rect,
                WindowLayer::Floating,
                ProcessId(7),
            ),
            tiled(LogicalWindowId(2), slot_2_rect()),
        ],
    );
    assert_eq!(target, None, "the frontmost window is not a tiled leaf");
}

/// Slat's own windows (the Overlay panel, the stand-ins) cover the display but
/// are never the thing the user points at, so they are skipped entirely.
#[test]
fn slat_own_windows_are_skipped() {
    let own = window(
        LogicalWindowId(77),
        Rect::new(0.0, 0.0, 900.0, 600.0),
        WindowLayer::Normal,
        OWN,
    );
    let target = hovered(
        Point::new(450.0, 300.0),
        &[own, tiled(LogicalWindowId(2), slot_2_rect())],
    );
    assert_eq!(target, Some(LogicalWindowId(2)));
}

/// With nothing under the pointer, geometry answers: the strip above a Slot is
/// where that Slot's handle hangs, so pointing at the strip hovers the Slot
/// under it.
#[test]
fn the_strip_above_a_slot_hovers_that_slot() {
    let strip = Point::new(450.0, 6.0);
    assert!(!slot_2_rect().contains(strip));
    assert_eq!(hovered(strip, &[]), Some(LogicalWindowId(2)));
}

/// A point outside every Slot and every handle strip hovers nothing.
#[test]
fn a_point_between_windows_hovers_no_slot() {
    assert_eq!(hovered(Point::new(450.0, 700.0), &[]), None);
}

/// `handle_placement_for` puts the handle on the hovered Slot even while the
/// focus sits elsewhere.
#[test]
fn the_placement_lands_on_the_hovered_slot_not_the_focused_one() {
    let tree = tree();
    let placement = SlotDragState::handle_placement_for(
        SpaceId(7),
        &tree,
        Some(LogicalWindowId(3)),
        FocusOwner::Tiling(LogicalWindowId(1)),
        bounds(),
        InteractionPresentationSpec::default(),
    )
    .expect("the hovered Slot has a handle");
    assert_eq!(placement.source_window, LogicalWindowId(3));
    assert_eq!(placement.source_slot, 2);
    assert_eq!(
        placement.slot_rect,
        tree.compute_layout(bounds())[&NodeId(3)]
    );

    // No hover target falls back to the focus owner, which keeps every caller
    // that cannot resolve a hover working exactly as before.
    let fallback = SlotDragState::handle_placement_for(
        SpaceId(7),
        &tree,
        None,
        FocusOwner::Tiling(LogicalWindowId(1)),
        bounds(),
        InteractionPresentationSpec::default(),
    )
    .expect("the focused Slot has a handle");
    assert_eq!(fallback.source_window, LogicalWindowId(1));
}

/// A gesture starts from the hovered Slot's handle: pressing the bar above a
/// non-focused window drags *that* window, which is what makes the hovered
/// handle useful.
#[test]
fn a_gesture_starts_from_the_hovered_slots_handle() {
    let tree = tree();
    let placement = SlotDragState::handle_placement_for(
        SpaceId(7),
        &tree,
        Some(LogicalWindowId(3)),
        FocusOwner::Tiling(LogicalWindowId(1)),
        bounds(),
        InteractionPresentationSpec::default(),
    )
    .expect("the hovered Slot has a handle");
    let point = Point::new(
        placement.handle_rect.origin.x + placement.handle_rect.size.width / 2.0,
        placement.handle_rect.origin.y + placement.handle_rect.size.height / 2.0,
    );
    let memory = LayoutMemory::default();
    let presentation = InteractionPresentationSpec::default();
    let (hit_width, hit_height) = presentation.slot_drag_handle.hit_size;
    let state = SlotDragState::begin(
        point,
        SlotDragContext {
            space_id: SpaceId(7),
            tree: &tree,
            memory: &memory,
            focus_owner: FocusOwner::Tiling(LogicalWindowId(1)),
            hovered_source: Some(LogicalWindowId(3)),
            profile: &profile(),
            screen_bounds: bounds(),
            handle_hit_size: Size::new(hit_width, hit_height),
            windows_front_to_back: &[],
        },
    )
    .expect("the hovered handle arms the gesture");
    assert_eq!(state.source_window(), LogicalWindowId(3));
    assert_eq!(
        state.target_windows().collect::<Vec<_>>(),
        vec![LogicalWindowId(1), LogicalWindowId(2)],
        "the other two Slots are the drop targets"
    );
}

/// The hovered window must be a tiled leaf: a stub window whose id is not in
/// the tree hovers nothing rather than falling through to geometry that would
/// claim a Slot the pointer is not over.
#[test]
fn a_frontmost_window_outside_the_tree_hovers_nothing() {
    let target = hovered(
        Point::new(450.0, 300.0),
        &[tiled(LogicalWindowId(8), Rect::new(0.0, 0.0, 900.0, 600.0))],
    );
    assert_eq!(target, None);
}
