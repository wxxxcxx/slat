use super::super::ContainerTree;
use super::support::config;
use crate::legacy::{LogicalWindowId, Rect};
use slat_core::{LayoutConfig, LayoutPadding};

#[test]
fn single_window_dwindle_occupies_the_padded_screen() {
    let mut tree = ContainerTree::new(LayoutConfig {
        space_padding: LayoutPadding {
            top: 10.0,
            bottom: 10.0,
            left: 10.0,
            right: 10.0,
        },
        container_padding: 0.0,
        ..LayoutConfig::default()
    });
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);

    tree.insert_dwindle(&[LogicalWindowId(101)], screen);

    let layouts = tree.compute_layout(screen);
    assert_eq!(layouts.len(), 1);
    let (_, rect) = layouts.into_iter().next().unwrap();
    assert_eq!(rect, Rect::new(10.0, 10.0, 980.0, 780.0));
    assert_eq!(tree.focused_window_id(), Some(LogicalWindowId(101)));
}

#[test]
fn dwindle_follows_active_order_and_the_longer_edge() {
    let mut tree = ContainerTree::new(config(0.0, 10.0));
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);

    tree.insert_dwindle(
        &[
            LogicalWindowId(101),
            LogicalWindowId(102),
            LogicalWindowId(103),
        ],
        screen,
    );

    let layouts = tree.compute_layout(screen);
    let leaves = tree.all_leaves();
    let rect = |window_id| {
        let id = leaves
            .iter()
            .find(|(_, candidate)| *candidate == LogicalWindowId(window_id))
            .unwrap()
            .0;
        layouts[&id]
    };
    assert_eq!(rect(101), Rect::new(10.0, 10.0, 480.0, 780.0));
    assert_eq!(rect(102), Rect::new(510.0, 10.0, 480.0, 380.0));
    assert_eq!(rect(103), Rect::new(510.0, 410.0, 480.0, 380.0));
    assert_eq!(
        tree.all_window_ids(),
        vec![
            LogicalWindowId(101),
            LogicalWindowId(102),
            LogicalWindowId(103)
        ]
    );
}

#[test]
fn adjacent_windows_are_twice_the_container_padding_apart() {
    let mut tree = ContainerTree::new(config(10.0, 6.0));
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    tree.insert_dwindle(&[LogicalWindowId(101), LogicalWindowId(102)], screen);

    let layouts = tree.compute_layout(screen);
    let rect = |window_id| {
        let id = tree.find_leaf(LogicalWindowId(window_id)).unwrap().0;
        layouts[&id]
    };
    let left = rect(101);
    let right = rect(102);
    assert_eq!(left, Rect::new(16.0, 16.0, 478.0, 768.0));
    assert_eq!(right, Rect::new(506.0, 16.0, 478.0, 768.0));
    assert_eq!(right.origin.x - (left.origin.x + left.size.width), 12.0);
    assert_eq!(left.origin.x, 10.0 + 6.0);
    assert_eq!(left.origin.y, 10.0 + 6.0);
}

#[test]
fn nested_splits_keep_the_same_container_padding_between_windows() {
    let mut tree = ContainerTree::new(config(0.0, 5.0));
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    tree.insert_dwindle(
        &[
            LogicalWindowId(101),
            LogicalWindowId(102),
            LogicalWindowId(103),
        ],
        screen,
    );

    let layouts = tree.compute_layout(screen);
    let rect = |window_id| {
        let id = tree.find_leaf(LogicalWindowId(window_id)).unwrap().0;
        layouts[&id]
    };
    let a = rect(101);
    let b = rect(102);
    assert_eq!(a, Rect::new(5.0, 5.0, 490.0, 790.0));
    assert_eq!(b, Rect::new(505.0, 5.0, 490.0, 390.0));
    assert_eq!(b.origin.x - (a.origin.x + a.size.width), 10.0);
}

#[test]
fn zero_container_padding_makes_windows_touch_and_large_padding_clamps_to_zero() {
    let mut touching = ContainerTree::new(config(0.0, 0.0));
    touching.insert_dwindle(
        &[LogicalWindowId(101), LogicalWindowId(102)],
        Rect::new(0.0, 0.0, 1000.0, 800.0),
    );
    let layouts = touching.compute_layout(Rect::new(0.0, 0.0, 1000.0, 800.0));
    let rect = |window_id| {
        let id = touching.find_leaf(LogicalWindowId(window_id)).unwrap().0;
        layouts[&id]
    };
    assert_eq!(rect(101), Rect::new(0.0, 0.0, 500.0, 800.0));
    assert_eq!(rect(102), Rect::new(500.0, 0.0, 500.0, 800.0));

    let mut clamped = ContainerTree::new(config(0.0, 600.0));
    clamped.insert_dwindle(&[LogicalWindowId(101)], Rect::new(0.0, 0.0, 1000.0, 800.0));
    let layouts = clamped.compute_layout(Rect::new(0.0, 0.0, 1000.0, 800.0));
    let (_, rect) = layouts.into_iter().next().unwrap();
    assert_eq!(rect.size, crate::legacy::Size::new(0.0, 0.0));
}

#[test]
fn container_layout_tiles_without_gaps() {
    let mut tree = ContainerTree::new(config(10.0, 6.0));
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    tree.insert_dwindle(&[LogicalWindowId(101), LogicalWindowId(102)], screen);

    let containers = tree.compute_container_layout(screen);
    let leaves = tree.all_leaves();
    let left = containers[&leaves[0].0];
    let right = containers[&leaves[1].0];
    assert_eq!(left, Rect::new(10.0, 10.0, 490.0, 780.0));
    assert_eq!(right, Rect::new(500.0, 10.0, 490.0, 780.0));
    assert_eq!(left.origin.x + left.size.width, right.origin.x);
}

#[test]
fn insertion_splits_only_the_focused_slot_and_preserves_siblings() {
    let mut tree = ContainerTree::new(config(0.0, 0.0));
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    tree.insert_dwindle(&[LogicalWindowId(101), LogicalWindowId(102)], screen);
    let focused = tree.find_leaf(LogicalWindowId(102)).unwrap().0;
    tree.set_focused_node(Some(focused));

    tree.insert(LogicalWindowId(103), screen);

    let layouts = tree.compute_layout(screen);
    let rect = |window_id| {
        let id = tree.find_leaf(LogicalWindowId(window_id)).unwrap().0;
        layouts[&id]
    };
    assert_eq!(rect(101), Rect::new(0.0, 0.0, 500.0, 800.0));
    assert_eq!(rect(102), Rect::new(500.0, 0.0, 500.0, 400.0));
    assert_eq!(rect(103), Rect::new(500.0, 400.0, 500.0, 400.0));
}

#[test]
fn removal_collapses_singleton_splits() {
    let mut tree = ContainerTree::new(LayoutConfig::default());
    tree.insert_dwindle(
        &[LogicalWindowId(101), LogicalWindowId(102)],
        Rect::new(0.0, 0.0, 1000.0, 800.0),
    );

    tree.remove(LogicalWindowId(102));

    assert_eq!(tree.all_window_ids(), vec![LogicalWindowId(101)]);
    assert!(tree.root().unwrap().is_leaf());
}
