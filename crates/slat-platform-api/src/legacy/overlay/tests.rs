//! Tests for Split Divider placement, hit testing, cursor mapping and drag.

use super::{
    PointerCursor, SplitHandleDrag, SplitHandlePlacement, split_handle_at, split_handle_placements,
};
use crate::legacy::{NodeId, Point, Rect, SpaceId, SplitDividerState};
use slat_core::{ContainerNode, ContainerTree, SplitOrientation};
use slat_core::{LayoutConfig, LayoutPadding};

fn split_tree() -> ContainerTree {
    let root = ContainerNode::split(
        NodeId(3),
        SplitOrientation::Horizontal,
        vec![
            ContainerNode::leaf(NodeId(1), crate::legacy::LogicalWindowId(101)),
            ContainerNode::leaf(NodeId(2), crate::legacy::LogicalWindowId(102)),
        ],
        Some(vec![0.5, 0.5]),
    );
    let mut tree = ContainerTree::new(LayoutConfig {
        space_padding: LayoutPadding {
            top: 0.0,
            bottom: 0.0,
            left: 0.0,
            right: 0.0,
        },
        min_container_size: crate::legacy::Size::new(100.0, 100.0),
        ..LayoutConfig::default()
    });
    tree.set_root(Some(root));
    tree
}

#[test]
fn one_divider_covers_the_whole_seam_between_each_sibling_pair() {
    // Default Container Padding is 6pt, so adjacent windows are 12pt apart
    // and the hot zone is that 12pt band, centred on the seam.
    let tree = split_tree();
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let handles = split_handle_placements(&tree, screen);
    assert_eq!(handles.len(), 1);
    assert_eq!(handles[0].split_id, NodeId(3));
    assert_eq!(handles[0].left_child_index, 0);
    assert_eq!(handles[0].handle_rect, Rect::new(494.0, 0.0, 12.0, 800.0));
    assert_eq!(handles[0].available_length, 1000.0);
    assert_eq!(
        split_handle_at(Point::new(500.0, 400.0), &handles).map(|handle| handle.split_id),
        Some(NodeId(3))
    );
}

/// The old 64pt pill only answered at the seam's midpoint. The whole seam
/// is hot now, so the far end of the same boundary resizes too.
#[test]
fn the_far_end_of_the_seam_is_still_a_hit() {
    let tree = split_tree();
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let handles = split_handle_placements(&tree, screen);
    for y in [1.0, 100.0, 400.0, 799.0] {
        assert!(
            split_handle_at(Point::new(500.0, y), &handles).is_some(),
            "y = {y} inside the seam must hit"
        );
    }
    // Outside the band (12pt wide around x = 500) is not the divider.
    assert!(split_handle_at(Point::new(480.0, 400.0), &handles).is_none());
    assert!(split_handle_at(Point::new(520.0, 400.0), &handles).is_none());
}

#[test]
fn every_sibling_pair_gets_its_own_full_length_divider() {
    let root = ContainerNode::split(
        NodeId(9),
        SplitOrientation::Horizontal,
        vec![
            ContainerNode::leaf(NodeId(1), crate::legacy::LogicalWindowId(101)),
            ContainerNode::leaf(NodeId(2), crate::legacy::LogicalWindowId(102)),
            ContainerNode::leaf(NodeId(4), crate::legacy::LogicalWindowId(103)),
        ],
        Some(vec![0.25, 0.5, 0.25]),
    );
    let mut tree = split_tree();
    tree.set_root(Some(root));
    let handles = split_handle_placements(&tree, Rect::new(0.0, 0.0, 1000.0, 800.0));
    assert_eq!(handles.len(), 2);
    assert_eq!(
        handles
            .iter()
            .map(|handle| handle.left_child_index)
            .collect::<Vec<_>>(),
        vec![0, 1]
    );
    assert!(handles.iter().all(
        |handle| handle.handle_rect == Rect::new(handle.handle_rect.origin.x, 0.0, 12.0, 800.0)
    ));
    assert_eq!(handles[0].handle_rect.origin.x, 244.0);
    assert_eq!(handles[1].handle_rect.origin.x, 744.0);
}

