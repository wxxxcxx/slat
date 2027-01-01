use super::super::{SlotDragContext, SlotDragHandleGeometry, SlotDragState, SlotDragWindowRect};
use crate::{
    ContainerNode, ContainerTree, FocusOwner, LayoutConfig, LayoutMemory, LayoutPadding,
    LogicalWindowId, NodeId, Point, Rect, Size, SlotProfile, SpaceId, SplitOrientation,
};

/// The presentation spec's default pill hit size (48×14); the adapter test in
/// `slat-platform-api` pins the spec to the same numbers.
const HIT_SIZE: Size = Size::new(48.0, 14.0);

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

fn uncovered_rect(geometry: &SlotDragHandleGeometry) -> Option<Rect> {
    let handle_bottom = geometry.handle_rect.origin.y + geometry.handle_rect.size.height;
    let height = handle_bottom.min(geometry.slot_rect.origin.y) - geometry.handle_rect.origin.y;
    (height > 0.0 && geometry.handle_rect.size.width > 0.0).then(|| {
        Rect::new(
            geometry.handle_rect.origin.x,
            geometry.handle_rect.origin.y,
            geometry.handle_rect.size.width,
            height,
        )
    })
}

fn click_point(geometry: &SlotDragHandleGeometry) -> Option<Point> {
    uncovered_rect(geometry).map(|rect| {
        Point::new(
            rect.origin.x + rect.size.width / 2.0,
            rect.origin.y + rect.size.height / 2.0,
        )
    })
}

fn placement_of(window_id: LogicalWindowId, screen_bounds: Rect) -> SlotDragHandleGeometry {
    let tree = tree();
    SlotDragState::handle_geometry(
        &tree,
        FocusOwner::Tiling(window_id),
        screen_bounds,
        HIT_SIZE,
    )
    .expect("a focused tiled window has a handle")
}

/// The handle hangs above the focused Slot's top edge, horizontally centered
/// on it, and covers zero pixels of the Slot it names: 450pt wide Slot 1
/// starting at x = 6 leaves the default 48pt pill at x = 130. The pill is
/// 14pt tall (`window-drag-redesign` §2.1) but the 12pt default top gap is
/// the ADR-0043 ceiling, so the pill is clamped to 12pt there and still ends
/// exactly on the Slot's top edge.
#[test]
fn handle_sits_above_the_slot_top_edge_horizontally_centered() {
    let handle = placement_of(LogicalWindowId(1), bounds());
    let (hit_width, hit_height) = (HIT_SIZE.width, HIT_SIZE.height);
    assert_eq!(handle.source_slot, 0);
    assert_eq!(handle.source_window, LogicalWindowId(1));
    assert_eq!(handle.slot_rect, Rect::new(12.0, 12.0, 284.0, 576.0));
    assert_eq!(
        (hit_width, hit_height),
        (48.0, 14.0),
        "the pill's design size"
    );
    assert_eq!(
        handle.handle_rect,
        Rect::new(130.0, 0.0, 48.0, 12.0),
        "the 12pt top gap clamps the 14pt pill without covering a Slot pixel"
    );
    assert_eq!(
        handle.handle_rect.origin.y + handle.handle_rect.size.height,
        handle.slot_rect.origin.y,
        "the pill ends exactly on the Slot's top edge"
    );
    assert_eq!(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.slot_rect.origin.x + handle.slot_rect.size.width / 2.0,
        "the bar is centered on the Slot, not hung off an edge"
    );
    assert_eq!(
        handle.handle_rect.origin.y + handle.handle_rect.size.height,
        handle.slot_rect.origin.y,
        "the bar's bottom edge touches the Slot's top edge without crossing it"
    );

    assert!(
        SlotDragState::handle_geometry(
            &tree(),
            FocusOwner::Floating(LogicalWindowId(2)),
            bounds(),
            HIT_SIZE,
        )
        .is_none()
    );
}

