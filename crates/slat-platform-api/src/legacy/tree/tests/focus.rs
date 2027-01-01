use super::super::{ContainerNode, ContainerTree, SplitOrientation};
use super::support::focus_tree;
use crate::legacy::{FocusDirection, LogicalWindowId, NodeId};
use slat_core::{FocusWrapping, LayoutConfig};

#[test]
fn focus_parent_and_child_preserve_split_identity_and_mru_stack() {
    let (mut tree, leaf_a, vertical, leaf_b, leaf_c) = focus_tree(FocusWrapping::Off);

    tree.set_focused_node(Some(leaf_c));
    tree.set_focused_node(Some(leaf_b));
    tree.set_focused_node(Some(leaf_c));

    assert_eq!(tree.focus_parent(), Some(vertical));
    assert_eq!(tree.focus_child(), Some(leaf_c));
    assert_eq!(
        tree.find_node(vertical).unwrap().orientation(),
        Some(SplitOrientation::Vertical)
    );
    assert_ne!(leaf_a, leaf_c);
}

#[test]
fn directional_focus_walks_the_tree_and_descends_the_focus_stack() {
    let (mut tree, leaf_a, vertical, leaf_b, leaf_c) = focus_tree(FocusWrapping::Off);
    tree.set_focused_node(Some(leaf_c));
    tree.set_focused_node(Some(leaf_b));
    tree.set_focused_node(Some(leaf_a));

    assert_eq!(tree.focus_direction(FocusDirection::Right), Some(leaf_b));
    assert_eq!(tree.focus_direction(FocusDirection::Down), Some(leaf_c));
    assert_eq!(tree.focus_direction(FocusDirection::Up), Some(leaf_b));
    assert_eq!(tree.focus_direction(FocusDirection::Left), Some(leaf_a));
    assert_eq!(tree.focused_window_id(), Some(LogicalWindowId(1)));
    assert_eq!(tree.focus_next(), Some(leaf_b));
    tree.set_focused_node(Some(vertical));
    assert_eq!(tree.focus_prev(), Some(leaf_a));
    assert_eq!(tree.find_node(vertical).unwrap().id(), vertical);
}

#[test]
fn focus_wrapping_off_stays_at_the_edge_and_geometry_is_never_read() {
    let (mut tree, leaf_a, ..) = focus_tree(FocusWrapping::Off);

    // set_root established a tree without ever computing a layout. A geometry-based
    // implementation would have no rectangles to consult and could not return this result.
    assert_eq!(tree.focus_direction(FocusDirection::Left), Some(leaf_a));
    assert_eq!(tree.focused_node_id(), Some(leaf_a));
}

#[test]
fn focus_wrapping_on_and_workspace_wrap_to_the_lowest_mru_candidate() {
    for wrapping in [FocusWrapping::On, FocusWrapping::Workspace] {
        let (mut tree, leaf_a, _, leaf_b, leaf_c) = focus_tree(wrapping);
        tree.set_focused_node(Some(leaf_b));
        tree.set_focused_node(Some(leaf_c));
        tree.set_focused_node(Some(leaf_b));
        tree.set_focused_node(Some(leaf_a));

        assert_eq!(tree.focus_direction(FocusDirection::Left), Some(leaf_b));
    }
}

#[test]
fn focus_wrapping_force_wraps_within_the_first_matching_parent() {
    let leaf_x = ContainerNode::leaf(NodeId(10), LogicalWindowId(10));
    let leaf_a = ContainerNode::leaf(NodeId(11), LogicalWindowId(11));
    let leaf_b = ContainerNode::leaf(NodeId(12), LogicalWindowId(12));
    let inner = ContainerNode::split(
        NodeId(13),
        SplitOrientation::Horizontal,
        vec![leaf_a.clone(), leaf_b.clone()],
        None,
    );
    let root = ContainerNode::split(
        NodeId(14),
        SplitOrientation::Horizontal,
        vec![leaf_x.clone(), inner],
        None,
    );
    let mut tree = ContainerTree::new(LayoutConfig {
        focus_wrapping: FocusWrapping::Force,
        ..LayoutConfig::default()
    });
    tree.set_root(Some(root));
    tree.set_focused_node(Some(leaf_a.id()));
    assert_eq!(
        tree.focus_direction(FocusDirection::Left),
        Some(leaf_b.id())
    );

    let mut on_tree = ContainerTree::new(LayoutConfig {
        focus_wrapping: FocusWrapping::On,
        ..LayoutConfig::default()
    });
    on_tree.set_root(Some(ContainerNode::split(
        NodeId(14),
        SplitOrientation::Horizontal,
        vec![
            leaf_x,
            ContainerNode::split(
                NodeId(13),
                SplitOrientation::Horizontal,
                vec![leaf_a, leaf_b],
                None,
            ),
        ],
        None,
    )));
    on_tree.set_focused_node(Some(NodeId(11)));
    assert_eq!(
        on_tree.focus_direction(FocusDirection::Left),
        Some(NodeId(10))
    );
}

#[test]
fn removing_the_focused_window_leaves_no_dangling_focus() {
    let (mut tree, leaf_a, _, leaf_b, _) = focus_tree(FocusWrapping::Off);
    tree.remove(LogicalWindowId(1));
    assert_eq!(tree.focused_node_id(), Some(leaf_b));
    assert_eq!(tree.focused_window_id(), Some(LogicalWindowId(2)));

    tree.remove(LogicalWindowId(2));
    tree.remove(LogicalWindowId(3));
    assert_eq!(tree.focused_node_id(), None);
    assert_eq!(tree.focused_window_id(), None);
    assert_eq!(tree.root(), None);
    assert_ne!(leaf_a, leaf_b);
}