/// A `Vertical` split stacks its children, so its seam runs across the
/// parent's full width.
#[test]
fn a_vertical_split_divider_runs_across_the_parent_width() {
    let mut tree = split_tree();
    tree.set_root(Some(ContainerNode::split(
        NodeId(3),
        SplitOrientation::Vertical,
        vec![
            ContainerNode::leaf(NodeId(1), crate::legacy::LogicalWindowId(101)),
            ContainerNode::leaf(NodeId(2), crate::legacy::LogicalWindowId(102)),
        ],
        Some(vec![0.5, 0.5]),
    )));
    let handles = split_handle_placements(&tree, Rect::new(0.0, 0.0, 1000.0, 800.0));
    assert_eq!(handles[0].handle_rect, Rect::new(0.0, 394.0, 1000.0, 12.0));
    assert_eq!(handles[0].available_length, 800.0);
}

/// Zero Container Padding puts the windows flush, yet the hot zone keeps its
/// 8pt floor so the divider stays reachable.
#[test]
fn zero_padding_still_leaves_an_eight_point_hot_zone() {
    let mut tree = split_tree();
    tree.config.container_padding = 0.0;
    let handles = split_handle_placements(&tree, Rect::new(0.0, 0.0, 1000.0, 800.0));
    assert_eq!(handles[0].handle_rect, Rect::new(496.0, 0.0, 8.0, 800.0));
}

/// The placement carries the raw window gap beside its floored hot zone. The
/// rail is a state token that ignores both (Hover 1pt), so the gap only
/// widens the reachable band, never the paint.
#[test]
fn a_placement_reports_the_raw_seam_gap_beside_its_floored_hot_zone() {
    for (padding, gap, hot) in [(0.0, 0.0, 8.0), (2.0, 4.0, 8.0), (6.0, 12.0, 12.0)] {
        let mut tree = split_tree();
        tree.config.container_padding = padding;
        let handles = split_handle_placements(&tree, Rect::new(0.0, 0.0, 1000.0, 800.0));
        assert_eq!(handles[0].seam_gap, gap, "padding {padding}");
        assert_eq!(handles[0].handle_rect.size.width, hot, "padding {padding}");
        assert_eq!(
            crate::legacy::divider_line_thickness(
                crate::legacy::SplitDividerState::Hover,
                Default::default()
            ),
            1.0,
            "padding {padding}"
        );
    }
}

/// A wide window gap must not make the control look like a slab: the hot
/// zone follows the gap, but the rail stays the spec's hairline.
#[test]
fn the_painted_line_is_thinner_than_a_wide_hot_zone() {
    let mut tree = split_tree();
    tree.config.container_padding = 20.0;
    let handles = split_handle_placements(&tree, Rect::new(0.0, 0.0, 1000.0, 800.0));
    let thickness = handles[0].handle_rect.size.width;
    assert_eq!(thickness, 40.0);
    assert_eq!(
        crate::legacy::divider_line_thickness(
            crate::legacy::SplitDividerState::Dragging,
            Default::default()
        ),
        2.0
    );
}

/// ADR-0045: the visible difference is a daemon fact carried inside the
/// placement, it is not re-derived by the carrier. Geometry production leaves
/// `visible_rects` empty, so a freshly placed divider reveals nothing until
/// the presenter stamps the difference.
#[test]
fn geometry_production_leaves_the_visible_difference_empty() {
    let tree = split_tree();
    let handles = split_handle_placements(&tree, Rect::new(0.0, 0.0, 1000.0, 800.0));
    let divider = &handles[0];
    assert!(
        divider.visible_rects.is_empty(),
        "a placement carries no occlusion difference before the daemon computes it"
    );
    assert!(
        !divider.reveals_at(Point::new(500.0, 400.0)),
        "an unstamped divider must reveal nothing: it has no reachable pixel"
    );
}