/// The handle must not intrude on Slot content at all (0px): for every Slot in
/// a tiled layout its rect ends exactly at the Slot's top edge and its
/// reachable pixels lie outside every tiled window, so a click on it arms Slot
/// Drag while a click one pixel lower belongs to the window.
#[test]
fn the_handle_takes_zero_pixels_of_the_slot_and_keeps_a_clickable_pixel_outside_every_tiled_window()
{
    let tree = tree();
    let screen_bounds = bounds();
    let layouts = tree.compute_layout(screen_bounds);
    let windows = tree
        .all_leaves()
        .iter()
        .map(|(node, _)| layouts[node])
        .collect::<Vec<_>>();

    for (slot, (_, window_id)) in tree.all_leaves().iter().enumerate() {
        let placement = SlotDragState::handle_geometry(
            &tree,
            FocusOwner::Tiling(*window_id),
            screen_bounds,
            HIT_SIZE,
        )
        .unwrap_or_else(|| panic!("Slot {slot} exposes a handle"));
        let uncovered = uncovered_rect(&placement)
            .unwrap_or_else(|| panic!("Slot {slot}'s handle keeps pixels outside its window"));
        assert_eq!(
            uncovered, placement.handle_rect,
            "Slot {slot}: the whole handle is outside the source window"
        );
        for window in &windows {
            assert!(
                !rects_overlap(uncovered, *window),
                "Slot {slot}: uncovered handle {uncovered:?} overlaps tiled window {window:?}"
            );
        }
        let point = click_point(&placement).expect("the strip has a centre");
        assert!(placement.handle_rect.contains(point));
        assert!(
            windows.iter().all(|window| !window.contains(point)),
            "Slot {slot}: the handle click point {point:?} must be outside every tiled window"
        );
        let memory: LayoutMemory = LayoutMemory::default();
        assert!(
            SlotDragState::begin(
                point,
                SlotDragContext {
                    space_id: SpaceId(7),
                    tree: &tree,
                    memory: &memory,
                    focus_owner: FocusOwner::Tiling(*window_id),
                    hovered_source: None,
                    profile: &profile(),
                    screen_bounds,
                    handle_hit_size: HIT_SIZE,
                    windows_front_to_back: &[],
                },
            )
            .is_some(),
            "Slot {slot}: a click on the uncovered pixel must start Slot Drag"
        );
        let memory: LayoutMemory = LayoutMemory::default();
        assert!(
            SlotDragState::begin(
                Point::new(point.x, placement.slot_rect.origin.y + 1.0),
                SlotDragContext {
                    space_id: SpaceId(7),
                    tree: &tree,
                    memory: &memory,
                    focus_owner: FocusOwner::Tiling(*window_id),
                    hovered_source: None,
                    profile: &profile(),
                    screen_bounds,
                    handle_hit_size: HIT_SIZE,
                    windows_front_to_back: &[],
                },
            )
            .is_none(),
            "Slot {slot}: one pixel inside the Slot is window content, not the handle"
        );
    }
}

fn rects_overlap(left: Rect, right: Rect) -> bool {
    left.origin.x < right.origin.x + right.size.width
        && right.origin.x < left.origin.x + left.size.width
        && left.origin.y < right.origin.y + right.size.height
        && right.origin.y < left.origin.y + left.size.height
}

