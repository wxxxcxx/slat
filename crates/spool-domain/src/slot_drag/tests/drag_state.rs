use super::super::SlotDragState;
use crate::{
    ContainerNode, ContainerTree, FocusOwner, InteractionPresentationSpec, LayoutConfig,
    LayoutMemory, NodeId, Point, Rect, SlotDragContext, SlotDragWindowRect, SlotProfile, SpaceId,
    SplitOrientation, WindowId,
};

fn tree() -> ContainerTree {
    let root = ContainerNode::split(
        NodeId(10),
        SplitOrientation::Horizontal,
        vec![
            ContainerNode::leaf(NodeId(1), WindowId(1)),
            ContainerNode::leaf(NodeId(2), WindowId(2)),
            ContainerNode::leaf(NodeId(3), WindowId(3)),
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

#[test]
fn handle_placement_belongs_only_to_the_focused_tiled_slot() {
    let tree = tree();
    let bounds = Rect::new(0.0, 0.0, 900.0, 600.0);
    let handle = SlotDragState::handle_placement(
        SpaceId(7),
        &tree,
        FocusOwner::Tiling(WindowId(2)),
        bounds,
        InteractionPresentationSpec::default(),
    )
    .expect("a focused tiled window has a handle");
    assert_eq!(handle.source_slot, 1);
    assert_eq!(handle.source_window, WindowId(2));
    assert!(
        (handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0
            - (handle.slot_rect.origin.x + handle.slot_rect.size.width))
            .abs()
            < 1e-9,
        "the handle straddles the Slot's trailing edge"
    );
    assert!(
        (handle.handle_rect.origin.y
            - (handle.slot_rect.origin.y
                + InteractionPresentationSpec::default()
                    .slot_drag_handle
                    .top_inset))
            .abs()
            < 1e-9
    );

    assert!(
        SlotDragState::handle_placement(
            SpaceId(7),
            &tree,
            FocusOwner::Floating(WindowId(2)),
            bounds,
            InteractionPresentationSpec::default(),
        )
        .is_none()
    );
}

/// ADR-0038 §4: the Underlay sits below real windows, so a tiled window
/// that fills its leaf covers every pixel of the handle inside its own
/// slot rect. Whatever the focused Slot, the handle must keep a strip of
/// pixels outside *every* tiled window — otherwise Slot Drag has no
/// reachable entry point at all (`RM-INPUT-002`).
#[test]
fn the_handle_keeps_a_clickable_pixel_outside_every_tiled_window() {
    let tree = tree();
    let bounds = Rect::new(0.0, 0.0, 900.0, 600.0);
    let layouts = tree.compute_layout(bounds);
    let presentation = InteractionPresentationSpec::default();
    let windows = tree
        .all_leaves()
        .iter()
        .map(|(node, _)| layouts[node])
        .collect::<Vec<_>>();

    for (slot, (_, window_id)) in tree.all_leaves().iter().enumerate() {
        let placement = SlotDragState::handle_placement(
            SpaceId(7),
            &tree,
            FocusOwner::Tiling(*window_id),
            bounds,
            presentation,
        )
        .unwrap_or_else(|| panic!("Slot {slot} exposes a handle"));
        let uncovered = placement
            .uncovered_rect()
            .unwrap_or_else(|| panic!("Slot {slot}'s handle keeps pixels outside its window"));
        for window in &windows {
            assert!(
                !rects_overlap(uncovered, *window),
                "Slot {slot}: uncovered handle strip {uncovered:?} overlaps tiled window {window:?}"
            );
        }
        let point = placement.click_point().expect("the strip has a centre");
        assert!(placement.handle_rect.contains(point));
        assert!(
            windows.iter().all(|window| !window.contains(point)),
            "Slot {slot}: the handle click point {point:?} must be outside every tiled window"
        );
        assert!(
            SlotDragState::begin(
                point,
                SlotDragContext {
                    space_id: SpaceId(7),
                    tree: &tree,
                    memory: &LayoutMemory::default(),
                    focus_owner: FocusOwner::Tiling(*window_id),
                    profile: &profile(),
                    screen_bounds: bounds,
                    presentation,
                    windows_front_to_back: &[],
                },
            )
            .is_some(),
            "Slot {slot}: a click on the uncovered pixel must start Slot Drag"
        );
    }
}

fn rects_overlap(left: Rect, right: Rect) -> bool {
    left.origin.x < right.origin.x + right.size.width
        && right.origin.x < left.origin.x + left.size.width
        && left.origin.y < right.origin.y + right.size.height
        && right.origin.y < left.origin.y + left.size.height
}

#[test]
fn only_the_handle_starts_and_the_source_slot_is_not_a_target() {
    let tree = tree();
    let bounds = Rect::new(0.0, 0.0, 900.0, 600.0);
    let memory = LayoutMemory::default();
    let presentation = InteractionPresentationSpec::default();
    let handle = SlotDragState::handle_placement(
        SpaceId(7),
        &tree,
        FocusOwner::Tiling(WindowId(2)),
        bounds,
        presentation,
    )
    .unwrap();
    let handle_center = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );

    assert!(
        SlotDragState::begin(
            Point::new(450.0, 300.0),
            SlotDragContext {
                space_id: SpaceId(7),
                tree: &tree,
                memory: &memory,
                focus_owner: FocusOwner::Tiling(WindowId(2)),
                profile: &profile(),
                screen_bounds: bounds,
                presentation,
                windows_front_to_back: &[],
            },
        )
        .is_none(),
        "a titlebar/content press outside the handle must not start Slot Drag"
    );

    let state = SlotDragState::begin(
        handle_center,
        SlotDragContext {
            space_id: SpaceId(7),
            tree: &tree,
            memory: &memory,
            focus_owner: FocusOwner::Tiling(WindowId(2)),
            profile: &profile(),
            screen_bounds: bounds,
            presentation,
            windows_front_to_back: &[],
        },
    )
    .expect("the focused Slot handle starts Slot Drag");
    assert_eq!(state.target_slot(Point::new(150.0, 300.0)), Some(0));
    assert_eq!(state.target_slot(Point::new(750.0, 300.0)), Some(2));
    assert_eq!(state.target_slot(Point::new(450.0, 300.0)), None);
    assert_eq!(state.target_slot(Point::new(450.0, 700.0)), None);

    assert_eq!(state.source_window(), WindowId(2));
    let mut targets = state.target_windows().collect::<Vec<_>>();
    targets.sort();
    assert_eq!(targets, vec![WindowId(1), WindowId(3)]);

    assert_eq!(state.window_at(Point::new(150.0, 300.0)), Some(WindowId(1)));
    assert_eq!(state.window_at(Point::new(750.0, 300.0)), Some(WindowId(3)));
    assert!(
        state.window_at(Point::new(450.0, 300.0)).is_none(),
        "the source Slot and empty space never gain a drop-active state"
    );
}

#[test]
fn frontmost_non_tiled_window_masks_the_target_but_background_occluders_do_not() {
    let tree = tree();
    let bounds = Rect::new(0.0, 0.0, 900.0, 600.0);
    let memory = LayoutMemory::default();
    let presentation = InteractionPresentationSpec::default();
    let handle = SlotDragState::handle_placement(
        SpaceId(7),
        &tree,
        FocusOwner::Tiling(WindowId(2)),
        bounds,
        presentation,
    )
    .unwrap();
    let point = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    let target_rect = Rect::new(600.0, 0.0, 300.0, 600.0);
    let front = [
        SlotDragWindowRect {
            window_id: WindowId(9),
            rect: target_rect,
        },
        SlotDragWindowRect {
            window_id: WindowId(3),
            rect: target_rect,
        },
    ];
    let state = SlotDragState::begin(
        point,
        SlotDragContext {
            space_id: SpaceId(7),
            tree: &tree,
            memory: &memory,
            focus_owner: FocusOwner::Tiling(WindowId(2)),
            profile: &profile(),
            screen_bounds: bounds,
            presentation,
            windows_front_to_back: &front,
        },
    )
    .unwrap();
    assert_eq!(state.target_slot(Point::new(150.0, 300.0)), Some(0));
    assert_eq!(state.target_slot(Point::new(750.0, 300.0)), None);

    let behind = [
        SlotDragWindowRect {
            window_id: WindowId(3),
            rect: target_rect,
        },
        SlotDragWindowRect {
            window_id: WindowId(9),
            rect: target_rect,
        },
    ];
    let state = SlotDragState::begin(
        point,
        SlotDragContext {
            space_id: SpaceId(7),
            tree: &tree,
            memory: &memory,
            focus_owner: FocusOwner::Tiling(WindowId(2)),
            profile: &profile(),
            screen_bounds: bounds,
            presentation,
            windows_front_to_back: &behind,
        },
    )
    .unwrap();
    assert_eq!(
        state.target_slot(Point::new(750.0, 300.0)),
        Some(2),
        "an occluder behind the target Slot must not block it"
    );
}

#[test]
fn snapshot_invalidates_on_space_chain_or_profile_change() {
    let tree = tree();
    let bounds = Rect::new(0.0, 0.0, 900.0, 600.0);
    let memory = LayoutMemory::default();
    let presentation = InteractionPresentationSpec::default();
    let handle = SlotDragState::handle_placement(
        SpaceId(7),
        &tree,
        FocusOwner::Tiling(WindowId(2)),
        bounds,
        presentation,
    )
    .unwrap();
    let point = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    let state = SlotDragState::begin(
        point,
        SlotDragContext {
            space_id: SpaceId(7),
            tree: &tree,
            memory: &memory,
            focus_owner: FocusOwner::Tiling(WindowId(2)),
            profile: &profile(),
            screen_bounds: bounds,
            presentation,
            windows_front_to_back: &[],
        },
    )
    .unwrap();

    assert!(state.is_valid(SpaceId(7), &tree, &profile()));
    assert!(!state.is_valid(SpaceId(8), &tree, &profile()));
    assert!(!state.is_valid(
        SpaceId(7),
        &tree,
        &SlotProfile::from_ratios(vec![0.3]).unwrap()
    ));

    let changed = ContainerNode::split(
        NodeId(10),
        SplitOrientation::Horizontal,
        vec![
            ContainerNode::leaf(NodeId(1), WindowId(2)),
            ContainerNode::leaf(NodeId(2), WindowId(1)),
            ContainerNode::leaf(NodeId(3), WindowId(3)),
        ],
        Some(vec![1.0, 1.0, 1.0]),
    );
    let mut changed_tree = ContainerTree::new(tree.config.clone());
    changed_tree.set_root(Some(changed));
    assert!(!state.is_valid(SpaceId(7), &changed_tree, &profile()));
}