#[test]
fn only_unoccluded_pixels_reveal_the_divider() {
    let tree = split_tree();
    let handles = split_handle_placements(&tree, Rect::new(0.0, 0.0, 1000.0, 800.0));
    let divider = &handles[0];
    // A window covering the top half of the hot zone leaves the bottom half
    // reachable.
    let covering_top = Rect::new(480.0, 0.0, 40.0, 400.0);
    let mut stamped = divider.clone();
    stamped.visible_rects = stamped.visible_rects_against(&[covering_top]);
    assert!(!stamped.reveals_at(Point::new(500.0, 100.0)));
    assert!(stamped.reveals_at(Point::new(500.0, 600.0)));
    // A window covering the whole hot zone hides the divider entirely: it
    // must not reveal, must not take the cursor and must pass clicks
    // through.
    let covering_all = Rect::new(0.0, 0.0, 1000.0, 800.0);
    assert!(divider.visible_rects_against(&[covering_all]).is_empty());
    let mut covered = divider.clone();
    covered.visible_rects = covered.visible_rects_against(&[covering_all]);
    assert!(!covered.reveals_at(Point::new(500.0, 400.0)));
    // No occluder at all: every hot-zone pixel is reachable.
    assert_eq!(
        divider.visible_rects_against(&[]),
        vec![divider.handle_rect]
    );
}

#[test]
fn horizontal_drag_delta_uses_the_actual_parent_width() {
    let tree = split_tree();
    let screen = Rect::new(0.0, 0.0, 1900.0, 800.0);
    let handles = split_handle_placements(&tree, screen);
    let mut drag = SplitHandleDrag::default();
    assert!(drag.begin(SpaceId(1), Point::new(950.0, 400.0), &handles));
    let change = drag
        .drag(Point::new(1050.0, 400.0))
        .expect("a horizontal drag produces one ratio delta");
    assert!((change.delta - 100.0 / 1900.0).abs() < 1e-9, "{change:?}");
}

#[test]
fn vertical_drag_down_increases_the_top_child_ratio() {
    let mut tree = split_tree();
    tree.set_root(Some(ContainerNode::split(
        NodeId(3),
        SplitOrientation::Vertical,
        vec![
            ContainerNode::leaf(NodeId(1), crate::legacy::LogicalWindowId(101)),
            ContainerNode::leaf(NodeId(2), crate::legacy::LogicalWindowId(102)),
        ],
        Some(vec![0.5, 0.5]),
    )));
    let screen = Rect::new(0.0, 0.0, 1900.0, 800.0);
    let handles = split_handle_placements(&tree, screen);
    let mut drag = SplitHandleDrag::default();
    assert!(drag.begin(SpaceId(1), Point::new(950.0, 400.0), &handles));
    let change = drag
        .drag(Point::new(950.0, 500.0))
        .expect("a vertical drag produces one ratio delta");
    assert!((change.delta - (100.0 / 800.0)).abs() < 1e-9, "{change:?}");
    tree.adjust_ratio(
        change.split_id,
        change.left_child_index,
        change.delta,
        tree.config.min_container_size,
        change.parent_rect,
    );
    assert!(
        tree.root().unwrap().ratios()[0] > 0.5,
        "dragging down must enlarge the top child"
    );
}

#[test]
fn split_handle_drag_is_bound_to_its_originating_space() {
    let tree = split_tree();
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let handles = split_handle_placements(&tree, screen);
    let mut drag = SplitHandleDrag::default();
    assert!(drag.begin(SpaceId(7), Point::new(500.0, 400.0), &handles));
    assert_eq!(drag.space_id(), Some(SpaceId(7)));
    assert!(drag.is_valid_for(SpaceId(7), &handles));
    assert!(!drag.is_valid_for(SpaceId(8), &handles));
    assert!(drag.end());
    assert_eq!(drag.space_id(), None);
}