/// A narrow top gap shrinks the pill to the room that exists instead of
/// letting it push into Slot content: with only 4pt of room above the Slot's
/// top edge, the pill becomes 4pt tall and starts at the ceiling. Zero room
/// collapses it to nothing rather than covering one pixel of the Slot.
#[test]
fn a_narrow_top_gap_shrinks_the_bar_instead_of_intruding() {
    let narrow = placement_with_top_gap(4.0);
    assert_eq!(narrow.slot_rect.origin.y, 4.0);
    assert_eq!(narrow.handle_rect, Rect::new(426.0, 0.0, 48.0, 4.0));

    // The default 12pt gap is shorter than the 14pt pill: the pill is clamped
    // to the gap, never allowed to cover Slot content.
    let default_gap = placement_with_top_gap(12.0);
    assert_eq!(default_gap.handle_rect, Rect::new(426.0, 0.0, 48.0, 12.0));

    // Exactly 14pt of room: the pill fills the gap at its full design height.
    let exact = placement_with_top_gap(14.0);
    assert_eq!(exact.slot_rect.origin.y, 14.0);
    assert_eq!(exact.handle_rect, Rect::new(426.0, 0.0, 48.0, 14.0));

    // More room than the pill needs: the pill hangs from the Slot's top edge
    // and leaves the slack at the ceiling.
    let roomy = placement_with_top_gap(20.0);
    assert_eq!(roomy.handle_rect, Rect::new(426.0, 6.0, 48.0, 14.0));

    // Zero room (the Slot starts at the Space's top edge): the bar collapses
    // to nothing rather than covering one pixel of the Slot.
    let none = placement_with_top_gap(0.0);
    assert_eq!(none.handle_rect.size.height, 0.0);
    assert_eq!(none.handle_rect.origin.y, none.slot_rect.origin.y);
    assert_eq!(uncovered_rect(&none), None);
}

/// The ceiling is the Space's own top edge, not a constant: shifting the whole
/// Space down by 100pt moves the bar down with it and still stops at the top of
/// the narrow gap.
#[test]
fn the_shrunk_bar_hangs_from_the_spaces_top_edge() {
    let handle = placement_with_top_gap_at(4.0, 100.0);
    assert_eq!(handle.slot_rect.origin.y, 104.0);
    assert_eq!(handle.handle_rect, Rect::new(426.0, 100.0, 48.0, 4.0));
}

/// A Slot narrower than the bar clamps the bar to the Slot's width and keeps
/// it centered, so the handle never spills over a neighbouring Slot.
#[test]
fn a_narrow_slot_clamps_the_bar_to_its_own_width() {
    let handle = placement_of(LogicalWindowId(1), Rect::new(0.0, 0.0, 40.0, 600.0));
    assert!(handle.slot_rect.size.width < 36.0, "{:?}", handle.slot_rect);
    assert_eq!(handle.handle_rect.size.width, handle.slot_rect.size.width);
    assert_eq!(handle.handle_rect.origin.x, handle.slot_rect.origin.x);
    assert_eq!(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.slot_rect.origin.x + handle.slot_rect.size.width / 2.0
    );
    assert_eq!(
        handle.handle_rect.origin.y + handle.handle_rect.size.height,
        handle.slot_rect.origin.y
    );
}

/// One-slot trees whose top row starts `gap` points below the Space's top edge.
/// A leaf is inset by `space_padding + container_padding`, so zeroing the
/// Space padding and setting the container padding to `gap` puts the Slot's top
/// edge exactly `gap` points down.
fn placement_with_top_gap(gap: f64) -> SlotDragHandleGeometry {
    placement_with_top_gap_at(gap, 0.0)
}

fn placement_with_top_gap_at(gap: f64, screen_y: f64) -> SlotDragHandleGeometry {
    let root = ContainerNode::leaf(NodeId(1), LogicalWindowId(1));
    let mut config = LayoutConfig {
        container_padding: gap,
        ..LayoutConfig::default()
    };
    config.space_padding = LayoutPadding {
        top: 0.0,
        bottom: 0.0,
        left: 0.0,
        right: 0.0,
    };
    let mut tree = ContainerTree::new(config);
    tree.set_root(Some(root));
    let screen_bounds = Rect::new(0.0, screen_y, 900.0, 600.0);
    SlotDragState::handle_geometry(
        &tree,
        FocusOwner::Tiling(LogicalWindowId(1)),
        screen_bounds,
        HIT_SIZE,
    )
    .expect("the single Slot has a handle")
}

#[test]
fn only_the_handle_starts_and_the_source_slot_is_not_a_target() {
    let tree = tree();
    let memory: LayoutMemory = LayoutMemory::default();
    let handle = placement_of(LogicalWindowId(2), bounds());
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
                focus_owner: FocusOwner::Tiling(LogicalWindowId(2)),
                hovered_source: None,
                profile: &profile(),
                screen_bounds: bounds(),
                handle_hit_size: HIT_SIZE,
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
            focus_owner: FocusOwner::Tiling(LogicalWindowId(2)),
            hovered_source: None,
            profile: &profile(),
            screen_bounds: bounds(),
            handle_hit_size: HIT_SIZE,
            windows_front_to_back: &[],
        },
    )
    .expect("the focused Slot handle starts Slot Drag");
    assert_eq!(state.target_slot(Point::new(150.0, 300.0)), Some(0));
    assert_eq!(state.target_slot(Point::new(750.0, 300.0)), Some(2));
    assert_eq!(state.target_slot(Point::new(450.0, 300.0)), None);
    assert_eq!(state.target_slot(Point::new(450.0, 700.0)), None);

    assert_eq!(state.source_window(), LogicalWindowId(2));
    let mut targets = state.target_windows().collect::<Vec<_>>();
    targets.sort();
    assert_eq!(targets, vec![LogicalWindowId(1), LogicalWindowId(3)]);

    assert_eq!(
        state.window_at(Point::new(150.0, 300.0)),
        Some(LogicalWindowId(1))
    );
    assert_eq!(
        state.window_at(Point::new(750.0, 300.0)),
        Some(LogicalWindowId(3))
    );
    assert!(
        state.window_at(Point::new(450.0, 300.0)).is_none(),
        "the source Slot and empty space never gain a drop-active state"
    );
}

#[test]
fn frontmost_non_tiled_window_masks_the_target_but_background_occluders_do_not() {
    let tree = tree();
    let memory: LayoutMemory = LayoutMemory::default();
    let handle = placement_of(LogicalWindowId(2), bounds());
    let point = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    let target_rect = Rect::new(600.0, 0.0, 300.0, 600.0);
    let front = [
        SlotDragWindowRect {
            window_id: LogicalWindowId(9),
            rect: target_rect,
        },
        SlotDragWindowRect {
            window_id: LogicalWindowId(3),
            rect: target_rect,
        },
    ];
    let state = SlotDragState::begin(
        point,
        SlotDragContext {
            space_id: SpaceId(7),
            tree: &tree,
            memory: &memory,
            focus_owner: FocusOwner::Tiling(LogicalWindowId(2)),
            hovered_source: None,
            profile: &profile(),
            screen_bounds: bounds(),
            handle_hit_size: HIT_SIZE,
            windows_front_to_back: &front,
        },
    )
    .unwrap();
    assert_eq!(state.target_slot(Point::new(150.0, 300.0)), Some(0));
    assert_eq!(state.target_slot(Point::new(750.0, 300.0)), None);

    let behind = [
        SlotDragWindowRect {
            window_id: LogicalWindowId(3),
            rect: target_rect,
        },
        SlotDragWindowRect {
            window_id: LogicalWindowId(9),
            rect: target_rect,
        },
    ];
    let state = SlotDragState::begin(
        point,
        SlotDragContext {
            space_id: SpaceId(7),
            tree: &tree,
            memory: &memory,
            focus_owner: FocusOwner::Tiling(LogicalWindowId(2)),
            hovered_source: None,
            profile: &profile(),
            screen_bounds: bounds(),
            handle_hit_size: HIT_SIZE,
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
    let memory: LayoutMemory = LayoutMemory::default();
    let handle = placement_of(LogicalWindowId(2), bounds());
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
            focus_owner: FocusOwner::Tiling(LogicalWindowId(2)),
            hovered_source: None,
            profile: &profile(),
            screen_bounds: bounds(),
            handle_hit_size: HIT_SIZE,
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
            ContainerNode::leaf(NodeId(1), LogicalWindowId(2)),
            ContainerNode::leaf(NodeId(2), LogicalWindowId(1)),
            ContainerNode::leaf(NodeId(3), LogicalWindowId(3)),
        ],
        Some(vec![1.0, 1.0, 1.0]),
    );
    let mut changed_tree = ContainerTree::new(tree.config.clone());
    changed_tree.set_root(Some(changed));
    assert!(!state.is_valid(SpaceId(7), &changed_tree, &profile()));
}