/// 票 #113: the resize cursor follows the **drag** axis, not the axis the
/// seam happens to be drawn on. A `Horizontal` split lays its children out
/// side by side, so its seam is a vertical line and the pointer moves
/// left/right — `HorizontalResize` (left-right narrow). `Vertical` is the
/// mirror image. A reversal here is the #113 bug.
#[test]
fn the_cursor_follows_the_drag_axis_not_the_seam_axis() {
    assert_eq!(
        PointerCursor::for_handle(&SplitHandlePlacement {
            split_id: NodeId(3),
            left_child_index: 0,
            orientation: SplitOrientation::Horizontal,
            handle_rect: Rect::new(494.0, 0.0, 12.0, 800.0),
            parent_rect: Rect::new(0.0, 0.0, 1000.0, 800.0),
            available_length: 1000.0,
            state: SplitDividerState::Idle,
            seam_gap: 12.0,
            visible_rects: Vec::new(),
        }),
        PointerCursor::HorizontalResize,
        "a side-by-side split must show the left-right resize cursor"
    );
    assert_eq!(
        PointerCursor::for_handle(&SplitHandlePlacement {
            split_id: NodeId(3),
            left_child_index: 0,
            orientation: SplitOrientation::Vertical,
            handle_rect: Rect::new(0.0, 394.0, 1000.0, 12.0),
            parent_rect: Rect::new(0.0, 0.0, 1000.0, 800.0),
            available_length: 800.0,
            state: SplitDividerState::Idle,
            seam_gap: 12.0,
            visible_rects: Vec::new(),
        }),
        PointerCursor::VerticalResize,
        "a stacked split must show the up-down resize cursor"
    );
}

#[test]
fn cursor_and_drag_delta_follow_handle_orientation() {
    let tree = split_tree();
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let handles = split_handle_placements(&tree, screen);
    let mut drag = SplitHandleDrag::default();
    assert_eq!(
        split_handle_at(Point::new(500.0, 400.0), &handles).map(PointerCursor::for_handle),
        Some(PointerCursor::HorizontalResize)
    );
    assert!(drag.begin(SpaceId(1), Point::new(500.0, 400.0), &handles));
    let change = drag
        .drag(Point::new(600.0, 400.0))
        .expect("a horizontal drag produces one ratio delta");
    assert_eq!(change.split_id, NodeId(3));
    assert_eq!(change.left_child_index, 0);
    assert!((change.delta - 100.0 / 1000.0).abs() < 1e-9);
    assert_eq!(change.parent_rect, screen);
    assert!(drag.end());
}

/// 票 06: a tick whose axis delta is real but tiny still produces its
/// delta — the cursor projects onto the boundary every tick, so the
/// handle never falls behind on slow drags. Only a zero delta (a
/// duplicate event or pure perpendicular motion) is a no-op.
#[test]
fn sub_threshold_drag_ticks_keep_tracking_the_cursor() {
    let tree = split_tree();
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let handles = split_handle_placements(&tree, screen);
    let mut drag = SplitHandleDrag::default();
    assert!(drag.begin(SpaceId(1), Point::new(500.0, 400.0), &handles));
    // available_length is 1000, so 0.5pt per tick is well under any
    // magnitude floor; the old `|delta| <= 0.001` dropped every tick
    // and froze the handle while the cursor moved.
    let mut expected_x = 500.0;
    for tick in 1..=20u32 {
        expected_x += 0.5;
        let change = drag
            .drag(Point::new(expected_x, 400.0))
            .expect("a sub-threshold tick still produces its ratio delta");
        assert!(
            (change.delta - 0.0005).abs() < 1e-9,
            "tick {tick}: {change:?}"
        );
    }
    // Pure perpendicular motion carries no boundary delta: still a no-op.
    assert!(drag.drag(Point::new(expected_x, 450.0)).is_none());
}
